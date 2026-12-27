// Double-clicked, the Windows program shows its window and no console beside it.
#![cfg_attr(all(windows, feature = "window", not(test)), windows_subsystem = "windows")]

mod addons;
mod cs2cfg;
mod desktop;
mod gamefiles;
mod http;
mod rcon;
#[cfg(windows)]
mod winnet;
mod api;
mod bots;
mod presets;
mod config;
mod servers;
mod store;
mod workshop;
mod tournament;
mod trainer;
mod bombdamage;
mod s2;
mod viewmodel;
mod update;
mod open;
#[cfg(windows)]
mod conpty;
#[cfg(feature = "window")]
mod window;
#[cfg(unix)]
mod host;

use std::{net::SocketAddr, sync::Arc};

fn main() {
    // The server host (host.rs) is this binary run as `cs2-manager __host <run dir> -- <server command>`.
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(unix)]
    if args.first().map(String::as_str) == Some("__host") {
        std::process::exit(host::main(&args[1..]));
    }
    #[cfg(feature = "window")]
    if window::wanted(&args) {
        window::main();
    }
    #[cfg(all(windows, feature = "window"))]
    conpty::attach_console();
    if let Err(e) = start(&args) {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("tokio runtime")
}

/// Without a window: a server in a terminal, or with --open / --browser its page in the browser.
fn start(args: &[String]) -> Result<(), String> {
    let cfg = config::Config::load()?;
    let flag = |name: &str| args.iter().any(|a| a == name);
    if flag("--stop") {
        return open::stop(&cfg);
    }
    let page = flag("--open") || flag("--browser");
    if page && open::running(&cfg) {
        open::page(&cfg);
        return Ok(());
    }
    let shown = cfg.clone();
    runtime().block_on(run(cfg, move |_| if page { open::page(&shown) }))
}

/// The manager, until it is told to close. `up` is called once it listens.
async fn run(cfg: config::Config, up: impl FnOnce(&Arc<api::AppState>)) -> Result<(), String> {
    let addr: SocketAddr = cfg.bind.parse().map_err(|_| format!("bind must look like 127.0.0.1:7878, got {:?}", cfg.bind))?;
    // Hosting later: anything reachable from the network must be protected.
    if !addr.ip().is_loopback() && cfg.token.is_none() {
        return Err(format!("refusing to listen on {addr} without a token. Set --token or CS2M_TOKEN, or bind to 127.0.0.1"));
    }
    let state = Arc::new(api::AppState::new(cfg.clone()).map_err(|e| format!("data dir {}: {e}", cfg.data_dir.display()))?);
    let listener = tokio::net::TcpListener::bind(addr).await.map_err(|e| format!("cannot listen on {addr}: {e}"))?;
    println!("CS2 Manager {} on http://{addr}", env!("CARGO_PKG_VERSION"));
    println!("data: {}", cfg.data_dir.display());
    if cfg.token.is_some() {
        println!("access token required. Open http://{addr}/?token=YOUR_TOKEN");
    }
    let hub = state.server_hub();
    // A server host left by an earlier manager: pick its server up. Else a server an older version left behind.
    #[cfg(unix)]
    let picked = hub.pick_up().await;
    #[cfg(not(unix))]
    let picked = false;
    if !picked {
        hub.adopt_leftover();
    }
    up(&state);
    // Closing the manager leaves the server to its host, which stops it once nobody is on it (Windows: it stops now).
    // An open page keeps its event stream (SSE) open, which a graceful shutdown would wait for forever: requests get
    // a second to finish, then the manager goes.
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    update::clean_up();
    let (quit, after) = (state.clone(), state.clone());
    let serve = axum::serve(listener, api::router(state)).with_graceful_shutdown(async move {
        tokio::select! { _ = shutdown() => {}, _ = quit.quit.notified() => {} }
        let _ = tx.send(());
    });
    let r = tokio::select! {
        r = serve => r.map_err(|e| e.to_string()),
        _ = async { let _ = rx.await; tokio::time::sleep(std::time::Duration::from_secs(1)).await } => Ok(()),
    };
    hub.detach().await;
    let new = after.relaunch.lock().unwrap().take();
    if let Some(exe) = new {
        println!("Updated. Starting the new version...");
        update::relaunch(&exe)?;
    }
    r
}

/// Ctrl-C, SIGTERM, or the terminal closing (SIGHUP).
async fn shutdown() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        match signal(SignalKind::terminate()) {
            Ok(mut term) => match signal(SignalKind::hangup()) {
                Ok(mut hup) => tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = term.recv() => {}, _ = hup.recv() => {} },
                Err(_) => tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = term.recv() => {} },
            },
            Err(_) => { let _ = tokio::signal::ctrl_c().await; }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
