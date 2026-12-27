//! Lineup capture on the game server: Metamod:Source, CounterStrikeSharp (with its .NET runtime) and the
//! CaptureThrows plugin, which posts every thrown grenade to this manager's /api/throw.
//!
//! Facts used here, checked 2026-12-16: Metamod 2.0 drops are listed at mms.alliedmods.net/mmsdrop/2.0, where
//! `mmsource-latest-<os>` holds the newest file name; CounterStrikeSharp publishes
//! `counterstrikesharp-with-runtime-<os>-<version>.zip` on GitHub. Both archives start at `addons/`, so they unpack
//! into `game/csgo`. Metamod is loaded through a `Game csgo/addons/metamod` search path in `game/csgo/gameinfo.gi`,
//! which game updates overwrite, so the line is checked again on every start.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};

const MMS_BASE: &str = "https://mms.alliedmods.net/mmsdrop/2.0/";
const CSS_LATEST: &str = "https://api.github.com/repos/roflmuffin/CounterStrikeSharp/releases/latest";
const PLUGIN: &str = "CaptureThrows";
const STATE_FILE: &str = "cs2m-addons.json";
const MMS_LINE: &str = "csgo/addons/metamod";
/// Surf timer and HUD: SharpTimer (GPL-3, github.com/SharpTimer/SharpTimer) and cs2-tags, which it needs. Pinned to
/// builds tried on a server (CounterStrikeSharp v1.0.381, 2026-12-17); a new version is a code change. Both are only
/// loaded while a preset with SharpTimer on runs: CounterStrikeSharp skips plugins/disabled, and loading a plugin on a
/// running server failed (System.Diagnostics.DiagnosticSource missing), so they move in or out before a start.
struct Extra {
    name: &'static str,
    folder: &'static str,
    version: &'static str,
    url: &'static str,
    sha256: &'static str,
    env: &'static str,
}
const SHARPTIMER: Extra = Extra {
    name: "SharpTimer",
    folder: "SharpTimer",
    version: "v0.4.3",
    url: "https://github.com/SharpTimer/SharpTimer/releases/download/v0.4.3/SharpTimer-v0.4.3.zip",
    sha256: "399b507a5ed6c388f79b0e012618761137f067d1ec9bde9e70e94097a30269b0",
    env: "CS2M_SHARPTIMER_URL",
};
const TAGS: Extra = Extra {
    name: "cs2-tags",
    folder: "cs2-tags",
    version: "v1.15",
    url: "https://github.com/CounterStrike2-Plugins-Archive/cs2-tags/releases/download/v1.15/cs2-tags-v1.15.zip",
    sha256: "785bc27025e1128960420e698498239706e4a7f95aaa018c04e525f23d456367",
    env: "CS2M_TAGS_URL",
};
/// SharpTimer's own per-map-prefix cfgs set surf physics (airaccelerate, bunnyhopping...): the preset does that.
const SHARPTIMER_EXECS: [&str; 3] = ["surf_.cfg", "bhop_.cfg", "vnl_.cfg"];

/// Keys of the admins.json entries this manager owns; everything else in that file is left alone.
const ADMIN_PREFIX: &str = "cs2m:";

/// A player on the manager's list. `level`: "player" (may join a private server, nothing more), "lineups" (record
/// lineups) or "full" (also every CounterStrikeSharp admin command and !rcon).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Admin {
    pub steamid: String,
    pub name: String,
    pub level: String,
    #[serde(default)]
    pub added: u64,
}

pub fn valid_steamid(s: &str) -> bool {
    s.len() == 17 && s.starts_with("7656119") && s.chars().all(|c| c.is_ascii_digit())
}

/// Who may join a private server: everyone on the manager's list (admins and players the host let in). The plugin reads
/// it on every connect (Access.cs).
pub fn write_access(csgo: &Path, private: bool, admins: &[Admin]) -> Result<(), String> {
    let path = plugin_config(csgo).with_file_name("access.json");
    write_json(&path, &json!({ "private": private, "allowed": admins.iter().map(|a| a.steamid.as_str()).collect::<Vec<_>>() }))
}

fn admin_flags(level: &str) -> Vec<&'static str> {
    if level == "full" { vec!["@css/root", "@cs2m/lineups"] } else { vec!["@cs2m/lineups"] }
}

pub fn csgo_dir(install_dir: &Path) -> PathBuf {
    install_dir.join("game").join("csgo")
}

fn os() -> &'static str {
    if cfg!(windows) { "windows" } else { "linux" }
}

fn metamod_present(csgo: &Path) -> bool {
    csgo.join("addons/metamod.vdf").is_file() || csgo.join("addons/metamod_x64.vdf").is_file()
}

fn css_present(csgo: &Path) -> bool {
    csgo.join("addons/counterstrikesharp/api/CounterStrikeSharp.API.dll").is_file()
}

fn plugin_dll(csgo: &Path) -> PathBuf {
    csgo.join(format!("addons/counterstrikesharp/plugins/{PLUGIN}/{PLUGIN}.dll"))
}

fn plugin_config(csgo: &Path) -> PathBuf {
    csgo.join(format!("addons/counterstrikesharp/configs/plugins/{PLUGIN}/{PLUGIN}.json"))
}

pub fn installed(csgo: &Path) -> bool {
    metamod_present(csgo) && css_present(csgo) && plugin_dll(csgo).is_file()
}

/// The plugin build this manager was compiled with (a Release build of plugin/CaptureThrows copies itself to
/// crates/daemon/plugin), so the manager alone, without a .NET SDK, can install it.
const BUILTIN_PLUGIN: &[u8] = include_bytes!("../plugin/CaptureThrows.dll");

/// Where the built plugin is taken from, first match wins: CS2M_CAPTURE_PLUGIN, `<data>/plugins/`, `plugins/` next to
/// the manager binary, the repo's Release build (when the manager runs from a checkout), then the copy built into the
/// manager (written to `<data>/plugin-builtin/`).
pub fn plugin_source(data_dir: &Path) -> Option<PathBuf> {
    let file = format!("{PLUGIN}.dll");
    let mut c: Vec<PathBuf> = Vec::new();
    if let Ok(p) = std::env::var("CS2M_CAPTURE_PLUGIN") {
        c.push(PathBuf::from(p));
    }
    c.push(data_dir.join("plugins").join(&file));
    if let Some(d) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        c.push(d.join("plugins").join(&file));
    }
    c.push(PathBuf::from(format!("plugin/{PLUGIN}/bin/Release/net10.0/{file}")));
    if let Some(p) = c.into_iter().find(|p| p.is_file()) {
        return Some(p.canonicalize().unwrap_or(p));
    }
    let p = data_dir.join("plugin-builtin").join(&file);
    if std::fs::read(&p).is_ok_and(|b| b == BUILTIN_PLUGIN) {
        return Some(p);
    }
    let tmp = p.with_extension("dll.tmp");
    std::fs::create_dir_all(p.parent()?).and_then(|_| std::fs::write(&tmp, BUILTIN_PLUGIN)).and_then(|_| std::fs::rename(&tmp, &p)).ok()?;
    Some(p)
}

pub fn status(install_dir: &Path, data_dir: &Path, enabled: bool) -> Value {
    let csgo = csgo_dir(install_dir);
    let versions = std::fs::read(csgo.join("addons").join(STATE_FILE)).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).unwrap_or(json!({}));
    let gameinfo = std::fs::read_to_string(csgo.join("gameinfo.gi")).ok().map(|t| has_metamod_line(&t));
    json!({
        "enabled": enabled,
        "installed": installed(&csgo),
        "metamod": metamod_present(&csgo).then(|| versions.get("metamod").cloned().unwrap_or(json!("unknown"))),
        "counterstrikesharp": css_present(&csgo).then(|| versions.get("counterstrikesharp").cloned().unwrap_or(json!("unknown"))),
        "plugin": plugin_dll(&csgo).is_file(),
        "sharptimer": sharptimer_installed(&csgo).then(|| versions.get("sharptimer").cloned().unwrap_or(json!("unknown"))),
        "pluginSource": plugin_source(data_dir),
        "gameinfo": gameinfo,
    })
}

pub fn get(url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let resp = crate::http::get(url).timeout(Duration::from_secs(300)).call().map_err(|e| format!("could not download {url}: {e}"))?;
    let mut buf = Vec::new();
    resp.into_reader().take(limit).read_to_end(&mut buf).map_err(|e| format!("download from {url} broke off: {e}"))?;
    Ok(buf)
}

/// Returns (version, archive URL) for the newest Metamod 2.0 build. CS2M_METAMOD_URL replaces the lookup (tests).
fn metamod_release() -> Result<(String, String), String> {
    if let Ok(u) = std::env::var("CS2M_METAMOD_URL") {
        return Ok(("test".into(), u));
    }
    let name = String::from_utf8(get(&format!("{MMS_BASE}mmsource-latest-{}", os()), 4096)?).map_err(|e| e.to_string())?;
    let name = name.trim();
    if !name.starts_with("mmsource-") || name.contains('/') {
        return Err(format!("unexpected answer from the Metamod download site: {name:?}"));
    }
    let version = name.trim_start_matches("mmsource-").split(&['-'][..]).take(2).collect::<Vec<_>>().join("-");
    Ok((version, format!("{MMS_BASE}{name}")))
}

/// Returns (version, archive URL) for the newest CounterStrikeSharp release with the bundled .NET runtime.
fn css_release() -> Result<(String, String), String> {
    if let Ok(u) = std::env::var("CS2M_CSS_URL") {
        return Ok(("test".into(), u));
    }
    let v: Value = serde_json::from_slice(&get(CSS_LATEST, 1024 * 1024)?).map_err(|e| format!("GitHub answered with something other than JSON: {e}"))?;
    let tag = v.get("tag_name").and_then(Value::as_str).unwrap_or("unknown").to_string();
    let want = format!("counterstrikesharp-with-runtime-{}-", os());
    let url = v
        .get("assets")
        .and_then(Value::as_array)
        .and_then(|a| a.iter().find(|x| x.get("name").and_then(Value::as_str).is_some_and(|n| n.starts_with(&want) && n.ends_with(".zip"))))
        .and_then(|x| x.get("browser_download_url").and_then(Value::as_str))
        .ok_or_else(|| format!("CounterStrikeSharp {tag} has no {want}*.zip download"))?;
    Ok((tag, url.to_string()))
}

/// Unpacks a .zip or .tar.gz that starts at `addons/` into `csgo`. Both crates refuse entries that leave the target.
fn unpack(bytes: Vec<u8>, url: &str, csgo: &Path) -> Result<(), String> {
    if bytes.starts_with(b"PK") {
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| format!("{url}: not a zip file: {e}"))?;
        if !(0..z.len()).filter_map(|i| z.name_for_index(i)).all(|n| n.starts_with("addons/")) {
            return Err(format!("{url}: unexpected layout (every file should be under addons/)"));
        }
        return z.extract(csgo).map_err(|e| format!("could not unpack {url}: {e}"));
    }
    #[cfg(unix)]
    if bytes.starts_with(&[0x1f, 0x8b]) {
        let mut check = tar::Archive::new(flate2::read::GzDecoder::new(std::io::Cursor::new(&bytes)));
        let entries = check.entries().map_err(|e| format!("could not read {url}: {e}"))?;
        for e in entries {
            let e = e.map_err(|e| format!("could not read {url}: {e}"))?;
            let p = e.path().map_err(|e| e.to_string())?.into_owned();
            if p.components().next().and_then(|c| c.as_os_str().to_str()) != Some("addons") {
                return Err(format!("{url}: unexpected layout (every file should be under addons/)"));
            }
        }
        let mut ar = tar::Archive::new(flate2::read::GzDecoder::new(std::io::Cursor::new(bytes)));
        ar.set_preserve_permissions(true);
        return ar.unpack(csgo).map_err(|e| format!("could not unpack {url}: {e}"));
    }
    Err(format!("{url}: not a .zip or .tar.gz archive"))
}

/// Downloads and installs Metamod, CounterStrikeSharp and the plugin. Blocking; `say` writes to the install log.
pub fn install(install_dir: &Path, data_dir: &Path, say: &dyn Fn(String)) -> Result<(), String> {
    let csgo = csgo_dir(install_dir);
    if !csgo.join("gameinfo.gi").is_file() {
        return Err("the CS2 server is not installed (game/csgo/gameinfo.gi is missing)".into());
    }
    // Check the plugin first: no point downloading 50 MB if the last step cannot be done.
    let src = plugin_source(data_dir).ok_or_else(|| {
        format!("the {PLUGIN} plugin is not built yet. In the repo run: nix develop .#plugin -c dotnet build -c Release plugin/{PLUGIN} \
                 (any .NET 10 SDK works), or put {PLUGIN}.dll in {}", data_dir.join("plugins").display())
    })?;
    let mut versions = std::fs::read(csgo.join("addons").join(STATE_FILE)).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).unwrap_or(json!({}));

    let (mv, murl) = metamod_release()?;
    say(format!("Downloading Metamod:Source {mv} from {murl}"));
    unpack(get(&murl, 64 * 1024 * 1024)?, &murl, &csgo)?;
    versions["metamod"] = json!(mv);

    let (cv, curl) = css_release()?;
    say(format!("Downloading CounterStrikeSharp {cv} with its .NET runtime (about 50 MB) from {curl}"));
    unpack(get(&curl, 512 * 1024 * 1024)?, &curl, &csgo)?;
    versions["counterstrikesharp"] = json!(cv);
    if !metamod_present(&csgo) || !css_present(&csgo) {
        return Err("the downloads unpacked but Metamod or CounterStrikeSharp files are missing".into());
    }

    let dst = plugin_dll(&csgo);
    std::fs::create_dir_all(dst.parent().unwrap()).map_err(|e| e.to_string())?;
    std::fs::copy(&src, &dst).map_err(|e| format!("could not copy {}: {e}", src.display()))?;
    say(format!("Installed {PLUGIN} from {}", src.display()));
    versions["plugin"] = json!(src.display().to_string());

    for x in [&TAGS, &SHARPTIMER] {
        let url = std::env::var(x.env).unwrap_or_else(|_| x.url.to_string());
        say(format!("Downloading {} {} from {url}", x.name, x.version));
        let bytes = get(&url, 64 * 1024 * 1024)?;
        if url == x.url {
            use sha2::Digest;
            let got: String = sha2::Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
            if got != x.sha256 {
                return Err(format!("{url}: the download is not the {} {} this manager was tested with (checksum differs)", x.name, x.version));
            }
        }
        unpack_extra(x, &bytes, &url, &csgo)?;
        versions[x.name.to_lowercase().replace('-', "_")] = json!(x.version);
    }
    let execs = csgo.join("cfg/SharpTimer/MapData/MapExecs");
    std::fs::create_dir_all(&execs).map_err(|e| e.to_string())?;
    for f in SHARPTIMER_EXECS {
        std::fs::write(execs.join(f), "// Emptied by CS2 Manager: the Surf preset sets the server settings.\n").map_err(|e| e.to_string())?;
    }
    remove_stock_map_zones(&csgo);
    say(format!("Installed SharpTimer {} (surf timer and HUD) and cs2-tags {}; they stay loaded and stay out of the way in presets that do not use SharpTimer", SHARPTIMER.version, TAGS.version));

    std::fs::write(csgo.join("addons").join(STATE_FILE), serde_json::to_vec_pretty(&versions).unwrap()).map_err(|e| e.to_string())?;
    crate::bots::write(&csgo)?;
    if let Some(m) = sync_gameinfo(&csgo, true)? {
        say(m);
    }
    Ok(())
}

/// Where an extra plugin's folder lives now: plugins/<folder> while loaded, else plugins/disabled/<folder>.
fn extra_home(csgo: &Path, x: &Extra) -> PathBuf {
    let plugins = csgo.join("addons/counterstrikesharp/plugins");
    let on = plugins.join(x.folder);
    if on.is_dir() { on } else { plugins.join("disabled").join(x.folder) }
}

pub fn sharptimer_installed(csgo: &Path) -> bool {
    [&TAGS, &SHARPTIMER].iter().all(|x| extra_home(csgo, x).join(format!("{}.dll", x.folder)).is_file())
}

/// SharpTimer's zip has one top folder (SharpTimer-vX/) holding addons/ and cfg/; cs2-tags' starts at
/// addons/counterstrikesharp's contents (plugins/, shared/, configs/). The plugin folder goes where the plugin is now
/// (disabled when new). Entries that would leave game/csgo are refused.
fn unpack_extra(x: &Extra, bytes: &[u8], url: &str, csgo: &Path) -> Result<(), String> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| format!("{url}: not a zip file: {e}"))?;
    let home = extra_home(csgo, x);
    let plugin_prefix = format!("addons/counterstrikesharp/plugins/{}/", x.folder);
    let mut n = 0;
    for i in 0..z.len() {
        let mut f = z.by_index(i).map_err(|e| format!("{url}: {e}"))?;
        if f.is_dir() {
            continue;
        }
        let Some(name) = f.enclosed_name() else { return Err(format!("{url}: unsafe path {:?}", f.name())) };
        let parts: Vec<String> = name.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        let rel = if x.folder == "SharpTimer" { parts[1..].join("/") } else { format!("addons/counterstrikesharp/{}", parts.join("/")) };
        if !(rel.starts_with("addons/counterstrikesharp/") || rel.starts_with("cfg/SharpTimer/")) {
            return Err(format!("{url}: unexpected layout ({rel})"));
        }
        let out = match rel.strip_prefix(&plugin_prefix) {
            Some(r) => home.join(r),
            None => csgo.join(&rel),
        };
        if let Some(d) = out.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let mut buf = Vec::new();
        f.read_to_end(&mut buf).map_err(|e| format!("{url}: {e}"))?;
        std::fs::write(&out, buf).map_err(|e| format!("could not write {}: {e}", out.display()))?;
        n += 1;
    }
    if !home.join(format!("{}.dll", x.folder)).is_file() {
        return Err(format!("{url}: {n} files unpacked but {}.dll is missing", x.folder));
    }
    Ok(())
}

/// Loads SharpTimer (and cs2-tags) at the next start, or not, by moving them in or out of plugins/disabled.
pub fn sync_sharptimer(csgo: &Path, on: bool) -> Result<Option<String>, String> {
    if !sharptimer_installed(csgo) {
        return Ok(None);
    }
    remove_stock_map_zones(csgo);
    let plugins = csgo.join("addons/counterstrikesharp/plugins");
    let mut moved = false;
    for x in [&TAGS, &SHARPTIMER] {
        let (active, off) = (plugins.join(x.folder), plugins.join("disabled").join(x.folder));
        let (from, to) = if on { (&off, &active) } else { (&active, &off) };
        if from.is_dir() {
            if to.is_dir() {
                std::fs::remove_dir_all(to).map_err(|e| e.to_string())?;
            }
            std::fs::create_dir_all(to.parent().unwrap()).map_err(|e| e.to_string())?;
            std::fs::rename(from, to).map_err(|e| format!("could not move {}: {e}", from.display()))?;
            moved = true;
        }
    }
    Ok(moved.then(|| if on { "SharpTimer loaded (surf timer and HUD; hidden and inactive in presets that do not use it)".to_string() } else { "SharpTimer off".to_string() }))
}

/// SharpTimer stays loaded for every preset, so a switch needs no restart. These are the settings that change
/// how the game plays: (key, value for presets that use SharpTimer = its own default, value for all others).
/// Each one is checked by SharpTimer 0.4.3 where it acts, so a change applies without reloading it.
const SHARPTIMER_PROFILE: [(&str, &str, &str); 30] = [
    // No ranks (decided for surf): no rank tags, !rank or !top; no chat adverts.
    ("sharptimer_rank_enabled", "false", "false"),
    ("sharptimer_top_enabled", "false", "false"),
    ("sharptimer_display_rank_tags_chat", "false", "false"),
    ("sharptimer_display_rank_tags_scoreboard", "false", "false"),
    ("sharptimer_ad_messages_enabled", "false", "false"),
    ("sharptimer_ad_sr_enabled", "false", "false"),
    ("sharptimer_checkpoints_enabled", "false", "false"),
    ("sharptimer_enable_timer_hud", "true", "false"),
    ("sharptimer_enable_velocity_hud", "true", "false"),
    ("sharptimer_enable_keys_hud", "true", "false"),
    ("sharptimer_enable_strafesync_hud", "false", "false"),
    ("sharptimer_enable_rankicons_hud", "false", "false"),
    ("sharptimer_enable_map_name_hud", "true", "false"),
    ("sharptimer_enable_map_tier_hud", "true", "false"),
    ("sharptimer_enable_map_type_hud", "true", "false"),
    ("sharptimer_remove_damage", "true", "false"),
    ("sharptimer_remove_collision", "true", "false"),
    ("sharptimer_remove_crouch_fatigue", "true", "false"),
    ("sharptimer_remove_legs", "true", "false"),
    ("sharptimer_apply_infinite_ammo", "true", "false"),
    ("sharptimer_kill_pointservercommand_entities", "true", "false"),
    ("sharptimer_custom_map_cfgs_enabled", "true", "false"),
    ("sharptimer_connectmsg_enabled", "true", "false"),
    ("sharptimer_connect_commands_msg_enabled", "true", "false"),
    ("sharptimer_enable_afk_hibernation", "true", "false"),
    ("sharptimer_enable_afk_warning", "true", "false"),
    ("sharptimer_print_start_speed", "true", "false"),
    ("sharptimer_respawn_enabled", "true", "false"),
    ("sharptimer_help_enabled", "true", "false"),
    ("sharptimer_styles_enabled", "true", "false"),
];

/// SharpTimer's movement modes set sv_airaccelerate, sv_accelerate, sv_air_max_wishspeed and sv_friction on every
/// player command (Standard: 150/10/30/5.2), whatever the server cfg says. Only its Custom mode is left on, filled
/// from the preset's own values or CS2's defaults, so the preset decides (Surf difficulty, normal Practice).
const SHARPTIMER_MOVEMENT: [(&str, &str, &str); 4] = [
    ("sharptimer_mode_custom_aa", "sv_airaccelerate", "12"),
    ("sharptimer_mode_custom_accel", "sv_accelerate", "5.5"),
    ("sharptimer_mode_custom_wishspeed", "sv_air_max_wishspeed", "30"),
    ("sharptimer_mode_custom_friction", "sv_friction", "5.2"),
];

/// Everything SharpTimer should run with for a preset: the profile, the movement mode, then the preset's own
/// sharptimer_* values (only when it uses SharpTimer).
pub fn sharptimer_values(on: bool, cvars: &[(String, String)]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut set = |k: &str, v: &str| match out.iter_mut().find(|(o, _)| o == k) {
        Some(e) => e.1 = v.to_string(),
        None => out.push((k.to_string(), v.to_string())),
    };
    for (k, yes, no) in SHARPTIMER_PROFILE {
        set(k, if on { yes } else { no });
    }
    set("sharptimer_default_mode", "custom");
    for m in ["standard", "85t", "102t", "128t", "source", "bhop"] {
        set(&format!("sharptimer_enable_{m}_mode"), "false");
    }
    set("sharptimer_enable_custom_mode", "true");
    for (k, cvar, default) in SHARPTIMER_MOVEMENT {
        set(k, cvars.iter().find(|(c, _)| c == cvar).map(|(_, v)| v.as_str()).unwrap_or(default));
    }
    if on {
        for (k, v) in cvars.iter().filter(|(k, _)| k.starts_with("sharptimer_")) {
            set(k, v);
        }
    }
    out
}

/// Zone files SharpTimer ships for stock maps (de_nuke): its timer would run there in Practice.
fn remove_stock_map_zones(csgo: &Path) {
    let Ok(rd) = std::fs::read_dir(csgo.join("cfg/SharpTimer/MapData")) else { return };
    for e in rd.flatten() {
        let n = e.file_name().to_string_lossy().to_string();
        if n.ends_with(".json") && ["de_", "cs_", "ar_", "dz_"].iter().any(|p| n.starts_with(p)) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// The preset's sharptimer_* values go into SharpTimer's own config.cfg too, which it runs itself (made from
/// example.config.cfg on its first load; made here when it is not there yet). Only the value of a known line changes.
pub fn write_sharptimer_config(csgo: &Path, cvars: &[(String, String)]) -> Result<(), String> {
    let dir = csgo.join("cfg/SharpTimer");
    let (cfg, example) = (dir.join("config.cfg"), dir.join("example.config.cfg"));
    let Ok(text) = std::fs::read_to_string(&cfg).or_else(|_| std::fs::read_to_string(&example)) else { return Ok(()) };
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let name = line.split_whitespace().next().unwrap_or("");
        match cvars.iter().find(|(k, _)| k == name && k.starts_with("sharptimer_")) {
            Some((k, v)) => {
                let rest = line[line.find(name).unwrap() + name.len()..].trim_start();
                let old = rest.split_whitespace().next().unwrap_or("");
                let comment = rest.find("//").map(|i| &rest[i..]).unwrap_or("").trim_end();
                let v = match (old.to_ascii_lowercase().as_str(), v.as_str()) {
                    ("true" | "false", "1") => "true",
                    ("true" | "false", "0") => "false",
                    _ => v.as_str(),
                };
                let pad = 52usize.saturating_sub(k.len()).max(1);
                out.push_str(&format!("{k}{}{v:<40}{comment}{}", " ".repeat(pad), if line.ends_with("\r\n") { "\r\n" } else if line.ends_with('\n') { "\n" } else { "" }));
            }
            None => out.push_str(line),
        }
    }
    if out != text || !cfg.is_file() {
        std::fs::write(&cfg, out).map_err(|e| format!("could not write {}: {e}", cfg.display()))?;
    }
    Ok(())
}

/// Copies a newer plugin build over the installed one (on every start), so plugin updates need no reinstall of
/// Metamod and CounterStrikeSharp. Returns a message when it copied. A running server picks the file up on the next
/// start (CounterStrikeSharp may also hot-reload it).
pub fn update_plugin(csgo: &Path, data_dir: &Path) -> Result<Option<String>, String> {
    let dst = plugin_dll(csgo);
    let Some(src) = plugin_source(data_dir) else { return Ok(None) };
    if !dst.is_file() {
        return Ok(None);
    }
    let new = std::fs::read(&src).map_err(|e| format!("could not read {}: {e}", src.display()))?;
    if std::fs::read(&dst).is_ok_and(|old| old == new) {
        return Ok(None);
    }
    let tmp = dst.with_extension("dll.tmp");
    std::fs::write(&tmp, &new).and_then(|_| std::fs::rename(&tmp, &dst)).map_err(|e| format!("could not update {}: {e}", dst.display()))?;
    Ok(Some(format!("Updated {PLUGIN} from {}", src.display())))
}

/// Points the plugin at this manager. Other settings in the file (written by the plugin on first load) are kept.
pub fn write_plugin_config(csgo: &Path, manager_url: &str, token: Option<&str>, require_admin: bool) -> Result<(), String> {
    let path = plugin_config(csgo);
    let mut v = read_object(&path);
    v["ManagerUrl"] = json!(manager_url);
    v["Token"] = json!(token.unwrap_or(""));
    v["RequireAdmin"] = json!(require_admin);
    write_json(&path, &v)
}

fn read_object(path: &Path) -> Value {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).filter(Value::is_object).unwrap_or(json!({}))
}

fn write_json(path: &Path, v: &Value) -> Result<(), String> {
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.cs2m-tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(v).unwrap())
        .and_then(|_| std::fs::rename(&tmp, path))
        .map_err(|e| format!("could not write {}: {e}", path.display()))
}

/// Puts the manager's admins into CounterStrikeSharp's configs/admins.json under "cs2m:<steamid>" keys, replacing the
/// ones written before and keeping entries someone added by hand. Skipped when CounterStrikeSharp is not installed.
pub fn write_admins(csgo: &Path, admins: &[Admin]) -> Result<bool, String> {
    if !css_present(csgo) {
        return Ok(false);
    }
    let path = csgo.join("addons/counterstrikesharp/configs/admins.json");
    let mut v = read_object(&path);
    let o = v.as_object_mut().unwrap();
    o.retain(|k, _| !k.starts_with(ADMIN_PREFIX));
    for a in admins.iter().filter(|a| a.level != "player") {
        o.insert(format!("{ADMIN_PREFIX}{}", a.steamid), json!({ "identity": a.steamid, "flags": admin_flags(&a.level) }));
    }
    write_json(&path, &v)?;
    Ok(true)
}

fn is_path_line(l: &str, path: &str) -> bool {
    let mut w = l.split("//").next().unwrap_or("").split_whitespace();
    w.next() == Some("Game") && w.next() == Some(path) && w.next().is_none()
}

fn has_metamod_line(text: &str) -> bool {
    text.lines().any(|l| is_path_line(l, MMS_LINE))
}

/// Adds the search paths of Metamod and the manager's bots (enabled) or removes them (disabled). Returns the new text, or
/// None if nothing changes. They go right after `Game_LowViolence`, or before the first `Game` line inside SearchPaths.
pub fn patch_gameinfo(text: &str, enabled: bool) -> Option<String> {
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let ours = [MMS_LINE, crate::bots::LINE];
    let lines: Vec<&str> = text.split(nl).filter(|l| !ours.iter().any(|p| is_path_line(l, p))).collect();
    if !enabled {
        return Some(lines.join(nl)).filter(|new| new != text);
    }
    let start = lines.iter().position(|l| l.trim() == "SearchPaths")?;
    let first = |pred: &dyn Fn(&str) -> bool| lines.iter().enumerate().skip(start).find(|(_, l)| pred(l.trim())).map(|(i, _)| i);
    let (anchor, at) = match first(&|l| l.starts_with("Game_LowViolence")) {
        Some(i) => (i, i + 1),
        None => first(&|l| l.split_whitespace().next() == Some("Game")).map(|i| (i, i))?,
    };
    let indent: String = lines[anchor].chars().take_while(|c| c.is_whitespace()).collect();
    let mut out: Vec<String> = lines.iter().map(|s| s.to_string()).collect();
    out.splice(at..at, ours.map(|p| format!("{indent}Game\t{p}")));
    Some(out.join(nl)).filter(|new| new != text)
}

/// Applies patch_gameinfo to the file. Returns a message when the file changed.
pub fn sync_gameinfo(csgo: &Path, enabled: bool) -> Result<Option<String>, String> {
    let path = csgo.join("gameinfo.gi");
    let text = std::fs::read_to_string(&path).map_err(|e| format!("could not read {}: {e}", path.display()))?;
    let Some(new) = patch_gameinfo(&text, enabled) else {
        if enabled && !has_metamod_line(&text) {
            return Err("gameinfo.gi has no SearchPaths block with a Game line; cannot add Metamod".into());
        }
        return Ok(None);
    };
    let tmp = path.with_extension("gi.cs2m-tmp");
    std::fs::write(&tmp, new).and_then(|_| std::fs::rename(&tmp, &path)).map_err(|e| format!("could not write {}: {e}", path.display()))?;
    Ok(Some(if enabled { "Added Metamod to gameinfo.gi (lineup capture on).".into() } else { "Removed Metamod from gameinfo.gi (lineup capture off).".into() }))
}

// ------------------------------------------------------------------ Steam relay (friends without port forwarding)

const RELAY_TAG: &str = "// CS2 Manager: Steam relay";

/// gameinfo_branchspecific.gi with the Steam Datagram Relay listen settings added (`on`) or removed. None = no change.
/// The two settings are the ones 5Stack documents for SDR on dedicated servers; lines are tagged so they can be removed.
pub fn patch_relay(text: &str, on: bool) -> Option<String> {
    let has = text.contains(RELAY_TAG);
    if has == on {
        return None;
    }
    if !on {
        let mut out = String::new();
        let mut skip = 0;
        for line in text.split_inclusive('\n') {
            if skip > 0 {
                skip -= 1;
                continue;
            }
            if line.contains(RELAY_TAG) {
                // The NetworkSystem block is four lines: name, {, setting, }.
                if line.trim_start().starts_with("NetworkSystem") {
                    skip = 3;
                }
                continue;
            }
            out.push_str(line);
        }
        return Some(out);
    }
    // The convar goes on its own line after the ConVars block's brace, the NetworkSystem block before the file's last
    // brace. Whole lines with the file's own line ending, so turning it off gives back the file byte for byte.
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let cv = text.find("ConVars")?;
    let open = cv + text[cv..].find('{')?;
    let after = open + text[open..].find('\n')? + 1;
    let mut s = String::with_capacity(text.len() + 200);
    s.push_str(&text[..after]);
    s.push_str(&format!("\t\t\"net_p2p_listen_dedicated\" \"1\" {RELAY_TAG}{nl}"));
    s.push_str(&text[after..]);
    let last = s.rfind('}')?;
    let line = s[..last].rfind('\n').map_or(0, |i| i + 1);
    s.insert_str(line, &format!("\tNetworkSystem {RELAY_TAG}{nl}\t{{{nl}\t\t\"CreateListenSocketP2P\" \"2\"{nl}\t}}{nl}"));
    Some(s)
}

/// Game updates replace the file, so this runs on every start. Returns a message when it changed something.
pub fn sync_relay(csgo: &Path, on: bool) -> Result<Option<String>, String> {
    let path = csgo.join("gameinfo_branchspecific.gi");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return if on { Err(format!("{} is missing; cannot turn on the Steam relay", path.display())) } else { Ok(None) };
    };
    let Some(new) = patch_relay(&text, on) else {
        if on && !text.contains(RELAY_TAG) {
            return Err("gameinfo_branchspecific.gi has no ConVars block; cannot turn on the Steam relay".into());
        }
        return Ok(None);
    };
    let tmp = path.with_extension("gi.cs2m-tmp");
    std::fs::write(&tmp, new).and_then(|_| std::fs::rename(&tmp, &path)).map_err(|e| format!("could not write {}: {e}", path.display()))?;
    Ok(Some(if on { "Steam relay on (gameinfo_branchspecific.gi): friends connect with the relay address, no port forwarding.".into() } else { "Steam relay off (gameinfo_branchspecific.gi).".into() }))
}

#[cfg(test)]
mod tests {
    #[test]
    fn builtin_plugin_is_current() {
        // The embedded DLL must be the build of the plugin source next to it: rebuild it (dotnet build -c Release
        // plugin/CaptureThrows) and commit crates/daemon/plugin/CaptureThrows.dll.
        let src = include_str!("../../../plugin/CaptureThrows/CaptureThrowsPlugin.cs");
        let v = src.split("ModuleVersion => \"").nth(1).and_then(|s| s.split('"').next()).unwrap();
        let utf16: Vec<u8> = v.encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
        assert!(BUILTIN_PLUGIN.windows(utf16.len()).any(|w| w == utf16), "crates/daemon/plugin/CaptureThrows.dll is not plugin {v}");
    }

    use super::*;

    #[test]
    fn relay_round_trips() {
        let gi = "\"GameInfo\"\n{\n\tConVars\n\t{\n\t\t\"cl_usesocketsforloopback\" \"0\"\n\t}\n\n}\n";
        let on = patch_relay(gi, true).unwrap();
        assert!(on.contains("\tConVars\n\t{\n\t\t\"net_p2p_listen_dedicated\" \"1\""), "{on}");
        assert!(on.ends_with("\t}\n\n\tNetworkSystem // CS2 Manager: Steam relay\n\t{\n\t\t\"CreateListenSocketP2P\" \"2\"\n\t}\n}\n"), "{on}");
        assert_eq!(patch_relay(&on, true), None);
        assert_eq!(patch_relay(&on, false).unwrap(), gi);
        assert_eq!(patch_relay(gi, false), None);
        assert_eq!(patch_relay("\"GameInfo\"\n{\n}\n", true), None, "no ConVars block");
        // Valve's file mixes line endings (one CRLF after a brace on a real server): off gives back the exact bytes.
        let mixed = gi.replace("\tConVars\n\t{\n", "\tConVars\n\t{\r\n");
        let on = patch_relay(&mixed, true).unwrap();
        assert_eq!(patch_relay(&on, false).unwrap(), mixed);
    }

    const GI: &str = "\"GameInfo\"\n{\n\tFileSystem\n\t{\n\t\tSearchPaths\n\t\t{\n\t\t\tGame_LowViolence\tcsgo_lv // Perfect World content override\n\n\t\t\tGame\tcsgo\n\t\t\tGame\tcore\n\t\t}\n\t}\n}\n";

    #[test]
    fn adds_after_low_violence_once() {
        let a = patch_gameinfo(GI, true).unwrap();
        assert!(a.contains("csgo_lv // Perfect World content override\n\t\t\tGame\tcsgo/addons/metamod\n\t\t\tGame\tcsgo/addons/cs2m-bots\n\n\t\t\tGame\tcsgo\n"), "{a}");
        assert_eq!(patch_gameinfo(&a, true), None);
        // from before the bots had one
        assert_eq!(patch_gameinfo(&a.replace("\t\t\tGame\tcsgo/addons/cs2m-bots\n", ""), true).unwrap(), a);
    }

    #[test]
    fn removes_and_round_trips() {
        let a = patch_gameinfo(GI, true).unwrap();
        assert_eq!(patch_gameinfo(&a, false).unwrap(), GI);
        assert_eq!(patch_gameinfo(GI, false), None);
    }

    #[test]
    fn without_low_violence_goes_before_first_game() {
        let gi = GI.replace("\t\t\tGame_LowViolence\tcsgo_lv // Perfect World content override\n", "");
        let a = patch_gameinfo(&gi, true).unwrap();
        assert!(a.contains("{\n\n\t\t\tGame\tcsgo/addons/metamod\n\t\t\tGame\tcsgo/addons/cs2m-bots\n\t\t\tGame\tcsgo\n"), "{a}");
    }

    #[test]
    fn keeps_crlf_and_ignores_commented_line() {
        let gi = GI.replace('\n', "\r\n").replace("Game\tcore", "// Game\tcsgo/addons/metamod\r\n\t\t\tGame\tcore");
        let a = patch_gameinfo(&gi, true).unwrap();
        assert!(a.contains("override\r\n\t\t\tGame\tcsgo/addons/metamod\r\n"));
        assert!(!a.replace("\r\n", "").contains("\n"));
    }

    #[test]
    fn admins_keep_hand_written_entries() {
        let dir = std::env::temp_dir().join(format!("cs2m-admins-{}", std::process::id()));
        let csgo = dir.join("csgo");
        std::fs::create_dir_all(csgo.join("addons/counterstrikesharp/api")).unwrap();
        std::fs::write(csgo.join("addons/counterstrikesharp/api/CounterStrikeSharp.API.dll"), b"x").unwrap();
        let file = csgo.join("addons/counterstrikesharp/configs/admins.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, r#"{"me":{"identity":"76561190000000001","flags":["@css/root"]},"cs2m:76561190000000009":{"identity":"76561190000000009","flags":[]}}"#).unwrap();
        let a = Admin { steamid: "76561190000000002".into(), name: "x".into(), level: "lineups".into(), added: 0 };
        let p = Admin { steamid: "76561190000000003".into(), name: "friend".into(), level: "player".into(), added: 0 };
        assert!(write_admins(&csgo, &[a.clone(), p.clone()]).unwrap());
        let v: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert!(v.get("me").is_some(), "hand-written entry kept");
        assert!(v.get("cs2m:76561190000000009").is_none(), "removed admin dropped");
        assert_eq!(v["cs2m:76561190000000002"]["flags"], json!(["@cs2m/lineups"]));
        assert!(v.get("cs2m:76561190000000003").is_none(), "a player who may only join is no admin");
        // a private server lets in everyone on the list, admins and players
        write_access(&csgo, true, &[a, p]).unwrap();
        let acc: Value = serde_json::from_slice(&std::fs::read(csgo.join("addons/counterstrikesharp/configs/plugins/CaptureThrows/access.json")).unwrap()).unwrap();
        assert_eq!(acc, json!({ "private": true, "allowed": ["76561190000000002", "76561190000000003"] }));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn sharptimer_config_values() {
        let dir = std::env::temp_dir().join(format!("cs2m-st-{}", std::process::id()));
        let cfg = dir.join("cfg/SharpTimer");
        std::fs::create_dir_all(&cfg).unwrap();
        std::fs::write(cfg.join("example.config.cfg"), "// top\nsharptimer_enable_strafesync_hud                    true                                    // Sync %\nsharptimer_hud_primary_color #00FF00 // c\nother_line 1\n").unwrap();
        let cv = vec![("sharptimer_enable_strafesync_hud".to_string(), "0".to_string()), ("sharptimer_hud_primary_color".into(), "#FFFFFF".into()), ("other_line".into(), "5".into())];
        write_sharptimer_config(&dir, &cv).unwrap();
        let out = std::fs::read_to_string(cfg.join("config.cfg")).unwrap();
        assert!(out.contains("sharptimer_enable_strafesync_hud                    false"), "{out}");
        assert!(out.contains("// Sync %\n") && out.contains("#FFFFFF") && out.contains("other_line 1\n") && out.starts_with("// top\n"));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn sharptimer_profile_per_preset() {
        let get = |v: &[(String, String)], k: &str| v.iter().find(|(a, _)| a == k).map(|(_, b)| b.clone()).unwrap();
        let surf = vec![("sv_airaccelerate".to_string(), "800".to_string()), ("sv_accelerate".into(), "10".into()), ("sharptimer_enable_keys_hud".into(), "0".into())];
        let on = sharptimer_values(true, &surf);
        assert_eq!(get(&on, "sharptimer_remove_damage"), "true");
        assert_eq!(get(&on, "sharptimer_enable_keys_hud"), "0");
        assert_eq!(get(&on, "sharptimer_mode_custom_aa"), "800");
        assert_eq!(get(&on, "sharptimer_mode_custom_accel"), "10");
        assert_eq!(get(&on, "sharptimer_default_mode"), "custom");
        let off = sharptimer_values(false, &surf[2..]);
        assert_eq!(get(&off, "sharptimer_remove_damage"), "false");
        assert_eq!(get(&off, "sharptimer_enable_keys_hud"), "false");
        assert_eq!(get(&off, "sharptimer_mode_custom_aa"), "12");
        assert_eq!(get(&off, "sharptimer_enable_standard_mode"), "false");
        assert_eq!(off.len(), on.len());
    }

    #[test]
    fn steamids() {
        assert!(valid_steamid("76561198000000000"));
        assert!(!valid_steamid("7656119800000000"));
        assert!(!valid_steamid("76561198x00000000"));
        assert!(!valid_steamid("12345678901234567"));
    }

    #[test]
    fn no_search_paths_is_none() {
        assert_eq!(patch_gameinfo("\"GameInfo\"\n{\n}\n", true), None);
    }
}
