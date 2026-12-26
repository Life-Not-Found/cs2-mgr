//! Is there a newer release? Asks GitHub for the latest release of the repository named in Cargo.toml (`repository`),
//! at most every six hours and only while a page is open. Nothing is sent but the request itself. With no repository
//! set, or `update_check = false` in config.toml, it never asks.
//!
//! On Windows it can also install it, when the user says so: `install` downloads the release's exe, checks it and puts
//! it in this one's place (a running exe can be renamed), main then closes this manager and `relaunch` starts the new one.
//! Elsewhere the manager comes from Nix or a checkout, which update it themselves.

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
const REPO: &str = env!("CARGO_PKG_REPOSITORY");

#[derive(Default)]
pub struct Updates {
    /// When it was asked, whether that worked, and the release found.
    last: Mutex<Option<(Instant, bool, Option<Release>)>>,
    installing: Mutex<()>,
}

#[derive(Clone, Debug, PartialEq)]
struct Release {
    version: String,
    page: String,
    /// The download for this system and its SHA-256, when the release has one that can be checked.
    file: Option<(String, String)>,
}

/// The release file that replaces this program; None where it is not updated this way. CS2M_UPDATE_ASSET sets it (tests).
fn asset() -> Option<String> {
    std::env::var("CS2M_UPDATE_ASSET").ok().or_else(|| cfg!(windows).then(|| "cs2-mgr.exe".into()))
}

/// "https://github.com/someone/cs2-mgr" -> "someone/cs2-mgr".
fn slug(repo: &str) -> Option<&str> {
    let s = repo.trim_end_matches('/').trim_end_matches(".git").strip_prefix("https://github.com/")?;
    (s.split('/').count() == 2 && s.split('/').all(|p| !p.is_empty())).then_some(s)
}

/// "v1.2.3" -> [1, 2, 3]; None for anything else (a pre-release such as 1.2.3-beta too).
fn version(s: &str) -> Option<[u64; 3]> {
    let mut it = s.trim().trim_start_matches('v').split('.').map(|p| p.parse::<u64>().ok());
    let v = [it.next()??, it.next()??, it.next().unwrap_or(Some(0))?];
    it.next().is_none().then_some(v)
}

fn newer(latest: &str, current: &str) -> bool {
    matches!((version(latest), version(current)), (Some(a), Some(b)) if a > b)
}

/// Page and download only count when they are on the repository itself.
fn parse(v: &Value, repo: &str, asset: Option<&str>) -> Option<Release> {
    let tag = v.get("tag_name")?.as_str()?;
    version(tag)?;
    let own = |v: Option<&Value>, under: &str| v.and_then(Value::as_str).filter(|u| u.starts_with(&format!("{}/{under}", repo.trim_end_matches('/')))).map(str::to_string);
    let file = v.get("assets").and_then(Value::as_array).into_iter().flatten().find(|a| asset.is_some() && a["name"].as_str() == asset).and_then(|a| {
        let sha = a["digest"].as_str()?.strip_prefix("sha256:")?;
        Some((own(a.get("browser_download_url"), "releases/download/")?, sha.to_ascii_lowercase()))
    });
    Some(Release {
        version: tag.trim_start_matches('v').to_string(),
        page: own(v.get("html_url"), "").unwrap_or_else(|| format!("{}/releases", repo.trim_end_matches('/'))),
        file,
    })
}

/// CS2M_UPDATE_REPO and CS2M_RELEASES_URL replace the repository and GitHub's API (tests).
fn ask() -> Result<Option<Release>, String> {
    let repo = std::env::var("CS2M_UPDATE_REPO").unwrap_or_else(|_| REPO.into());
    let Some(s) = slug(&repo) else { return Ok(None) };
    let base = std::env::var("CS2M_RELEASES_URL").unwrap_or_else(|_| "https://api.github.com/repos".into());
    match crate::http::get(&format!("{base}/{s}/releases/latest")).set("User-Agent", "cs2-manager").timeout(Duration::from_secs(10)).call() {
        Ok(r) => serde_json::from_reader::<_, Value>(std::io::Read::take(r.into_reader(), 1024 * 1024)).map(|v| parse(&v, &repo, asset().as_deref())).map_err(|e| e.to_string()),
        Err(ureq::Error::Status(404, _)) => Ok(None), // no release yet
        Err(e) => Err(e.to_string()),
    }
}

/// cs2-mgr.exe -> cs2-mgr.new.exe and cs2-mgr.old.exe, in the same folder.
fn beside(exe: &Path) -> (PathBuf, PathBuf) {
    let stem = exe.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let ext = exe.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (exe.with_file_name(format!("{stem}.new{ext}")), exe.with_file_name(format!("{stem}.old{ext}")))
}

/// What `<program> --version` prints ("cs2-manager 0.3.1" -> "0.3.1"), waiting at most 20 s.
fn version_of(program: &Path) -> Result<String, String> {
    let mut c = std::process::Command::new(program);
    #[cfg(windows)]
    crate::conpty::no_window(&mut c);
    c.arg("--version").stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
    let mut child = c.spawn().map_err(|e| e.to_string())?;
    let until = Instant::now() + Duration::from_secs(20);
    while child.try_wait().map_err(|e| e.to_string())?.is_none() {
        if Instant::now() > until {
            let _ = child.kill();
            let _ = child.wait();
            return Err("no answer".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    text.strip_prefix("cs2-manager ").map(str::to_string).ok_or_else(|| format!("it exited with {}", out.status))
}

/// Removes the program an update replaced (a moment later: it may still be closing).
pub fn clean_up() {
    let Some((_, old)) = std::env::current_exe().ok().map(|e| beside(&e)).filter(|p| p.1.exists()) else { return };
    std::thread::spawn(move || {
        for _ in 0..20 {
            std::thread::sleep(Duration::from_secs(1));
            if std::fs::remove_file(&old).is_ok() {
                return;
            }
        }
    });
}

/// Starts the new program with this one's arguments. A page open in the browser reloads itself, so it is not opened
/// again; the manager's own window closed with this program, and the new one opens it.
pub fn relaunch(exe: &Path) -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).filter_map(|a| match a.as_str() {
            "--browser" => Some("--headless".into()),
            "--open" if !cfg!(feature = "window") => None,
            _ => Some(a),
        }).collect();
    start(exe, &args).map_err(|e| format!("updated, but could not start {}: {e}. Start it yourself", exe.display()))
}

#[cfg(not(windows))]
fn start(exe: &Path, args: &[String]) -> Result<(), String> {
    std::process::Command::new(exe).args(args).spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// Like a double-click, in a window of its own: this one's window closes with this program.
#[cfg(windows)]
fn start(exe: &Path, args: &[String]) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(hwnd: isize, op: *const u16, file: *const u16, params: *const u16, dir: *const u16, show: i32) -> isize;
    }
    let wide = |s: &std::ffi::OsStr| s.encode_wide().chain([0]).collect::<Vec<u16>>();
    let line = args.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" ");
    let (op, file, params) = (wide("open".as_ref()), wide(exe.as_os_str()), wide(line.as_ref()));
    // SAFETY: the strings are zero-terminated and live through the call; the other pointers may be null.
    let r = unsafe { ShellExecuteW(0, op.as_ptr(), file.as_ptr(), params.as_ptr(), std::ptr::null(), 1) };
    if r > 32 { Ok(()) } else { Err(format!("Windows error {r}")) }
}

/// One argument of a Windows command line, the way programs read it back.
#[cfg(any(windows, test))]
pub(crate) fn quote(a: &str) -> String {
    if !a.is_empty() && !a.contains([' ', '\t', '"']) {
        return a.into();
    }
    let (mut out, mut slashes) = (String::from('"'), 0);
    for c in a.chars() {
        if c == '"' {
            out.push_str(&"\\".repeat(slashes + 1));
        }
        slashes = if c == '\\' { slashes + 1 } else { 0 };
        out.push(c);
    }
    out + &"\\".repeat(slashes) + "\""
}

impl Updates {
    /// Blocking (network): run it off the async threads. A failure is quiet and tried again after half an hour.
    pub fn status(&self, enabled: bool) -> Value {
        let mut g = self.last.lock().unwrap();
        let fresh = g.as_ref().is_some_and(|(at, ok, _)| at.elapsed() < Duration::from_secs(if *ok { 6 * 3600 } else { 1800 }));
        if enabled && !fresh {
            let old = g.take().and_then(|l| l.2);
            *g = Some(match ask() {
                Ok(r) => (Instant::now(), true, r),
                Err(_) => (Instant::now(), false, old),
            });
        }
        let found = g.as_ref().and_then(|l| l.2.clone()).filter(|_| enabled);
        let is_newer = found.as_ref().is_some_and(|f| newer(&f.version, CURRENT));
        json!({ "current": CURRENT, "latest": found.as_ref().map(|f| &f.version), "url": found.as_ref().map(|f| &f.page), "newer": is_newer,
            "canInstall": is_newer && found.as_ref().is_some_and(|f| f.file.is_some()) })
    }

    /// Puts the newest release in the place of `exe` (this program). Blocking. Returns the new version; on any error the
    /// old program is still there.
    pub fn install(&self, exe: &Path) -> Result<String, String> {
        let _one = self.installing.try_lock().map_err(|_| "the update is already being installed")?;
        let found = self.last.lock().unwrap().as_ref().and_then(|l| l.2.clone()).filter(|f| newer(&f.version, CURRENT));
        let found = found.ok_or("there is no newer version")?;
        let (url, sha) = found.file.ok_or("this release has no download for this system")?;
        // Tests serve the file themselves.
        let from = std::env::var("CS2M_UPDATE_DOWNLOAD").unwrap_or(url);
        let bytes = crate::addons::get(&from, 256 * 1024 * 1024)?;
        use sha2::Digest;
        let got: String = sha2::Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
        if got != sha {
            return Err("the download is damaged or not the released file (checksum differs). Nothing was changed".into());
        }
        let (new, old) = beside(exe);
        let clean = |e: String| { let _ = std::fs::remove_file(&new); e };
        std::fs::write(&new, &bytes).map_err(|e| clean(format!("cannot write to {}: {e}. Download the new version from the release page instead", new.display())))?;
        #[cfg(unix)]
        std::fs::set_permissions(&new, std::os::unix::fs::PermissionsExt::from_mode(0o755)).map_err(|e| clean(e.to_string()))?;
        // It must run here and be what the release says, before the old one goes.
        let says = version_of(&new).map_err(|e| clean(format!("the new version does not start ({e}). Nothing was changed")))?;
        if says != found.version {
            return Err(clean(format!("the file in release {} is version {says}. Nothing was changed", found.version)));
        }
        let _ = std::fs::remove_file(&old);
        std::fs::rename(exe, &old).map_err(|e| clean(format!("cannot replace {}: {e}", exe.display())))?;
        if let Err(e) = std::fs::rename(&new, exe) {
            let _ = std::fs::rename(&old, exe);
            return Err(clean(format!("cannot replace {}: {e}", exe.display())));
        }
        Ok(found.version)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_and_pages() {
        assert!(newer("v0.10.0", "0.9.3") && newer("1.0", "0.9.9") && !newer("0.3.0", "0.3.0") && !newer("0.2.9", "0.3.0"));
        assert!(!newer("v9.0.0-beta", "0.3.0") && !newer("latest", "0.3.0"));
        assert_eq!(slug("https://github.com/a/b/"), Some("a/b"));
        assert_eq!((slug(""), slug("https://example.com/a/b"), slug("https://github.com/a")), (None, None, None));
        let repo = "https://github.com/a/b";
        let r = |u: &str| parse(&json!({ "tag_name": "v1.2.3", "html_url": u }), repo, None).unwrap().page;
        assert_eq!(r("https://github.com/a/b/releases/tag/v1.2.3"), "https://github.com/a/b/releases/tag/v1.2.3");
        assert_eq!(r("https://evil.example/x"), "https://github.com/a/b/releases", "a page elsewhere is not linked");
        assert!(parse(&json!({ "message": "rate limit" }), repo, None).is_none());
        let f = |url: &str, digest: Value| parse(&json!({ "tag_name": "v1.2.3", "assets": [{ "name": "other.zip" }, { "name": "x.exe", "browser_download_url": url, "digest": digest }] }), repo, Some("x.exe")).unwrap().file;
        let good = "https://github.com/a/b/releases/download/v1.2.3/x.exe";
        assert_eq!(f(good, json!("sha256:AB")), Some((good.into(), "ab".into())));
        assert_eq!((f("https://evil.example/x.exe", json!("sha256:ab")), f(good, Value::Null)), (None, None), "elsewhere, or nothing to check it with");
    }

    #[test]
    fn names_and_arguments() {
        assert_eq!(beside(Path::new("/a/cs2-mgr.exe")), ("/a/cs2-mgr.new.exe".into(), "/a/cs2-mgr.old.exe".into()));
        assert_eq!(beside(Path::new("/a/cs2-manager")).1, PathBuf::from("/a/cs2-manager.old"));
        assert_eq!(["--bind=1", "C:\\My games\\", "a\"b", ""].map(quote), ["--bind=1", "\"C:\\My games\\\\\"", "\"a\\\"b\"", "\"\""]);
    }
}
