//! "Use the CS2 you play on": the server's game files come from the CS2 client installed on this PC instead of a
//! separate 70 GB download. The server folder gets a symlink for every .vpk of the client (99% of the size) and its own
//! copy of every other file. The client is only read: none of its files is written, renamed, deleted or hard-linked, so
//! its contents, inodes, link counts and timestamps stay as they are.
//!
//! Only .vpk files are links. CS2 opens them read-only and nothing writes them. Everything the server, the plugins or
//! the manager write (gameinfo.gi, cfg/, the binaries, addons/) is the server's own copy, and every write here goes to a
//! temporary name and is renamed into place, which replaces a link instead of writing through it.
//! Research and tests: docs/server-install-research.md, tests/research/, tests/server/gamefiles_flow.py.

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Written into the server folder: which client the files came from and which files this module made.
pub const MARK: &str = "cs2m-gamefiles.json";
/// The depot with the server program for this platform, and the game content depot.
const BIN_DEPOT: &str = if cfg!(windows) { "2347771" } else { "2347773" };
const CONTENT_DEPOT: &str = "2347770";
/// Folders of the client that are its own (caches, replays, Workshop downloads) or the server's own.
const SKIP_DIRS: [&str; 8] = ["_iconcache", "replays", "screenshots", "WINDOWSTEMPDIR_FONTCONFIG_CACHE", "steamapps", "addons", "logs", "shadercache"];
/// Copied only when the server has none: the manager keeps its own block in it.
const KEEP_SERVERS: [&str; 1] = ["game/csgo/cfg/server.cfg"];

#[derive(Clone, Debug)]
pub struct Client {
    pub dir: PathBuf,
    pub version: Option<String>,
    pub build: String,
    /// Why it cannot be used right now, in words for the user.
    pub problem: Option<String>,
}

impl Client {
    pub fn json(&self) -> Value {
        json!({ "dir": self.dir, "version": self.version, "build": self.build, "problem": self.problem })
    }
}

static CACHE: std::sync::Mutex<Option<(Instant, Option<Client>)>> = std::sync::Mutex::new(None);

/// The CS2 client on this PC, for the status: every Steam library that lists app 730 (or CS2M_CS2_CLIENT).
/// Cached for 10 seconds, since the Server page polls the status.
pub fn find() -> Option<Client> {
    if let Some((at, v)) = CACHE.lock().unwrap().as_ref() {
        if at.elapsed() < Duration::from_secs(10) {
            return v.clone();
        }
    }
    find_fresh()
}

/// The same, looked up now: for setup and start, which must not act on what Steam said a few seconds ago.
pub fn find_fresh() -> Option<Client> {
    let v = find_now();
    *CACHE.lock().unwrap() = Some((Instant::now(), v.clone()));
    v
}

fn find_now() -> Option<Client> {
    // tests: a folder, or empty for "no CS2 on this PC"
    if let Some(d) = std::env::var_os("CS2M_CS2_CLIENT") {
        return (!d.is_empty()).then(|| inspect(&PathBuf::from(d)));
    }
    let mut found: Vec<Client> = Vec::new();
    for root in crate::cs2cfg::steam_roots() {
        let mut libs = vec![root.clone()];
        if let Ok(t) = std::fs::read_to_string(root.join("steamapps/libraryfolders.vdf")) {
            libs.extend(crate::cs2cfg::pairs(&t).into_iter().filter(|(k, _)| k == "path").map(|(_, v)| PathBuf::from(v.replace("\\\\", "\\"))));
        }
        for lib in libs {
            let acf = lib.join("steamapps/appmanifest_730.acf");
            let Ok(t) = std::fs::read_to_string(&acf) else { continue };
            let dir = crate::cs2cfg::pairs(&t).into_iter().find(|(k, _)| k == "installdir").map(|(_, v)| v).unwrap_or_else(|| "Counter-Strike Global Offensive".into());
            let c = inspect(&lib.join("steamapps/common").join(dir));
            if !found.iter().any(|f| same(&f.dir, &c.dir)) {
                found.push(c);
            }
        }
    }
    // a usable one first
    found.sort_by_key(|c| c.problem.is_some());
    found.into_iter().next()
}

fn same(a: &Path, b: &Path) -> bool {
    a.canonicalize().ok().zip(b.canonicalize().ok()).is_some_and(|(a, b)| a == b) || a == b
}

/// Reads the client's app manifest (two folders up: steamapps/appmanifest_730.acf) and checks it can be used.
pub fn inspect(dir: &Path) -> Client {
    let acf = dir.parent().and_then(Path::parent).map(|p| p.join("appmanifest_730.acf"));
    let text = acf.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    let kv = crate::cs2cfg::pairs(&text);
    let get = |k: &str| kv.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone());
    let depots = text.split_once("InstalledDepots").map(|(_, rest)| rest.to_string()).unwrap_or_default();
    let has = |d: &str| depots.contains(&format!("\"{d}\""));
    let version = patch_version(dir);
    let exe = if cfg!(windows) { dir.join("game/bin/win64/cs2.exe") } else { dir.join("game/bin/linuxsteamrt64/cs2") };
    let problem = if !dir.join("game/csgo").is_dir() {
        Some(format!("no CS2 game files in {}", dir.display()))
    } else if text.is_empty() {
        Some("Steam's record of this CS2 install (appmanifest_730.acf) is missing".into())
    } else if get("StateFlags").as_deref() != Some("4") {
        Some("Steam has not finished installing or updating CS2. Open Steam and let it finish.".into())
    } else if !has(CONTENT_DEPOT) {
        Some("CS2's game content is not fully installed".into())
    } else if !has(BIN_DEPOT) || !exe.is_file() {
        Some(if cfg!(windows) { "the CS2 program for Windows is missing from this install".into() } else {
            "this CS2 is the Windows version (run through Proton), which has no Linux server program. Turn off Proton for CS2 in Steam (Properties, Compatibility) to use it.".into()
        })
    } else if version.is_none() {
        Some("CS2's version file (game/csgo/steam.inf) is missing".into())
    } else {
        None
    };
    Client { dir: dir.to_path_buf(), version, build: get("buildid").unwrap_or_default(), problem }
}

pub fn patch_version(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join("game/csgo/steam.inf")).ok()?;
    text.lines().find_map(|l| l.trim().strip_prefix("PatchVersion=")).map(|s| s.trim().to_string())
}

/// What the server folder says about its game files: None for a separate copy.
pub fn mark(server: &Path) -> Option<Value> {
    std::fs::read(server.join(MARK)).ok().and_then(|b| serde_json::from_slice(&b).ok())
}

#[derive(Default, Debug)]
pub struct Synced {
    pub linked: usize,
    pub copied: usize,
    pub removed: usize,
    pub copied_bytes: u64,
    /// Real .vpk files of an earlier separate copy that became links (bytes freed).
    pub freed_bytes: u64,
}

/// Every file under the client's game/ folder, relative ("game/csgo/pak01_000.vpk"), with its metadata.
fn client_files(client: &Path) -> Result<Vec<(String, std::fs::Metadata)>, String> {
    let mut out = Vec::new();
    let mut stack = vec![client.join("game")];
    while let Some(d) = stack.pop() {
        let rd = std::fs::read_dir(&d).map_err(|e| format!("cannot read {}: {e}", d.display()))?;
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let Ok(m) = std::fs::symlink_metadata(e.path()) else { continue };
            if m.is_dir() {
                if !SKIP_DIRS.contains(&name.as_str()) {
                    stack.push(e.path());
                }
            } else if m.is_file() {
                let rel = e.path().strip_prefix(client).unwrap().to_string_lossy().replace('\\', "/");
                out.push((rel, m));
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

fn tmp_of(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(".cs2m-tmp");
    PathBuf::from(s)
}

#[cfg(unix)]
fn make_link(target: &Path, at: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, at)
}
#[cfg(windows)]
fn make_link(target: &Path, at: &Path) -> std::io::Result<()> {
    std::os::windows::fs::symlink_file(target, at)
}

/// Makes `dst` a symlink to `target` (replacing whatever is there by a rename, never writing through it).
fn link(target: &Path, dst: &Path) -> Result<(), String> {
    let tmp = tmp_of(dst);
    let _ = std::fs::remove_file(&tmp);
    make_link(target, &tmp).map_err(|e| {
        if cfg!(windows) {
            format!("Windows did not let the manager make links ({e}). Turn on Developer Mode (Settings, System, For developers), or choose Download a separate copy.")
        } else {
            format!("could not make a link at {}: {e}", dst.display())
        }
    })?;
    std::fs::rename(&tmp, dst).map_err(|e| format!("could not put the link at {}: {e}", dst.display()))
}

/// Copies `src` to `dst` through a temporary name, keeping its modification time (how later syncs see it is current).
fn copy(src: &Path, dst: &Path, modified: Option<std::time::SystemTime>) -> Result<u64, String> {
    let tmp = tmp_of(dst);
    let _ = std::fs::remove_file(&tmp);
    let n = std::fs::copy(src, &tmp).map_err(|e| format!("could not copy {}: {e}", src.display()))?;
    if let Some(t) = modified {
        if let Ok(f) = std::fs::File::options().write(true).open(&tmp) {
            let _ = f.set_modified(t);
        }
    }
    std::fs::rename(&tmp, dst).map_err(|e| format!("could not write {}: {e}", dst.display()))?;
    Ok(n)
}

/// Makes the server folder match the client: links for .vpk files, copies of the rest, and removes the files an
/// earlier sync made that the client no longer has. Fast when nothing changed (it compares sizes and times).
/// `progress(done, total)` is called as it goes.
pub fn sync(client: &Client, server: &Path, progress: &dyn Fn(usize, usize)) -> Result<Synced, String> {
    if let Some(p) = &client.problem {
        return Err(format!("CS2 at {}: {p}", client.dir.display()));
    }
    let cdir = client.dir.canonicalize().unwrap_or_else(|_| client.dir.clone());
    let sdir = server.canonicalize().unwrap_or_else(|_| server.to_path_buf());
    if sdir.starts_with(&cdir) || cdir.starts_with(&sdir) {
        return Err("the server folder cannot be inside the CS2 install (or the other way round)".into());
    }
    std::fs::create_dir_all(server).map_err(|e| format!("cannot create {}: {e}", server.display()))?;
    let files = client_files(&cdir)?;
    let before: Vec<String> = mark(server).and_then(|m| m.get("files").cloned()).and_then(|f| serde_json::from_value(f).ok()).unwrap_or_default();
    let mut s = Synced::default();
    let total = files.len();
    for (k, (rel, meta)) in files.iter().enumerate() {
        if k % 50 == 0 {
            progress(k, total);
        }
        let src = cdir.join(rel);
        let dst = server.join(rel);
        if let Some(parent) = dst.parent() {
            no_link_dirs(server, parent)?;
            std::fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        let have = std::fs::symlink_metadata(&dst).ok();
        if rel.ends_with(".vpk") {
            if have.as_ref().is_some_and(|m| m.file_type().is_symlink()) && std::fs::read_link(&dst).ok().as_deref() == Some(src.as_path()) {
                continue;
            }
            if let Some(m) = have.as_ref().filter(|m| m.is_file()) {
                s.freed_bytes += m.len();
            }
            link(&src, &dst)?;
            s.linked += 1;
        } else {
            if KEEP_SERVERS.contains(&rel.as_str()) && have.as_ref().is_some_and(|m| m.is_file()) {
                continue;
            }
            let current = have.as_ref().is_some_and(|m| m.is_file() && m.len() == meta.len() && m.modified().ok() == meta.modified().ok());
            if current {
                continue;
            }
            s.copied_bytes += copy(&src, &dst, meta.modified().ok())?;
            s.copied += 1;
        }
    }
    progress(total, total);
    let now: std::collections::HashSet<&str> = files.iter().map(|(r, _)| r.as_str()).collect();
    for rel in before.iter().filter(|r| !now.contains(r.as_str())) {
        let p = server.join(rel);
        if std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_file() || m.file_type().is_symlink()) && std::fs::remove_file(&p).is_ok() {
            s.removed += 1;
        }
    }
    // A separate copy's Steam record would make SteamCMD believe it is installed; this folder follows the client now.
    let _ = std::fs::remove_file(server.join("steamapps/appmanifest_730.acf"));
    let list: Vec<&str> = files.iter().map(|(r, _)| r.as_str()).filter(|r| !KEEP_SERVERS.contains(r)).collect();
    let m = json!({ "client": cdir, "version": client.version, "build": client.build, "files": list });
    let tmp = server.join(format!("{MARK}.tmp"));
    std::fs::write(&tmp, serde_json::to_vec(&m).unwrap()).and_then(|_| std::fs::rename(&tmp, server.join(MARK))).map_err(|e| e.to_string())?;
    check(server)?;
    Ok(s)
}

/// A folder on the way to a file must be a real folder: a linked folder would let writes reach the client.
fn no_link_dirs(server: &Path, dir: &Path) -> Result<(), String> {
    let mut p = dir;
    while p.starts_with(server) && p != server {
        if std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(format!("{} is a link to another folder; remove it first", p.display()));
        }
        p = match p.parent() { Some(q) => q, None => break };
    }
    Ok(())
}

/// The rule that keeps the client safe: under game/, only .vpk files may be links. Run after each sync and before a start.
pub fn check(server: &Path) -> Result<(), String> {
    let mut stack = vec![server.join("game")];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(m) = std::fs::symlink_metadata(e.path()) else { continue };
            let name = e.file_name().to_string_lossy().to_string();
            if m.file_type().is_symlink() {
                // a Workshop folder may be linked on purpose (shared downloads); everything else must not be
                if !name.ends_with(".vpk") || !std::fs::metadata(e.path()).is_ok_and(|t| t.is_file()) {
                    return Err(format!("{} is a link, and only .vpk files may be links to CS2's files. Choose Check files on the Server page.", e.path().display()));
                }
            } else if m.is_dir() {
                stack.push(e.path());
            }
        }
    }
    Ok(())
}

/// Before turning the folder into a separate copy: removes the links (SteamCMD downloads those files) and the mark.
pub fn unlink_all(server: &Path) -> Result<usize, String> {
    let mut n = 0;
    let mut stack = vec![server.join("game")];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(m) = std::fs::symlink_metadata(e.path()) else { continue };
            if m.file_type().is_symlink() {
                std::fs::remove_file(e.path()).map_err(|e2| format!("could not remove {}: {e2}", e.path().display()))?;
                n += 1;
            } else if m.is_dir() {
                stack.push(e.path());
            }
        }
    }
    let _ = std::fs::remove_file(server.join(MARK));
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_client(root: &Path) -> PathBuf {
        let lib = root.join("lib/steamapps");
        let dir = lib.join("common/Counter-Strike Global Offensive");
        for (p, t) in [
            ("game/csgo/pak01_000.vpk", "PAK0"),
            ("game/csgo/pak01_dir.vpk", "DIR"),
            ("game/csgo/maps/de_dust2.vpk", "DUST"),
            ("game/csgo/gameinfo.gi", "SearchPaths"),
            ("game/csgo/steam.inf", "PatchVersion=1.42.0.2\n"),
            ("game/csgo/cfg/server.cfg", "// client\n"),
            ("game/csgo/cfg/gamemode_competitive.cfg", "mp_maxrounds 24\n"),
            ("game/csgo/replays/x.dem", "demo"),
            ("game/bin/linuxsteamrt64/cs2", "elf"),
            ("game/bin/win64/cs2.exe", "exe"),
        ] {
            std::fs::create_dir_all(dir.join(p).parent().unwrap()).unwrap();
            std::fs::write(dir.join(p), t).unwrap();
        }
        std::fs::write(lib.join("appmanifest_730.acf"), "\"AppState\"\n{\n\t\"StateFlags\"\t\t\"4\"\n\t\"installdir\"\t\t\"Counter-Strike Global Offensive\"\n\t\"buildid\"\t\t\"27459479\"\n\t\"InstalledDepots\"\n\t{\n\t\t\"2347770\"\n\t\t{\n\t\t}\n\t\t\"2347771\"\n\t\t{\n\t\t}\n\t\t\"2347773\"\n\t\t{\n\t\t}\n\t}\n}\n").unwrap();
        dir
    }

    fn snapshot(dir: &Path) -> Vec<String> {
        let mut out = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let m = std::fs::symlink_metadata(e.path()).unwrap();
                if m.is_dir() { stack.push(e.path()); continue; }
                #[cfg(unix)]
                let extra = { use std::os::unix::fs::MetadataExt; format!("{} {} {}", m.ino(), m.nlink(), m.ctime()) };
                #[cfg(not(unix))]
                let extra = String::new();
                out.push(format!("{} {} {:?} {extra} {}", e.path().display(), m.len(), m.modified().ok(), std::fs::read_to_string(e.path()).unwrap_or_default()));
            }
        }
        out.sort();
        out
    }

    #[test]
    fn links_vpks_copies_the_rest_and_leaves_the_client_alone() {
        let t = std::env::temp_dir().join(format!("cs2m-gamefiles-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let cdir = fake_client(&t);
        let server = t.join("server");
        let before = snapshot(&cdir);
        let c = inspect(&cdir);
        assert_eq!(c.problem, None, "{:?}", c.problem);
        assert_eq!(c.version.as_deref(), Some("1.42.0.2"));
        let s = sync(&c, &server, &|_, _| {}).unwrap();
        assert_eq!(s.linked, 3);
        let vpk = server.join("game/csgo/pak01_000.vpk");
        assert!(std::fs::symlink_metadata(&vpk).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_to_string(&vpk).unwrap(), "PAK0");
        for p in ["game/csgo/gameinfo.gi", "game/csgo/cfg/server.cfg", "game/bin/linuxsteamrt64/cs2"] {
            assert!(std::fs::symlink_metadata(server.join(p)).unwrap().is_file(), "{p} must be a copy");
        }
        assert!(!server.join("game/csgo/replays").exists(), "the client's replays are its own");
        // the manager's own edits (gameinfo.gi by rename, server.cfg in place) never reach the client
        std::fs::write(server.join("game/csgo/gameinfo.gi.x"), "Game csgo/addons/metamod").unwrap();
        std::fs::rename(server.join("game/csgo/gameinfo.gi.x"), server.join("game/csgo/gameinfo.gi")).unwrap();
        std::fs::write(server.join("game/csgo/cfg/server.cfg"), "// cs2m block\n").unwrap();
        // nothing changed: nothing done; a second sync keeps the server's own server.cfg
        let again = sync(&c, &server, &|_, _| {}).unwrap();
        assert_eq!((again.linked, again.removed), (0, 0));
        assert_eq!(std::fs::read_to_string(server.join("game/csgo/cfg/server.cfg")).unwrap(), "// cs2m block\n");
        assert_eq!(snapshot(&cdir), before, "the client install must not change");
        // a CS2 update (Steam renames new files in, removes old ones): the server follows
        std::fs::write(cdir.join("game/csgo/pak01_001.vpk"), "NEW").unwrap();
        std::fs::remove_file(cdir.join("game/csgo/maps/de_dust2.vpk")).unwrap();
        std::fs::write(cdir.join("game/csgo/steam.inf"), "PatchVersion=1.42.0.3\n").unwrap();
        let c2 = inspect(&cdir);
        let u = sync(&c2, &server, &|_, _| {}).unwrap();
        assert_eq!((u.linked, u.removed), (1, 1));
        assert!(!server.join("game/csgo/maps/de_dust2.vpk").exists());
        assert_eq!(std::fs::read_to_string(server.join("game/csgo/steam.inf")).unwrap(), "PatchVersion=1.42.0.3\n");
        check(&server).unwrap();
        // a link that is not a .vpk is refused
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(cdir.join("game/csgo/gameinfo.gi"), server.join("game/csgo/x.cfg")).unwrap();
            assert!(check(&server).is_err());
            std::fs::remove_file(server.join("game/csgo/x.cfg")).unwrap();
        }
        // back to a separate copy: links go, copies stay
        assert_eq!(unlink_all(&server).unwrap(), 3);
        assert!(server.join("game/bin/linuxsteamrt64/cs2").is_file() && !server.join(MARK).exists());
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn says_why_a_client_cannot_be_used() {
        let t = std::env::temp_dir().join(format!("cs2m-gamefiles-p-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let cdir = fake_client(&t);
        let acf = t.join("lib/steamapps/appmanifest_730.acf");
        let text = std::fs::read_to_string(&acf).unwrap();
        std::fs::write(&acf, text.replace("\"StateFlags\"\t\t\"4\"", "\"StateFlags\"\t\t\"6\"")).unwrap();
        assert!(inspect(&cdir).problem.unwrap().contains("not finished"));
        std::fs::write(&acf, text.replace(&format!("\"{BIN_DEPOT}\""), "\"1\"")).unwrap();
        assert!(inspect(&cdir).problem.is_some());
        let server = t.join("lib/steamapps/common/Counter-Strike Global Offensive/server");
        std::fs::write(&acf, &text).unwrap();
        assert!(sync(&inspect(&cdir), &server, &|_, _| {}).unwrap_err().contains("inside"));
        let _ = std::fs::remove_dir_all(&t);
    }
}
