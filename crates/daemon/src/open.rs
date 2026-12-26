//! For starting the manager from an application menu, where there is no terminal: `--open` shows the page in the
//! browser or in the manager's own window (window.rs), and starts no second manager when one is running; `--stop` closes
//! the running one.

use crate::config::Config;
use std::{process::{Command, Stdio}, time::Duration};

/// Where a browser or another manager on this PC reaches the manager.
pub fn base(cfg: &Config) -> String {
    crate::api::plugin_url(cfg.bind.parse().ok())
}

/// A manager (not some other program) answers on this address.
pub fn running(cfg: &Config) -> bool {
    if cfg.bind.parse::<std::net::SocketAddr>().is_err() {
        return false; // `base` would ask the usual address, where another manager may run
    }
    crate::http::get(&format!("{}/api/health", base(cfg)))
        .timeout(Duration::from_secs(2))
        .call()
        .ok()
        .and_then(|r| serde_json::from_str::<serde_json::Value>(&r.into_string().ok()?).ok())
        .is_some_and(|v| v["name"] == "cs2-manager")
}

/// The page's address, with the token when there is one.
pub fn address(cfg: &Config) -> String {
    match &cfg.token {
        Some(t) => format!("{}/?token={t}", base(cfg)),
        None => format!("{}/", base(cfg)),
    }
}

/// Opens the page in the default browser, and says so when that does not work.
pub fn page(cfg: &Config) {
    if let Err(e) = system_open(&address(cfg)) {
        eprintln!("could not open the browser ({e}). Open {}/ yourself.", base(cfg));
    }
}

/// A link from the page that is not the manager's: a website or Steam, nothing else.
#[cfg(feature = "window")]
pub fn external(url: &str) {
    if !["https://", "http://", "steam://"].iter().any(|s| url.starts_with(s)) {
        return;
    }
    if let Err(e) = system_open(url) {
        eprintln!("could not open {url} ({e})");
    }
}

fn system_open(url: &str) -> Result<(), String> {
    let (program, args): (&str, &[&str]) = if cfg!(windows) {
        ("rundll32", &["url.dll,FileProtocolHandler"])
    } else if cfg!(target_os = "macos") {
        ("open", &[])
    } else {
        ("xdg-open", &[])
    };
    let mut c = Command::new(program);
    c.args(args).arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // Its own group: Ctrl-C on the manager must not close a browser it opened.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut c, 0);
    match c.spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
            Ok(())
        }
        Err(e) => Err(format!("{program}: {e}")),
    }
}

/// Brings the running manager's window to the front; false when it has none.
#[cfg(feature = "window")]
pub fn show(cfg: &Config) -> bool {
    // Wayland hands a program started from the menu the right to take the focus: pass it on.
    let token = ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"].iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()));
    post(cfg, "/api/show", &serde_json::json!({ "token": token }).to_string())
        .ok()
        .and_then(|r| serde_json::from_str::<serde_json::Value>(&r.into_string().ok()?).ok())
        .is_some_and(|v| v["shown"] == true)
}

fn post(cfg: &Config, path: &str, body: &str) -> Result<ureq::Response, String> {
    let mut r = crate::http::post(&format!("{}{path}", base(cfg))).timeout(Duration::from_secs(5));
    if let Some(t) = &cfg.token {
        r = r.set("Authorization", &format!("Bearer {t}"));
    }
    r.set("Content-Type", "application/json").send_string(body).map_err(|e| e.to_string())
}

/// Asks the running manager to close, like Ctrl-C in its terminal.
pub fn stop(cfg: &Config) -> Result<(), String> {
    if !running(cfg) {
        println!("CS2 Manager is not running on {}", base(cfg));
        return Ok(());
    }
    post(cfg, "/api/quit", "{}").map_err(|e| format!("could not stop the manager: {e}"))?;
    println!("CS2 Manager stopped");
    Ok(())
}
