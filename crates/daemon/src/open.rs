//! For starting the manager from an application menu, where there is no terminal: `--open` shows the page in the
//! browser (and starts no second manager when one is running), `--stop` closes the running one.

use crate::config::Config;
use std::{process::{Command, Stdio}, time::Duration};

/// Where a browser or another manager on this PC reaches the manager.
fn base(cfg: &Config) -> String {
    crate::api::plugin_url(cfg.bind.parse().ok())
}

/// A manager (not some other program) answers on this address.
pub fn running(cfg: &Config) -> bool {
    crate::http::get(&format!("{}/api/health", base(cfg)))
        .timeout(Duration::from_secs(2))
        .call()
        .ok()
        .and_then(|r| serde_json::from_str::<serde_json::Value>(&r.into_string().ok()?).ok())
        .is_some_and(|v| v["name"] == "cs2-manager")
}

/// Opens the page in the default browser, and says so when that does not work.
pub fn page(cfg: &Config) {
    let url = match &cfg.token {
        Some(t) => format!("{}/?token={t}", base(cfg)),
        None => format!("{}/", base(cfg)),
    };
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
        Ok(mut child) => { std::thread::spawn(move || child.wait()); }
        Err(e) => eprintln!("could not open the browser ({program}: {e}). Open {}/ yourself.", base(cfg)),
    }
}

/// Asks the running manager to close, like Ctrl-C in its terminal.
pub fn stop(cfg: &Config) -> Result<(), String> {
    if !running(cfg) {
        println!("CS2 Manager is not running on {}", base(cfg));
        return Ok(());
    }
    let mut r = crate::http::post(&format!("{}/api/quit", base(cfg))).timeout(Duration::from_secs(5));
    if let Some(t) = &cfg.token {
        r = r.set("Authorization", &format!("Bearer {t}"));
    }
    r.set("Content-Type", "application/json").send_string("{}").map_err(|e| format!("could not stop the manager: {e}"))?;
    println!("CS2 Manager stopped");
    Ok(())
}
