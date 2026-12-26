//! Settings come from, in increasing priority: defaults, config.toml, CS2M_* env vars, command line flags.
//! Nothing here depends on the OS or distribution: paths come from the `directories` crate.

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Address to listen on. Loopback by default; anything else requires `token`.
    pub bind: String,
    /// Where db.json, inbox.json and later media and server installs live.
    pub data_dir: PathBuf,
    /// Shared secret for /api. None means open, which is only allowed on loopback.
    pub token: Option<String>,
    /// Serve the UI from this folder instead of the copy built into the binary (for development).
    pub ui_dir: Option<PathBuf>,
    /// Let API clients change which programs the manager runs (SteamCMD path, launch wrapper).
    /// Always allowed on loopback; off by default when the manager listens on a network address.
    pub allow_exec_settings: bool,
    /// Look on GitHub for a newer release (update.rs).
    pub update_check: bool,
}

fn dirs() -> Option<ProjectDirs> {
    ProjectDirs::from("", "", "cs2-manager")
}

impl Default for Config {
    fn default() -> Self {
        Config {
            bind: "127.0.0.1:7878".into(),
            data_dir: dirs().map(|d| d.data_dir().to_path_buf()).unwrap_or_else(|| PathBuf::from("data")),
            token: None,
            ui_dir: None,
            allow_exec_settings: false,
            update_check: true,
        }
    }
}

const HELP: &str = "cs2-manager [--config FILE] [--bind IP:PORT] [--data-dir DIR] [--token SECRET] [--ui-dir DIR] [--open | --browser | --headless | --stop | --version]\n\
--open: show the page, in the manager's own window or (builds without one) in the browser. --browser: in the browser.\n\
Both only show it when a manager is already running. --headless: no page (on Windows the window opens without it).\n\
--stop: close the running one.\n\
Env: CS2M_BIND, CS2M_DATA_DIR, CS2M_TOKEN, CS2M_UPDATE_CHECK=0. Default config file: <config dir>/cs2-manager/config.toml";

fn flag(args: &[String], name: &str) -> Option<String> {
    let eq = format!("{name}=");
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == name {
            return it.next().cloned();
        }
        if let Some(v) = a.strip_prefix(&eq) {
            return Some(v.to_string());
        }
    }
    None
}

impl Config {
    pub fn load() -> Result<Config, String> {
        let args: Vec<String> = std::env::args().skip(1).collect();
        if args.iter().any(|a| a == "--help" || a == "-h") {
            println!("{HELP}");
            std::process::exit(0);
        }
        if args.iter().any(|a| a == "--version" || a == "-V") {
            println!("cs2-manager {}", env!("CARGO_PKG_VERSION"));
            std::process::exit(0);
        }
        let explicit = flag(&args, "--config").map(PathBuf::from);
        let path = explicit.clone().or_else(|| dirs().map(|d| d.config_dir().join("config.toml")));
        let mut cfg = Config::default();
        if let Some(p) = path {
            match std::fs::read_to_string(&p) {
                Ok(t) => cfg = toml::from_str(&t).map_err(|e| format!("{}: {e}", p.display()))?,
                Err(e) if explicit.is_none() && e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("{}: {e}", p.display())),
            }
        }
        if let Ok(v) = std::env::var("CS2M_BIND") { cfg.bind = v; }
        if let Ok(v) = std::env::var("CS2M_DATA_DIR") { cfg.data_dir = v.into(); }
        if let Ok(v) = std::env::var("CS2M_TOKEN") { cfg.token = Some(v); }
        if let Ok(v) = std::env::var("CS2M_UPDATE_CHECK") { cfg.update_check = v != "0"; }
        if let Some(v) = flag(&args, "--bind") { cfg.bind = v; }
        if let Some(v) = flag(&args, "--data-dir") { cfg.data_dir = v.into(); }
        if let Some(v) = flag(&args, "--token") { cfg.token = Some(v); }
        if let Some(v) = flag(&args, "--ui-dir") { cfg.ui_dir = Some(v.into()); }
        if cfg.token.as_deref() == Some("") { cfg.token = None; }
        Ok(cfg)
    }
}
