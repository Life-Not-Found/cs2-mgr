//! Reads the CS2 client's own saved settings (crosshair, viewmodel) from Steam's userdata folder on this machine:
//! `<steam>/userdata/<account id>/730/local/cfg/cs2_user_convars_0_slot0.vcfg`, a KeyValues text file that CS2 writes
//! when settings change or the game quits. Only values that differ from CS2's defaults are in it. Read-only, and only
//! the crosshair and viewmodel settings leave this module. Works when the manager runs on the PC that plays CS2.

use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const FILE: &str = "730/local/cfg/cs2_user_convars_0_slot0.vcfg";
/// steamid64 = this + account id
const STEAMID64_BASE: u64 = 76561197960265728;

fn wanted(name: &str) -> bool {
    name.starts_with("cl_crosshair") || name.starts_with("viewmodel_") || name.starts_with("cl_ironsight_") || name == "cl_prefer_lefthanded"
}

/// Steam folders to look in: CS2M_STEAM_ROOT first (a path list), then the usual places for each platform.
pub fn steam_roots() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::env::var_os("CS2M_STEAM_ROOT").map(|v| std::env::split_paths(&v).collect()).unwrap_or_default();
    if std::env::var_os("CS2M_STEAM_ROOT").is_none() {
        if cfg!(windows) {
            if let Some(p) = windows_steam_path() {
                out.push(p);
            }
            for v in ["ProgramFiles(x86)", "ProgramFiles"] {
                if let Some(p) = std::env::var_os(v) {
                    out.push(PathBuf::from(p).join("Steam"));
                }
            }
        } else if let Some(h) = std::env::var_os("HOME").map(PathBuf::from) {
            for p in [".local/share/Steam", ".steam/steam", ".var/app/com.valvesoftware.Steam/.local/share/Steam", "snap/steam/common/.local/share/Steam", "Library/Application Support/Steam"] {
                out.push(h.join(p));
            }
        }
    }
    let mut seen = Vec::new();
    out.retain(|p| {
        let c = p.canonicalize().unwrap_or_else(|_| p.clone());
        if !p.join("userdata").is_dir() || seen.contains(&c) {
            return false;
        }
        seen.push(c);
        true
    });
    out
}

#[cfg(windows)]
fn windows_steam_path() -> Option<PathBuf> {
    let mut c = std::process::Command::new("reg");
    #[cfg(windows)]
    crate::conpty::no_window(&mut c);
    let o = c.args(["query", r"HKCU\Software\Valve\Steam", "/v", "SteamPath"]).output().ok()?;
    let s = String::from_utf8_lossy(&o.stdout);
    let line = s.lines().find(|l| l.contains("SteamPath"))?;
    let p = line.split("REG_SZ").nth(1)?.trim();
    (!p.is_empty()).then(|| PathBuf::from(p.replace('/', "\\")))
}
#[cfg(not(windows))]
fn windows_steam_path() -> Option<PathBuf> {
    None
}

/// `"name"  "value"` pairs from a KeyValues text file (nesting ignored).
pub fn pairs(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let q: Vec<&str> = line.split('"').collect();
        // "a" "b" splits into ["", a, ws, b, ""]
        if q.len() >= 5 && q[0].trim().is_empty() && q[2].trim().is_empty() {
            out.push((q[1].to_string(), q[3].to_string()));
        }
    }
    out
}

fn persona(root: &Path, account: &str) -> Option<String> {
    let t = std::fs::read_to_string(root.join("userdata").join(account).join("config/localconfig.vdf")).ok()?;
    pairs(&t).into_iter().find(|(k, _)| k == "PersonaName").map(|(_, v)| v)
}

/// Every account on this machine that has CS2 settings, newest first.
pub fn read_all(roots: &[PathBuf]) -> Value {
    let mut accounts = Vec::new();
    for root in roots {
        let Ok(rd) = std::fs::read_dir(root.join("userdata")) else { continue };
        for e in rd.flatten() {
            let account = e.file_name().to_string_lossy().to_string();
            let Ok(id) = account.parse::<u64>() else { continue };
            if id == 0 {
                continue;
            }
            let f = e.path().join(FILE);
            let Ok(text) = std::fs::read_to_string(&f) else { continue };
            let modified = std::fs::metadata(&f).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
            let convars: serde_json::Map<String, Value> = pairs(&text).into_iter().filter(|(k, _)| wanted(k)).map(|(k, v)| (k, Value::String(v))).collect();
            accounts.push(json!({
                "account": account, "steamid": (STEAMID64_BASE + id).to_string(), "name": persona(root, &account),
                "modified": modified, "file": f.display().to_string(), "convars": convars,
            }));
        }
    }
    accounts.sort_by_key(|a| std::cmp::Reverse(a["modified"].as_u64().unwrap_or(0)));
    json!({ "accounts": accounts, "searched": roots.iter().map(|r| r.display().to_string()).collect::<Vec<_>>() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_userdata_folder() {
        let d = std::env::temp_dir().join(format!("cs2m-cfg-{}", std::process::id()));
        let cfg = d.join("userdata/39734272/730/local/cfg");
        std::fs::create_dir_all(&cfg).unwrap();
        std::fs::create_dir_all(d.join("userdata/39734272/config")).unwrap();
        std::fs::write(cfg.join("cs2_user_convars_0_slot0.vcfg"), "\"config\"\n{\n\t\"convars\"\n\t{\n\t\t\"cl_crosshair_gap\"\t\t\"6\"\n\t\t\"cl_crosshair_recoil\"\t\t\"true\"\n\t\t\"viewmodel_fov\"\t\t\"68\"\n\t\t\"sensitivity\"\t\t\"1.1\"\n\t}\n}\n").unwrap();
        std::fs::write(d.join("userdata/39734272/config/localconfig.vdf"), "\"UserLocalConfigStore\"\n{\n\t\"friends\"\n\t{\n\t\t\"PersonaName\"\t\t\"Player\"\n\t}\n}\n").unwrap();
        std::fs::create_dir_all(d.join("userdata/0/730/local/cfg")).unwrap();
        let v = read_all(&[d.clone()]);
        let a = &v["accounts"][0];
        assert_eq!(v["accounts"].as_array().unwrap().len(), 1);
        assert_eq!(a["steamid"], "76561198000000000");
        assert_eq!(a["name"], "Player");
        assert_eq!(a["convars"]["cl_crosshair_gap"], "6");
        assert_eq!(a["convars"]["cl_crosshair_recoil"], "true");
        assert_eq!(a["convars"]["viewmodel_fov"], "68");
        assert!(a["convars"].get("sensitivity").is_none(), "only crosshair and viewmodel settings leave");
        std::fs::remove_dir_all(&d).ok();
    }
}
