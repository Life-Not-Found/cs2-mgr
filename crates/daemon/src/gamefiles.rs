//! "Use the CS2 you play on": the server's game files come from the CS2 client installed on this PC instead of a
//! separate 70 GB download. On Linux the server folder gets a symlink for every .vpk of the client (99% of the size) and
//! its own copy of every other file. On Windows every file is copied (no download, but the same 70 GB): CS2's Windows
//! server reads no data through a linked .vpk, wherever the link points (fresh Windows 11 VM, 2026-12-22: de_dust2
//! linked = "world.vwrld ... not in the system", a copy loads; a link to a copy inside the server folder fails too).
//! The client is only read: none of its files is written, renamed, deleted or hard-linked, so its contents, inodes,
//! link counts and timestamps stay as they are.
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
            let c = inspect(&lib.join("steamapps").join("common").join(dir));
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
    // as Windows spells it (the Steam library list may be lower case), without the \\?\ prefix
    let dir = plain(&dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf()));
    Client { dir, version, build: get("buildid").unwrap_or_default(), problem }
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
    /// .vpk files of a separate copy of the same CS2 build that were kept as they are (only their times changed).
    pub adopted: usize,
    /// .vpk files linked or copied: the game's content changed (gameinfo.gi, which the manager edits, is copied back at
    /// every start and does not count).
    pub vpks: usize,
}

/// Are the client's .vpk files linked (Linux, macOS) or copied (Windows: its CS2 server cannot read through links)?
/// CS2M_GAMEFILES_COPY=1 copies them anywhere, for tests of the Windows way.
pub fn link_vpks() -> bool {
    !cfg!(windows) && std::env::var("CS2M_GAMEFILES_COPY").map_or(true, |v| v != "1")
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

/// Makes `dst` a symlink to `target`. A link is made in one step, so it is made in place: whatever is there (an older
/// link, or a separate copy's file) is removed first, never written through. Not a rename over the old one: Windows
/// refused renaming a new link over an existing one with "file already exists" (os error 183, real Windows PC 2026-12-22).
/// Brief failures (a virus scanner holding the file) are tried again.
fn link_io(target: &Path, dst: &Path) -> std::io::Result<()> {
    retry(|| match std::fs::symlink_metadata(dst) {
        Ok(m) if m.is_dir() => Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "a folder is in the way")),
        Ok(m) => remove(dst, &m),
        Err(_) => Ok(()),
    })?;
    retry(|| make_link(target, dst))
}

/// Removes a file or link; a read-only file (Windows) loses that first.
fn remove(p: &Path, m: &std::fs::Metadata) -> std::io::Result<()> {
    match std::fs::remove_file(p) {
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && m.is_file() && m.permissions().readonly() => {
            let mut perm = m.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            perm.set_readonly(false);
            std::fs::set_permissions(p, perm)?;
            std::fs::remove_file(p)
        }
        r => r,
    }
}

/// Runs `f` until it works, up to 6 more times over about 1.5 s.
fn retry(mut f: impl FnMut() -> std::io::Result<()>) -> std::io::Result<()> {
    let mut n = 0;
    loop {
        match f() {
            Err(_) if n < 6 => {
                n += 1;
                std::thread::sleep(Duration::from_millis(25 << n.min(4)));
            }
            r => return r,
        }
    }
}

/// `base` joined with a "/"-separated relative path, with this system's separators ("game/csgo/x.vpk").
fn under(base: &Path, rel: &str) -> PathBuf {
    rel.split('/').filter(|c| !c.is_empty()).fold(base.to_path_buf(), |p, c| p.join(c))
}

/// A path without Windows' \\?\ prefix (canonicalize adds it), as people and links should see it.
pub fn plain(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    match s.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => p.to_path_buf(),
    }
}

/// Does the link at `dst` point to `src`? (Windows reads links back with the \\?\ prefix, in any letter case.)
fn links_to(dst: &Path, src: &Path) -> bool {
    let Ok(t) = std::fs::read_link(dst) else { return false };
    let (a, b) = (plain(&t), plain(src));
    if cfg!(windows) { a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy()) } else { a == b }
}

fn link(target: &Path, dst: &Path) -> Result<(), String> {
    link_io(target, dst).map_err(|e| format!("could not make a link at {}: {e}", dst.display()))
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

/// The client's folder as links should name it.
fn client_dir(client: &Client) -> PathBuf {
    plain(&client.dir.canonicalize().unwrap_or_else(|_| client.dir.clone()))
}

/// Is the server's copy of a client file current (same size and time)? A link never is a copy.
fn current(have: Option<&std::fs::Metadata>, meta: &std::fs::Metadata) -> bool {
    have.is_some_and(|m| m.is_file() && m.len() == meta.len() && m.modified().ok() == meta.modified().ok())
}

/// Will this file be a copy (not a link)? `link`: .vpk files are linked (link_vpks).
fn copied(rel: &str, links: bool) -> bool {
    !rel.ends_with(".vpk") || !links
}

/// How many bytes a sync would copy now: a start that has much to copy runs it as a job with progress instead.
pub fn pending_bytes(client: &Client, server: &Path) -> u64 {
    pending(client, server, link_vpks())
}

fn pending(client: &Client, server: &Path, links: bool) -> u64 {
    plan(client, &client_dir(client), server, links).map_or(0, |p| tally(&p).copy_bytes)
}

/// What a sync does with one of the client's files.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Act {
    /// The server has it already (a current copy, the right link, or its own server.cfg).
    Keep,
    /// A separate copy's .vpk of the same CS2 build and size: the same file, so it stays and only takes CS2's time.
    Adopt,
    Link,
    Copy,
}

type Planned = (String, std::fs::Metadata, Option<std::fs::Metadata>, Act);

/// The build of the separate copy SteamCMD finished in `server` (its own Steam record), if it is one.
fn separate_build(server: &Path) -> Option<String> {
    let t = std::fs::read_to_string(server.join("steamapps/appmanifest_730.acf")).ok()?;
    let kv = crate::cs2cfg::pairs(&t);
    let get = |k: &str| kv.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone());
    get("StateFlags").filter(|s| s == "4").and(get("buildid")).filter(|b| !b.is_empty())
}

/// What a sync would do with each of the client's files.
fn plan(client: &Client, cdir: &Path, server: &Path, links: bool) -> Result<Vec<Planned>, String> {
    // A separate copy of the same build has the same files (SteamCMD and Steam fetch one manifest); only the times differ.
    let same_build = separate_build(server).is_some_and(|b| b == client.build);
    Ok(client_files(cdir)?.into_iter().map(|(rel, meta)| {
        let dst = under(server, &rel);
        let have = std::fs::symlink_metadata(&dst).ok();
        let file = have.as_ref().is_some_and(|m| m.is_file());
        let act = if !copied(&rel, links) {
            if have.as_ref().is_some_and(|m| m.file_type().is_symlink()) && links_to(&dst, &under(cdir, &rel)) { Act::Keep } else { Act::Link }
        } else if (KEEP_SERVERS.contains(&rel.as_str()) && file) || current(have.as_ref(), &meta) {
            Act::Keep
        } else if same_build && rel.ends_with(".vpk") && file && have.as_ref().is_some_and(|m| m.len() == meta.len()) {
            Act::Adopt
        } else {
            Act::Copy
        };
        (rel, meta, have, act)
    }).collect())
}

/// What a sync would do, in numbers (for the confirmation before a switch, and the space check).
#[derive(Default, Debug, Clone)]
pub struct Preview {
    /// Real files of a separate copy that a link replaces, and their size (freed).
    pub to_link: usize,
    pub freed: u64,
    pub links: usize,
    pub copies: usize,
    pub copy_bytes: u64,
    /// Files the server already has, kept as they are (a separate copy's same files included).
    pub kept: usize,
    pub kept_bytes: u64,
    /// How much more room the folder needs while it syncs: what it grows by, plus the biggest file copied (a copy is
    /// made beside the old file before it replaces it).
    pub grow: u64,
}

fn tally(plan: &[Planned]) -> Preview {
    let mut p = Preview::default();
    let mut net: i128 = 0;
    let mut biggest = 0;
    for (_, meta, have, act) in plan {
        let old = have.as_ref().filter(|m| m.is_file()).map_or(0, |m| m.len());
        match act {
            Act::Keep | Act::Adopt => { p.kept += 1; p.kept_bytes += meta.len(); }
            Act::Link => {
                p.links += 1;
                if old > 0 { p.to_link += 1; p.freed += old; }
            }
            Act::Copy => {
                p.copies += 1;
                p.copy_bytes += meta.len();
                net += meta.len() as i128 - old as i128;
                biggest = biggest.max(meta.len());
            }
        }
    }
    p.grow = net.max(0) as u64 + biggest;
    p
}

/// What a sync from `client` would do to `server` now.
pub fn preview(client: &Client, server: &Path) -> Result<Preview, String> {
    plan(client, &client_dir(client), server, link_vpks()).map(|p| tally(&p))
}

/// The real files under `dir` (links not followed) and their size, and the links and the size of what they point to.
pub fn folder_size(dir: &Path) -> (u64, usize, u64) {
    let (mut bytes, mut links, mut behind) = (0, 0, 0);
    for (p, m) in tree(dir) {
        if m.file_type().is_symlink() {
            links += 1;
            behind += std::fs::metadata(&p).map_or(0, |t| t.len());
        } else if m.is_file() {
            bytes += m.len();
        }
    }
    (bytes, links, behind)
}

/// Are `a` and `b` (or the nearest folders above them that exist) on the same drive, so a move is a rename?
pub fn same_drive(a: &Path, b: &Path) -> bool {
    let near = |p: &Path| p.ancestors().find(|a| a.exists()).map(Path::to_path_buf);
    let (Some(a), Some(b)) = (near(a), near(b)) else { return false };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(&a).ok().zip(std::fs::metadata(&b).ok()).is_some_and(|(x, y)| x.dev() == y.dev())
    }
    #[cfg(windows)]
    {
        let drive = |p: &Path| p.canonicalize().ok().and_then(|c| c.components().next().map(|c| c.as_os_str().to_string_lossy().to_lowercase()));
        drive(&a).is_some() && drive(&a) == drive(&b)
    }
    #[cfg(not(any(unix, windows)))]
    {
        false
    }
}

/// Makes the server folder match the client: links for .vpk files (copies on Windows), copies of the rest, and removes
/// the files an earlier sync made that the client no longer has. Fast when nothing changed (it compares sizes and
/// times). `progress(done, total)` is called as it goes, in bytes copied.
pub fn sync(client: &Client, server: &Path, progress: &dyn Fn(u64, u64)) -> Result<Synced, String> {
    sync_as(client, server, progress, link_vpks())
}

fn sync_as(client: &Client, server: &Path, progress: &dyn Fn(u64, u64), links: bool) -> Result<Synced, String> {
    if let Some(p) = &client.problem {
        return Err(format!("CS2 at {}: {p}", client.dir.display()));
    }
    let cdir = client_dir(client);
    let sdir = plain(&resolved(server));
    if sdir.starts_with(&cdir) || cdir.starts_with(&sdir) {
        return Err("the server folder cannot be inside the CS2 install (or the other way round)".into());
    }
    std::fs::create_dir_all(server).map_err(|e| format!("cannot create {}: {e}", server.display()))?;
    let files = plan(client, &cdir, server, links)?;
    let p = tally(&files);
    let need = p.copy_bytes;
    // a copy that replaces an older one needs room for what it grows by, not for all of it
    if let Ok(free) = fs2::available_space(server) {
        if free < p.grow + (1 << 30) {
            return Err(format!("not enough disk space for the copy of CS2's files: {} GB free, {} GB needed", free >> 30, (p.grow >> 30) + 1));
        }
    }
    let before: Vec<String> = mark(server).and_then(|m| m.get("files").cloned()).and_then(|f| serde_json::from_value(f).ok()).unwrap_or_default();
    let mut s = Synced::default();
    let mut last = 0u64;
    progress(0, need);
    for (rel, meta, have, act) in &files {
        if s.copied_bytes - last > 64 << 20 {
            last = s.copied_bytes;
            progress(last.min(need), need);
        }
        let src = under(&cdir, rel);
        let dst = under(server, rel);
        match act {
            Act::Keep => continue,
            Act::Adopt => {
                // the same file: it takes CS2's time so later syncs see it is current; if that fails it is copied
                let t = meta.modified().ok();
                if t.is_some_and(|t| std::fs::File::options().write(true).open(&dst).and_then(|f| f.set_modified(t)).is_ok()) {
                    s.adopted += 1;
                    continue;
                }
            }
            Act::Link | Act::Copy => {}
        }
        if let Some(parent) = dst.parent() {
            no_link_dirs(server, parent)?;
            std::fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        if *act == Act::Link {
            s.freed_bytes += have.as_ref().filter(|m| m.is_file()).map_or(0, |m| m.len());
            link(&src, &dst)?;
            s.linked += 1;
            s.vpks += 1;
            continue;
        }
        // a link from before (Windows: an older version linked .vpk files) goes; the copy takes its place
        if let Some(m) = have.as_ref().filter(|m| m.file_type().is_symlink()) {
            retry(|| remove(&dst, m)).map_err(|e| format!("could not remove the link {}: {e}", dst.display()))?;
        }
        s.copied_bytes += copy(&src, &dst, meta.modified().ok())?;
        s.copied += 1;
        s.vpks += rel.ends_with(".vpk") as usize;
    }
    progress(need, need);
    let now: std::collections::HashSet<&str> = files.iter().map(|(r, ..)| r.as_str()).collect();
    for rel in before.iter().filter(|r| !now.contains(r.as_str())) {
        let p = under(server, rel);
        if std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_file() || m.file_type().is_symlink()) && std::fs::remove_file(&p).is_ok() {
            s.removed += 1;
        }
    }
    // A separate copy's Steam record would make SteamCMD believe it is installed; this folder follows the client now.
    let _ = std::fs::remove_file(server.join("steamapps/appmanifest_730.acf"));
    let list: Vec<&str> = files.iter().map(|(r, ..)| r.as_str()).filter(|r| !KEEP_SERVERS.contains(r)).collect();
    let m = json!({ "client": cdir, "version": client.version, "build": client.build, "files": list });
    let tmp = server.join(format!("{MARK}.tmp"));
    std::fs::write(&tmp, serde_json::to_vec(&m).unwrap()).and_then(|_| std::fs::rename(&tmp, server.join(MARK))).map_err(|e| e.to_string())?;
    check_as(server, links)?;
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

/// The rule that keeps the client safe: under game/, only .vpk files may be links (where CS2 cannot read through them,
/// none: `links` false). Run at the end of every sync, so before every start on the CS2's files.
fn check_as(server: &Path, links: bool) -> Result<(), String> {
    let mut stack = vec![server.join("game")];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(m) = std::fs::symlink_metadata(e.path()) else { continue };
            let name = e.file_name().to_string_lossy().to_string();
            if m.file_type().is_symlink() {
                if name.ends_with(".vpk") && !links {
                    return Err(format!("{} is a link, and CS2 on Windows cannot read its game files through links. Choose Update from CS2 on the Server page: it copies them.", e.path().display()));
                }
                // a Workshop folder may be linked on purpose (shared downloads); everything else must not be
                if name.ends_with(".vpk") && std::fs::metadata(e.path()).is_err() {
                    let to = std::fs::read_link(e.path()).map(|t| t.display().to_string()).unwrap_or_default();
                    return Err(format!("{} points to {to}, which is not there. Is the drive with CS2 connected? If CS2 moved, choose Update from CS2 on the Server page.", e.path().display()));
                }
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

/// Can `dir` hold links? FAT and exFAT drives cannot. Makes `dir` if it is missing and tries one link inside it, removed
/// again. Where .vpk files are copied (Windows) any folder will do.
pub fn links_work(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    if !link_vpks() {
        return Ok(());
    }
    let probe = dir.join(".cs2m-linktest");
    let at = dir.join(".cs2m-linktest.link");
    let _ = std::fs::remove_file(&at);
    std::fs::write(&probe, b"").map_err(|e| format!("cannot write in {}: {e}", dir.display()))?;
    let r = make_link(&probe, &at);
    let _ = std::fs::remove_file(&at);
    let _ = std::fs::remove_file(&probe);
    r.map_err(|e| format!("{} is on a drive that cannot hold links ({e}; FAT and exFAT drives cannot). Choose a folder on another drive, or Download a separate copy.", dir.display()))
}

/// `p` with links in the part that exists resolved, for comparing folders that may not exist yet.
fn resolved(p: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut q = p;
    loop {
        if let Ok(c) = q.canonicalize() {
            return rest.iter().rev().fold(c, |a, n| a.join(n));
        }
        match (q.file_name(), q.parent()) {
            (Some(n), Some(up)) => { rest.push(n.to_owned()); q = up; }
            _ => return p.to_path_buf(),
        }
    }
}

/// Why the server folder cannot move from `from` to `to`, if it cannot.
pub fn can_move(from: &Path, to: &Path) -> Result<(), String> {
    let (f, t) = (resolved(from), resolved(to));
    if f == t {
        return Err("that is the folder the server is in already".into());
    }
    if t.starts_with(&f) || f.starts_with(&t) {
        return Err("the new folder cannot be inside the old one (or the other way round)".into());
    }
    if let Ok(mut rd) = std::fs::read_dir(to) {
        if rd.next().is_some() {
            return Err(format!("{} is not empty: choose a new or empty folder", to.display()));
        }
    } else if to.exists() {
        return Err(format!("{} is a file", to.display()));
    }
    Ok(())
}

/// Every entry under `dir` (folders first), without following links.
fn tree(dir: &Path) -> Vec<(PathBuf, std::fs::Metadata)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(m) = std::fs::symlink_metadata(e.path()) else { continue };
            if m.is_dir() {
                stack.push(e.path());
            }
            out.push((e.path(), m));
        }
    }
    out
}

/// Moves the server folder. On the same drive that is a rename. Across drives everything is copied (links stay links
/// to the same files, times kept so later syncs see the copies are current), then the old folder is removed; a copy
/// that fails is removed again and the old folder stays. Returns true when it copied. `progress(done, total)` in bytes.
pub fn move_server(from: &Path, to: &Path, progress: &dyn Fn(u64, u64)) -> Result<bool, String> {
    move_tree(from, to, progress, true)
}

fn move_tree(from: &Path, to: &Path, progress: &dyn Fn(u64, u64), rename: bool) -> Result<bool, String> {
    can_move(from, to)?;
    if let Some(up) = to.parent() {
        std::fs::create_dir_all(up).map_err(|e| format!("cannot create {}: {e}", up.display()))?;
    }
    let _ = std::fs::remove_dir(to);
    if rename && std::fs::rename(from, to).is_ok() {
        return Ok(false);
    }
    let all = tree(from);
    let total: u64 = all.iter().filter(|(_, m)| m.is_file()).map(|(_, m)| m.len()).sum();
    if let Some(free) = to.ancestors().find(|a| a.exists()).and_then(|a| fs2::available_space(a).ok()) {
        if free < total + (1 << 30) {
            return Err(format!("not enough space on the new folder's drive: {} GB free, {} GB needed", free >> 30, (total >> 30) + 1));
        }
    }
    let res = (|| -> Result<(), String> {
        std::fs::create_dir_all(to).map_err(|e| format!("cannot create {}: {e}", to.display()))?;
        let mut done = 0u64;
        let mut last = 0u64;
        for (p, m) in &all {
            let rel = p.strip_prefix(from).map_err(|e| e.to_string())?;
            let dst = to.join(rel);
            if let Some(up) = dst.parent() {
                std::fs::create_dir_all(up).map_err(|e| format!("cannot create {}: {e}", up.display()))?;
            }
            if m.file_type().is_symlink() {
                let target = std::fs::read_link(p).map_err(|e| format!("cannot read the link {}: {e}", p.display()))?;
                #[cfg(windows)]
                let made = if !std::fs::metadata(p).is_ok_and(|t| t.is_dir()) { make_link(&target, &dst) } else { std::os::windows::fs::symlink_dir(&target, &dst) };
                #[cfg(not(windows))]
                let made = make_link(&target, &dst);
                made.map_err(|e| format!("could not make a link at {}: {e}", dst.display()))?;
            } else if m.is_dir() {
                std::fs::create_dir_all(&dst).map_err(|e| format!("cannot create {}: {e}", dst.display()))?;
            } else if m.is_file() {
                std::fs::copy(p, &dst).map_err(|e| format!("could not copy {}: {e}", p.display()))?;
                if let (Ok(t), Ok(f)) = (m.modified(), std::fs::File::options().write(true).open(&dst)) {
                    let _ = f.set_modified(t);
                }
                done += m.len();
                if done - last > 64 << 20 {
                    progress(done, total);
                    last = done;
                }
            }
        }
        progress(total, total);
        Ok(())
    })();
    if let Err(e) = res {
        // only what this copy made: `to` was new or empty
        let _ = std::fs::remove_dir_all(to);
        return Err(e);
    }
    if tree(to).len() != all.len() {
        let _ = std::fs::remove_dir_all(to);
        return Err("the copy came out different from the old folder; nothing was moved".into());
    }
    // remove_dir_all never follows links, so CS2's files behind the .vpk links stay
    let _ = std::fs::remove_dir_all(from);
    Ok(true)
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

    // links are made only where CS2 reads through them (not Windows: link_vpks)
    #[cfg(unix)]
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
        let s = sync_as(&c, &server, &|_, _| {}, true).unwrap();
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
        let again = sync_as(&c, &server, &|_, _| {}, true).unwrap();
        assert_eq!((again.linked, again.removed), (0, 0));
        assert_eq!(std::fs::read_to_string(server.join("game/csgo/cfg/server.cfg")).unwrap(), "// cs2m block\n");
        assert_eq!(snapshot(&cdir), before, "the client install must not change");
        // a CS2 update (Steam renames new files in, removes old ones): the server follows
        std::fs::write(cdir.join("game/csgo/pak01_001.vpk"), "NEW").unwrap();
        std::fs::remove_file(cdir.join("game/csgo/maps/de_dust2.vpk")).unwrap();
        std::fs::write(cdir.join("game/csgo/steam.inf"), "PatchVersion=1.42.0.3\n").unwrap();
        let c2 = inspect(&cdir);
        let u = sync_as(&c2, &server, &|_, _| {}, true).unwrap();
        assert_eq!((u.linked, u.removed), (1, 1));
        assert!(!server.join("game/csgo/maps/de_dust2.vpk").exists());
        assert_eq!(std::fs::read_to_string(server.join("game/csgo/steam.inf")).unwrap(), "PatchVersion=1.42.0.3\n");
        check_as(&server, true).unwrap();
        // a link that is not a .vpk is refused
        std::os::unix::fs::symlink(cdir.join("game/csgo/gameinfo.gi"), server.join("game/csgo/x.cfg")).unwrap();
        assert!(check_as(&server, true).is_err());
        std::fs::remove_file(server.join("game/csgo/x.cfg")).unwrap();
        // back to a separate copy: links go, copies stay
        assert_eq!(unlink_all(&server).unwrap(), 3);
        assert!(server.join("game/bin/linuxsteamrt64/cs2").is_file() && !server.join(MARK).exists());
        let _ = std::fs::remove_dir_all(&t);
    }

    #[cfg(unix)]
    #[test]
    fn moves_a_linked_server_and_leaves_the_client_alone() {
        let root = std::env::temp_dir().join(format!("cs2m-move-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cdir = fake_client(&root);
        let c = inspect(&cdir);
        let before = snapshot(&root.join("lib"));
        for (rename, name) in [(false, "copied"), (true, "renamed")] {
            let from = root.join("srv-a");
            let to = root.join("other").join(name);
            sync_as(&c, &from, &|_, _| {}, true).unwrap();
            std::fs::write(from.join("game/csgo/cfg/server.cfg"), "hostname mine").unwrap();
            assert!(can_move(&from, &from.join("x")).is_err(), "not into itself");
            assert_eq!(move_tree(&from, &to, &|_, _| {}, rename).unwrap(), !rename);
            assert!(!from.exists(), "{name}: old folder gone");
            let vpk = to.join("game/csgo/pak01_dir.vpk");
            assert!(std::fs::symlink_metadata(&vpk).unwrap().file_type().is_symlink(), "{name}: still a link");
            assert_eq!(std::fs::read_link(&vpk).unwrap(), cdir.canonicalize().unwrap().join("game/csgo/pak01_dir.vpk"));
            assert_eq!(std::fs::read_to_string(to.join("game/csgo/cfg/server.cfg")).unwrap(), "hostname mine");
            check_as(&to, true).unwrap();
            assert_eq!(sync_as(&c, &to, &|_, _| {}, true).unwrap().copied, 0, "{name}: copies kept their times");
            let busy = root.join("busy");
            std::fs::create_dir_all(&busy).unwrap();
            std::fs::write(busy.join("f"), "").unwrap();
            assert!(can_move(&to, &busy).is_err(), "not into a folder with files");
        }
        assert_eq!(before, snapshot(&root.join("lib")), "client unchanged");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn keeps_a_separate_copy_of_the_same_build() {
        // a SteamCMD copy of the client's build has the same files with other times: they stay, nothing is copied twice
        let root = std::env::temp_dir().join(format!("cs2m-adopt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cdir = fake_client(&root);
        let c = inspect(&cdir);
        let server = root.join("srv");
        let vpks = ["game/csgo/pak01_000.vpk", "game/csgo/pak01_dir.vpk", "game/csgo/maps/de_dust2.vpk"];
        for p in vpks {
            std::fs::create_dir_all(server.join(p).parent().unwrap()).unwrap();
            std::fs::write(server.join(p), std::fs::read(cdir.join(p)).unwrap()).unwrap();
            let old = std::time::SystemTime::now() - Duration::from_secs(86_400);
            std::fs::File::options().write(true).open(server.join(p)).unwrap().set_modified(old).unwrap();
        }
        let acf = |build: &str| format!("\"AppState\"\n{{\n\t\"StateFlags\"\t\t\"4\"\n\t\"buildid\"\t\t\"{build}\"\n}}\n");
        std::fs::create_dir_all(server.join("steamapps")).unwrap();
        // another build: copied, and the space check counts only what the folder grows by
        std::fs::write(server.join("steamapps/appmanifest_730.acf"), acf("1")).unwrap();
        let p = tally(&plan(&c, &client_dir(&c), &server, false).unwrap());
        // the .vpk files already there (4 + 3 + 4 bytes) are replaced, not added; plus the biggest file (steam.inf, 22)
        assert!(p.copies >= 3 && p.grow == p.copy_bytes - 11 + 22, "{p:?}");
        std::fs::write(server.join("steamapps/appmanifest_730.acf"), acf("27459479")).unwrap();
        let p = tally(&plan(&c, &client_dir(&c), &server, false).unwrap());
        assert_eq!(p.kept, 3, "{p:?}");
        let s = sync_as(&c, &server, &|_, _| {}, false).unwrap();
        assert_eq!(s.adopted, 3, "{s:?}");
        assert_eq!(s.vpks, 0, "the content did not change");
        for p in vpks {
            let (a, b) = (std::fs::metadata(server.join(p)).unwrap(), std::fs::metadata(cdir.join(p)).unwrap());
            assert_eq!(a.modified().unwrap(), b.modified().unwrap(), "{p} takes CS2's time");
        }
        assert!(!server.join("steamapps/appmanifest_730.acf").exists());
        assert_eq!(pending(&c, &server, false), 0, "and counts as current from then on");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn copies_everything_where_cs2_cannot_read_links() {
        // the Windows way: CS2's Windows server reads no data through a linked .vpk
        let root = std::env::temp_dir().join(format!("cs2m-copyall-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cdir = fake_client(&root);
        let c = inspect(&cdir);
        let before = snapshot(&root.join("lib"));
        let server = root.join("srv");
        // an older version's links are replaced by copies
        #[cfg(unix)]
        {
            sync_as(&c, &server, &|_, _| {}, true).unwrap();
            assert!(check_as(&server, false).is_err(), "a .vpk link is refused where CS2 cannot read through it");
            assert!(pending(&c, &server, false) > 0 && pending(&c, &server, true) == 0);
        }
        let s = sync_as(&c, &server, &|_, _| {}, false).unwrap();
        assert_eq!(s.linked, 0);
        assert!(s.copied >= 3, "{s:?}");
        for p in ["game/csgo/pak01_000.vpk", "game/csgo/pak01_dir.vpk", "game/csgo/maps/de_dust2.vpk", "game/csgo/gameinfo.gi"] {
            assert!(std::fs::symlink_metadata(server.join(p)).unwrap().is_file(), "{p} must be a copy");
        }
        assert_eq!(std::fs::read_to_string(server.join("game/csgo/pak01_000.vpk")).unwrap(), "PAK0");
        check_as(&server, false).unwrap();
        assert_eq!(pending(&c, &server, false), 0);
        assert_eq!(sync_as(&c, &server, &|_, _| {}, false).unwrap().copied, 0, "nothing changed: nothing copied");
        // a CS2 update: only the changed file is copied
        std::fs::write(cdir.join("game/csgo/pak01_001.vpk"), "NEW").unwrap();
        assert_eq!(pending(&c, &server, false), 3);
        assert_eq!(sync_as(&c, &server, &|_, _| {}, false).unwrap().copied, 1);
        assert_eq!(std::fs::read_to_string(server.join("game/csgo/pak01_001.vpk")).unwrap(), "NEW");
        std::fs::remove_file(cdir.join("game/csgo/pak01_001.vpk")).unwrap();
        assert_eq!(before, snapshot(&root.join("lib")), "client unchanged");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn paths_as_people_see_them() {
        assert_eq!(plain(Path::new(r"\\?\C:\Program Files (x86)\Steam")), PathBuf::from(r"C:\Program Files (x86)\Steam"));
        assert_eq!(plain(Path::new(r"\\?\UNC\nas\games")), PathBuf::from(r"\\nas\games"));
        assert_eq!(plain(Path::new("/home/x")), PathBuf::from("/home/x"));
        assert_eq!(under(Path::new("/srv"), "game/csgo/pak01_000.vpk"), Path::new("/srv").join("game").join("csgo").join("pak01_000.vpk"));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_replaces_whatever_is_there() {
        let root = std::env::temp_dir().join(format!("cs2m-relink-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let (a, b, dst) = (root.join("a.vpk"), root.join("b.vpk"), root.join("x.vpk"));
        std::fs::write(&a, "A").unwrap();
        std::fs::write(&b, "B").unwrap();
        std::fs::write(&dst, "own copy").unwrap();
        link_io(&a, &dst).unwrap();
        assert!(links_to(&dst, &a) && std::fs::read_to_string(&dst).unwrap() == "A", "a file becomes a link");
        link_io(&b, &dst).unwrap();
        assert!(links_to(&dst, &b) && std::fs::read_to_string(&a).unwrap() == "A", "a link becomes another link; the old target is untouched");
        std::fs::create_dir_all(root.join("d.vpk")).unwrap();
        assert!(link_io(&a, &root.join("d.vpk")).is_err(), "never over a folder");
        let _ = std::fs::remove_dir_all(&root);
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
