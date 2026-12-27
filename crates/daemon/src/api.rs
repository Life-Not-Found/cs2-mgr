use crate::{
    config::Config,
    presets::{self, Preset},
    servers::ServerHub,
    store::Store,
    tournament::Tournament,
};
use axum::{
    body::Body,
    extract::{DefaultBodyLimit, Path, Request, State},
    http::{header, HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{
        sse::{Event, KeepAlive, Sse},
        Html, IntoResponse, Response,
    },
    routing::{delete, get, post, put},
    Json, Router,
};
use serde_json::{json, Map, Value};
use std::{
    convert::Infallible,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::broadcast;
use tokio_stream::{wrappers::BroadcastStream, Stream, StreamExt};

const UI: &str = include_str!("../ui/index.html");
/// Capture types: grenades, "route" (a recorded walk), "jump" (a skill jump from the plugin's /rec) and "wallbang" (a spray through a wall).
const TYPES: [&str; 7] = ["smoke", "flash", "molly", "he", "route", "jump", "wallbang"];

/// Given what lets a window take the focus on Wayland (an activation token).
pub type ShowWindow = Box<dyn Fn(Option<String>) + Send>;

pub struct AppState {
    cfg: Config,
    store: Store,
    inbox: Mutex<Vec<Value>>,
    tx: broadcast::Sender<(String, String)>,
    counter: AtomicU64,
    write_lock: tokio::sync::Mutex<()>,
    server: Arc<ServerHub>,
    updates: Arc<crate::update::Updates>,
    /// Told when the manager should close (POST /api/quit).
    pub quit: tokio::sync::Notify,
    /// The program an update just replaced: main starts it after closing.
    pub relaunch: Mutex<Option<std::path::PathBuf>>,
    /// Brings the manager's window to the front, when it has one (window.rs).
    pub show: Mutex<Option<ShowWindow>>,
    /// Saved presets (presets.json). Held across a whole create/update/launch so they cannot interleave.
    presets: tokio::sync::Mutex<Vec<Preset>>,
    /// The tournament of the Versus gamemode (tournament.json).
    tournament: tokio::sync::Mutex<Tournament>,
}

impl AppState {
    pub fn server_hub(&self) -> Arc<ServerHub> {
        self.server.clone()
    }

    pub fn new(cfg: Config) -> std::io::Result<Self> {
        let store = Store::open(&cfg.data_dir)?;
        let inbox = store
            .read_sync("inbox.json")
            .and_then(|b| serde_json::from_slice::<Vec<Value>>(&b).ok())
            .unwrap_or_default();
        let bind = cfg.bind.parse::<std::net::SocketAddr>().ok();
        let loopback = bind.is_some_and(|a| a.ip().is_loopback());
        let server = ServerHub::new(cfg.data_dir.clone(), loopback || cfg.allow_exec_settings, plugin_url(bind), cfg.token.clone());
        let (tx, _) = broadcast::channel(64);
        let mut presets = match store.read_sync("presets.json") {
            Some(b) => serde_json::from_slice::<Vec<Preset>>(&b).map_err(|e| std::io::Error::other(format!("presets.json: {e}")))?,
            None => presets::starter_presets(&server.legacy_map(), now_ms() / 1000),
        };
        // Gamemodes of an older version: what is the whole server's goes there, the rest into today's form. The file as it
        // was stays beside it.
        let wide = take_server_wide(&mut presets, &server.active_preset());
        if (presets::tidy_all(&mut presets, &presets::load_modes(&cfg.data_dir).0) || !wide.is_empty()) && store.read_sync("presets.json").is_some() {
            server.adopt_server_wide(&wide).map_err(std::io::Error::other)?;
            let file = cfg.data_dir.join("presets.json");
            std::fs::copy(&file, cfg.data_dir.join("presets.before-update.json"))?;
            presets::write_atomic(&file, &serde_json::to_string_pretty(&presets)?).map_err(std::io::Error::other)?;
        }
        let tournament = store.read_sync("tournament.json").and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Ok(Self { tournament: tokio::sync::Mutex::new(tournament), cfg, store, inbox: Mutex::new(inbox), tx, counter: AtomicU64::new(0), write_lock: tokio::sync::Mutex::new(()), server, updates: Default::default(), quit: Default::default(), relaunch: Default::default(), show: Default::default(), presets: tokio::sync::Mutex::new(presets) })
    }

    fn new_id(&self) -> String {
        format!("{:x}-{:x}", now_ms(), self.counter.fetch_add(1, Ordering::Relaxed))
    }

    async fn persist_inbox(&self) {
        let snapshot = self.inbox.lock().unwrap().clone();
        let _g = self.write_lock.lock().await;
        if let Ok(bytes) = serde_json::to_vec(&snapshot) {
            if let Err(e) = self.store.write("inbox.json", &bytes).await {
                eprintln!("could not save inbox.json: {e}");
            }
        }
    }
}

/// The game server runs on this machine, so the plugin uses loopback unless the manager is bound to one address only.
pub fn plugin_url(bind: Option<std::net::SocketAddr>) -> String {
    let Some(mut a) = bind else { return "http://127.0.0.1:7878".into() };
    if a.ip().is_unspecified() {
        a.set_ip(if a.is_ipv4() { std::net::Ipv4Addr::LOCALHOST.into() } else { std::net::Ipv6Addr::LOCALHOST.into() });
    }
    format!("http://{a}")
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn bad(msg: &str) -> (StatusCode, String) {
    (StatusCode::BAD_REQUEST, msg.to_string())
}

pub fn router(state: Arc<AppState>) -> Router {
    let api = Router::new()
        .route("/db", get(get_db).put(put_db).layer(DefaultBodyLimit::max(64 * 1024 * 1024)))
        .route("/media", get(media_list))
        .route("/media/{id}", get(media_get).put(media_put).delete(media_delete).layer(DefaultBodyLimit::disable()))
        .route("/inbox", get(list_inbox))
        .route("/inbox/{id}", delete(discard))
        .route("/inbox/name", post(name_capture))
        .route("/inbox/kind", post(swap_capture))
        .route("/throw", post(post_throw).layer(DefaultBodyLimit::max(64 * 1024)))
        .route("/events", get(events))
        .route("/update", get(update_status).post(update_install))
        .route("/quit", post(quit))
        .route("/show", post(show))
        .route("/server", get(server_status))
        .route("/server/config", put(server_config))
        .route("/server/install", post(server_install))
        .route("/server/install/plan", get(server_install_plan))
        .route("/server/space", get(server_space))
        .route("/server/folders", get(server_folders))
        .route("/server/capture/install", post(server_capture_install))
        .route("/trainer", get(trainer_lineups))
        .route("/bombdamage/{map}", get(bomb_damage))
        .route("/viewmodel", get(viewmodel_list))
        .route("/viewmodel/{weapon}", get(viewmodel))
        .route("/trainer/jump", post(replace_jump).layer(DefaultBodyLimit::max(256 * 1024)))
        .route("/trainer/jump/swap", post(swap_jump))
        .route("/trainer/lineup", post(replace_lineup).layer(DefaultBodyLimit::max(256 * 1024)))
        .route("/trainer/lineup/swap", post(swap_lineup))
        .route("/trainer/lineup/bot", post(lineup_bot))
        .route("/modes", get(list_modes))
        .route("/presets", get(list_presets).post(create_preset))
        .route("/presets/import", post(import_preset).layer(DefaultBodyLimit::max(1024 * 1024)))
        .route("/presets/{id}/export", get(export_preset))
        .route("/presets/{id}", put(update_preset).delete(delete_preset))
        .route("/presets/{id}/launch", post(launch_preset))
        .route("/server/players", post(server_players).layer(DefaultBodyLimit::max(64 * 1024)))
        .route("/server/admins/{steamid}", put(admin_put).delete(admin_delete))
        .route("/server/start", post(server_start))
        .route("/server/playlist", get(server_playlist).put(server_playlist_order))
        .route("/tournament", get(tournament_view).post(tournament_act).layer(DefaultBodyLimit::max(64 * 1024)))
        .route("/server/goto", get(goto_pending).post(goto_item).delete(goto_done))
        .route("/server/map", post(server_map))
        .route("/server/map/find", get(server_map_find))
        .route("/server/match-end", post(server_match_end))
        .route("/workshop/search", get(workshop_search))
        .route("/workshop/authors", get(workshop_authors))
        .route("/workshop/details", get(workshop_details))
        .route("/tools/cs2-settings", get(cs2_settings))
        .route("/desktop", get(desktop))
        .route("/workshop/resolve", post(workshop_resolve).layer(DefaultBodyLimit::max(256 * 1024)))
        .route("/server/stop", post(server_stop))
        .route("/server/command", post(server_command))
        .route("/server/commands", get(server_commands))
        .route("/server/log", get(server_log))
        .layer(middleware::from_fn_with_state(state.clone(), auth));
    Router::new()
        .route("/", get(index))
        .route("/maps.jpg", get(map_pictures))
        .route("/api/health", get(health))
        .nest("/api", api)
        .with_state(state)
}

/// Header `Authorization: Bearer X` or `?token=X` (EventSource cannot set headers).
async fn auth(State(s): State<Arc<AppState>>, req: Request, next: Next) -> Response {
    let Some(want) = s.cfg.token.as_deref() else {
        return next.run(req).await;
    };
    let by_header = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|t| t == want);
    let by_query = req.uri().query().is_some_and(|q| q.split('&').any(|p| p.strip_prefix("token=") == Some(want)));
    if by_header || by_query {
        next.run(req).await
    } else {
        (StatusCode::UNAUTHORIZED, "missing or wrong token").into_response()
    }
}

async fn index(State(s): State<Arc<AppState>>) -> Response {
    if let Some(dir) = &s.cfg.ui_dir {
        return match tokio::fs::read_to_string(dir.join("index.html")).await {
            Ok(t) => Html(t).into_response(),
            Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, format!("cannot read index.html in ui_dir: {e}")).into_response(),
        };
    }
    Html(UI).into_response()
}

/// Small pictures of CS2's own maps, one image (see STOCK_THUMBS in the UI).
async fn map_pictures() -> Response {
    ([(header::CONTENT_TYPE, "image/jpeg"), (header::CACHE_CONTROL, "max-age=86400")], &include_bytes!("../ui/maps.jpg")[..]).into_response()
}

async fn health(State(s): State<Arc<AppState>>) -> Json<Value> {
    Json(json!({ "ok": true, "name": "cs2-mgr", "version": env!("CARGO_PKG_VERSION"), "auth": s.cfg.token.is_some() }))
}

/// The newest release on GitHub, if there is a newer one than this.
async fn update_status(State(s): State<Arc<AppState>>) -> Json<Value> {
    let (u, on) = (s.updates.clone(), s.cfg.update_check);
    let mut v = tokio::task::spawn_blocking(move || u.status(on)).await.unwrap_or(Value::Null);
    if v["canInstall"] == true {
        // Windows: the game server is the manager's own child and stops with it.
        v["stopsServer"] = json!(cfg!(windows) && s.server.is_running());
        v["players"] = json!(s.server.humans());
    }
    Json(v)
}

/// Body {}: installs the newer version (where canInstall says so) and restarts the manager with it.
async fn update_install(State(s): State<Arc<AppState>>, Json(_): Json<Value>) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let err = |e: String| (StatusCode::CONFLICT, Json(json!({ "error": e })));
    if !s.cfg.update_check {
        return Err(err("looking for new versions is switched off".into()));
    }
    if s.server.is_installing() {
        return Err(err("the game server is being installed or updated; wait for that first".into()));
    }
    let exe = std::env::current_exe().map_err(|e| err(e.to_string()))?;
    let (u, to) = (s.updates.clone(), exe.clone());
    let version = tokio::task::spawn_blocking(move || u.install(&to)).await.map_err(|e| err(e.to_string()))?.map_err(err)?;
    *s.relaunch.lock().unwrap() = Some(exe);
    s.quit.notify_one();
    Ok(Json(json!({ "version": version })))
}

/// Closes the manager (`cs2-mgr --stop`). The JSON body keeps other websites out: a browser asks first, and gets no.
async fn quit(State(s): State<Arc<AppState>>, Json(_): Json<Value>) -> StatusCode {
    s.quit.notify_one();
    StatusCode::NO_CONTENT
}

/// The manager was started again (window.rs): its window comes to the front. `shown` is false when it has none.
async fn show(State(s): State<Arc<AppState>>, Json(b): Json<Value>) -> Json<Value> {
    let show = s.show.lock().unwrap();
    if let Some(f) = &*show {
        f(b["token"].as_str().map(str::to_string));
    }
    Json(json!({ "shown": show.is_some() }))
}

async fn get_db(State(s): State<Arc<AppState>>) -> Response {
    match s.store.read("db.json").await {
        Ok(Some(b)) => ([(header::CONTENT_TYPE, "application/json")], b).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn put_db(State(s): State<Arc<AppState>>, Json(v): Json<Value>) -> Result<StatusCode, (StatusCode, String)> {
    if !v.get("maps").is_some_and(Value::is_object) {
        return Err(bad("body must be a playbook database with a \"maps\" object"));
    }
    let bytes = serde_json::to_vec(&v).map_err(|e| bad(&e.to_string()))?;
    let _g = s.write_lock.lock().await;
    s.store.backup("db.json", Duration::from_secs(600)).await;
    s.store.write("db.json", &bytes).await.map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(StatusCode::NO_CONTENT)
}

// ------------------------------------------------------------------ lineup media

/// Lineup screenshots and videos live in <data>/media/<id>.<ext>; the playbook keeps only {id, kind, name}.
const MEDIA_TYPES: [(&str, &str); 8] = [
    ("png", "image/png"), ("jpg", "image/jpeg"), ("gif", "image/gif"), ("webp", "image/webp"),
    ("mp4", "video/mp4"), ("webm", "video/webm"), ("mov", "video/quicktime"), ("bin", "application/octet-stream"),
];
const MEDIA_MAX: usize = 1 << 30;

fn media_id_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn media_file(dir: &std::path::Path, id: &str) -> Option<(std::path::PathBuf, &'static str)> {
    MEDIA_TYPES.iter().map(|(ext, ct)| (dir.join(format!("{id}.{ext}")), *ct)).find(|(p, _)| p.is_file())
}

async fn media_put(State(s): State<Arc<AppState>>, Path(id): Path<String>, headers: HeaderMap, body: Body) -> Result<StatusCode, (StatusCode, String)> {
    use tokio::io::AsyncWriteExt;
    if !media_id_ok(&id) {
        return Err(bad("bad media id"));
    }
    let ct = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let ct = if ct == "image/jpg" { "image/jpeg".to_string() } else { ct };
    let ext = MEDIA_TYPES.iter().find(|(_, t)| *t == ct).map_or("bin", |(e, _)| *e);
    let dir = s.cfg.data_dir.join("media");
    let ise = |e: std::io::Error| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    tokio::fs::create_dir_all(&dir).await.map_err(ise)?;
    let tmp = dir.join(format!("{id}.part"));
    let mut f = tokio::fs::File::create(&tmp).await.map_err(ise)?;
    let mut stream = body.into_data_stream();
    let mut total = 0usize;
    while let Some(chunk) = stream.next().await {
        let c = match chunk {
            Ok(c) => c,
            Err(e) => { let _ = tokio::fs::remove_file(&tmp).await; return Err(bad(&e.to_string())); }
        };
        total += c.len();
        if total > MEDIA_MAX {
            drop(f);
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err((StatusCode::PAYLOAD_TOO_LARGE, "files are limited to 1 GB".into()));
        }
        f.write_all(&c).await.map_err(ise)?;
    }
    f.flush().await.map_err(ise)?;
    drop(f);
    if let Some((old, _)) = media_file(&dir, &id) {
        let _ = tokio::fs::remove_file(old).await;
    }
    tokio::fs::rename(&tmp, dir.join(format!("{id}.{ext}"))).await.map_err(ise)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn media_get(State(s): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    if !media_id_ok(&id) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let Some((p, ct)) = media_file(&s.cfg.data_dir.join("media"), &id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match tokio::fs::read(&p).await {
        Ok(b) => ([(header::CONTENT_TYPE, ct), (header::CACHE_CONTROL, "private, max-age=31536000, immutable")], b).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn media_delete(State(s): State<Arc<AppState>>, Path(id): Path<String>) -> StatusCode {
    if !media_id_ok(&id) {
        return StatusCode::BAD_REQUEST;
    }
    if let Some((p, _)) = media_file(&s.cfg.data_dir.join("media"), &id) {
        let _ = tokio::fs::remove_file(p).await;
    }
    StatusCode::NO_CONTENT
}

/// Every stored file with its size and age in seconds (the UI sweeps files no lineup uses).
async fn media_list(State(s): State<Arc<AppState>>) -> Json<Value> {
    let mut out = Vec::new();
    if let Ok(mut rd) = tokio::fs::read_dir(s.cfg.data_dir.join("media")).await {
        while let Ok(Some(e)) = rd.next_entry().await {
            let name = e.file_name().to_string_lossy().to_string();
            let Some((id, ext)) = name.rsplit_once('.') else { continue };
            if !media_id_ok(id) || !MEDIA_TYPES.iter().any(|(x, _)| *x == ext) {
                continue;
            }
            let Ok(m) = e.metadata().await else { continue };
            let age = m.modified().ok().and_then(|t| t.elapsed().ok()).map_or(0, |d| d.as_secs());
            out.push(json!({ "id": id, "bytes": m.len(), "age": age }));
        }
    }
    Json(Value::Array(out))
}

/// The map's baked bomb damage for the plugin's /bomb display (bombdamage.rs).
async fn bomb_damage(State(s): State<Arc<AppState>>, Path(map): Path<String>) -> Response {
    let dir = s.server.cfg().install_dir.clone();
    match tokio::task::spawn_blocking(move || crate::bombdamage::for_map(&dir, &map)).await {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err((code, why))) => (StatusCode::from_u16(code).unwrap_or(StatusCode::NOT_FOUND), why).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// The weapons the viewmodel preview can show, and whether CS2's files are here (viewmodel.rs).
async fn viewmodel_list(State(s): State<Arc<AppState>>) -> Json<Value> {
    Json(crate::viewmodel::list(&s.server.cfg().install_dir))
}

/// One weapon in CS2's own hands, out of the installed server's files; ?side=t|ct.
async fn viewmodel(State(s): State<Arc<AppState>>, Path(weapon): Path<String>, axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>) -> Response {
    let dir = s.server.cfg().install_dir.clone();
    let side = q.get("side").cloned().unwrap_or_else(|| "t".into());
    match tokio::task::spawn_blocking(move || crate::viewmodel::get(&dir, &weapon, &side)).await {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(why)) => (StatusCode::NOT_FOUND, why).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// The playbook's in-game lineups by map, for the plugin's trainer and /lineups.
async fn trainer_lineups(State(s): State<Arc<AppState>>) -> Response {
    match s.store.read("db.json").await {
        Ok(b) => {
            let db: Value = b.and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
            let mut out = crate::trainer::lineups(&db);
            out["jumps"] = crate::trainer::jumps(&db);
            Json(out).into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// The plugin's /s in the jump trainer: a better try replaces a skill jump's or boost's recording. The one before stays in `prev`.
async fn replace_jump(State(s): State<Arc<AppState>>, Json(b): Json<Value>) -> Result<Json<Value>, (StatusCode, String)> {
    replace_recording(&s, "jumps", b).await
}

/// The plugin's /s after /adjust in the wallbang trainer: the same for a lineup. `resync` tells the UI to move its
/// markers to the new spot (map coordinates need the radar, which only the UI has).
async fn replace_lineup(State(s): State<Arc<AppState>>, Json(b): Json<Value>) -> Result<Json<Value>, (StatusCode, String)> {
    replace_recording(&s, "lineups", b).await
}

/// /undo: a recording and the one it replaced (`prev`) change places, as the manager's "Earlier recording" button
/// does; `earlier` marks that the older one is in use. Again swaps them back.
async fn swap_jump(State(s): State<Arc<AppState>>, Json(b): Json<Value>) -> Result<Json<Value>, (StatusCode, String)> {
    swap_recording(&s, "jumps", b).await
}

async fn swap_lineup(State(s): State<Arc<AppState>>, Json(b): Json<Value>) -> Result<Json<Value>, (StatusCode, String)> {
    swap_recording(&s, "lineups", b).await
}

/// "jumps" or "lineups": the SSE event and the words for errors.
fn rec_kind(list: &str) -> (&'static str, &'static str) {
    if list == "jumps" { ("jump", "jump") } else { ("lineup", "lineup") }
}

/// Changes one recording of the playbook (db.json) under the write lock; `f` gets the jump or lineup and gives the answer.
async fn change_recording(s: &AppState, list: &str, id: &str, resync: bool, f: impl FnOnce(&mut Value) -> Result<Value, (StatusCode, String)>) -> Result<Json<Value>, (StatusCode, String)> {
    let err = |e: std::io::Error| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    let (event, what) = rec_kind(list);
    let changed = {
        let _g = s.write_lock.lock().await;
        let mut db: Value = s.store.read("db.json").await.map_err(err)?.and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
        let Some(j) = db.get_mut("maps").and_then(Value::as_object_mut).into_iter().flatten()
            .filter_map(|(_, m)| m.get_mut(list)?.as_array_mut()).flatten().find(|j| j["id"] == id)
        else {
            return Err((StatusCode::NOT_FOUND, format!("that {what} is not in the playbook")));
        };
        let out = f(j)?;
        if list == "lineups" && resync {
            j["resync"] = json!(true);
        }
        let bytes = serde_json::to_vec(&db).map_err(|e| bad(&e.to_string()))?;
        s.store.backup("db.json", Duration::from_secs(600)).await;
        s.store.write("db.json", &bytes).await.map_err(err)?;
        out
    };
    let _ = s.tx.send((event.into(), changed.to_string()));
    Ok(Json(changed))
}

async fn replace_recording(s: &AppState, list: &str, b: Value) -> Result<Json<Value>, (StatusCode, String)> {
    let id = b.get("id").and_then(Value::as_str).unwrap_or("").to_string();
    let game = b.get("game").cloned().unwrap_or(Value::Null);
    let ok = if list == "jumps" { crate::trainer::jump_ok(&game) } else { crate::trainer::lineup_ok(&game) };
    if id.is_empty() || !ok {
        return Err(bad(if list == "jumps" { "\"id\" and a \"game\" with pos, ang, land and hops are required" } else { "\"id\" and a \"game\" with pos, ang and land are required" }));
    }
    change_recording(s, list, &id.clone(), true, move |j| {
        j["prev"] = j["game"].take();
        j["game"] = game;
        if let Some(o) = j.as_object_mut() {
            o.remove("earlier"); // the UI's mark that the older of the two is in use
        }
        Ok(json!({ "id": id, "game": j["game"], "prev": j["prev"] }))
    })
    .await
}

async fn swap_recording(s: &AppState, list: &str, b: Value) -> Result<Json<Value>, (StatusCode, String)> {
    let id = b.get("id").and_then(Value::as_str).unwrap_or("").to_string();
    if id.is_empty() {
        return Err(bad("\"id\" is required"));
    }
    let what = rec_kind(list).1;
    change_recording(s, list, &id.clone(), true, move |j| {
        if j["prev"].is_null() {
            return Err((StatusCode::CONFLICT, format!("that {what} has no earlier recording")));
        }
        let game = j["game"].take();
        j["game"] = j["prev"].take();
        j["prev"] = game;
        let earlier = j["earlier"] != json!(true);
        if let Some(o) = j.as_object_mut() {
            if earlier { o.insert("earlier".into(), json!(true)); } else { o.remove("earlier"); }
        }
        Ok(json!({ "id": id, "game": j["game"], "prev": j["prev"], "earlier": earlier, "swapped": true }))
    })
    .await
}

/// /flashbot in game: a flash lineup's bot to blind, `{ id, bot: { pos: [x, y, z], yaw, crouch } }`, or `bot: null` to
/// take it away (the hit radius counts again). SSE "lineup" with `bot`.
async fn lineup_bot(State(s): State<Arc<AppState>>, Json(b): Json<Value>) -> Result<Json<Value>, (StatusCode, String)> {
    let id = b.get("id").and_then(Value::as_str).unwrap_or("").to_string();
    let bot = match b.get("bot") {
        None | Some(Value::Null) => Value::Null,
        Some(v) => crate::trainer::bot_spot(v).ok_or_else(|| bad("\"bot\" needs pos [x, y] or [x, y, z], yaw and crouch, or null"))?,
    };
    if id.is_empty() {
        return Err(bad("\"id\" is required"));
    }
    change_recording(&s, "lineups", &id.clone(), false, move |j| {
        if j["type"] != "flash" {
            return Err((StatusCode::CONFLICT, "only a flash lineup has a bot to blind".into()));
        }
        match j.as_object_mut() {
            Some(o) if bot.is_null() => { o.remove("bot"); }
            Some(o) => { o.insert("bot".into(), bot.clone()); }
            None => {}
        }
        Ok(json!({ "id": id, "bot": bot }))
    })
    .await
}

async fn list_inbox(State(s): State<Arc<AppState>>) -> Json<Vec<Value>> {
    Json(s.inbox.lock().unwrap().clone())
}

/// Called by the game server plugin (or curl) for every captured throw.
async fn post_throw(State(s): State<Arc<AppState>>, Json(mut v): Json<Value>) -> Result<(StatusCode, Json<Value>), (StatusCode, String)> {
    let obj = v.as_object_mut().ok_or_else(|| bad("body must be a JSON object"))?;
    if !obj.get("type").and_then(Value::as_str).is_some_and(|t| TYPES.contains(&t)) {
        return Err(bad("\"type\" must be smoke, flash, molly, he, route, jump or wallbang"));
    }
    obj.insert("id".into(), json!(s.new_id()));
    obj.insert("at".into(), json!(now_ms()));
    s.inbox.lock().unwrap().push(v.clone());
    s.persist_inbox().await;
    let _ = s.tx.send(("throw".into(), v.to_string()));
    Ok((StatusCode::CREATED, Json(v)))
}

/// The plugin's /name: renames the newest capture of that player still waiting in Captures.
async fn name_capture(State(s): State<Arc<AppState>>, Json(b): Json<Value>) -> Result<Json<Value>, (StatusCode, String)> {
    let steamid = b.get("steamid").and_then(Value::as_str).unwrap_or("");
    let name: String = b.get("name").and_then(Value::as_str).unwrap_or("").chars().filter(|c| !c.is_control()).take(80).collect();
    let name = name.trim().to_string();
    if steamid.is_empty() || name.is_empty() {
        return Err(bad("\"steamid\" and \"name\" are required"));
    }
    let renamed = {
        let mut inbox = s.inbox.lock().unwrap();
        inbox.iter_mut().rev().find(|c| c.pointer("/game/steamid").and_then(Value::as_str) == Some(steamid)).map(|c| {
            c["name"] = json!(name);
            if let Some(alt) = c.get_mut("alt").and_then(Value::as_object_mut) {
                alt.insert("name".into(), json!(name));
            }
            c.clone()
        })
    };
    let Some(c) = renamed else {
        return Err((StatusCode::NOT_FOUND, "no capture of yours is waiting in Captures (already imported or discarded?)".into()));
    };
    s.persist_inbox().await;
    let _ = s.tx.send(("rename".into(), json!({ "id": c["id"], "name": name }).to_string()));
    Ok(Json(c))
}

/// A capture that could be a skill jump or a route holds the other version in `alt`: this swaps them. By `id` (Captures),
/// or the newest one of `steamid` (the plugin's /s jump and /s route). Asking for what it already is changes nothing.
async fn swap_capture(State(s): State<Arc<AppState>>, Json(b): Json<Value>) -> Result<Json<Value>, (StatusCode, String)> {
    let text = |k: &str| b.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let (id, steamid, kind) = (text("id"), text("steamid"), text("type"));
    if (id.is_empty() && steamid.is_empty()) || !TYPES.contains(&kind.as_str()) {
        return Err(bad("\"type\" and \"id\" or \"steamid\" are required"));
    }
    let swapped = {
        let mut inbox = s.inbox.lock().unwrap();
        inbox.iter_mut().rev().filter(|c| c.get("alt").is_some_and(Value::is_object))
            .find(|c| if id.is_empty() { c.pointer("/game/steamid").and_then(Value::as_str) == Some(&steamid) } else { c.get("id").and_then(Value::as_str) == Some(&id) })
            .and_then(|c| {
                if c["type"] == kind.as_str() {
                    return Some(c.clone());
                }
                if c["alt"]["type"] != kind.as_str() {
                    return None;
                }
                let mut old = c.take();
                let mut new = old["alt"].take();
                new["id"] = old["id"].clone();
                new["at"] = old["at"].clone();
                old.as_object_mut()?.retain(|k, _| !matches!(k.as_str(), "alt" | "id" | "at"));
                new["alt"] = old;
                *c = new;
                Some(c.clone())
            })
    };
    let Some(c) = swapped else {
        return Err((StatusCode::NOT_FOUND, "no capture that could be that is waiting in Captures (already imported or discarded?)".into()));
    };
    s.persist_inbox().await;
    let _ = s.tx.send(("change".into(), c.to_string()));
    Ok(Json(c))
}

async fn discard(State(s): State<Arc<AppState>>, Path(id): Path<String>) -> StatusCode {
    let removed = {
        let mut inbox = s.inbox.lock().unwrap();
        let before = inbox.len();
        inbox.retain(|c| c.get("id").and_then(Value::as_str) != Some(id.as_str()));
        inbox.len() != before
    };
    if !removed {
        return StatusCode::NOT_FOUND;
    }
    s.persist_inbox().await;
    let _ = s.tx.send(("discard".into(), id));
    StatusCode::NO_CONTENT
}

async fn events(State(s): State<Arc<AppState>>) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let stream = BroadcastStream::new(s.tx.subscribe()).filter_map(|m| m.ok().map(|(kind, data)| Ok::<Event, Infallible>(Event::default().event(kind).data(data))));
    Sse::new(stream).keep_alive(KeepAlive::default())
}

// ------------------------------------------------------------------ game server

type ApiResult = Result<Json<Value>, (StatusCode, Json<Value>)>;

fn fail(code: StatusCode, msg: String) -> (StatusCode, Json<Value>) {
    (code, Json(json!({ "error": msg })))
}

/// Console commands and settings of this CS2 build, for the console's suggestions.
async fn server_commands(State(s): State<Arc<AppState>>) -> Json<Value> {
    Json(s.server.command_list().await)
}

async fn server_status(State(s): State<Arc<AppState>>) -> Json<Value> {
    Json(s.server.status())
}

async fn server_config(State(s): State<Arc<AppState>>, Json(patch): Json<Value>) -> ApiResult {
    // the next start would turn an installed server's files over without asking: it switches through POST
    // /api/server/install, which is confirmed first
    if patch.get("gameFiles").and_then(Value::as_str).is_some_and(|v| v != s.server.cfg().game_files) && s.server.installed() {
        return Err(fail(StatusCode::BAD_REQUEST, "an installed server switches its game files through Server files > Change (POST /api/server/install with confirm), which says first what it deletes".into()));
    }
    let before = s.server.cfg();
    s.server.patch_config(&patch).map_err(|e| fail(StatusCode::BAD_REQUEST, e))?;
    if patch.get("private").is_some() {
        s.server.sync_access().await.map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    }
    server_wide_changed(&s, &before).await?;
    Ok(Json(s.server.status()))
}

/// A new name, password and so on reach a server that runs a gamemode at once, unless the gamemode sets its own.
async fn server_wide_changed(s: &AppState, before: &crate::servers::ServerConfig) -> Result<(), (StatusCode, Json<Value>)> {
    let Some(run) = s.server.running_plan() else { return Ok(()) };
    if before.server_wide_all() == s.server.cfg().server_wide_all() {
        return Ok(());
    }
    let list = s.presets.lock().await;
    let Some(p) = list.iter().find(|p| p.id == run.preset_id) else { return Ok(()) };
    let plan = plan_for(s, p)?;
    let mut changes = presets::Changes::default();
    for ((k, was), (_, now)) in before.server_wide_all().into_iter().zip(s.server.cfg().server_wide_all()) {
        let own = presets::plan(&mode_by_id(s, &p.mode)?, p).is_ok_and(|p| p.cvars.iter().any(|(c, _)| c == k));
        if was != now && !own {
            changes.console.push(presets::cvar_line(k, &now));
        }
    }
    s.server.apply_live(plan, &changes, Vec::new()).await.map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))
}

async fn server_install(State(s): State<Arc<AppState>>, body: axum::body::Bytes) -> ApiResult {
    // The body is optional, so parse it leniently: {"validate": true} forces a full file check, "gameFiles" picks
    // "download" or "cs2" (gamefiles.rs), "plugin": true adds the in-game plugin when it is not installed, "installDir"
    // is the server folder (an installed server moves there).
    let b = serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null);
    let validate = b.get("validate").and_then(Value::as_bool);
    let plugin = b.get("plugin").and_then(Value::as_bool).unwrap_or(false);
    let confirm = b.get("confirm").and_then(Value::as_bool).unwrap_or(false);
    s.server.install(validate, b.get("gameFiles").and_then(Value::as_str), plugin, b.get("installDir").and_then(Value::as_str), confirm).map_err(|e| fail(StatusCode::CONFLICT, e))?;
    Ok(Json(s.server.status()))
}

/// What POST /api/server/install with these choices (?gameFiles=&installDir=) deletes and moves, for the user to confirm.
async fn server_install_plan(State(s): State<Arc<AppState>>, axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>) -> Json<Value> {
    let (files, dir) = (q.get("gameFiles").cloned(), q.get("installDir").cloned().filter(|d| !d.is_empty()));
    let srv = s.server.clone();
    Json(tokio::task::spawn_blocking(move || srv.install_plan(files.as_deref(), dir.as_deref())).await.unwrap_or(Value::Null))
}

/// Free space for a folder the setup is about to use (the folder itself or the nearest one above it that exists).
async fn server_space(axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>) -> Json<Value> {
    let dir = std::path::PathBuf::from(q.get("dir").map(String::as_str).unwrap_or(""));
    Json(json!({ "freeGb": if dir.is_absolute() { crate::servers::free_gb(&dir) } else { None } }))
}

/// The folder picker for the server folder: the folders in `dir` (or, when `dir` does not exist yet, in the nearest
/// folder above it that does), its parent, free space, and places to start (drives, home, mounted disks). Names only.
async fn server_folders(axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>) -> ApiResult {
    let want = q.get("dir").map(|s| s.trim()).filter(|s| !s.is_empty()).map(std::path::PathBuf::from);
    let roots = tokio::task::spawn_blocking(folder_roots).await.unwrap_or_default();
    let Some(want) = want else {
        return Ok(Json(json!({ "dir": null, "roots": roots, "folders": [] })));
    };
    if !want.is_absolute() {
        return Err(fail(StatusCode::BAD_REQUEST, "a full path, for example C:\\CS2 Server or /home/you/cs2-server".into()));
    }
    let res = tokio::task::spawn_blocking(move || {
        let dir = want.ancestors().find(|a| a.is_dir()).map(std::path::Path::to_path_buf).ok_or("no such drive or folder")?;
        let mut folders: Vec<String> = std::fs::read_dir(&dir).map_err(|e| format!("cannot open {}: {e}", dir.display()))?
            .flatten()
            .filter(|e| std::fs::metadata(e.path()).is_ok_and(|m| m.is_dir()) && !hidden(e))
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        folders.sort_by_key(|n| n.to_lowercase());
        folders.truncate(5000);
        Ok::<_, String>(json!({
            "dir": crate::gamefiles::plain(&dir),
            "wanted": crate::gamefiles::plain(&want),
            "parent": dir.parent().map(crate::gamefiles::plain),
            "folders": folders,
            "freeGb": crate::servers::free_gb(&dir),
            "roots": roots,
        }))
    }).await.map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    res.map(Json).map_err(|e| fail(StatusCode::NOT_FOUND, e))
}

/// Folders the picker leaves out: dot folders, and on Windows hidden or system ones ($Recycle.Bin, System Volume Information).
fn hidden(e: &std::fs::DirEntry) -> bool {
    let name = e.file_name().to_string_lossy().to_string();
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if e.metadata().is_ok_and(|m| m.file_attributes() & (0x2 | 0x4) != 0) {
            return true;
        }
    }
    name.starts_with('.') || name.starts_with('$')
}

/// Places the folder picker starts from: Windows drives; home, / and mounted disks elsewhere.
fn folder_roots() -> Vec<Value> {
    let mut out = Vec::new();
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(std::path::PathBuf::from);
    if let Some(h) = home.filter(|h| h.is_dir()) {
        out.push(json!({ "name": "Home", "path": h }));
    }
    if cfg!(windows) {
        for l in b'C'..=b'Z' {
            let p = format!("{}:\\", l as char);
            if std::path::Path::new(&p).is_dir() {
                out.push(json!({ "name": format!("{}:", l as char), "path": p }));
            }
        }
    } else {
        out.push(json!({ "name": "/", "path": "/" }));
        let mounts = std::fs::read_to_string("/proc/mounts").unwrap_or_default();
        let mut seen = std::collections::HashSet::new();
        for line in mounts.lines() {
            let Some(at) = line.split_whitespace().nth(1) else { continue };
            let at = at.replace("\\040", " ");
            if ["/mnt/", "/media/", "/run/media/", "/Volumes/"].iter().any(|p| at.starts_with(p)) && seen.insert(at.clone()) {
                let name = std::path::Path::new(&at).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| at.clone());
                out.push(json!({ "name": name, "path": at }));
            }
        }
        if let Ok(rd) = std::fs::read_dir("/Volumes") {
            for e in rd.flatten() {
                out.push(json!({ "name": e.file_name().to_string_lossy(), "path": e.path() }));
            }
        }
    }
    out
}

async fn server_capture_install(State(s): State<Arc<AppState>>) -> ApiResult {
    s.server.install_capture().map_err(|e| fail(StatusCode::CONFLICT, e))?;
    Ok(Json(s.server.status()))
}

/// Called by the game server plugin with everyone who is connected.
async fn server_players(State(s): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    s.server.set_players(&body).map_err(|e| fail(StatusCode::BAD_REQUEST, e))?;
    Ok(Json(json!({ "ok": true })))
}

async fn tournament_view(State(s): State<Arc<AppState>>) -> Json<Value> {
    let now = s.server.tournament();
    Json(s.tournament.lock().await.view(now.as_ref()))
}

/// One action on the tournament (tournament.rs `act`): {do, ...}. The plugin says `game: true`; an action from the page is
/// passed on to it. Answers {message, tournament}; 409 {error} when it cannot be done.
async fn tournament_act(State(s): State<Arc<AppState>>, Json(b): Json<Value>) -> ApiResult {
    let conflict = |e: String| fail(StatusCode::CONFLICT, e);
    let game = b.get("game").and_then(Value::as_bool).unwrap_or(false);
    let now = s.server.tournament();
    // Ending an old one works without its gamemode running.
    let ends = b.get("do").and_then(Value::as_str) == Some("end");
    let Some(set) = now.clone().or_else(|| ends.then(|| presets::Playlist::default().tournament_settings())) else {
        return Err(conflict("The gamemode that is running has no tournament.".into()));
    };
    if !game && b.get("do").and_then(Value::as_str) == Some("start") {
        // Only the plugin knows who is on a side.
        s.server.tell_tournament(true).await.map_err(conflict)?;
        return Ok(Json(json!({ "message": "Starting…", "tournament": s.tournament.lock().await.view(now.as_ref()) })));
    }
    let mut t = s.tournament.lock().await;
    let message = t.act(&b, &set).map_err(|e| {
        // Start on the page went through the plugin: that is where its answer has to go too.
        if game && b.get("do").and_then(Value::as_str) == Some("start") {
            let _ = s.tx.send(("tournament".into(), json!({ "error": e }).to_string()));
        }
        conflict(e)
    })?;
    let bytes = serde_json::to_vec_pretty(&*t).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    s.store.write("tournament.json", &bytes).await.map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let view = t.view(now.as_ref());
    drop(t);
    let _ = s.tx.send(("tournament".into(), view.to_string()));
    if !game && now.is_some() {
        let _ = s.server.tell_tournament(false).await;
    }
    Ok(Json(json!({ "message": message, "tournament": view })))
}

async fn admin_put(State(s): State<Arc<AppState>>, Path(id): Path<String>, Json(body): Json<Value>) -> ApiResult {
    let name = body.get("name").and_then(Value::as_str);
    let level = body.get("level").and_then(Value::as_str);
    s.server.set_admin(&id, name, level).await.map_err(|e| fail(StatusCode::BAD_REQUEST, e))?;
    Ok(Json(s.server.status()))
}

async fn admin_delete(State(s): State<Arc<AppState>>, Path(id): Path<String>) -> ApiResult {
    s.server.remove_admin(&id).await.map_err(|e| fail(StatusCode::BAD_REQUEST, e))?;
    Ok(Json(s.server.status()))
}

async fn server_start(State(s): State<Arc<AppState>>) -> ApiResult {
    let plan = active_plan(&s).await?;
    s.server.start(plan).await.map_err(|e| fail(StatusCode::CONFLICT, e))?;
    Ok(Json(s.server.status()))
}

/// The active preset, if one is chosen; else None: the profile's own map and mode (how the manager worked before presets).
async fn active_plan(s: &AppState) -> Result<Option<presets::Plan>, (StatusCode, Json<Value>)> {
    let active = s.server.active_preset();
    if active.is_empty() {
        return Ok(None);
    }
    let list = s.presets.lock().await;
    let p = list.iter().find(|p| p.id == active).ok_or_else(|| fail(StatusCode::CONFLICT, format!("the gamemode {active} no longer exists; start another one")))?;
    Ok(Some(plan_for(s, p)?))
}

/// Body: {lineup: id}. Puts the player on an in-game lineup: starts the server on its map (active preset), or changes
/// to that map, or (already there) asks the plugin now. The plugin picks the lineup up from GET /api/server/goto when
/// an admin spawns, so this also works while the player is still connecting.
async fn goto_item(State(s): State<Arc<AppState>>, Json(b): Json<Value>) -> ApiResult {
    let id = |k: &str| b.get(k).and_then(Value::as_str);
    let db: Value = s.store.read("db.json").await.ok().flatten().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
    let (map, item, name) = if let Some(id) = id("jump") {
        let (map, j) = crate::trainer::find_jump(&db, id).ok_or_else(|| fail(StatusCode::NOT_FOUND, "this jump is not saved yet, or has nothing to jump".into()))?;
        let name = j["name"].clone();
        (map, json!({ "jump": j }), name)
    } else {
        let (map, l) = crate::trainer::find(&db, id("lineup").unwrap_or(""))
            .ok_or_else(|| fail(StatusCode::NOT_FOUND, "this lineup was not recorded in game (it has no stand position), or it is not saved yet".into()))?;
        let name = l["name"].clone();
        (map, json!({ "lineup": l }), name)
    };
    let action = match s.server.current_map() {
        None => {
            let plan = active_plan(&s).await?;
            s.server.set_goto(&map, item);
            s.server.start_on(plan, Some(map.clone())).await.map_err(|e| { s.server.clear_goto(); fail(StatusCode::CONFLICT, e) })?;
            "start"
        }
        Some(m) if m == map => {
            s.server.set_goto(&map, item);
            s.server.command("css_cs2m_goto").await.map_err(|e| fail(StatusCode::CONFLICT, e))?;
            "now"
        }
        Some(_) => {
            s.server.set_goto(&map, item);
            s.server.change_map(None, Some(&map)).await.map_err(|e| fail(StatusCode::CONFLICT, e))?;
            "changelevel"
        }
    };
    let st = s.server.status();
    let mut out = json!({ "action": action, "map": map, "name": name, "players": s.server.humans(), "connect": st["connect"]["url"] });
    if st["capture"]["enabled"] != json!(true) || st["capture"]["plugin"] != json!(true) {
        out["warning"] = json!("Lineup capture (the CaptureThrows plugin) is off or not installed, so you will join the map but not be put on the spot.");
    }
    Ok(Json(out))
}

async fn goto_pending(State(s): State<Arc<AppState>>) -> Json<Value> {
    Json(s.server.goto())
}

/// The plugin put the player on the lineup.
async fn goto_done(State(s): State<Arc<AppState>>) -> StatusCode {
    s.server.clear_goto();
    StatusCode::NO_CONTENT
}

// ------------------------------------------------------------------ gamemodes and presets

fn mode_by_id(s: &AppState, id: &str) -> Result<presets::Mode, (StatusCode, Json<Value>)> {
    presets::load_modes(&s.cfg.data_dir).0.into_iter().find(|m| m.id == id).ok_or_else(|| fail(StatusCode::BAD_REQUEST, format!("no rules called {id}")))
}

fn plan_for(s: &AppState, p: &Preset) -> Result<presets::Plan, (StatusCode, Json<Value>)> {
    let mode = mode_by_id(s, &p.mode).map_err(|_| fail(StatusCode::CONFLICT, format!("gamemode {} uses the rules {}, which are missing", p.name, p.mode)))?;
    server_plan(s, &mode, p)
}

/// The preset's plan with the server's own settings (name, password, ...) in it.
fn server_plan(s: &AppState, mode: &presets::Mode, p: &Preset) -> Result<presets::Plan, (StatusCode, Json<Value>)> {
    let mut plan = presets::plan(mode, p).map_err(|e| fail(StatusCode::BAD_REQUEST, e))?;
    for (k, v) in s.server.cfg().server_wide() {
        if !plan.cvars.iter().any(|(c, _)| c == k) {
            plan.cvars.push((k.into(), v));
        }
    }
    Ok(plan)
}

/// Takes the server-wide settings out of gamemodes saved when each had its own: the active gamemode's count, then the
/// first one's that has any.
fn take_server_wide(list: &mut [Preset], active: &str) -> Map<String, Value> {
    let mut out = Map::new();
    let mut order: Vec<&mut Preset> = list.iter_mut().collect();
    order.sort_by_key(|p| p.id != active);
    for p in order {
        for k in presets::SERVER_WIDE {
            if let Some(v) = p.overrides.remove(k) {
                out.entry(k).or_insert(v);
            }
        }
    }
    out
}

async fn save_presets(s: &AppState, list: &[Preset]) -> Result<(), (StatusCode, Json<Value>)> {
    let bytes = serde_json::to_vec_pretty(list).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    s.store.write("presets.json", &bytes).await.map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

fn presets_json(s: &AppState, list: &[Preset]) -> Value {
    json!({ "presets": list, "active": s.server.active_preset(), "running": s.server.running_plan().map(|p| p.preset_id) })
}

async fn list_modes(State(s): State<Arc<AppState>>) -> Json<Value> {
    Json(modes_json(&s))
}

fn modes_json(s: &AppState) -> Value {
    let (modes, errors) = presets::load_modes(&s.cfg.data_dir);
    json!({ "modes": modes, "errors": errors, "userDir": presets::user_modes_dir(&s.cfg.data_dir), "catalog": presets::catalog(), "series": presets::SERIES.map(|(k, _)| k), "stockMaps": crate::workshop::stock_maps(&s.server.cfg().install_dir) })
}

fn write_mode(dir: &std::path::Path, text: &str) -> Result<(), (StatusCode, Json<Value>)> {
    std::fs::create_dir_all(dir).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, format!("{}: {e}", dir.display())))?;
    presets::write_atomic(&dir.join("mode.toml"), text).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))
}

/// GET: one gamemode as a file to give away, with its starting point when that is a mode.toml of your own.
async fn export_preset(State(s): State<Arc<AppState>>, Path(id): Path<String>) -> ApiResult {
    let p = s.presets.lock().await.iter().find(|p| p.id == id).cloned().ok_or_else(|| fail(StatusCode::NOT_FOUND, "no such gamemode".into()))?;
    let m = mode_by_id(&s, &p.mode)?;
    let rules = match (&m.path, m.source.as_str()) {
        (Some(dir), "user") => {
            let text = std::fs::read_to_string(dir.join("mode.toml")).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
            json!({ "id": m.id, "name": m.name, "toml": presets::without_passwords(&text) })
        }
        _ => json!({ "id": m.id, "name": m.name, "builtin": true }),
    };
    // The file is made to be given away: no passwords in it.
    let (mut p, secret) = (p, presets::is_password);
    p.values.retain(|k, _| !secret(k));
    p.overrides.retain(|k, _| !secret(k));
    p.commands.retain(|l| !secret(l.split_whitespace().next().unwrap_or("")));
    Ok(Json(json!({
        "kind": "cs2m-gamemode", "version": 1, "app": env!("CARGO_PKG_VERSION"),
        "name": p.name, "gameAlias": p.game_alias, "maxPlayers": p.max_players, "values": p.values, "overrides": p.overrides, "commands": p.commands, "playlist": p.playlist, "rules": rules,
    })))
}

/// An exported gamemode: its own rules are saved first (the same file again is reused; a different one under the same
/// id gets a new id), then the gamemode is made like a new one.
async fn import_preset(State(s): State<Arc<AppState>>, Json(b): Json<Value>) -> ApiResult {
    let bad = |m: String| fail(StatusCode::BAD_REQUEST, m);
    if b.get("kind").and_then(Value::as_str) != Some("cs2m-gamemode") {
        return Err(bad("not a CS2//MGR gamemode file".into()));
    }
    let rules = b.get("rules").ok_or_else(|| bad("the file has no rules".into()))?;
    let (modes, _) = presets::load_modes(&s.cfg.data_dir);
    let mut notes = Vec::new();
    let mode_id = if let Some(text) = rules.get("toml").and_then(Value::as_str) {
        let parsed = presets::parse_mode(text, "user", None).map_err(|e| bad(format!("the rules in this file: {e}")))?;
        let same = modes.iter().find(|m| m.id == parsed.id && m.source == "user")
            .and_then(|m| m.path.as_ref()).and_then(|d| std::fs::read_to_string(d.join("mode.toml")).ok()).is_some_and(|t| t == text);
        if same {
            parsed.id
        } else {
            if modes.iter().filter(|m| m.source == "user").count() >= 200 {
                return Err(bad("at most 200 gamemodes of your own".into()));
            }
            let root = presets::user_modes_dir(&s.cfg.data_dir);
            let mut taken: Vec<String> = modes.iter().map(|m| m.id.clone()).collect();
            if let Ok(rd) = std::fs::read_dir(&root) {
                taken.extend(rd.flatten().filter_map(|e| e.file_name().to_str().map(str::to_string)));
            }
            let (id, text) = if taken.contains(&parsed.id) {
                let id = presets::new_id(&parsed.name, &taken);
                let mut t: toml::Table = text.parse().map_err(|e: toml::de::Error| bad(e.to_string()))?;
                t.insert("id".into(), toml::Value::String(id.clone()));
                t.insert("name".into(), toml::Value::String(format!("{} (imported)", parsed.name).chars().take(60).collect()));
                notes.push(format!("Rules with the id {} were already here, so these were saved as {id}.", parsed.id));
                (id, toml::to_string(&t).map_err(|e| bad(e.to_string()))?)
            } else {
                (parsed.id.clone(), text.to_string())
            };
            presets::parse_mode(&text, "user", None).map_err(|e| bad(format!("the rules in this file: {e}")))?;
            write_mode(&root.join(&id), &text)?;
            id
        }
    } else {
        let id = rules.get("id").and_then(Value::as_str).unwrap_or("");
        mode_by_id(&s, id).map_err(|_| bad(format!("the file uses built-in rules called {id}, which this version does not have")))?.id
    };
    let mut name = b.get("name").and_then(Value::as_str).filter(|n| presets::valid_name(n)).unwrap_or("Imported gamemode").trim().to_string();
    if s.presets.lock().await.iter().any(|p| p.name == name) {
        name = format!("{name} (imported)").chars().take(60).collect();
    }
    let mut body = json!({ "name": name, "mode": mode_id });
    for k in ["gameAlias", "maxPlayers", "values", "overrides", "commands", "playlist"] {
        if let Some(v) = b.get(k) {
            body[k] = v.clone();
        }
    }
    // A file from an older version may set what is the whole server's now, or what is no setting any more.
    if let Some(o) = body.get_mut("overrides").and_then(Value::as_object_mut) {
        presets::doubled_settings(o);
        o.retain(|k, _| presets::is_setting(k));
    }
    let Json(mut out) = create_preset(State(s.clone()), Json(body)).await?;
    out["notes"] = json!(notes);
    out["modes"] = modes_json(&s);
    Ok(Json(out))
}

async fn list_presets(State(s): State<Arc<AppState>>) -> Json<Value> {
    let list = s.presets.lock().await;
    Json(presets_json(&s, &list))
}

/// Takes `gameAlias` and `maxPlayers` (null: the starting point's), `overrides` (server settings, replaced as a whole),
/// `commands` (list of lines) and `playlist` from a body.
fn set_extras(p: &mut Preset, b: &Value) -> Result<(), (StatusCode, Json<Value>)> {
    let bad = |e: String| fail(StatusCode::BAD_REQUEST, e);
    if let Some(a) = b.get("gameAlias") {
        p.game_alias = match a {
            Value::Null => None,
            a => Some(a.as_str().filter(|a| presets::GAME_ALIASES.contains(a)).ok_or_else(|| bad(format!("game type must be one of {}", presets::GAME_ALIASES.join(", "))))?.to_string()),
        };
    }
    if let Some(n) = b.get("maxPlayers") {
        p.max_players = match n {
            Value::Null => None,
            n => Some(n.as_u64().filter(|n| (1..=64).contains(n)).ok_or_else(|| bad("max players: 1 to 64".into()))? as u16),
        };
    }
    if let Some(pl) = b.get("playlist") {
        let pl: presets::Playlist = serde_json::from_value(pl.clone()).map_err(|e| bad(format!("playlist: {e}")))?;
        p.playlist = presets::normalize_playlist(&pl).map_err(bad)?;
    }
    let mut moved = p.playlist.clone();
    if let Some(o) = b.get("overrides") {
        let mut o = o.as_object().ok_or_else(|| bad("overrides must be an object".into()))?.clone();
        presets::moved_settings(&mut o, &mut moved);
        presets::doubled_settings(&mut o);
        if let Some(v) = o.remove("mp_roundtime_defuse") {
            o.insert("mp_roundtime".into(), v);
        }
        p.overrides = presets::normalize_overrides(&o).map_err(bad)?;
        p.playlist = moved;
    }
    if let Some(c) = b.get("commands") {
        p.commands = presets::normalize_commands(c.as_array().ok_or_else(|| bad("commands must be a list of lines".into()))?).map_err(bad)?;
    }
    Ok(())
}

/// Body: {name, mode, gameAlias?, maxPlayers?, values?, overrides?, commands?, playlist?}. Values are checked against the
/// starting point; missing ones take its defaults.
async fn create_preset(State(s): State<Arc<AppState>>, Json(b): Json<Value>) -> ApiResult {
    let name = b.get("name").and_then(Value::as_str).filter(|n| presets::valid_name(n)).ok_or_else(|| fail(StatusCode::BAD_REQUEST, "name: 1 to 60 characters".into()))?.trim().to_string();
    let mode = mode_by_id(&s, b.get("mode").and_then(Value::as_str).unwrap_or(""))?;
    let values = b.get("values").and_then(Value::as_object).cloned().unwrap_or_default();
    let mut list = s.presets.lock().await;
    if list.len() >= 200 {
        return Err(fail(StatusCode::BAD_REQUEST, "at most 200 gamemodes".into()));
    }
    let taken: Vec<String> = list.iter().map(|p| p.id.clone()).collect();
    let mut p = Preset { id: presets::new_id(&name, &taken), name, mode: mode.id.clone(), values, created: now_ms() / 1000, ..Default::default() };
    set_extras(&mut p, &b)?;
    settle(&mut p, &mode)?;
    list.push(p.clone());
    save_presets(&s, &list).await?;
    Ok(Json(json!({ "preset": p, "list": presets_json(&s, &list) })))
}

/// Checks the values and brings the preset into today's form (tidy).
fn settle(p: &mut Preset, mode: &presets::Mode) -> Result<(), (StatusCode, Json<Value>)> {
    presets::tidy(p, mode);
    p.values = presets::normalize(mode, &p.values).map_err(|e| fail(StatusCode::BAD_REQUEST, e))?;
    Ok(())
}

/// Body: {name?, mode?, gameAlias?, maxPlayers?, values?, overrides?, commands?, playlist?}. If the server runs this preset, live settings are sent at once and the answer says which
/// changes wait for a map change or a restart.
async fn update_preset(State(s): State<Arc<AppState>>, Path(id): Path<String>, Json(b): Json<Value>) -> ApiResult {
    let mut list = s.presets.lock().await;
    let i = list.iter().position(|p| p.id == id).ok_or_else(|| fail(StatusCode::NOT_FOUND, "no such gamemode".into()))?;
    let mut mode = mode_by_id(&s, &list[i].mode)?;
    let mut p = list[i].clone();
    // Another starting point: values it does not know are dropped, the rest kept.
    if let Some(m) = b.get("mode").and_then(Value::as_str).filter(|m| *m != p.mode) {
        mode = mode_by_id(&s, m)?;
        p.mode = mode.id.clone();
        p.values = presets::normalize_saved(&mode, &p.values).0;
    }
    if let Some(n) = b.get("name") {
        p.name = n.as_str().filter(|n| presets::valid_name(n)).ok_or_else(|| fail(StatusCode::BAD_REQUEST, "name: 1 to 60 characters".into()))?.trim().to_string();
    }
    // Saved values are made to fit the gamemode first, so a value the mode no longer allows cannot block a save.
    let before = Preset { values: presets::normalize_saved(&mode, &p.values).0, ..p.clone() };
    if let Some(v) = b.get("values") {
        let mut merged = before.values.clone();
        for (k, x) in v.as_object().ok_or_else(|| fail(StatusCode::BAD_REQUEST, "values must be an object".into()))? {
            merged.insert(k.clone(), x.clone());
        }
        p.values = merged;
    }
    set_extras(&mut p, &b)?;
    settle(&mut p, &mode)?;
    let running = s.server.running_plan().filter(|r| r.preset_id == p.id);
    let mut changes = match &running {
        // Another starting point under the running gamemode.
        Some(r) if r.mode_id != mode.id => presets::plan_changes(&mode, r, &server_plan(&s, &mode, &p)?),
        _ => presets::preset_changes(&mode, &before, &p),
    };
    if running.is_some() {
        // Plan checks the new values as a whole (e.g. a required map); if it fails, nothing is saved.
        let plan = server_plan(&s, &mode, &p)?;
        apply_changes(&s, plan, &mut changes).await?;
    } else {
        changes.settle(&Default::default(), None);
    }
    let running = running.is_some();
    list[i] = p.clone();
    save_presets(&s, &list).await?;
    Ok(Json(json!({ "preset": p, "changes": changes, "running": running, "applied": running && !changes.console.is_empty(), "waiting": s.server.waiting(), "list": presets_json(&s, &list) })))
}

/// Brings the running server to `plan`: live lines now, the rest noted as waiting for a map change or a restart.
async fn apply_changes(s: &AppState, plan: presets::Plan, changes: &mut presets::Changes) -> Result<(), (StatusCode, Json<Value>)> {
    let defaults = if changes.unset.is_empty() { Default::default() } else { s.server.cvar_defaults().await };
    let resets = changes.settle(&defaults, Some(&plan));
    s.server.apply_live(plan, changes, resets).await.map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))
}

async fn delete_preset(State(s): State<Arc<AppState>>, Path(id): Path<String>) -> ApiResult {
    if s.server.running_plan().is_some_and(|r| r.preset_id == id) {
        return Err(fail(StatusCode::CONFLICT, "the server is running this gamemode; stop it first".into()));
    }
    let mut list = s.presets.lock().await;
    let before = list.len();
    list.retain(|p| p.id != id);
    if list.len() == before {
        return Err(fail(StatusCode::NOT_FOUND, "no such gamemode".into()));
    }
    save_presets(&s, &list).await?;
    if s.server.active_preset() == id {
        s.server.set_active_preset("").map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    }
    Ok(Json(presets_json(&s, &list)))
}

/// Makes the preset active and starts the server with it. A server running another preset switches to it without a
/// restart when it can (players stay connected); the same preset, or one needing more player slots, restarts it.
async fn launch_preset(State(s): State<Arc<AppState>>, Path(id): Path<String>) -> ApiResult {
    let mut list = s.presets.lock().await;
    let i = list.iter().position(|p| p.id == id).ok_or_else(|| fail(StatusCode::NOT_FOUND, "no such gamemode".into()))?;
    let plan = plan_for(&s, &list[i])?;
    let mut how = "start";
    let mut rejoin = 0;
    if s.server.is_running() {
        let same = s.server.running_plan().is_some_and(|r| r.preset_id == id);
        match s.server.live_switch_blocker(&plan) {
            None if !same => how = "switch",
            Some(why) if !same => {
                s.server.log_note(format!("Restarting for gamemode {}: {why}", plan.preset_name));
                how = "restart";
            }
            _ => how = "restart",
        }
        if how == "restart" {
            // A restart drops everyone and CS2 does not reconnect by itself: say so in game first; the page that
            // launched reconnects its own player once the new server listens ("rejoin" below).
            rejoin = s.server.humans();
            if rejoin > 0 {
                let _ = s.server.command(&format!("say Switching to {}: the server restarts. Rejoin in about 30 seconds.", plan.preset_name.replace(['"', ';'], ""))).await;
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            }
            s.server.stop().await.map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
        }
    }
    s.server.set_active_preset(&id).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    if how == "switch" {
        s.server.switch_live(plan).await.map_err(|e| fail(StatusCode::CONFLICT, e))?;
    } else {
        s.server.start(Some(plan)).await.map_err(|e| fail(StatusCode::CONFLICT, e))?;
    }
    list[i].last_used = now_ms() / 1000;
    save_presets(&s, &list).await?;
    let mut st = s.server.status();
    st["launch"] = json!(how);
    st["rejoin"] = json!(rejoin > 0);
    Ok(Json(st))
}

async fn server_stop(State(s): State<Arc<AppState>>) -> ApiResult {
    s.server.stop().await.map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(s.server.status()))
}

async fn server_command(State(s): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    let cmd = body.get("cmd").and_then(Value::as_str).unwrap_or("");
    s.server.command(cmd).await.map_err(|e| fail(StatusCode::BAD_REQUEST, e))?;
    Ok(Json(json!({ "ok": true })))
}

async fn server_log(State(s): State<Arc<AppState>>, axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>) -> Json<Value> {
    let since = q.get("since").and_then(|v| v.parse().ok()).unwrap_or(0);
    Json(s.server.log_since(since))
}

// ------------------------------------------------------------------ playlist and Workshop

/// Each map also says whether bots can play on it (`bots`: true, false, or null when it is not on the server yet).
async fn server_playlist(State(s): State<Arc<AppState>>) -> Json<Value> {
    let (mut list, dir) = (s.server.playlist(), s.server.cfg().install_dir.clone());
    let list = tokio::task::spawn_blocking(move || {
        for m in list.get_mut("maps").and_then(Value::as_array_mut).into_iter().flatten() {
            m["bots"] = json!(crate::bombdamage::bots_can_play(&dir, presets::game_map(m["map"].as_str().unwrap_or(""))));
        }
        list
    });
    Json(list.await.unwrap_or(Value::Null))
}

/// Body: {order: [indices]}: the running playlist in a new order (Map queue drag and drop).
async fn server_playlist_order(State(s): State<Arc<AppState>>, Json(b): Json<Value>) -> ApiResult {
    let order: Vec<usize> = b.get("order").and_then(Value::as_array).ok_or_else(|| fail(StatusCode::BAD_REQUEST, "order: a list of playlist indices".into()))?
        .iter().map(|v| v.as_u64().map(|i| i as usize)).collect::<Option<_>>().ok_or_else(|| fail(StatusCode::BAD_REQUEST, "order: a list of playlist indices".into()))?;
    s.server.reorder_queue(&order).map_err(|e| fail(StatusCode::CONFLICT, e))?;
    Ok(Json(s.server.playlist()))
}

/// Body: {} for the next playlist map, {index} for a playlist entry, or {map} for any map name or Workshop ID.
async fn server_map(State(s): State<Arc<AppState>>, body: axum::body::Bytes) -> ApiResult {
    let b: Value = if body.is_empty() { json!({}) } else { serde_json::from_slice(&body).map_err(|e| fail(StatusCode::BAD_REQUEST, e.to_string()))? };
    let index = b.get("index").and_then(Value::as_u64).map(|i| i as usize);
    let map = b.get("map").and_then(Value::as_str);
    let label = s.server.change_map(index, map).await.map_err(|e| fail(StatusCode::CONFLICT, e))?;
    Ok(Json(json!({ "map": label, "playlist": s.server.playlist() })))
}

/// ?q=mirage: the running playlist's entry a player means by a name (plugin /map <name>): {index, map, title}, or
/// {matches: [{index, map, title}]} with the candidates (empty: none, or no server).
async fn server_map_find(State(s): State<Arc<AppState>>, axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>) -> Json<Value> {
    let q = q.get("q").map(|s| s.chars().take(80).collect::<String>()).unwrap_or_default();
    let maps: Vec<presets::PlaylistMap> = s.server.playlist().get("maps").and_then(|m| serde_json::from_value(m.clone()).ok()).unwrap_or_default();
    let entry = |i: usize| json!({ "index": i, "map": maps[i].map, "title": presets::map_label(&maps[i]) });
    match presets::find_map(&q, &maps) {
        Ok(i) => Json(entry(i)),
        Err(v) => Json(json!({ "matches": v.into_iter().take(6).map(entry).collect::<Vec<_>>() })),
    }
}

/// The plugin saw the end of a match (cs_win_panel_match).
async fn server_match_end(State(s): State<Arc<AppState>>) -> StatusCode {
    s.server.match_ended();
    StatusCode::NO_CONTENT
}

/// ?q=text&page=n&sort=relevance|trend|popular|new|updated&days=n&tag=Classic. CS2 Workshop maps, 30 a page.
/// The CS2 client's saved crosshair and viewmodel settings for each Steam account on this machine (cs2cfg.rs).
/// The colours of the desktop, for the page's "System" theme.
async fn desktop() -> ApiResult {
    tokio::task::spawn_blocking(crate::desktop::read).await.map(|c| Json(json!(c))).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

async fn cs2_settings() -> ApiResult {
    tokio::task::spawn_blocking(|| crate::cs2cfg::read_all(&crate::cs2cfg::steam_roots())).await.map(Json).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

async fn workshop_search(axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>) -> ApiResult {
    let text = q.get("q").cloned().unwrap_or_default();
    let page = q.get("page").and_then(|p| p.parse().ok()).unwrap_or(1);
    let sort = q.get("sort").cloned().unwrap_or_else(|| "relevance".into());
    let days = q.get("days").and_then(|d| d.parse().ok()).unwrap_or(90);
    let tag = q.get("tag").cloned().unwrap_or_default();
    let author = q.get("author").cloned();
    let out = tokio::task::spawn_blocking(move || match author {
        Some(a) => crate::workshop::by_author(&a, page, &sort, &tag),
        None => crate::workshop::search(&text, page, &sort, days, &tag),
    });
    out.await.map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?.map(Json).map_err(|e| fail(StatusCode::BAD_GATEWAY, e))
}

/// ?q=: who made CS2 maps under that name (or behind that profile link).
async fn workshop_authors(axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>) -> ApiResult {
    let text = q.get("q").cloned().unwrap_or_default();
    let out = tokio::task::spawn_blocking(move || crate::workshop::authors(&text)).await.map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    out.map(Json).map_err(|e| fail(StatusCode::BAD_GATEWAY, e))
}

/// Body: {text}. Map names, Workshop IDs, links and collections -> playlist entries with titles.
/// ?ids=1,2,3 (Workshop IDs, at most 300): `{ "<id>": {title, preview} }` for the map lists' thumbnails.
async fn workshop_details(axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>) -> ApiResult {
    let ids: Vec<String> = q.get("ids").map(|s| s.split(',').map(str::trim).filter(|i| !i.is_empty()).map(str::to_string).collect()).unwrap_or_default();
    if ids.len() > 300 || ids.iter().any(|i| i.len() > 20 || !i.chars().all(|c| c.is_ascii_digit())) {
        return Err(fail(StatusCode::BAD_REQUEST, "ids: up to 300 Workshop IDs, comma separated".into()));
    }
    let out = tokio::task::spawn_blocking(move || crate::workshop::details(&ids)).await.map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(out))
}

async fn workshop_resolve(State(s): State<Arc<AppState>>, Json(b): Json<Value>) -> ApiResult {
    let text = b.get("text").and_then(Value::as_str).unwrap_or("").to_string();
    if text.len() > 100_000 {
        return Err(fail(StatusCode::BAD_REQUEST, "too much text".into()));
    }
    let stock = crate::workshop::stock_maps(&s.server.cfg().install_dir);
    let out = tokio::task::spawn_blocking(move || crate::workshop::resolve(&text, &stock)).await.map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(out))
}
