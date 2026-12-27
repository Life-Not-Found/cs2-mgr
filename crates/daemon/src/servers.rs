//! CS2 dedicated server: install through SteamCMD, start, stop, console.
//!
//! Runs on Windows and on any Linux distribution. Distro specifics (Arch, NixOS, ...) only change the hints shown
//! to the user and the optional launch wrapper (for example `steam-run`); the logic is the same everywhere.
//! Facts used here come from Valve's CS2 dedicated server and SteamCMD pages:
//! app id 730, `force_install_dir` before `login anonymous`, Windows `game/bin/win64/cs2.exe`,
//! Linux `game/cs2.sh`, and `-dedicated` is required or the game client starts instead.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    fs::File,
    io::Write as _,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use crate::addons::Admin;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    process::Command,
};

/// Where console lines go: the server's stdin, or (with the server host) its command FIFO.
type ConsoleIn = Box<dyn AsyncWrite + Send + Unpin>;

const APP_ID: &str = "730";
const LOG_LINES: usize = 3000;
const STEAMCMD_URL_WINDOWS: &str = "https://steamcdn-a.akamaihd.net/client/installer/steamcmd.zip";
const STEAMCMD_URL_LINUX: &str = "https://steamcdn-a.akamaihd.net/client/installer/steamcmd_linux.tar.gz";
use crate::presets::{game_type_lines, mode_cfg, Changes, Plan, Playlist, PlaylistMap, Wait, GAME_ALIASES};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfig {
    pub install_dir: PathBuf,
    /// Empty: use `steamcmd` from PATH, else a copy the manager downloads itself.
    pub steamcmd: String,
    /// Command prefix for SteamCMD and the server, e.g. `steam-run` on NixOS. Split on spaces.
    pub wrapper: String,
    pub map: String,
    pub port: u16,
    pub max_players: u16,
    pub game_alias: String,
    pub lan: bool,
    pub cheats: bool,
    pub gslt: String,
    /// Address players type to reach the server; used for the connect button.
    pub host: String,
    pub extra_args: String,
    /// Load Metamod, CounterStrikeSharp and the CaptureThrows plugin when they are installed (see addons.rs).
    pub capture: bool,
    /// Let every player record lineups, not only admins.
    pub capture_open: bool,
    /// Steam Web API key, passed as -authkey (some Workshop downloads need it). Optional.
    pub authkey: String,
    /// Before each start, ask Steam whether this server version is still current and update it first if not
    /// (players on the new game version cannot join an old server: "Your client is out of date").
    pub auto_update: bool,
    /// Only the people on the manager's list (admins and players let in) may join; the plugin kicks anyone else.
    pub private: bool,
    /// The preset Start uses ("" = none: start with map, gameAlias, maxPlayers and cheats above, as before presets).
    pub active_preset: String,
    /// Where the game files come from: "download" (a separate copy through SteamCMD) or "cs2" (links to the CS2
    /// installed on this PC, see gamefiles.rs).
    pub game_files: String,
    /// The server's name in CS2 ("" = CS2's own, or a hostname line in server.cfg).
    pub server_name: String,
    /// Players type it to join ("" = none).
    pub password: String,
    /// Player slots the server browser shows; -1 = the real number.
    pub visible_slots: i32,
    /// An empty server sleeps (sv_hibernate_when_empty).
    pub sleep: bool,
}

impl ServerConfig {
    /// The settings that are the whole server's, whatever gamemode runs, as cvars (presets::SERVER_WIDE).
    pub fn server_wide_all(&self) -> [(&'static str, String); 4] {
        [("hostname", self.server_name.clone()), ("sv_password", self.password.clone()), ("sv_visiblemaxplayers", self.visible_slots.to_string()), ("sv_hibernate_when_empty", (self.sleep as u8).to_string())]
    }

    /// Those that are not CS2's own value.
    pub fn server_wide(&self) -> Vec<(&'static str, String)> {
        let own = ["", "", "-1", "1"];
        self.server_wide_all().into_iter().zip(own).filter(|((_, v), own)| v != own).map(|(c, _)| c).collect()
    }

    fn defaults(data_dir: &Path) -> Self {
        ServerConfig {
            install_dir: data_dir.join("servers").join("default"),
            steamcmd: String::new(),
            wrapper: String::new(),
            map: "de_dust2".into(),
            port: 27015,
            max_players: 10,
            game_alias: "competitive".into(),
            lan: true,
            cheats: true,
            gslt: String::new(),
            host: "127.0.0.1".into(),
            extra_args: String::new(),
            capture: true,
            capture_open: false,
            authkey: String::new(),
            auto_update: true,
            private: true,
            active_preset: String::new(),
            game_files: "download".into(),
            server_name: String::new(),
            password: String::new(),
            visible_slots: -1,
            sleep: true,
        }
    }
}

/// Text that stays inside its quotes on a console line.
fn plain_value(s: &str, max: usize) -> bool {
    s.chars().count() <= max && !s.chars().any(|c| c.is_control() || matches!(c, ';' | '"' | '\\'))
}

#[derive(Clone, Serialize)]
pub struct LogLine {
    pub id: u64,
    pub kind: &'static str,
    pub text: String,
}

#[derive(Default, Clone)]
struct Install {
    running: bool,
    percent: Option<f32>,
    phase: String,
    error: Option<String>,
    hint: Option<String>,
    logged: i32,
    last: String,
    /// The job's steps as the user sees them, and the one running now.
    steps: Vec<String>,
    step: usize,
    /// SteamCMD's "(done / total)" bytes while it downloads.
    bytes: Option<(u64, u64)>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Run {
    pid: u32,
    started_at: u64,
    /// The preset the server was started with, if any.
    plan: Option<Plan>,
    /// The map the manager last loaded (start, playlist or "change map").
    map: String,
    rotation: Rotation,
    /// Player slots the server was started with (-maxplayers cannot change without a restart).
    max_players: u16,
    /// Saved changes this server does not have yet: they need a map change or a restart.
    #[serde(default)]
    waiting: Vec<Wait>,
    /// An edit changed the game type: set right before the next map change (plan.game_alias is the one running).
    #[serde(default)]
    next_alias: Option<String>,
    /// CS2 could not load the map ("Switch to loop 'game' failed"): what the manager tells the user, until a map loads.
    #[serde(default, skip)]
    load_failed: Option<String>,
}

impl Run {
    /// Takes a saved edit into the waiting list. A change taken back before it applied stops waiting.
    fn note_changes(&mut self, c: &Changes) {
        self.waiting.retain(|w| !c.done.contains(&w.key));
        for w in &c.waits {
            match self.waiting.iter().position(|x| x.key == w.key) {
                Some(i) if self.waiting[i].was == w.now => { self.waiting.remove(i); }
                Some(i) => { let was = self.waiting[i].was.clone(); self.waiting[i] = Wait { was, ..w.clone() }; }
                None => self.waiting.push(w.clone()),
            }
        }
        if self.next_alias.is_none() {
            self.waiting.retain(|w| w.key != "game_alias");
        }
    }

    fn map_loaded(&mut self) {
        self.waiting.retain(|w| w.restart);
    }
}

/// The running preset's playlist: the order maps are played in and when the next change is due.
#[derive(Clone, Default, Serialize, Deserialize)]
struct Rotation {
    maps: Vec<PlaylistMap>,
    index: usize,
    minutes: u32,
    match_end: bool,
    vote: bool,
    /// Two players draft the maps and the plugin changes them (missing in a run saved by an older version).
    #[serde(default)]
    draft: bool,
    vote_seconds: u32,
    /// The time was up and the plugin was asked for a vote: without a map change by then, the next map comes anyway.
    vote_until: Option<u64>,
    /// Unix time of the next timed change.
    next_at: Option<u64>,
    /// Warnings already given for this change: 1 = a minute before, 2 = ten seconds before.
    warned: u8,
}

impl Rotation {
    fn new(p: &Playlist, current: &str) -> Self {
        let mut maps = p.maps.clone();
        if p.shuffle {
            shuffle(&mut maps);
        }
        // Keep playing the current map's place in the order (after an edit, or a shuffled first map).
        // A current map that is not in the playlist: the next map is the first one.
        let index = maps.iter().position(|m| m.map == current).unwrap_or(if current.is_empty() { 0 } else { maps.len().saturating_sub(1) });
        Rotation { maps, index, minutes: p.minutes, match_end: p.match_end, vote: p.vote, draft: p.drafts(), vote_seconds: p.vote_seconds, vote_until: None, next_at: (p.minutes > 0).then(|| now() + p.minutes as u64 * minute()), warned: 0 }
    }

    /// An edited playlist takes over without starting again: the order of this run (dragged or shuffled) stays, new
    /// maps are played last, removed ones drop out, and the current map's time keeps counting. A new order or shuffle
    /// setting in the edit wins over this run's order.
    fn update(&mut self, old: &Playlist, new: &Playlist, current: &str) {
        let has = |l: &[PlaylistMap], m: &PlaylistMap| l.iter().any(|x| x.map == m.map);
        let names = |l: &[PlaylistMap], in_: &[PlaylistMap]| l.iter().filter(|m| has(in_, m)).map(|m| m.map.clone()).collect::<Vec<_>>();
        let own_order = names(&self.maps, &old.maps) != names(&old.maps, &self.maps);
        let same_order = names(&old.maps, &new.maps) == names(&new.maps, &old.maps);
        let time = (self.next_at, self.warned, self.vote_until, self.minutes);
        if (own_order || new.shuffle) && same_order && old.shuffle == new.shuffle {
            // In the order they come up, the current map first.
            let n = self.maps.len();
            let at = self.maps.iter().position(|m| m.map == current);
            let first = at.unwrap_or((self.index + 1) % n.max(1));
            let mut maps: Vec<PlaylistMap> = (0..n).map(|k| &self.maps[(first + k) % n]).filter_map(|m| new.maps.iter().find(|x| x.map == m.map).cloned()).collect();
            let mut more: Vec<PlaylistMap> = new.maps.iter().filter(|m| !has(&maps, m)).cloned().collect();
            if new.shuffle {
                shuffle(&mut more);
            }
            maps.extend(more);
            *self = Rotation::new(&Playlist { maps, shuffle: false, ..new.clone() }, current);
        } else {
            // A current map the edit removed: go on with the first map after it that is still there.
            let n = self.maps.len();
            let follow = (1..=n).map(|k| self.maps[(self.index + k) % n].map.clone()).find(|m| new.maps.iter().any(|x| x.map == *m));
            *self = Rotation::new(new, current);
            if !self.maps.iter().any(|m| m.map == current) {
                if let Some(i) = follow.and_then(|f| self.maps.iter().position(|m| m.map == f)) {
                    self.index = (i + self.maps.len() - 1) % self.maps.len();
                }
            }
        }
        if time.3 == self.minutes {
            (self.next_at, self.warned, self.vote_until) = (time.0, time.1, time.2);
        }
    }

    /// Changes whenever the UI's queue card has something new to show.
    fn stamp(&self) -> String {
        format!("{}|{}|{}{}|{:?}", self.maps.iter().map(|m| format!("{}{}", m.map, m.game_alias.as_deref().unwrap_or(""))).collect::<Vec<_>>().join(","), self.index, self.votes(), self.draft, self.next_at)
    }

    fn votes(&self) -> bool {
        self.match_end && self.vote && !self.draft && self.maps.len() > 1
    }

    fn next(&self) -> Option<&PlaylistMap> {
        (!self.maps.is_empty()).then(|| &self.maps[(self.index + 1) % self.maps.len()])
    }
}

/// Fisher-Yates with a seed from the clock: good enough to vary a map order.
fn shuffle<T>(v: &mut [T]) {
    let mut x = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1) | 1;
    for i in (1..v.len()).rev() {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        v.swap(i, (x % (i as u64 + 1)) as usize);
    }
}

/// Seconds in a playlist "minute". CS2M_MINUTE_SECS shortens it for tests.
fn minute() -> u64 {
    std::env::var("CS2M_MINUTE_SECS").ok().and_then(|v| v.parse().ok()).filter(|v| *v > 0).unwrap_or(60)
}

/// The console command that loads a map: Workshop IDs need host_workshop_map.
pub fn changelevel(map: &str) -> String {
    if crate::presets::is_workshop(map) { format!("host_workshop_map {map}") } else { format!("changelevel {map}") }
}

/// Workshop titles are other people's text: keep only what cannot end a console command or start another.
fn say_safe(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric() || " -_.()[]!#&+,:".contains(*c)).take(60).collect()
}

fn map_label(m: &PlaylistMap) -> String {
    if m.title.is_empty() { m.map.clone() } else { m.title.clone() }
}

#[derive(Clone)]
struct Exit {
    code: Option<i32>,
    at: u64,
    hint: Option<String>,
}

struct Inner {
    cfg: ServerConfig,
    /// This run's RCON password (Windows), kept out of the log like the token.
    rcon_pw: String,
    /// The server Stop was pressed for: its exit is no crash, so no "stopped right after starting" hint.
    stopping: Option<u32>,
    log: VecDeque<LogLine>,
    next_id: u64,
    install: Install,
    run: Option<Run>,
    last_exit: Option<Exit>,
    log_file: Option<File>,
    log_path: Option<PathBuf>,
    /// Who is on the server, as the plugin last reported it (cleared when the server stops).
    players: Value,
    admins: Vec<Admin>,
    /// "Go to lineup" from the UI: the plugin puts the next admin who spawns (or who is already in) on this lineup.
    goto: Option<Goto>,
    /// A server this manager did not start (left over from an earlier run that was killed) still running from the
    /// install folder: its process ids. It is stopped when its last player leaves.
    leftover: Vec<i32>,
    /// `cvarlist` output being collected for the console's suggestions (kept out of the log), and whether it is complete.
    capture: Option<(Vec<String>, bool)>,
    /// When this manager picked up a running server (0 = it did not).
    picked_up: u64,
}

struct Goto {
    map: String,
    item: Value,
    until: u64,
}

/// How long a "Go to lineup" waits for the player to arrive.
const GOTO_SECS: u64 = 600;

pub struct ServerHub {
    data_dir: PathBuf,
    exec_editable: bool,
    /// Where the CaptureThrows plugin, running next to the game server, reaches this manager.
    manager_url: String,
    token: Option<String>,
    inner: Mutex<Inner>,
    stdin: tokio::sync::Mutex<Option<ConsoleIn>>,
    /// Windows: console commands go over RCON (rcon.rs) once it answers; replies come back through `rcon_out`.
    rcon: tokio::sync::Mutex<Option<crate::rcon::Rcon>>,
    rcon_out: Mutex<Option<tokio::sync::mpsc::UnboundedSender<String>>>,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub fn server_exe(dir: &Path) -> PathBuf {
    if cfg!(windows) { dir.join("game").join("bin").join("win64").join("cs2.exe") } else { dir.join("game").join("cs2.sh") }
}

fn work_dir(dir: &Path) -> PathBuf {
    if cfg!(windows) { dir.join("game").join("bin").join("win64") } else { dir.join("game") }
}

fn distro() -> String {
    if let Ok(d) = std::env::var("CS2M_DISTRO") {
        return d;
    }
    if !cfg!(target_os = "linux") {
        return String::new();
    }
    std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|t| t.lines().find_map(|l| l.strip_prefix("ID=").map(|v| v.trim_matches('"').to_string())))
        .unwrap_or_default()
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    let exts: &[&str] = if cfg!(windows) { &[".exe", ".cmd", ".bat", ""] } else { &[""] };
    std::env::split_paths(&std::env::var_os("PATH")?).find_map(|d| {
        exts.iter().map(|e| d.join(format!("{name}{e}"))).find(|p| p.is_file())
    })
}

// The setup's steps, as the Server page lists them.
const CHECK_STEP: &str = "Check your CS2";
/// Linking on Linux; on Windows the .vpk files are copied too (gamefiles::link_vpks).
fn link_step() -> &'static str {
    if crate::gamefiles::link_vpks() { "Link the game files" } else { "Copy the game files" }
}
const STEAMCMD_STEP: &str = "Get SteamCMD";
const DOWNLOAD_STEP: &str = "Download the server";
const MOVE_STEP: &str = "Move the server files";
const PLUGIN_STEP: &str = "Add the in-game plugin";

pub fn free_gb(path: &Path) -> Option<u64> {
    let mut p = path;
    loop {
        if p.exists() {
            return fs2::available_space(p).ok().map(|b| b / (1024 * 1024 * 1024));
        }
        p = p.parent()?;
    }
}

/// True when something already holds this UDP port. Binding it ourselves fails with AddrInUse exactly when a server
/// is listening there (no SO_REUSEADDR), on both Windows and Linux.
#[cfg(not(windows))]
fn udp_port_taken(port: u16) -> bool {
    matches!(std::net::UdpSocket::bind(("0.0.0.0", port)), Err(e) if e.kind() == std::io::ErrorKind::AddrInUse)
}

/// Windows: from its socket table. A bind test cannot tell there (CS2 allows address reuse, so a second bind of its port
/// succeeds, even an exclusive one) and the probe's socket could take the server's packets.
#[cfg(windows)]
fn udp_port_taken(port: u16) -> bool {
    crate::winnet::udp_bound(port)
}

fn listen_timeout() -> u64 {
    std::env::var("CS2M_LISTEN_TIMEOUT_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(90)
}

/// SteamCMD and the server colour their output ("[0m" in the log), and a Windows pseudo console adds cursor moves and
/// the window title (ESC ] 0;title BEL). Remove the escape codes.
fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\u{1b}' {
            match it.next() {
                Some('[') => {
                    let mut arg = String::new();
                    for n in it.by_ref() {
                        if ('@'..='~').contains(&n) {
                            // A console moves the cursor right over a run of blanks instead of printing them.
                            if n == 'C' || n == 'X' {
                                out.push_str(&" ".repeat(arg.parse::<usize>().unwrap_or(1).clamp(1, 1000)));
                            }
                            break;
                        }
                        arg.push(n);
                    }
                }
                Some(']') => {
                    while let Some(n) = it.next() {
                        if n == '\u{7}' || (n == '\u{1b}' && it.next_if_eq(&'\\').is_some()) { break; }
                    }
                }
                _ => {}
            }
        } else if c == '\u{7}' {
        } else {
            out.push(c);
        }
    }
    out
}

fn need_gb() -> u64 {
    std::env::var("CS2M_NEED_GB").ok().and_then(|v| v.parse().ok()).unwrap_or(75)
}

/// The wrapper actually used. An explicit setting always wins. On NixOS, programs that are not Nix-built (the CS2 server,
/// a SteamCMD the manager downloaded) cannot run directly: no /bin/bash, no standard loader. steam-run provides both,
/// so it is used automatically when it is on PATH. Nix-built programs (nixpkgs steamcmd) already work and are left alone.
fn effective_wrapper(configured: &str, program: &Path) -> String {
    if !configured.trim().is_empty() {
        return configured.to_string();
    }
    if distro() == "nixos" && !program.starts_with("/nix/store") && find_in_path("steam-run").is_some() {
        return "steam-run".into();
    }
    String::new()
}

/// `wrapper` is split on spaces: first word is the program, the rest are its leading arguments.
fn wrap(wrapper: &str, program: &Path, args: &[String]) -> Command {
    let mut parts = wrapper.split_whitespace();
    let mut cmd = match parts.next() {
        Some(w) => {
            let mut c = Command::new(w);
            c.args(parts).arg(program);
            c
        }
        None => Command::new(program),
    };
    cmd.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(unix)]
    cmd.process_group(0); // own process group, so the whole tree can be stopped
    cmd
}

/// A pseudo-terminal pair (master, slave) with a wide window, or None if the system has none.
#[cfg(unix)]
pub(crate) fn open_pty() -> Option<(File, File)> {
    use std::os::fd::FromRawFd;
    let (mut m, mut s) = (0, 0);
    let mut ws = libc::winsize { ws_row: 50, ws_col: 250, ws_xpixel: 0, ws_ypixel: 0 };
    // SAFETY: openpty writes two new file descriptors on success; we take ownership of both.
    unsafe {
        if libc::openpty(&mut m, &mut s, std::ptr::null_mut(), std::ptr::null_mut(), &mut ws) != 0 {
            return None;
        }
        Some((File::from_raw_fd(m), File::from_raw_fd(s)))
    }
}

fn kill_tree(pid: u32, signal_term: bool) {
    #[cfg(unix)]
    unsafe {
        libc::kill(-(pid as i32), if signal_term { libc::SIGTERM } else { libc::SIGKILL });
    }
    #[cfg(windows)]
    {
        let _ = signal_term;
        let mut c = std::process::Command::new("taskkill");
        crate::conpty::no_window(&mut c);
        let _ = c.args(["/PID", &pid.to_string(), "/T", "/F"]).output();
    }
}

/// `cvarlist` rows ("name   : value or cmd : flags : help") as [name, help, value] (value "cmd" for commands).
fn parse_cvarlist(lines: &[String]) -> Vec<Value> {
    let mut out: Vec<Value> = lines.iter().filter_map(|l| {
        let mut parts = l.splitn(4, " : ");
        let name = parts.next()?.trim();
        let value = parts.next()?.trim();
        let _flags = parts.next()?;
        let help = parts.next().unwrap_or("").trim();
        (!name.is_empty() && name.len() <= 80 && name.chars().all(|c| c.is_ascii_alphanumeric() || "_.+-".contains(c))).then(|| json!([name, help, value]))
    }).collect();
    out.sort_by(|a, b| a[0].as_str().cmp(&b[0].as_str()));
    out.dedup_by(|a, b| a[0] == b[0]);
    out
}

#[cfg(unix)]
fn read_json(p: &Path) -> Option<Value> {
    std::fs::read(p).ok().and_then(|b| serde_json::from_slice(&b).ok())
}

/// Follows the host's out.log into `out` until the server has exited (exit.json) and everything is read. Picking a
/// server up starts with its last few kilobytes.
#[cfg(unix)]
async fn tail_out(log: PathBuf, exit: PathBuf, mut out: tokio::io::DuplexStream, resumed: bool) {
    use tokio::io::AsyncSeekExt;
    let mut f = loop {
        match tokio::fs::File::open(&log).await {
            Ok(f) => break f,
            Err(_) if !exit.exists() => tokio::time::sleep(Duration::from_millis(100)).await,
            Err(_) => return,
        }
    };
    if resumed {
        let len = f.metadata().await.map_or(0, |m| m.len());
        let _ = f.seek(std::io::SeekFrom::Start(len.saturating_sub(16 * 1024))).await;
        let mut skip = [0u8; 1];
        while len > 16 * 1024 && f.read(&mut skip).await.is_ok_and(|n| n == 1) && skip[0] != b'\n' {}
    }
    let mut buf = vec![0u8; 16 * 1024];
    let mut done = false;
    loop {
        match f.read(&mut buf).await {
            Ok(0) | Err(_) => {
                if done {
                    return;
                }
                done = exit.exists();   // one more read after the server is gone, for the last lines
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            Ok(n) => {
                if out.write_all(&buf[..n]).await.is_err() {
                    return;
                }
            }
        }
    }
}

/// Prints to the manager's terminal, ignoring a closed one (after a SIGHUP println! would panic).
pub fn say_out(msg: &str) {
    use std::io::Write;
    let _ = writeln!(std::io::stdout(), "{msg}");
}

/// Human players on the server at 127.0.0.1:port by Steam's server query (A2S_INFO: players minus bots); None when it
/// does not answer within 1 s.
pub fn a2s_humans(port: u16) -> Option<usize> {
    let s = std::net::UdpSocket::bind("127.0.0.1:0").ok()?;
    s.set_read_timeout(Some(Duration::from_secs(1))).ok()?;
    let mut q = b"\xff\xff\xff\xffTSource Engine Query\x00".to_vec();
    let mut buf = [0u8; 1400];
    s.send_to(&q, ("127.0.0.1", port)).ok()?;
    let mut n = s.recv(&mut buf).ok()?;
    if n >= 9 && buf[4] == 0x41 {
        // challenge: ask again with it
        q.extend_from_slice(&buf[5..9]);
        s.send_to(&q, ("127.0.0.1", port)).ok()?;
        n = s.recv(&mut buf).ok()?;
    }
    a2s_info_humans(&buf[..n])
}

/// The players-minus-bots count of an A2S_INFO reply (header, protocol, name, map, folder, game, app id, players,
/// max players, bots).
fn a2s_info_humans(d: &[u8]) -> Option<usize> {
    if d.len() < 6 || d[4] != 0x49 {
        return None;
    }
    let mut p = 6;
    for _ in 0..4 {
        p += d.get(p..)?.iter().position(|&b| b == 0)? + 1;
    }
    p += 2;
    Some((*d.get(p)? as usize).saturating_sub(*d.get(p + 2)? as usize))
}

/// Processes running a dedicated server from this install folder (any argument under it plus -dedicated). Linux only.
fn stray_servers(install_dir: &Path) -> Vec<i32> {
    #[cfg(target_os = "linux")]
    {
        let dir = install_dir.to_string_lossy().to_string();
        let me = std::process::id() as i32;
        std::fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|e| {
            let pid: i32 = e.file_name().to_str()?.parse().ok()?;
            let raw = std::fs::read(e.path().join("cmdline")).ok()?;
            let args: Vec<String> = raw.split(|&b| b == 0).map(|a| String::from_utf8_lossy(a).to_string()).collect();
            (pid != me && args.iter().any(|a| a == "-dedicated") && args.iter().any(|a| a.starts_with(&dir))).then_some(pid)
        }).collect()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = install_dir;
        Vec::new()
    }
}

fn end_pids(pids: &[i32], term: bool) {
    #[cfg(unix)]
    for &p in pids {
        // SAFETY: getpgid and kill only read a process group and send a signal. The server's whole group goes (the
        // manager started it in its own), never the manager's.
        unsafe {
            let sig = if term { libc::SIGTERM } else { libc::SIGKILL };
            let g = libc::getpgid(p);
            if g > 1 && g != libc::getpgid(0) { libc::kill(-g, sig); }
            libc::kill(p, sig);
        }
    }
    #[cfg(not(unix))]
    let _ = (pids, term);
}

/// CS2's `differences` table (name, value, default, flags, help; the columns are as wide as the line of underscores
/// under the header) -> name and default of every cvar that is not at its default.
fn parse_differences(lines: &[String]) -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    let Some(u) = lines.iter().position(|l| l.contains("____") && l.trim_end().chars().all(|c| c == '_' || c == ' ')) else {
        return out;
    };
    let rule = lines[u].trim_end();
    let mut cols: Vec<(usize, usize)> = Vec::new();
    let mut start = None;
    for (i, c) in rule.char_indices().chain([(rule.len(), ' ')]) {
        match (c == '_', start) {
            (true, None) => start = Some(i),
            (false, Some(a)) => {
                cols.push((a, i));
                start = None;
            }
            _ => {}
        }
    }
    if cols.len() < 3 {
        return out;
    }
    for row in &lines[u + 1..] {
        let row = row.trim_end_matches(['\r', '\n']);
        let name = row.get(cols[0].0..cols[0].1.min(row.len())).unwrap_or("").trim();
        if !crate::presets::valid_cvar_name(name) || !row.is_char_boundary(cols[2].0.min(row.len())) {
            break;
        }
        let default = row.get(cols[2].0.min(row.len())..cols[2].1.min(row.len())).unwrap_or("").trim();
        out.insert(name.to_string(), default.to_string());
    }
    out
}

/// Whether a player who went through a map change is still loading: their last signon line ("Client 0 'name' signon
/// state X -> Y") is not FULL (in game) or NONE (gone).
fn clients_loading(lines: &[&str]) -> bool {
    let mut last: Vec<(&str, &str)> = Vec::new();
    for t in lines {
        let Some(i) = t.find(" signon state ") else { continue };
        let Some(to) = t[i..].split("-> ").nth(1) else { continue };
        let who = t[..i].splitn(3, ' ').nth(2).unwrap_or("");
        match last.iter_mut().find(|(w, _)| *w == who) {
            Some(e) => e.1 = to.trim(),
            None => last.push((who, to.trim())),
        }
    }
    last.iter().any(|(_, s)| *s != "SIGNONSTATE_FULL" && *s != "SIGNONSTATE_NONE")
}

/// The CaptureThrows plugin's settings and their defaults: `differences` does not list a plugin's cvars, so a
/// preset switch resets these from here.
const PLUGIN_CVARS: &[(&str, &str)] = &[
    ("cs2m_best_of", "3"),
    ("cs2m_bot_killable", "0"),
    ("cs2m_bot_respawn", "1"),
    ("cs2m_bot_skill", "0"),
    ("cs2m_cmd_bots", "1"),
    ("cs2m_cmd_clear", "1"),
    ("cs2m_cmd_god", "1"),
    ("cs2m_cmd_lineups", "1"),
    ("cs2m_cmd_maps", "1"),
    ("cs2m_cmd_noclip", "1"),
    ("cs2m_cmd_record", "1"),
    ("cs2m_cmd_rethrow", "1"),
    ("cs2m_cmd_trainer", "1"),
    ("cs2m_draft", "0"),
    ("cs2m_endless_round", "0"),
    ("cs2m_fill_teams", "0"),
    ("cs2m_godmode", "0"),
    ("cs2m_instant_defuse", "0"),
    ("cs2m_no_warmup", "0"),
    ("cs2m_normal_movement", "0"),
    ("cs2m_ph", "0"),
    ("cs2m_ph_clones", "4"),
    ("cs2m_ph_forcereroll", "1"),
    ("cs2m_ph_forcetaunt", "1"),
    ("cs2m_ph_hidetime", "60"),
    ("cs2m_ph_knife", "1"),
    ("cs2m_ph_missdamage", "2"),
    ("cs2m_ph_radar", "0"),
    ("cs2m_ph_randomseekers", "1"),
    ("cs2m_ph_rerolls", "3"),
    ("cs2m_ph_roundtime", "6"),
    ("cs2m_ph_tagrenade", "1"),
    ("cs2m_random_maps", "0"),
    ("cs2m_spawn_health", "100"),
    ("cs2m_team_size", "1"),
    ("cs2m_tournament", "0"),
    ("cs2m_train_flash_blind", "1.5"),
    ("cs2m_train_hits", "5"),
    ("cs2m_train_miss_resets", "1"),
    ("cs2m_train_mode", "easy"),
    ("cs2m_train_mode_boosts", "easy"),
    ("cs2m_train_mode_jumps", "easy"),
    ("cs2m_train_mode_wallbangs", "easy"),
    ("cs2m_train_radius", "80"),
    ("cs2m_train_trail", "1"),
    ("cs2m_vote_seconds", "25"),
    ("cs2m_wait_minutes", "3"),
];

/// The server's version from game/csgo/steam.inf: ("1.42.0.1", 14201), the number Steam's UpToDateCheck takes
/// (checked 2026-12-17: 14201 got "Server version required: 1.42.0.2"; ServerVersion=2000952 always said up to date).
fn patch_version(install_dir: &Path) -> Option<(String, u64)> {
    let text = std::fs::read_to_string(install_dir.join("game/csgo/steam.inf")).ok()?;
    let label = text.lines().find_map(|l| l.trim().strip_prefix("PatchVersion="))?.trim().to_string();
    let digits: String = label.chars().filter(|c| c.is_ascii_digit()).collect();
    Some((label.clone(), digits.parse().ok()?))
}

/// Asks Steam whether a server of this version can still be joined: Some(version wanted) when it cannot.
/// CS2M_UPTODATE_URL replaces Steam's URL (tests).
fn update_required(version: u64) -> Result<Option<String>, String> {
    let base = std::env::var("CS2M_UPTODATE_URL").unwrap_or_else(|_| "https://api.steampowered.com/ISteamApps/UpToDateCheck/v1/".into());
    let url = format!("{base}?appid=730&version={version}");
    let resp = crate::http::get(&url).timeout(Duration::from_secs(10)).call().map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_reader(std::io::Read::take(resp.into_reader(), 64 * 1024)).map_err(|e| e.to_string())?;
    let r = v.get("response").ok_or("unexpected answer from Steam")?;
    if r.get("up_to_date").and_then(Value::as_bool) != Some(false) {
        return Ok(None);
    }
    // "Server version required: 1.42.0.2"
    let want = r.get("message").and_then(Value::as_str).and_then(|m| m.rsplit(": ").next()).map(str::to_string)
        .or_else(|| r.get("required_version").and_then(Value::as_u64).map(|n| n.to_string()));
    Ok(Some(want.unwrap_or_else(|| "a newer version".into())))
}

/// Files with the server token or the server's raw output: not for the PC's other users. (Windows keeps the user's
/// folder private already.)
fn only_me(p: &Path, mode: u32) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode))
    }
    #[cfg(not(unix))]
    {
        let _ = (p, mode);
        Ok(())
    }
}

/// The running server's waiting changes for the UI.
fn waiting_json(r: &Run) -> Value {
    json!(r.waiting.iter().map(|w| json!({ "label": w.label, "restart": w.restart })).collect::<Vec<_>>())
}

/// Why CS2 could not load a map, from the server lines before "Switch to loop 'game' failed" (newest first).
fn load_failure<'a>(newest_first: impl Iterator<Item = &'a str>, game_files: &str) -> String {
    let mut map = None;
    let mut missing = None;
    for l in newest_first {
        if missing.is_none() {
            if let Some(r) = l.split_once("RESOURCE_TYPE_WORLD resource '").and_then(|x| x.1.split_once('\'')) {
                missing = Some(r.0.to_string());
            }
        }
        if let Some(m) = l.trim().strip_prefix("Loading map \"").and_then(|x| x.split_once('"')) {
            map = Some(m.0.to_string());
            break;
        }
    }
    let Some(map) = map else {
        return "CS2 could not load the map, so the server sits with no map and nobody can join. The lines above say why.".into();
    };
    let what = match &missing {
        Some(f) => format!("CS2 could not load {map}: it could not read {f}, so the server sits with no map and nobody can join."),
        None => format!("CS2 could not load {map}, so the server sits with no map and nobody can join. The lines above say why."),
    };
    if missing.is_some() && game_files == "cs2" && crate::presets::valid_map(&map) && !map.bytes().all(|b| b.is_ascii_digit()) {
        format!("{what} Its data is in game/csgo/maps/{map}.vpk, which the server reads from your CS2. Choose Update from CS2 on the Server page; if it still fails, Copy log and send it.")
    } else {
        what
    }
}

/// The map in the server's "Host activate: Changelevel (de_dust2)".
fn map_changed_to(line: &str) -> Option<&str> {
    let m = line.split_once("Host activate: Changelevel (")?.1.split(')').next()?.trim();
    crate::presets::valid_map(m).then_some(m)
}

impl Inner {
    /// The server changed map by itself (the trainer, /map, the console): show that one, and count its time from now.
    /// Workshop maps are known by their ID here and by a file name there, so only maps we can tell apart count.
    fn follow_map(&mut self, m: &str) {
        // Any map load runs the new cfg; a new game type still waits for a map change by the manager.
        if now() >= self.picked_up + 10 {
            if let Some(r) = self.run.as_mut().filter(|r| r.next_alias.is_none()) {
                r.map_loaded();
            }
        }
        let Some(run) = self.run.as_mut().filter(|r| r.map != m) else { return };
        let workshop = run.map.bytes().all(|b| b.is_ascii_digit());
        // Picking a server up reads old log lines again: a change from before the Workshop map says nothing.
        if workshop && now() < self.picked_up + 10 {
            return;
        }
        let at = run.rotation.maps.iter().position(|x| x.map == m);
        if at.is_none() && !crate::workshop::stock_maps(&self.cfg.install_dir).iter().any(|x| x == m) {
            return;
        }
        run.map = m.to_string();
        let ro = &mut run.rotation;
        if let Some(i) = at {
            ro.index = i;
        }
        ro.next_at = (ro.minutes > 0).then(|| now() + ro.minutes as u64 * minute());
        ro.warned = 0;
        ro.vote_until = None;
    }
}

fn valid_text(s: &str, max: usize, extra: &str) -> bool {
    s.len() <= max && s.chars().all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
}

impl ServerHub {
    pub fn new(data_dir: PathBuf, exec_editable: bool, manager_url: String, token: Option<String>) -> Arc<Self> {
        let defaults = ServerConfig::defaults(&data_dir);
        let mut merged = serde_json::to_value(&defaults).unwrap();
        if let Some(saved) = std::fs::read(data_dir.join("server.json")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) {
            if let (Some(m), Some(s)) = (merged.as_object_mut(), saved.as_object()) {
                for (k, v) in s {
                    m.insert(k.clone(), v.clone());
                }
            }
        }
        let cfg = serde_json::from_value(merged).unwrap_or(defaults);
        let admins: Vec<Admin> = std::fs::read(data_dir.join("admins.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Arc::new(ServerHub {
            data_dir,
            exec_editable,
            manager_url,
            token,
            inner: Mutex::new(Inner { cfg, rcon_pw: String::new(), stopping: None, log: VecDeque::new(), next_id: 1, install: Install::default(), run: None, last_exit: None, log_file: None, log_path: None, players: json!(null), admins, goto: None, leftover: Vec::new(), capture: None, picked_up: 0 }),
            stdin: tokio::sync::Mutex::new(None),
            rcon: tokio::sync::Mutex::new(None),
            rcon_out: Mutex::new(None),
        })
    }

    fn push(&self, kind: &'static str, text: impl Into<String>) {
        let mut g = self.inner.lock().unwrap();
        let id = g.next_id;
        g.next_id += 1;
        let mut text: String = text.into();
        // CS2 prints its whole command line, the server token included. It has no place in a log people send around.
        for secret in [&g.cfg.gslt, &g.cfg.authkey, &g.rcon_pw] {
            if secret.len() >= 8 && text.contains(secret.as_str()) {
                text = text.replace(secret.as_str(), "<token>");
            }
        }
        if kind == "server" {
            if let Some((buf, done)) = g.capture.as_mut().filter(|c| !c.1) {
                // The end line ("3914 total convars/concommands"), not the cvarlist entry whose help says
                // "Show the list of convars/concommands.".
                *done = text.trim().split_once(' ').is_some_and(|(n, rest)| n.parse::<u32>().is_ok() && rest.contains("convars/concommands"));
                buf.push(text);
                return;
            }
        }
        if kind != "install" {
            if let Some(f) = g.log_file.as_mut() {
                let _ = writeln!(f, "{text}");
            }
        }
        if kind == "server" {
            if let Some(m) = map_changed_to(&text) {
                g.follow_map(m);
            }
            if text.contains("Host activate: Changelevel (") {
                if let Some(r) = g.run.as_mut() {
                    r.load_failed = None;
                }
            }
            if text.trim() == "Switch to loop 'game' failed" {
                let why = load_failure(g.log.iter().rev().take(300).filter(|l| l.kind == "server").map(|l| l.text.as_str()), &g.cfg.game_files);
                if let Some(r) = g.run.as_mut() {
                    r.load_failed = Some(why.clone());
                }
                if let Some(f) = g.log_file.as_mut() {
                    let _ = writeln!(f, "{text}");
                    let _ = writeln!(f, "{why}");
                }
                g.log.push_back(LogLine { id, kind, text });
                let mid = g.next_id;
                g.next_id += 1;
                g.log.push_back(LogLine { id: mid, kind: "manager", text: why });
                while g.log.len() > LOG_LINES {
                    g.log.pop_front();
                }
                return;
            }
            // It sleeps the moment the last player leaves, before the plugin can report that they left.
            if text.trim() == "Server is hibernating" && g.players["list"].is_array() {
                g.players["list"] = json!([]);
            }
        }
        g.log.push_back(LogLine { id, kind, text });
        while g.log.len() > LOG_LINES {
            g.log.pop_front();
        }
    }

    /// Every console command and setting of this CS2 build (for the console's suggestions): the server's `cvarlist`,
    /// asked once per build and cached in <data>/commands.json. A stopped server answers from the cache, or with none.
    pub async fn command_list(&self) -> Value {
        let ver = patch_version(&self.cfg().install_dir).map_or(0, |v| v.1);
        let path = self.data_dir.join("commands.json");
        let cached: Option<Value> = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok());
        let usable = |c: &Value| c["list"].as_array().is_some_and(|a| !a.is_empty());
        if let Some(c) = cached.as_ref().filter(|c| c["version"] == ver && usable(c)) {
            return c.clone();
        }
        let none = || cached.clone().filter(usable).unwrap_or_else(|| json!({ "version": 0, "list": [] }));
        if !self.is_running() {
            return none();
        }
        {
            let mut g = self.inner.lock().unwrap();
            if g.capture.is_some() {
                return none();
            }
            g.capture = Some((Vec::new(), false));
        }
        let _ = self.write_stdin("cvarlist").await;
        for _ in 0..100 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            if self.inner.lock().unwrap().capture.as_ref().is_some_and(|c| c.1) {
                break;
            }
        }
        let Some((lines, true)) = self.inner.lock().unwrap().capture.take() else {
            return none();
        };
        let list = parse_cvarlist(&lines);
        let out = json!({ "version": ver, "list": list });
        if !list.is_empty() {
            let _ = std::fs::write(&path, out.to_string());
        }
        out
    }

    /// A line from the manager in the server log.
    pub fn log_note(&self, text: impl Into<String>) {
        self.push("manager", text);
    }

    fn tail(&self, kind: &str, n: usize) -> Vec<String> {
        let g = self.inner.lock().unwrap();
        let mut v: Vec<String> = g.log.iter().rev().filter(|l| l.kind == kind).take(n).map(|l| l.text.clone()).collect();
        v.reverse();
        v
    }

    pub fn log_since(&self, since: u64) -> Value {
        let g = self.inner.lock().unwrap();
        let lines: Vec<&LogLine> = g.log.iter().filter(|l| l.id > since).collect();
        json!({ "lines": lines, "last": g.next_id - 1 })
    }

    pub fn cfg(&self) -> ServerConfig {
        self.inner.lock().unwrap().cfg.clone()
    }

    pub fn installed(&self) -> bool {
        server_exe(&self.cfg().install_dir).is_file()
    }

    pub fn status(&self) -> Value {
        let g = self.inner.lock().unwrap();
        let cfg = g.cfg.clone();
        let installed = server_exe(&cfg.install_dir).is_file();
        let free = free_gb(&cfg.install_dir);
        let mut warnings: Vec<String> = Vec::new();
        let d = distro();
        if !installed && cfg.game_files == "download" && free.is_some_and(|f| f < need_gb()) {
            warnings.push(format!("Only {} GB free where the server would be installed; the download is about 70 GB.", free.unwrap()));
        }
        if cfg!(target_os = "linux") && cfg.install_dir.to_string_lossy().chars().any(|c| c.is_ascii_uppercase()) {
            warnings.push("The install path has capital letters. Valve notes this can break the install on some Linux distributions.".into());
        }
        if cfg!(target_os = "linux") && d == "nixos" && cfg.wrapper.trim().is_empty() && find_in_path("steam-run").is_none() {
            warnings.push("NixOS: the CS2 server cannot run directly. Put steam-run on PATH (the repo's nix develop shell does) or set the launch wrapper. See docs/platforms.md.".into());
        }
        #[cfg(windows)]
        {
            let pf = std::env::var("ProgramFiles(x86)").unwrap_or_else(|_| "C:\\Program Files (x86)".into());
            if !Path::new(&pf).join("Steam").join("steamclient64.dll").is_file() {
                warnings.push("The Steam client must be installed on this PC for the server to start (it provides steamclient64.dll).".into());
            }
        }
        let steamcmd_found = if !cfg.steamcmd.is_empty() {
            Some(cfg.steamcmd.clone())
        } else {
            find_in_path("steamcmd").or_else(|| self.managed_steamcmd().filter(|p| p.is_file())).map(|p| p.display().to_string())
        };
        let listening = g.run.is_some() && udp_port_taken(cfg.port);
        let age = g.run.as_ref().map(|r| now().saturating_sub(r.started_at)).unwrap_or(0);
        let diagnosis = if let Some(f) = g.run.as_ref().and_then(|r| r.load_failed.clone()).filter(|_| !listening) {
            Some(f)
        } else if g.run.is_some() && !listening && age >= listen_timeout() {
            Some(format!("The server process has run for {age} seconds but nothing is listening on UDP port {}. The server log says why; Copy log collects it.", cfg.port))
        } else { None };
        json!({
            "listening": listening,
            "diagnosis": diagnosis,
            "logFile": g.log_path.as_ref().map(|p| p.display().to_string()),
            "installed": installed,
            "installing": g.install.running,
            "install": { "percent": g.install.percent, "phase": g.install.phase, "error": g.install.error, "hint": g.install.hint, "steps": g.install.steps, "step": g.install.step, "bytes": g.install.bytes },
            "gameFiles": {
                "source": cfg.game_files,
                "version": patch_version(&cfg.install_dir).map(|v| v.0),
                "cs2": crate::gamefiles::find().map(|c| c.json()),
                "linkedFrom": crate::gamefiles::mark(&cfg.install_dir).and_then(|m| m.get("client").cloned()),
                // .vpk files linked (false on Windows: copied, CS2 there reads nothing through links)
                "links": crate::gamefiles::link_vpks(),
            },
            "running": g.run.is_some(),
            "pid": g.run.as_ref().map(|r| r.pid),
            "startedAt": g.run.as_ref().map(|r| r.started_at),
            "lastExit": g.last_exit.as_ref().map(|e| json!({ "code": e.code, "at": e.at, "hint": e.hint })),
            "config": cfg,
            "session": g.run.as_ref().map(|r| match &r.plan {
                Some(p) => json!({ "presetId": p.preset_id, "presetName": p.preset_name, "mode": p.mode_name, "map": r.map, "mapTitle": r.rotation.maps.iter().find(|m| m.map == r.map).map(|m| m.title.clone()).filter(|t| !t.is_empty()), "playlist": r.rotation.maps.len() > 1, "queue": r.rotation.stamp(), "waiting": waiting_json(r) }),
                None => json!({ "presetId": null, "presetName": null, "mode": cfg.game_alias, "map": cfg.map }),
            }),
            "connect": { "url": format!("steam://connect/{}:{}", cfg.host, cfg.port), "console": format!("connect {}:{}", cfg.host, cfg.port) },
            "platform": { "os": std::env::consts::OS, "distro": d },
            "needGb": need_gb(), "freeGb": free,
            "execEditable": self.exec_editable,
            "steamcmd": { "found": steamcmd_found, "managedDir": self.data_dir.join("steamcmd") },
            "warnings": warnings,
            "capture": crate::addons::status(&cfg.install_dir, &self.data_dir, cfg.capture),
            "players": g.players,
            "admins": g.admins,
            "leftover": !g.leftover.is_empty(),
        })
    }

    pub fn patch_config(&self, patch: &Value) -> Result<(), String> {
        let o = patch.as_object().ok_or("body must be a JSON object")?;
        let busy = {
            let g = self.inner.lock().unwrap();
            g.install.running || g.run.is_some()
        };
        let mut cfg = self.cfg();
        for (k, v) in o {
            let s = v.as_str();
            let n = v.as_u64();
            let b = v.as_bool();
            match k.as_str() {
                "map" => cfg.map = s.filter(|s| !s.is_empty() && valid_text(s, 80, "_./-")).ok_or("map: letters, digits and _ . / - only")?.to_string(),
                "port" => cfg.port = n.filter(|p| (1024..=65535).contains(p)).ok_or("port must be 1024 to 65535")? as u16,
                "maxPlayers" => cfg.max_players = n.filter(|p| (1..=64).contains(p)).ok_or("maxPlayers must be 1 to 64")? as u16,
                "gameAlias" => cfg.game_alias = s.filter(|s| GAME_ALIASES.contains(s)).ok_or("unknown game mode")?.to_string(),
                "lan" => cfg.lan = b.ok_or("lan must be true or false")?,
                "private" => cfg.private = b.ok_or("private must be true or false")?,
                "autoUpdate" => cfg.auto_update = b.ok_or("autoUpdate must be true or false")?,
                "gameFiles" => {
                    let v = s.filter(|v| *v == "download" || *v == "cs2").ok_or("gameFiles: download or cs2")?.to_string();
                    if busy && v != cfg.game_files {
                        return Err("stop the server and wait for installs to finish first".into());
                    }
                    cfg.game_files = v;
                }
                "cheats" => cfg.cheats = b.ok_or("cheats must be true or false")?,
                "capture" => cfg.capture = b.ok_or("capture must be true or false")?,
                "captureOpen" => cfg.capture_open = b.ok_or("captureOpen must be true or false")?,
                "gslt" => cfg.gslt = s.filter(|s| valid_text(s, 64, "")).ok_or("gslt: letters and digits only")?.to_string(),
                "authkey" => cfg.authkey = s.filter(|s| valid_text(s, 64, "")).ok_or("authkey: letters and digits only")?.to_string(),
                "host" => cfg.host = s.filter(|s| !s.is_empty() && valid_text(s, 255, ".-:_[]")).ok_or("host: a hostname or IP address")?.to_string(),
                "extraArgs" => cfg.extra_args = s.filter(|s| s.len() <= 300 && !s.chars().any(|c| c.is_control())).ok_or("extraArgs: plain text, at most 300 characters")?.to_string(),
                "installDir" => {
                    let p = PathBuf::from(s.ok_or("installDir must be text")?);
                    if !p.is_absolute() || p.to_string_lossy().contains('"') || p.to_string_lossy().chars().any(|c| c.is_control()) {
                        return Err("installDir must be an absolute path without quotes".into());
                    }
                    if busy && p != cfg.install_dir {
                        return Err("stop the server and wait for installs to finish before moving the install folder".into());
                    }
                    cfg.install_dir = p;
                }
                "steamcmd" | "wrapper" => {
                    let t = s.ok_or("must be text")?.trim().to_string();
                    let cur = if k == "wrapper" { &cfg.wrapper } else { &cfg.steamcmd };
                    if t != *cur {
                        if !self.exec_editable {
                            return Err(format!("{k} can only be changed on this machine (or set allow_exec_settings in config.toml)"));
                        }
                        if t.chars().any(|c| c.is_control()) {
                            return Err("no control characters".into());
                        }
                        if k == "wrapper" { cfg.wrapper = t } else { cfg.steamcmd = t }
                    }
                }
                "serverName" => cfg.server_name = s.map(str::trim).filter(|s| plain_value(s, 100)).ok_or("server name: at most 100 characters, without ; quotes or backslashes")?.to_string(),
                "password" => cfg.password = s.filter(|s| plain_value(s, 60)).ok_or("password: at most 60 characters, without ; quotes or backslashes")?.to_string(),
                "visibleSlots" => cfg.visible_slots = v.as_i64().filter(|n| (-1..=64).contains(n)).ok_or("slots shown: -1 (the real number) to 64")? as i32,
                "sleep" => cfg.sleep = b.ok_or("sleep must be true or false")?,
                other => return Err(format!("unknown setting {other}")),
            }
        }
        self.save_cfg(cfg)
    }

    /// Server-wide settings an older version kept in each gamemode, unless they are set here already.
    pub fn adopt_server_wide(&self, old: &serde_json::Map<String, Value>) -> Result<(), String> {
        let mut cfg = self.cfg();
        let text = |k: &str| old.get(k).and_then(Value::as_str).filter(|t| plain_value(t, 100)).unwrap_or("").to_string();
        if cfg.server_name.is_empty() {
            cfg.server_name = text("hostname");
        }
        if cfg.password.is_empty() {
            cfg.password = text("sv_password");
        }
        if let Some(n) = old.get("sv_visiblemaxplayers").and_then(Value::as_i64).filter(|n| (-1..=64).contains(n)) {
            cfg.visible_slots = n as i32;
        }
        if let Some(b) = old.get("sv_hibernate_when_empty").and_then(Value::as_bool) {
            cfg.sleep = b;
        }
        self.save_cfg(cfg)
    }

    fn save_cfg(&self, cfg: ServerConfig) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(&cfg).map_err(|e| e.to_string())?;
        let tmp = self.data_dir.join("server.json.tmp");
        std::fs::create_dir_all(&self.data_dir).map_err(|e| e.to_string())?;
        std::fs::write(&tmp, bytes).and_then(|_| only_me(&tmp, 0o600)).and_then(|_| std::fs::rename(&tmp, self.data_dir.join("server.json"))).map_err(|e| e.to_string())?;
        self.inner.lock().unwrap().cfg = cfg;
        Ok(())
    }

    pub fn legacy_map(&self) -> String {
        self.cfg().map
    }

    pub fn active_preset(&self) -> String {
        self.cfg().active_preset
    }

    fn managed_steamcmd(&self) -> Option<PathBuf> {
        let d = self.data_dir.join("steamcmd");
        Some(if cfg!(windows) { d.join("steamcmd.exe") } else { d.join("steamcmd.sh") })
    }

    // ---------------------------------------------------------------- install

    /// Installs or updates the server's game files, from `files` ("download" or "cs2"; None keeps the setting), and the
    /// in-game plugin too when `plugin` is set and it is not installed yet. `dir` is the server folder: before an
    /// install it is only saved, an installed server moves there (gamefiles::move_server).
    /// What install() with these choices deletes and moves on an installed server, in lines for the user to confirm
    /// (empty: nothing to confirm). `confirm` says whether install() refuses without `confirmed`.
    pub fn install_plan(&self, files: Option<&str>, dir: Option<&str>) -> Value {
        let cfg = self.cfg();
        let from = cfg.install_dir.clone();
        let to = dir.map(PathBuf::from).filter(|d| *d != from);
        let src = files.unwrap_or(&cfg.game_files);
        let switch = src != cfg.game_files;
        if !self.installed() || (!switch && to.is_none()) {
            return json!({ "confirm": false, "lines": [] });
        }
        if let Some(to) = &to {
            if let Err(e) = crate::gamefiles::can_move(&from, to) {
                return json!({ "confirm": false, "lines": [], "error": e });
            }
        }
        let gb = |b: u64| if b >= 10_000_000_000 { format!("{} GB", b / 1_000_000_000) } else if b >= 1_000_000_000 { format!("{:.1} GB", b as f64 / 1e9) } else { format!("{} MB", b.div_ceil(1_000_000)) };
        let files = |n: usize| if n == 1 { "1 file".to_string() } else { format!("{n} files") };
        let mut lines: Vec<String> = Vec::new();
        let (mut size, links, behind) = crate::gamefiles::folder_size(&from);
        if switch && src == "cs2" {
            match crate::gamefiles::find_fresh().filter(|c| c.problem.is_none()).map(|c| crate::gamefiles::preview(&c, &from)) {
                Some(Ok(p)) => {
                    if p.to_link > 0 {
                        lines.push(format!("Deletes {} of the separate copy's game files ({}): links to your CS2's files take their place.", p.to_link, gb(p.freed)));
                        size = size.saturating_sub(p.freed);
                    }
                    if p.kept > 0 && !crate::gamefiles::link_vpks() {
                        lines.push(format!("Keeps {} ({}) that are the same as your CS2's.", files(p.kept), gb(p.kept_bytes)));
                    }
                    if p.copies > 0 {
                        lines.push(format!("Copies {} ({}) from your CS2.", files(p.copies), gb(p.copy_bytes)));
                    }
                    lines.push("SteamCMD stops updating this folder: the server follows your CS2 when Steam updates it. Your server's settings, plugins and Workshop maps stay.".into());
                }
                Some(Err(e)) => lines.push(format!("Switches to your CS2's files ({e}).")),
                None => lines.push("Switches to your CS2's files.".into()),
            }
        } else if switch {
            if links > 0 {
                lines.push(format!("Deletes the {links} links to your CS2's files, then SteamCMD downloads those files ({}). Your CS2 is not changed.", gb(behind)));
            } else {
                lines.push("SteamCMD takes the folder over: it checks the files and downloads what differs from its copy.".into());
            }
        }
        if let Some(to) = &to {
            let (f, t) = (from.display(), to.display());
            lines.push(if crate::gamefiles::same_drive(&from, to) {
                format!("Moves the server folder from {f} to {t} (the same drive: at once).")
            } else {
                format!("Copies the server folder ({}) from {f} to {t}, then deletes {f}.", gb(size))
            });
        }
        json!({ "confirm": true, "lines": lines })
    }

    pub fn install(self: &Arc<Self>, validate: Option<bool>, files: Option<&str>, plugin: bool, dir: Option<&str>, confirmed: bool) -> Result<(), String> {
        let mut move_to = None;
        if let Some(d) = dir.filter(|d| Path::new(d) != self.cfg().install_dir) {
            if !self.installed() {
                self.patch_config(&json!({ "installDir": d }))?;
            } else {
                let to = PathBuf::from(d);
                if !to.is_absolute() || d.contains('"') || d.chars().any(|c| c.is_control()) {
                    return Err("the server folder must be an absolute path without quotes".into());
                }
                {
                    let g = self.inner.lock().unwrap();
                    if g.install.running || g.run.is_some() {
                        return Err("stop the server and wait for installs to finish before moving it".into());
                    }
                }
                let from = self.cfg().install_dir;
                crate::gamefiles::can_move(&from, &to)?;
                if !stray_servers(&from).is_empty() {
                    return Err("a server from this folder is still running; stop it first".into());
                }
                move_to = Some(to);
            }
        }
        if !confirmed && self.installed() && (move_to.is_some() || files.is_some_and(|f| f != self.cfg().game_files)) {
            return Err("switching or moving an installed server deletes or moves files: show the user what GET /api/server/install/plan says, then send confirm: true".into());
        }
        if let Some(f) = files {
            self.patch_config(&json!({ "gameFiles": f }))?;
        }
        let cfg = self.cfg();
        let shared = cfg.game_files == "cs2";
        if let (true, Some(to)) = (shared, &move_to) {
            // the links have to work where the server goes, before anything changes here
            let made = !to.exists();
            let r = crate::gamefiles::links_work(to);
            if made {
                let _ = std::fs::remove_dir(to);
            }
            r?;
        }
        let plugin = plugin && !crate::addons::status(&cfg.install_dir, &self.data_dir, cfg.capture).get("installed").and_then(Value::as_bool).unwrap_or(false);
        let validate = validate.unwrap_or_else(|| !self.installed());
        // Linking first makes a separate copy small before it moves; a download goes to the new folder.
        let mut steps: Vec<String> = Vec::new();
        if move_to.is_some() && !shared {
            steps.push(MOVE_STEP.into());
        }
        steps.extend(if shared { [CHECK_STEP, link_step()] } else { [STEAMCMD_STEP, DOWNLOAD_STEP] }.map(String::from));
        if move_to.is_some() && shared {
            steps.push(MOVE_STEP.into());
        }
        if plugin {
            steps.push(PLUGIN_STEP.into());
        }
        let what = if move_to.is_some() { "Move" } else if shared { "Setup from your CS2" } else { "Install" };
        self.run_job(what, move |hub| async move {
            hub.inner.lock().unwrap().install.steps = steps;
            if let (Some(to), false) = (&move_to, shared) {
                hub.do_move(to.clone()).await?;
            }
            if shared { hub.do_link().await?; } else { hub.do_install(validate).await?; }
            if let (Some(to), true) = (&move_to, shared) {
                hub.do_move(to.clone()).await?;
            }
            if plugin {
                hub.set_step(PLUGIN_STEP, "plugin");
                hub.add_plugin().await?;
            }
            Ok(())
        })
    }

    /// Moves the installed server to `to` and saves the new folder.
    async fn do_move(self: &Arc<Self>, to: PathBuf) -> Result<(), String> {
        self.set_step(MOVE_STEP, "moving");
        let from = self.cfg().install_dir;
        let hub = self.clone();
        let (f, t) = (from.clone(), to.clone());
        let copied = tokio::task::spawn_blocking(move || crate::gamefiles::move_server(&f, &t, &|done, total| {
            let mut g = hub.inner.lock().unwrap();
            g.install.bytes = Some((done, total));
            if total > 0 {
                g.install.percent = Some(done as f32 * 100.0 / total as f32);
            }
        })).await.map_err(|e| e.to_string())??;
        let mut cfg = self.cfg();
        cfg.install_dir = to.clone();
        self.save_cfg(cfg)?;
        self.push("manager", if copied { format!("Server files copied to {} (another drive).", to.display()) } else { format!("Server files moved to {}.", to.display()) });
        if from.exists() {
            self.push("manager", format!("Some files in {} could not be removed; delete that folder yourself.", from.display()));
        }
        Ok(())
    }

    /// Marks the step named `step` (one of the job's steps) as the one running.
    fn set_step(&self, step: &str, phase: &str) {
        let mut g = self.inner.lock().unwrap();
        if let Some(i) = g.install.steps.iter().position(|s| s == step) {
            g.install.step = i;
        }
        g.install.phase = phase.into();
        g.install.percent = None;
        g.install.bytes = None;
    }

    /// The server's game files from the CS2 on this PC (gamefiles.rs): links for .vpk files (copies on Windows),
    /// copies of the rest.
    async fn do_link(self: &Arc<Self>) -> Result<(), String> {
        let cfg = self.cfg();
        self.set_step(CHECK_STEP, "checking CS2");
        let client = tokio::task::spawn_blocking(crate::gamefiles::find_fresh).await.map_err(|e| e.to_string())?
            .ok_or("CS2 was not found on this PC. Install it in Steam, or choose Download a separate copy.")?;
        if let Some(p) = &client.problem {
            return Err(format!("CS2 at {} cannot be used: {p}", client.dir.display()));
        }
        // a copy of everything (Windows) checks its own size; links need little
        if let (true, Some(free)) = (crate::gamefiles::link_vpks(), free_gb(&cfg.install_dir)) {
            if free < 2 {
                return Err(format!("not enough disk space: {free} GB free, about 2 GB needed"));
            }
        }
        let d = cfg.install_dir.clone();
        tokio::task::spawn_blocking(move || crate::gamefiles::links_work(&d)).await.map_err(|e| e.to_string())??;
        self.push("manager", format!("Using CS2 {} at {}", client.version.as_deref().unwrap_or("?"), client.dir.display()));
        self.set_step(link_step(), if crate::gamefiles::link_vpks() { "linking" } else { "copying" });
        let (n, _) = self.sync_files(&cfg, client).await?;
        self.push("manager", n);
        Ok(())
    }

    /// Runs gamefiles::sync with progress; returns what it did, in words, and whether it changed anything.
    async fn sync_files(self: &Arc<Self>, cfg: &ServerConfig, client: crate::gamefiles::Client) -> Result<(String, bool), String> {
        let hub = self.clone();
        let dir = cfg.install_dir.clone();
        let s = tokio::task::spawn_blocking(move || {
            crate::gamefiles::sync(&client, &dir, &|done, total| {
                let mut g = hub.inner.lock().unwrap();
                if total > 0 {
                    g.install.percent = Some(done as f32 * 100.0 / total as f32);
                }
                // the page shows GB, speed and time left for a big copy (Windows)
                g.install.bytes = (total > 256 << 20).then_some((done, total));
            })
        }).await.map_err(|e| e.to_string())??;
        let mb = |b: u64| (b as f64 / 1e6).round() as u64;
        let mut out = if crate::gamefiles::link_vpks() {
            format!("Game files: {} linked to CS2, {} copied ({} MB)", s.linked, s.copied, mb(s.copied_bytes))
        } else {
            format!("Game files: {} copied from CS2 ({} MB)", s.copied, mb(s.copied_bytes))
        };
        if s.adopted > 0 {
            out += &format!(", {} kept (the separate copy's, the same as CS2's)", s.adopted);
        }
        if s.removed > 0 {
            out += &format!(", {} removed", s.removed);
        }
        if s.freed_bytes > 0 {
            out += &format!(". The separate copy's {} GB of .vpk files are links now (that space is free).", s.freed_bytes / 1_000_000_000);
        }
        Ok((out, s.vpks + s.removed > 0))
    }

    async fn add_plugin(self: &Arc<Self>) -> Result<(), String> {
        let cfg = self.cfg();
        let h = self.clone();
        let c = cfg.clone();
        tokio::task::spawn_blocking(move || crate::addons::install(&c.install_dir, &h.data_dir, &|m| h.push("install", m)))
            .await
            .map_err(|e| e.to_string())??;
        self.sync_plugin_files(&cfg);
        Ok(())
    }

    /// Installs Metamod, CounterStrikeSharp and the CaptureThrows plugin into the server (addons.rs).
    pub fn install_capture(self: &Arc<Self>) -> Result<(), String> {
        if !self.installed() {
            return Err("install the CS2 server first".into());
        }
        self.run_job("In-game plugin install", |hub| async move {
            hub.inner.lock().unwrap().install.steps = vec![PLUGIN_STEP.into()];
            hub.set_step(PLUGIN_STEP, "plugin");
            hub.add_plugin().await?;
            if !hub.cfg().capture {
                hub.push("manager", "The in-game plugin is installed but switched off (Use it, on the plugin card).");
            }
            Ok(())
        })
    }

    /// Runs one install-type job in the background, with the shared progress state and guards.
    fn run_job<F, Fut>(self: &Arc<Self>, what: &'static str, job: F) -> Result<(), String>
    where
        F: FnOnce(Arc<Self>) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<(), String>> + Send + 'static,
    {
        {
            let mut g = self.inner.lock().unwrap();
            if g.install.running {
                return Err("an install is already running".into());
            }
            if g.run.is_some() {
                return Err("stop the server before installing or updating".into());
            }
            g.install = Install { running: true, phase: "starting".into(), logged: -1, ..Default::default() };
        }
        let hub = self.clone();
        tokio::spawn(async move {
            let res = job(hub.clone()).await;
            let mut hint = None;
            let err = match res {
                Ok(()) => None,
                Err(e) => {
                    hint = hub.hint_for(&hub.tail("install", 40).join("\n"));
                    Some(e)
                }
            };
            if let Some(e) = &err {
                hub.push("manager", format!("{what} failed: {e}"));
            } else {
                hub.push("manager", format!("{what} finished."));
            }
            let mut g = hub.inner.lock().unwrap();
            let (steps, step) = (std::mem::take(&mut g.install.steps), g.install.step);
            g.install = Install { running: false, percent: if err.is_none() { Some(100.0) } else { g.install.percent }, phase: if err.is_none() { "done".into() } else { "failed".into() }, error: err, hint, logged: -1, steps, step, ..Default::default() };
        });
        Ok(())
    }

    async fn do_install(self: &Arc<Self>, validate: bool) -> Result<(), String> {
        let cfg = self.cfg();
        // nothing downloaded yet, or links to CS2 that become downloads
        if !server_exe(&cfg.install_dir).is_file() || crate::gamefiles::mark(&cfg.install_dir).is_some() {
            if let Some(free) = free_gb(&cfg.install_dir) {
                if free < need_gb() {
                    return Err(format!("not enough disk space: {free} GB free, about {} GB needed", need_gb()));
                }
            }
        }
        std::fs::create_dir_all(&cfg.install_dir).map_err(|e| format!("cannot create {}: {e}", cfg.install_dir.display()))?;
        self.set_step(STEAMCMD_STEP, "steamcmd");
        // Files linked to CS2 before: SteamCMD would keep the links, so they go first and it downloads those files.
        let mut validate = validate;
        if crate::gamefiles::mark(&cfg.install_dir).is_some() {
            let d = cfg.install_dir.clone();
            let n = tokio::task::spawn_blocking(move || crate::gamefiles::unlink_all(&d)).await.map_err(|e| e.to_string())??;
            self.push("manager", format!("Making a separate copy: {n} links to CS2's files removed, SteamCMD downloads them."));
            validate = true;
        }
        let steamcmd = self.resolve_steamcmd(&cfg).await?;
        self.push("manager", format!("Using SteamCMD at {}", steamcmd.display()));

        // Valve's documented form. Every argument is its own argv element, so a path with spaces needs no quoting.
        // (An earlier version used +runscript with a relative file; wrappers that change directory, like the nixpkgs
        // steamcmd, could not find it.) force_install_dir must come before login.
        let mut args: Vec<String> = vec![
            "+@ShutdownOnFailedCommand".into(), "1".into(), "+@NoPromptForPassword".into(), "1".into(),
            "+force_install_dir".into(), cfg.install_dir.display().to_string(),
            "+login".into(), "anonymous".into(),
            "+app_update".into(), APP_ID.into(),
        ];
        if validate {
            args.push("validate".into());
        }
        args.push("+quit".into());

        for attempt in 1..=2 {
            self.set_step(DOWNLOAD_STEP, "downloading");
            let w = effective_wrapper(&cfg.wrapper, &steamcmd);
            if attempt == 1 && w != cfg.wrapper {
                self.push("manager", format!("NixOS: running SteamCMD through {w} (set Launch wrapper to override)."));
            }
            let mut cmd = wrap(&w, &steamcmd, &args);
            #[cfg(windows)]
            crate::conpty::no_window(cmd.as_std_mut());
            self.own_home(&mut cmd);
            self.push("manager", if attempt == 1 { "Running SteamCMD (the download is about 70 GB)..." } else { "Running SteamCMD again..." });
            let code = self.run_logged(cmd, "install", true).await?;
            if server_exe(&cfg.install_dir).is_file() {
                return Ok(());
            }
            if attempt == 1 {
                self.push("manager", format!("SteamCMD exited with {} before the server files appeared. First runs update SteamCMD itself, so trying once more.", code.map_or("no status".into(), |c| c.to_string())));
            }
        }
        Err("SteamCMD finished but the server files are not there".into())
    }

    async fn resolve_steamcmd(self: &Arc<Self>, cfg: &ServerConfig) -> Result<PathBuf, String> {
        if !cfg.steamcmd.is_empty() {
            let p = PathBuf::from(&cfg.steamcmd);
            return if p.is_file() { Ok(p) } else { Err(format!("steamcmd path {} does not exist", p.display())) };
        }
        if let Some(p) = find_in_path("steamcmd") {
            return Ok(p);
        }
        let managed = self.managed_steamcmd().unwrap();
        if managed.is_file() {
            return Ok(managed);
        }
        self.push("manager", "SteamCMD was not found on PATH. Downloading it from Valve...");
        let dir = self.data_dir.join("steamcmd");
        let url = std::env::var("CS2M_STEAMCMD_URL").unwrap_or_else(|_| if cfg!(windows) { STEAMCMD_URL_WINDOWS } else { STEAMCMD_URL_LINUX }.to_string());
        let p = tokio::task::spawn_blocking(move || download_steamcmd(&dir, &url)).await.map_err(|e| e.to_string())??;
        self.push("manager", format!("SteamCMD unpacked to {}", p.parent().unwrap_or(&p).display()));
        Ok(p)
    }

    /// Runs a command, streaming its output into the log. Returns the exit code.
    async fn run_logged(self: &Arc<Self>, mut cmd: Command, kind: &'static str, track_progress: bool) -> Result<Option<i32>, String> {
        let mut child = cmd.spawn().map_err(|e| format!("could not start {:?}: {e}", cmd.as_std().get_program()))?;
        drop(child.stdin.take());
        let out = child.stdout.take().map(|s| tokio::spawn(pump(self.clone(), s, kind, track_progress)));
        let err = child.stderr.take().map(|s| tokio::spawn(pump(self.clone(), s, kind, track_progress)));
        let status = child.wait().await.map_err(|e| e.to_string())?;
        for h in [out, err].into_iter().flatten() {
            let _ = h.await;
        }
        Ok(status.code())
    }

    fn hint_for(&self, text: &str) -> Option<String> {
        let t = text.to_lowercase();
        let d = distro();
        let missing_lib = t.contains("cannot open shared object file") || t.contains("could not start dynamically linked executable") || t.contains("libgcc_s") || t.contains("no such file or directory");
        if cfg!(target_os = "linux") && missing_lib {
            return Some(match d.as_str() {
                "nixos" => "NixOS cannot run downloaded Linux programs directly. Install steamcmd and steam-run (both unfree), then set the launch wrapper to steam-run. See docs/platforms.md.".into(),
                "arch" | "manjaro" | "endeavouros" | "cachyos" => "Enable the multilib repository, then install steamcmd from the AUR (for example yay -S steamcmd). It pulls in the 32-bit libraries SteamCMD needs (lib32-gcc-libs and others).".into(),
                _ => "SteamCMD is a 32-bit program. Install your distribution's 32-bit support libraries (Debian and Ubuntu: lib32gcc-s1 after enabling i386), or install its steamcmd package.".into(),
            });
        }
        if t.contains("failed to open/bind server socket") {
            return Some("The game port is in use: another CS2 server (perhaps one left running by an earlier run of the manager) holds it. Stop that one, or change the port.".into());
        }
        if t.contains("no space left") || t.contains("0x202") || t.contains("disk write failure") {
            return Some(if self.cfg().game_files == "cs2" && crate::gamefiles::link_vpks() { "The disk looks full. A server on your CS2's files needs about 2 GB free.".into() } else { "The disk looks full. The server needs about 75 GB free.".into() });
        }
        if t.contains("failed to load module") && t.contains("steamclient") {
            return Some(if cfg!(windows) { "Install the Steam client on this PC; the server loads steamclient64.dll from it.".into() } else { "The server could not load steamclient.so. The manager links it from Steam (~/.local/share/Steam/linux64) or SteamCMD: open Steam once, or set the SteamCMD path under Server files.".into() });
        }
        None
    }

    // ------------------------------------------------------------------ run

    /// Starts the server. With a plan (a resolved preset) its map, mode and player count are used and its cvars are
    /// written to cfg/cs2m/active.cfg; without one, the profile's map, gameAlias, maxPlayers and cheats are used.
    pub async fn start(self: &Arc<Self>, plan: Option<Plan>) -> Result<(), String> {
        self.start_on(plan, None).await
    }

    /// Start, on `map` instead of the preset's first map when given (Go to lineup). With auto update on and a CS2
    /// update out, the server is updated first: this returns at once and the start follows the update.
    pub async fn start_on(self: &Arc<Self>, plan: Option<Plan>, map_override: Option<String>) -> Result<(), String> {
        self.start_inner(plan, map_override, true).await
    }

    /// The start after an update (boxed: it is reached from start_inner itself).
    fn start_after_update(self: Arc<Self>, plan: Option<Plan>, map_override: Option<String>) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
        Box::pin(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                if !self.inner.lock().unwrap().install.running {
                    break;
                }
            }
            if self.inner.lock().unwrap().install.error.is_some() {
                self.push("manager", "The update failed, so the server was not started. Start it again to retry, or turn off updating before each start.");
                return;
            }
            if let Err(e) = self.start_inner(plan, map_override, false).await {
                self.push("manager", format!("Start after the update failed: {e}"));
            }
        })
    }

    async fn start_inner(self: &Arc<Self>, plan: Option<Plan>, map_override: Option<String>, check_update: bool) -> Result<(), String> {
        let cfg = self.cfg();
        {
            let g = self.inner.lock().unwrap();
            if g.run.is_some() {
                return Err("the server is already running".into());
            }
            if !g.leftover.is_empty() {
                return Err("a server left running by an earlier run of the manager still holds the port: it stops when its last player leaves, or press Stop to end it now".into());
            }
            if g.install.running {
                return Err("wait for the install to finish".into());
            }
        }
        let exe = server_exe(&cfg.install_dir);
        if !exe.is_file() {
            return Err("the server is not installed yet".into());
        }
        if cfg.game_files == "cs2" {
            // The game files follow the CS2 on this PC: bring over what Steam changed since the last start.
            let client = tokio::task::spawn_blocking(crate::gamefiles::find_fresh).await.map_err(|e| e.to_string())?
                .ok_or("CS2 was not found on this PC any more. Reinstall it in Steam, or set the server up with a separate copy (Server files).")?;
            if let Some(p) = &client.problem {
                return Err(format!("the server uses the game files of CS2 at {}, which cannot be used right now: {p}", client.dir.display()));
            }
            // Much to copy (Windows, after a CS2 update): as a job with progress, then the start.
            if check_update {
                let (c, d) = (client.clone(), cfg.install_dir.clone());
                let pending = tokio::task::spawn_blocking(move || crate::gamefiles::pending_bytes(&c, &d)).await.unwrap_or(0);
                if pending > 1 << 30 {
                    self.push("manager", format!("{} GB of CS2's files changed since the server last took them: copying them before the start", pending / 1_000_000_000));
                    self.install(Some(false), None, false, None, false)?;
                    tokio::spawn(self.clone().start_after_update(plan, map_override));
                    return Ok(());
                }
            }
            let before = patch_version(&cfg.install_dir).map(|v| v.0);
            let (msg, changed) = self.sync_files(&cfg, client.clone()).await?;
            if before != client.version {
                self.push("manager", format!("{msg} (CS2 {} now).", client.version.as_deref().unwrap_or("?")));
            } else if changed {
                self.push("manager", msg);
            }
            if check_update && cfg.auto_update {
                if let Some((label, v)) = patch_version(&cfg.install_dir) {
                    if let Ok(Ok(Some(need))) = tokio::task::spawn_blocking(move || update_required(v)).await {
                        self.push("manager", format!("CS2 has an update that Steam has not installed yet (this PC has {label}, Steam wants {need}). Open Steam so it updates CS2; until then players on the new version cannot join."));
                    }
                }
            }
        } else if check_update && cfg.auto_update {
            if let Some((label, v)) = patch_version(&cfg.install_dir) {
                match tokio::task::spawn_blocking(move || update_required(v)).await.map_err(|e| e.to_string()).and_then(|r| r) {
                    Ok(Some(need)) => {
                        self.push("manager", format!("CS2 has an update (this server is {label}, Steam wants {need}): updating the server before it starts"));
                        self.install(Some(false), None, false, None, false)?;
                        tokio::spawn(self.clone().start_after_update(plan, map_override));
                        return Ok(());
                    }
                    Ok(None) => {}
                    Err(e) => self.push("manager", format!("Could not check for a CS2 update ({e}); starting anyway")),
                }
            }
        }
        #[cfg(unix)]
        if let Some(msg) = self.ensure_sdk64(&cfg) {
            self.push("manager", msg);
        }
        self.open_server_log();
        self.prepare_capture(&cfg);
        {
            let csgo = crate::addons::csgo_dir(&cfg.install_dir);
            // Loaded for every preset (no restart on a switch); presets that do not use it get a profile that hides it.
            let want = cfg.capture && plan.as_ref().is_some_and(|p| p.sharptimer);
            match crate::addons::sync_sharptimer(&csgo, cfg.capture) {
                Ok(Some(m)) => self.push("manager", m),
                Ok(None) => {}
                Err(e) => self.push("manager", format!("SharpTimer: {e}")),
            }
            if want && !crate::addons::sharptimer_installed(&csgo) {
                self.push("manager", "This gamemode uses SharpTimer (surf timer and HUD), which is not installed: Server page, In-game plugin, Update the plugin.");
            }
        }
        // The Steam relay option is gone (CS2 clients could not reach a server by its relay address): take out the
        // lines an earlier version wrote into gameinfo_branchspecific.gi.
        match crate::addons::sync_relay(&crate::addons::csgo_dir(&cfg.install_dir), false) {
            Ok(Some(m)) => self.push("manager", m),
            Ok(None) => {}
            Err(e) => self.push("manager", e),
        }
        if !cfg.lan && cfg.gslt.is_empty() {
            self.push("manager", "No server token (GSLT): CS2 then lets only players on your network in. For friends, make one at https://steamcommunity.com/dev/managegameservers (App ID 730) and paste it under Server files and connection.");
        }
        // With no map set, the playlist decides the first map (a random one when it shuffles); a map that is set
        // keeps its place in the playlist if it is in it.
        let mut plan = plan;
        if let (Some(m), Some(p)) = (&map_override, plan.as_mut()) {
            p.map = m.clone();
            p.from_playlist = false;
        }
        let rotation = match plan.as_mut() {
            Some(p) if !p.playlist.maps.is_empty() => {
                let r = Rotation::new(&p.playlist, if p.from_playlist { "" } else { &p.map });
                if p.from_playlist {
                    p.map = r.maps[0].map.clone();
                }
                r
            }
            _ => Rotation::default(),
        };
        if let Some(p) = plan.as_mut() {
            p.map_alias = crate::presets::map_alias(&p.map, &p.playlist.maps);
        }
        let (alias, map, max_players, cheats) = match &plan {
            Some(p) => (p.alias().to_string(), p.map.clone(), p.max_players, p.cheats.clone()),
            None => (cfg.game_alias.clone(), cfg.map.clone(), cfg.max_players, Some((cfg.cheats as u8).to_string())),
        };
        let map = map_override.unwrap_or(map);
        if let Err(e) = crate::presets::write_server_files(&cfg.install_dir, &alias, plan.as_ref()) {
            return Err(format!("could not write the gamemode's config files: {e}"));
        }
        let start_map = map.clone();
        let mut args: Vec<String> = vec![
            "-dedicated".into(), "-console".into(), "-usercon".into(),
            "-port".into(), cfg.port.to_string(),
            "-maxplayers".into(), max_players.to_string(),
        ];
        // The alias alone sets type and mode; Rush has none.
        let lines = game_type_lines(&alias);
        let n = if lines[0].0 == "game_alias" { 1 } else { 2 };
        args.extend(lines.into_iter().take(n).flat_map(|(k, v)| [format!("+{k}"), v]));
        if cfg!(windows) {
            args.extend(["+rcon_password".into(), self.rcon_for_run()]);
        }
        // A Workshop map on the command line leaves the server idle: Steam is not up until a map loads (seen on a
        // real server). Boot on a stock map and load the Workshop map once the server has logged on to Steam.
        let workshop = crate::presets::is_workshop(&map).then(|| map.clone());
        if workshop.is_some() {
            let boot = if crate::presets::valid_map(&cfg.map) && !crate::presets::is_workshop(&cfg.map) { cfg.map.clone() } else { "de_dust2".into() };
            args.extend(["+map".into(), boot]);
        } else {
            args.extend(["+map".into(), map]);
        }
        args.extend(["+sv_lan".into(), (cfg.lan as u8).to_string()]);
        if let Some(c) = cheats {
            args.extend(["+sv_cheats".into(), c]);
        }
        if !cfg.gslt.is_empty() {
            args.push("+sv_setsteamaccount".into());
            args.push(cfg.gslt.clone());
        }
        if !cfg.authkey.is_empty() {
            args.push("-authkey".into());
            args.push(cfg.authkey.clone());
        }
        args.extend(cfg.extra_args.split_whitespace().map(str::to_string));
        let wrapper = effective_wrapper(&cfg.wrapper, &exe);
        if wrapper != cfg.wrapper {
            self.push("manager", format!("NixOS: starting the server through {wrapper} (set Launch wrapper to override)."));
        }
        let mut cmd = wrap(&wrapper, &exe, &args);
        self.own_home(&mut cmd);
        cmd.current_dir(work_dir(&cfg.install_dir));
        let shown: Vec<String> = args.iter().map(|a| if (a == &cfg.gslt || a == &cfg.authkey) && !a.is_empty() { "<token>".into() } else { a.clone() }).collect();
        if let Some(p) = &plan {
            self.push("manager", format!("Gamemode {} ({}) on {}", p.preset_name, p.mode_name, p.map));
            for n in &p.notes {
                self.push("manager", format!("Gamemode {}: {n}", p.preset_name));
            }
        }
        self.push("manager", format!("Starting: {}{} {}", if wrapper.is_empty() { String::new() } else { format!("{wrapper} ") }, exe.display(), shown.join(" ")));
        let spawn_error = |not_found: bool, e: String| {
            if not_found && wrapper.is_empty() {
                if distro() == "nixos" {
                    "could not start the server: cs2.sh exists but its interpreter (/bin/bash) does not, which is normal on NixOS. Put steam-run on PATH (nix develop does) or set Launch wrapper to steam-run.".to_string()
                } else {
                    format!("could not start the server: {} exists but the system could not run it (missing interpreter or loader): {e}", exe.display())
                }
            } else if not_found {
                format!("could not start the server: the launch wrapper '{wrapper}' was not found on PATH")
            } else {
                format!("could not start the server: {e}")
            }
        };
        let log_mark = self.inner.lock().unwrap().next_id;
        // Linux and macOS: the server host owns the server, so the manager can exit and come back (host.rs).
        #[cfg(unix)]
        let spawned = self.spawn_hosted(cmd, cfg.port).await.map_err(|(nf, e)| spawn_error(nf, e));
        #[cfg(not(unix))]
        let spawned = self.spawn_direct(cmd).await.map_err(|e| spawn_error(e.kind() == std::io::ErrorKind::NotFound, e.to_string()));
        let pid = match spawned {
            Ok(p) => p,
            Err(msg) => {
                self.push("manager", msg.clone());
                let mut g = self.inner.lock().unwrap();
                g.log_file = None;
                g.last_exit = Some(Exit { code: None, at: now(), hint: Some(msg.clone()) });
                return Err(msg);
            }
        };
        if rotation.maps.len() > 1 {
            let r = &rotation;
            let mut when: Vec<String> = Vec::new();
            if r.match_end {
                when.push(if r.draft { "the teams pick their maps (Versus)" } else if r.vote { "players vote for the next one when a match ends" } else { "the next one when a match ends" }.into());
            }
            if r.minutes > 0 {
                when.push(format!("{} every {} min", if r.votes() { "a vote" } else { "changing" }, r.minutes));
            }
            if when.is_empty() {
                when.push("staying until someone changes it".into());
            }
            self.push("manager", format!("Playlist: {} maps{}, {}", r.maps.len(), if r.maps.len() > 1 && plan.as_ref().is_some_and(|p| p.playlist.shuffle) { " shuffled" } else { "" }, when.join(", ")));
        }
        {
            let mut g = self.inner.lock().unwrap();
            g.run = Some(Run { pid, started_at: now(), plan, map: start_map, rotation, max_players, waiting: Vec::new(), next_alias: None, load_failed: None });
            g.last_exit = None;
        }
        tokio::spawn(self.clone().rotate_loop(pid));
        tokio::spawn(self.clone().reapply_on_wake(pid, log_mark));
        if let Some(id) = workshop {
            self.push("manager", format!("Workshop map {id}: booting on a stock map, loading it once the server is on Steam"));
            tokio::spawn(self.clone().load_workshop_when_ready(pid, log_mark, id));
        }
        #[cfg(unix)]
        {
            self.save_state();
            tokio::spawn(self.clone().heartbeat(pid));
        }
        Ok(())
    }

    /// The server has exited (its process, or the host's exit.json): clear the run and keep why.
    async fn finish_run(&self, pid: u32, code: Option<i32>, started: u64) {
        // The main process is gone; sweep anything it left behind in its process group (Linux and macOS).
        #[cfg(unix)]
        kill_tree(pid, false);
        tokio::time::sleep(Duration::from_millis(300)).await; // let the output drain
        *self.stdin.lock().await = None;
        *self.rcon.lock().await = None;
        *self.rcon_out.lock().unwrap() = None;
        let asked = self.inner.lock().unwrap().stopping.take() == Some(pid);
        let early = !asked && now().saturating_sub(started) < 30;
        let hint = if early { self.hint_for(&self.tail("server", 40).join("\n")).or_else(|| self.crash_hint()) } else { None };
        self.push("manager", format!("Server exited{}", code.map(|c| format!(" with code {c}")).unwrap_or_default()));
        let mut g = self.inner.lock().unwrap();
        if g.run.as_ref().is_some_and(|r| r.pid == pid) {
            g.run = None;
        }
        g.log_file = None;
        g.players = json!(null);
        g.last_exit = Some(Exit { code, at: now(), hint });
        #[cfg(unix)]
        let _ = std::fs::remove_file(self.run_dir().join("state.json"));
    }

    /// Windows: the server is the manager's own child and stops with it. Its stdin is the manager's console, so what
    /// the manager writes arrives as typed keys (CS2 reads commands only from a console); its output comes through pipes
    /// (conpty.rs). CS2M_WIN_CONSOLE=conpty tries a pseudo console instead, CS2M_NO_PTY=1 plain pipes.
    #[cfg(not(unix))]
    async fn spawn_direct(self: &Arc<Self>, mut cmd: Command) -> Result<u32, std::io::Error> {
        #[cfg(windows)]
        let mut keys = None;
        #[cfg(windows)]
        if std::env::var_os("CS2M_NO_PTY").is_none() && std::env::var("CS2M_WIN_CONSOLE").as_deref() != Ok("conpty") {
            match crate::conpty::console_input() {
                Ok((stdin, k)) => {
                    cmd.stdin(Stdio::from(stdin));
                    keys = Some(k);
                }
                Err(e) => self.push("manager", format!("No console for the server ({e}); console commands will not reach it.")),
            }
        }
        #[cfg(windows)]
        if crate::conpty::available() && std::env::var_os("CS2M_NO_PTY").is_none() && std::env::var("CS2M_WIN_CONSOLE").as_deref() == Ok("conpty") {
            match crate::conpty::spawn(cmd.as_std()) {
                Ok(c) => {
                    let crate::conpty::Console { pid, input, output, exit } = c;
                    *self.stdin.lock().await = Some(Box::new(crate::conpty::Keys(tokio::fs::File::from_std(input))) as ConsoleIn);
                    tokio::spawn(pump(self.clone(), tokio::fs::File::from_std(output), "server", false));
                    let (hub, started) = (self.clone(), now());
                    tokio::spawn(async move {
                        let code = tokio::task::spawn_blocking(move || exit.wait()).await.ok().flatten();
                        hub.finish_run(pid, code, started).await;
                    });
                    return Ok(pid);
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(e),
                Err(e) => self.push("manager", format!("No console for the server ({e}); console commands will not reach it.")),
            }
        }
        let mut child = cmd.spawn()?;
        let pid = child.id().ok_or_else(|| std::io::Error::other("the server exited immediately"))?;
        *self.stdin.lock().await = child.stdin.take().map(|s| Box::new(s) as ConsoleIn);
        #[cfg(windows)]
        if let Some(k) = keys {
            *self.stdin.lock().await = Some(Box::new(k) as ConsoleIn);
        }
        if let Some(s) = child.stdout.take() { tokio::spawn(pump(self.clone(), s, "server", false)); }
        if let Some(s) = child.stderr.take() { tokio::spawn(pump(self.clone(), s, "server", false)); }
        let hub = self.clone();
        let started = now();
        tokio::spawn(async move {
            let code = child.wait().await.ok().and_then(|s| s.code());
            hub.finish_run(pid, code, started).await;
        });
        Ok(pid)
    }

    /// A new RCON password for the run about to start, and the task that puts RCON replies into the log.
    fn rcon_for_run(self: &Arc<Self>) -> String {
        let pw = crate::rcon::new_password();
        self.inner.lock().unwrap().rcon_pw = pw.clone();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        *self.rcon_out.lock().unwrap() = Some(tx);
        let hub = self.clone();
        tokio::spawn(async move {
            while let Some(text) = rx.recv().await {
                for l in text.lines().filter(|l| !l.trim().is_empty()) {
                    hub.push("server", l.to_string());
                }
            }
        });
        pw
    }

    /// Sends a console command over RCON when this run has it; false = use the console instead (not up yet, refused,
    /// or no RCON on this system).
    async fn rcon_exec(&self, line: &str) -> bool {
        let (pw, port) = {
            let g = self.inner.lock().unwrap();
            (g.rcon_pw.clone(), g.cfg.port)
        };
        let Some(out) = self.rcon_out.lock().unwrap().clone() else { return false };
        if pw.is_empty() {
            return false;
        }
        let mut c = self.rcon.lock().await;
        if c.is_none() {
            // CS2 on Windows listens for RCON on the PC's network address, not on 127.0.0.1
            #[cfg(windows)]
            let host = crate::winnet::tcp_listener(port).unwrap_or(std::net::Ipv4Addr::LOCALHOST);
            #[cfg(not(windows))]
            let host = std::net::Ipv4Addr::LOCALHOST;
            match crate::rcon::connect((host, port).into(), &pw, out).await {
                Ok(r) => *c = Some(r),
                Err(crate::rcon::Error::Refused) => {
                    // the server bans an address after repeated failures: no more tries this run
                    *self.rcon_out.lock().unwrap() = None;
                    self.push("manager", "The server refused the manager's RCON password; commands go through its console.");
                    return false;
                }
                Err(crate::rcon::Error::Unreachable) => return false,
            }
        }
        let Some(r) = c.as_mut() else { return false };
        if r.exec(line).await.is_ok() {
            return true;
        }
        *c = None;
        false
    }

    #[cfg(unix)]
    fn run_dir(&self) -> PathBuf {
        self.data_dir.join("run")
    }

    /// Starts the server host (host.rs) with the server's command line and waits until the server runs. Errors say
    /// whether the program was not found.
    #[cfg(unix)]
    async fn spawn_hosted(self: &Arc<Self>, cmd: Command, port: u16) -> Result<u32, (bool, String)> {
        let dir = self.run_dir();
        std::fs::create_dir_all(&dir).map_err(|e| (false, e.to_string()))?;
        let _ = only_me(&dir, 0o700);
        for f in ["host.json", "exit.json", "out.log", "state.json", "attached"] {
            let _ = std::fs::remove_file(dir.join(f));
        }
        let std = cmd.as_std();
        let me = std::env::current_exe().map_err(|e| (false, e.to_string()))?;
        // Rebuilt or updated while running: Linux names the old file "<path> (deleted)"; the new one at <path> runs the host.
        let me = match me.to_str().and_then(|s| s.strip_suffix(" (deleted)")) {
            Some(p) if Path::new(p).is_file() => PathBuf::from(p),
            _ => me,
        };
        let mut h = Command::new(me);
        h.arg("__host").arg(&dir).arg("--").arg(std.get_program()).args(std.get_args());
        for (k, v) in std.get_envs() {
            match v { Some(v) => { h.env(k, v); } None => { h.env_remove(k); } }
        }
        if let Some(d) = std.get_current_dir() { h.current_dir(d); }
        h.env("CS2M_HOST_PORT", port.to_string()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        // CS2 with CounterStrikeSharp segfaults in its exit handlers after `quit` (ConCommand::Destroy, exit 139), on
        // every stop. Harmless, but each one left a ~230 MB core dump (systemd-coredump on NixOS) and desktop crash
        // reporters (KDE's DrKonqi) announced a crash. A core limit of 0 only stops the file: a pipe core_pattern
        // (systemd-coredump) still gets the crash. 1 is the kernel's "no dump at all, also to a pipe" value. Its own
        // session, so closing the manager's terminal does not reach it.
        // SAFETY: only setsid and setrlimit, which are async-signal-safe, between fork and exec.
        unsafe {
            h.pre_exec(|| {
                libc::setsid();
                let r = libc::rlimit { rlim_cur: 1, rlim_max: 1 };
                libc::setrlimit(libc::RLIMIT_CORE, &r);
                Ok(())
            });
        }
        self.touch_attached();
        let mut child = h.spawn().map_err(|e| (false, e.to_string()))?;
        tokio::spawn(async move { let _ = child.wait().await; });   // reap it if it ends while we run
        for _ in 0..100 {
            if let Some(v) = read_json(&dir.join("host.json")) {
                let pid = v["server"].as_u64().unwrap_or(0) as u32;
                self.attach(pid, false).await.map_err(|e| (false, e))?;
                return Ok(pid);
            }
            if let Some(v) = read_json(&dir.join("exit.json")) {
                let e = v["error"].as_str().unwrap_or("the server host ended").to_string();
                return Err((e.contains("No such file or directory"), e));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Err((false, "the server host did not start the server within 5 seconds".into()))
    }

    /// Connects to a hosted server: console into its FIFO, its output from out.log (from the end, or the last part
    /// when picking up a server a manager before this one started), and notice when it exits.
    #[cfg(unix)]
    async fn attach(self: &Arc<Self>, pid: u32, resumed: bool) -> Result<(), String> {
        let dir = self.run_dir();
        let fifo = tokio::fs::OpenOptions::new().write(true).open(dir.join("cmd")).await.map_err(|e| format!("server console: {e}"))?;
        *self.stdin.lock().await = Some(Box::new(fifo));
        let (rd, wr) = tokio::io::duplex(64 * 1024);
        tokio::spawn(pump(self.clone(), rd, "server", false));
        tokio::spawn(tail_out(dir.join("out.log"), dir.join("exit.json"), wr, resumed));
        let hub = self.clone();
        let started = read_json(&dir.join("host.json")).and_then(|v| v["started"].as_u64()).unwrap_or_else(now);
        tokio::spawn(async move {
            let dir = hub.run_dir();
            let host = read_json(&dir.join("host.json")).and_then(|v| v["host"].as_i64()).unwrap_or(0) as i32;
            let code = loop {
                tokio::time::sleep(Duration::from_millis(300)).await;
                if let Some(v) = read_json(&dir.join("exit.json")) {
                    break v["code"].as_i64().map(|c| c as i32);
                }
                // SAFETY: signal 0 only checks that the host is still there.
                if host > 0 && unsafe { libc::kill(host, 0) } != 0 && read_json(&dir.join("exit.json")).is_none() {
                    break None;
                }
            };
            hub.finish_run(pid, code, started).await;
        });
        Ok(())
    }

    #[cfg(unix)]
    fn touch_attached(&self) {
        let p = self.run_dir().join("attached");
        let _ = std::fs::create_dir_all(self.run_dir());
        let _ = File::create(&p).and_then(|f| f.set_modified(SystemTime::now()));
    }

    /// The run's gamemode, map and playlist, for a manager that picks the server up later.
    #[cfg(unix)]
    fn save_state(&self) {
        let st = self.inner.lock().unwrap().run.clone();
        if let Some(r) = st {
            if let Ok(t) = serde_json::to_string(&r) {
                let p = self.run_dir().join("state.json");
                let tmp = p.with_extension("tmp");
                if std::fs::write(&tmp, t).is_ok() {
                    let _ = std::fs::rename(&tmp, p);
                }
            }
        }
    }

    /// While this manager runs the server: tell the host it is here, and keep the run's state on disk.
    #[cfg(unix)]
    async fn heartbeat(self: Arc<Self>, pid: u32) {
        loop {
            if !self.inner.lock().unwrap().run.as_ref().is_some_and(|r| r.pid == pid) {
                return;
            }
            self.touch_attached();
            self.save_state();
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }

    /// The manager is closing: leave the server running (the host stops it once nobody is on it; a manager started
    /// later picks it up). Without the host (Windows) the server stops with the manager.
    pub async fn detach(self: &Arc<Self>) {
        #[cfg(unix)]
        if self.is_running() {
            self.save_state();
            let _ = std::fs::remove_file(self.run_dir().join("attached"));
            let msg = "The manager is closing; the server keeps running and stops once nobody is on it. Start the manager again to pick it up.";
            say_out(msg);
            self.push("manager", msg);
        }
        #[cfg(not(unix))]
        if self.is_running() {
            let _ = self.stop().await;
        }
    }

    /// At startup: a server host still running from an earlier manager. Picks its server up (console, log, gamemode,
    /// playlist) and keeps it going. Returns true when it did.
    #[cfg(unix)]
    pub async fn pick_up(self: &Arc<Self>) -> bool {
        let dir = self.run_dir();
        let Some(h) = read_json(&dir.join("host.json")) else { return false };
        let (host, pid) = (h["host"].as_i64().unwrap_or(0) as i32, h["server"].as_u64().unwrap_or(0) as u32);
        // SAFETY: signal 0 only checks that the processes exist.
        if host <= 0 || pid == 0 || read_json(&dir.join("exit.json")).is_some() || unsafe { libc::kill(host, 0) } != 0 || unsafe { libc::kill(pid as i32, 0) } != 0 {
            return false;
        }
        let run: Option<Run> = std::fs::read(dir.join("state.json")).ok().and_then(|b| serde_json::from_slice(&b).ok());
        let Some(mut run) = run.filter(|r| r.pid == pid) else { return false };
        run.rotation.next_at = None;
        run.rotation.warned = 0;
        self.open_server_log();
        self.touch_attached();
        let log_mark = self.inner.lock().unwrap().next_id;
        let what = run.plan.as_ref().map_or("no gamemode".to_string(), |p| p.preset_name.clone());
        let map = run.map.clone();
        {
            let mut g = self.inner.lock().unwrap();
            g.run = Some(run);
            g.last_exit = None;
            g.picked_up = now();
        }
        if let Err(e) = self.attach(pid, true).await {
            self.push("manager", format!("Could not pick up the running server: {e}"));
            self.inner.lock().unwrap().run = None;
            return false;
        }
        let msg = format!("Picked up the running server ({what} on {map}).");
        say_out(&msg);
        self.push("manager", msg);
        tokio::spawn(self.clone().rotate_loop(pid));
        tokio::spawn(self.clone().reapply_on_wake(pid, log_mark));
        tokio::spawn(self.clone().heartbeat(pid));
        true
    }

    /// Keeps the manager's and the server's output in <data>/logs/server-<time>.log (newest ten kept).
    fn open_server_log(&self) {
        let dir = self.data_dir.join("logs");
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        let _ = only_me(&dir, 0o700);
        let path = dir.join(format!("server-{}.log", now()));
        let file = File::create(&path).ok();
        if let Ok(rd) = std::fs::read_dir(&dir) {
            let mut old: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("server-") && n.ends_with(".log"))).collect();
            old.sort();
            let extra = old.len().saturating_sub(10);
            for p in old.into_iter().take(extra) {
                let _ = std::fs::remove_file(p);
            }
        }
        let mut g = self.inner.lock().unwrap();
        g.log_file = file;
        g.log_path = Some(path);
    }

    /// Game updates replace gameinfo.gi, so the Metamod line is checked on every start; the switch turns it on or off.
    fn prepare_capture(&self, cfg: &ServerConfig) {
        let csgo = crate::addons::csgo_dir(&cfg.install_dir);
        let ready = crate::addons::installed(&csgo);
        if !ready && !cfg.capture {
            return;
        }
        if !ready {
            // Not installed: only make sure a stale Metamod line cannot point at missing files.
            if let Err(e) = crate::addons::sync_gameinfo(&csgo, false) { self.push("manager", e); }
            return;
        }
        match crate::addons::sync_gameinfo(&csgo, cfg.capture) {
            Ok(Some(m)) => self.push("manager", m),
            Ok(None) => {}
            Err(e) => self.push("manager", format!("Lineup capture: {e}")),
        }
        if cfg.capture {
            self.sync_plugin_files(cfg);
            self.push("manager", format!("Lineup capture on: throws go to {}/api/throw ({})", self.manager_url, if cfg.capture_open { "every player can record" } else { "admins can record" }));
        }
    }

    /// Writes the plugin's config (manager URL, token, who may record) and the admin list into the server files.
    fn sync_plugin_files(&self, cfg: &ServerConfig) {
        let csgo = crate::addons::csgo_dir(&cfg.install_dir);
        match crate::addons::update_plugin(&csgo, &self.data_dir) {
            Ok(Some(m)) => self.push("manager", m),
            Ok(None) => {}
            Err(e) => self.push("manager", format!("Lineup capture: {e}")),
        }
        if let Err(e) = crate::addons::write_plugin_config(&csgo, &self.manager_url, self.token.as_deref(), !cfg.capture_open) {
            self.push("manager", format!("Lineup capture: {e}"));
        }
        let admins = self.inner.lock().unwrap().admins.clone();
        if let Err(e) = crate::addons::write_admins(&csgo, &admins) {
            self.push("manager", format!("Admins: {e}"));
        }
        if let Err(e) = crate::addons::write_access(&csgo, cfg.private, &admins) {
            self.push("manager", format!("Private server: {e}"));
        }
    }

    // ---------------------------------------------------------------- players and admins

    /// Called by the plugin with everyone on the server.
    pub fn set_players(&self, v: &Value) -> Result<(), String> {
        let players = v.get("players").and_then(Value::as_array).ok_or("players must be a list")?;
        if players.len() > 128 {
            return Err("too many players".into());
        }
        let clean: Vec<Value> = players
            .iter()
            .filter_map(|p| {
                let sid = p.get("steamid").and_then(Value::as_str).filter(|s| crate::addons::valid_steamid(s))?;
                let name: String = p.get("name").and_then(Value::as_str).unwrap_or("").chars().filter(|c| !c.is_control()).take(64).collect();
                Some(json!({
                    "steamid": sid, "name": name,
                    "canRecord": p.get("canRecord").and_then(Value::as_bool).unwrap_or(false),
                    "recording": p.get("recording").and_then(Value::as_str).filter(|r| ["off", "once", "all"].contains(r)).unwrap_or("off"),
                }))
            })
            .collect();
        let map: String = v.get("map").and_then(Value::as_str).unwrap_or("").chars().filter(|c| c.is_ascii_graphic()).take(80).collect();
        // Players a private server kicked (newest last), so the host can let them in.
        let away: Vec<Value> = v.get("turnedAway").and_then(Value::as_array).map(|l| l.iter().rev().take(20).rev().filter_map(|p| {
            let sid = p.get("steamid").and_then(Value::as_str).filter(|s| crate::addons::valid_steamid(s))?;
            let name: String = p.get("name").and_then(Value::as_str).unwrap_or("").chars().filter(|c| !c.is_control()).take(64).collect();
            Some(json!({ "steamid": sid, "name": name, "at": p.get("at").and_then(Value::as_u64).unwrap_or(0) }))
        }).collect()).unwrap_or_default();
        self.inner.lock().unwrap().players = json!({ "map": map, "list": clean, "turnedAway": away, "at": now() });
        Ok(())
    }

    /// Human players the plugin last reported.
    pub fn humans(&self) -> usize {
        let g = self.inner.lock().unwrap();
        if g.run.is_none() {
            return 0;
        }
        g.players.get("list").and_then(Value::as_array).map_or(0, |l| l.len())
    }

    pub fn current_map(&self) -> Option<String> {
        self.inner.lock().unwrap().run.as_ref().map(|r| r.map.clone())
    }

    /// `item`: `{lineup}` or `{jump}`.
    pub fn set_goto(&self, map: &str, item: Value) {
        self.inner.lock().unwrap().goto = Some(Goto { map: map.into(), item, until: now() + GOTO_SECS });
    }

    /// The pending "Go to" for the plugin: `{map, lineup}` or `{map, jump}`, or null.
    pub fn goto(&self) -> Value {
        let mut g = self.inner.lock().unwrap();
        if g.goto.as_ref().is_some_and(|x| x.until < now()) {
            g.goto = None;
        }
        g.goto.as_ref().map_or(json!(null), |x| {
            let mut out = x.item.clone();
            out["map"] = json!(x.map);
            out
        })
    }

    pub fn clear_goto(&self) {
        self.inner.lock().unwrap().goto = None;
    }

    pub async fn set_admin(&self, steamid: &str, name: Option<&str>, level: Option<&str>) -> Result<(), String> {
        if !crate::addons::valid_steamid(steamid) {
            return Err("steamid must be a SteamID64 (17 digits starting 7656119)".into());
        }
        let level = level.unwrap_or("lineups");
        if !["player", "lineups", "full"].contains(&level) {
            return Err("level must be player, lineups or full".into());
        }
        let name: String = name.unwrap_or("").chars().filter(|c| !c.is_control()).take(64).collect();
        self.update_admins(|list| match list.iter_mut().find(|a| a.steamid == steamid) {
            Some(a) => { a.level = level.into(); if !name.is_empty() { a.name = name.clone(); } }
            None => list.push(Admin { steamid: steamid.into(), name: name.clone(), level: level.into(), added: now() }),
        })
        .await
    }

    /// Writes the private server's list for the plugin and, while the server runs, has it check everyone already in.
    pub async fn sync_access(&self) -> Result<(), String> {
        let (admins, cfg, running) = {
            let g = self.inner.lock().unwrap();
            (g.admins.clone(), g.cfg.clone(), g.run.is_some())
        };
        crate::addons::write_access(&crate::addons::csgo_dir(&cfg.install_dir), cfg.private, &admins)?;
        if running && cfg.capture {
            let _ = self.write_stdin("css_cs2m_access").await;
        }
        Ok(())
    }

    pub async fn remove_admin(&self, steamid: &str) -> Result<(), String> {
        self.update_admins(|list| list.retain(|a| a.steamid != steamid)).await
    }

    async fn update_admins(&self, f: impl FnOnce(&mut Vec<Admin>)) -> Result<(), String> {
        let (admins, cfg, running) = {
            let mut g = self.inner.lock().unwrap();
            f(&mut g.admins);
            (g.admins.clone(), g.cfg.clone(), g.run.is_some())
        };
        let bytes = serde_json::to_vec_pretty(&admins).map_err(|e| e.to_string())?;
        let tmp = self.data_dir.join("admins.json.tmp");
        std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, self.data_dir.join("admins.json"))).map_err(|e| e.to_string())?;
        let csgo = crate::addons::csgo_dir(&cfg.install_dir);
        crate::addons::write_access(&csgo, cfg.private, &admins)?;
        if crate::addons::write_admins(&csgo, &admins)? && running && cfg.capture {
            // The plugin reloads them without a restart (it registers this command on the server console), then
            // checks everyone in against the list (someone taken off a private server's list leaves).
            let _ = self.write_stdin("css_cs2m_reload_admins").await;
            let _ = self.write_stdin("css_cs2m_access").await;
        }
        Ok(())
    }

    fn crash_hint(&self) -> Option<String> {
        let cfg = self.cfg();
        if cfg.capture && crate::addons::installed(&crate::addons::csgo_dir(&cfg.install_dir)) {
            return Some("The server stopped right after starting with lineup capture on. Game updates often break Metamod or CounterStrikeSharp until they are updated: switch Lineup capture off to start without them, or reinstall it to get the newest versions.".into());
        }
        if cfg!(target_os = "linux") && distro() == "nixos" {
            return Some("The server stopped right after starting. A NixOS forum thread reports CS2's server missing libraries even under steam-run; docs/platforms.md lists what to try (nix-ld, or a container).".into());
        }
        Some("The server stopped right after starting. The log above should say why.".into())
    }

    pub async fn stop(self: &Arc<Self>) -> Result<(), String> {
        let running = self.inner.lock().unwrap().run.as_ref().map(|r| r.pid);
        let pid = match running {
            Some(p) => p,
            None => {
                let leftover = !self.inner.lock().unwrap().leftover.is_empty();
                if leftover {
                    self.push("manager", "Stopping the server left from an earlier run of the manager.");
                    self.end_leftover().await;
                }
                return Ok(());
            }
        };
        self.push("manager", "Stopping the server...");
        self.inner.lock().unwrap().stopping = Some(pid);
        let _ = self.write_stdin("quit").await;
        if self.wait_stopped(6).await {
            return Ok(());
        }
        self.push("manager", "The server ignored quit; asking the process to end.");
        kill_tree(pid, true);
        if self.wait_stopped(3).await {
            return Ok(());
        }
        self.push("manager", "Forcing the process tree to stop.");
        kill_tree(pid, false);
        if self.wait_stopped(4).await { Ok(()) } else { Err("could not stop the server process".into()) }
    }

    /// At startup: a CS2 server still running from the install folder was left by an earlier run of the manager that
    /// was killed (it could not wait for its players). Stop it once nobody is on it.
    pub fn adopt_leftover(self: &Arc<Self>) {
        let pids = stray_servers(&self.cfg().install_dir);
        if pids.is_empty() {
            return;
        }
        self.inner.lock().unwrap().leftover = pids.clone();
        let msg = format!("A CS2 server from an earlier run of the manager is still running (pid {}): it stops when its last player leaves. Stop ends it now.", pids[0]);
        say_out(&msg);
        self.push("manager", msg);
        let hub = self.clone();
        tokio::spawn(async move {
            let mut silent = 0;
            loop {
                tokio::time::sleep(Duration::from_secs(5)).await;
                let dir = hub.cfg().install_dir;
                let still = tokio::task::spawn_blocking(move || stray_servers(&dir)).await.unwrap_or_default();
                if hub.inner.lock().unwrap().leftover.is_empty() {
                    return;   // Stop ended it
                }
                if still.is_empty() {
                    hub.inner.lock().unwrap().leftover.clear();
                    hub.push("manager", "The server from the earlier run has exited.");
                    return;
                }
                hub.inner.lock().unwrap().leftover = still;
                let port = hub.cfg().port;
                match tokio::task::spawn_blocking(move || a2s_humans(port)).await.ok().flatten() {
                    Some(0) => break,
                    Some(_) => silent = 0,
                    None => { silent += 1; if silent >= 3 { break; } }   // not answering for 15 s: nobody can be playing
                }
            }
            hub.push("manager", "Nobody is on the server from the earlier run any more: stopping it.");
            hub.end_leftover().await;
        });
    }

    async fn end_leftover(&self) {
        let pids = std::mem::take(&mut self.inner.lock().unwrap().leftover);
        let dir = self.cfg().install_dir;
        end_pids(&pids, true);
        for _ in 0..50 {
            tokio::time::sleep(Duration::from_millis(200)).await;
            if stray_servers(&dir).is_empty() {
                self.push("manager", "The server from the earlier run has stopped.");
                return;
            }
        }
        end_pids(&stray_servers(&dir), false);
        self.push("manager", "The server from the earlier run did not end; forced it to stop.");
    }

    async fn wait_stopped(&self, secs: u64) -> bool {
        for _ in 0..secs * 10 {
            if self.inner.lock().unwrap().run.is_none() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        self.inner.lock().unwrap().run.is_none()
    }

    async fn write_stdin(&self, line: &str) -> Result<(), String> {
        if self.rcon_exec(line).await {
            return Ok(());
        }
        let mut g = self.stdin.lock().await;
        let s = g.as_mut().ok_or("the server is not running")?;
        s.write_all(format!("{line}\n").as_bytes()).await.map_err(|e| e.to_string())?;
        s.flush().await.map_err(|e| e.to_string())
    }

    /// The preset the running server was started with.
    pub fn running_plan(&self) -> Option<Plan> {
        self.inner.lock().unwrap().run.as_ref().and_then(|r| r.plan.clone())
    }

    pub fn is_installing(&self) -> bool {
        self.inner.lock().unwrap().install.running
    }

    pub fn is_running(&self) -> bool {
        self.inner.lock().unwrap().run.is_some()
    }

    /// Records which preset Start uses. Saved with the profile.
    pub fn set_active_preset(&self, id: &str) -> Result<(), String> {
        let mut cfg = self.cfg();
        cfg.active_preset = id.to_string();
        self.save_cfg(cfg)
    }

    /// Why the running server cannot switch to `plan` without a restart, or None when it can.
    pub fn live_switch_blocker(&self, plan: &Plan) -> Option<String> {
        let g = self.inner.lock().unwrap();
        let r = g.run.as_ref()?;
        if plan.max_players > r.max_players {
            return Some(format!("it needs {} player slots and the server was started with {}", plan.max_players, r.max_players));
        }
        None
    }

    /// SharpTimer runs its config.cfg on map start, but takes its movement mode values in that same frame, so the
    /// values are also sent before the map changes. SharpTimer sets sv_timebetweenducks 0 while it removes crouch
    /// fatigue; a preset without SharpTimer gets CS2's default back.
    pub async fn send_sharptimer(&self, cfg: &ServerConfig, plan: &Plan) -> Result<(), String> {
        if !cfg.capture || !crate::addons::sharptimer_installed(&crate::addons::csgo_dir(&cfg.install_dir)) {
            return Ok(());
        }
        for (k, v) in crate::addons::sharptimer_values(plan.sharptimer, &plan.cvars) {
            if v.chars().all(|c| !matches!(c, '"' | ';' | '\n' | '\r')) {
                self.command(&crate::presets::cvar_line(&k, &v)).await?;
            }
        }
        if !plan.sharptimer && !plan.cvars.iter().any(|(k, _)| k == "sv_timebetweenducks") {
            self.command("sv_timebetweenducks 0.4").await?;
        }
        Ok(())
    }

    /// Switches the running server to another preset without a restart, so players stay connected: cvars the old
    /// preset set and the new one does not go back to their defaults (read from `differences`), the new config
    /// files are written, the game mode changes and the new preset's first map loads (its cfg runs on that load).
    pub async fn switch_live(self: &Arc<Self>, plan: Plan) -> Result<(), String> {
        let cfg = self.cfg();
        let old = self.running_plan();
        let mut plan = plan;
        let rotation = if plan.playlist.maps.is_empty() {
            Rotation::default()
        } else {
            let r = Rotation::new(&plan.playlist, if plan.from_playlist { "" } else { &plan.map });
            if plan.from_playlist {
                plan.map = r.maps[0].map.clone();
            }
            r
        };
        plan.map_alias = crate::presets::map_alias(&plan.map, &plan.playlist.maps);
        // While players change level the server counts as empty: hibernating then resets the settings just sent
        // (seen on a real server). No sleeping until everyone is back in. Waking up also undoes cvars sent just before it
        // (seen on a real server: a reset of sv_airaccelerate came back as the old value), so the new files are written and
        // the server is woken before anything else is sent.
        crate::presets::write_server_files(&cfg.install_dir, plan.alias(), Some(&plan))?;
        if self.command("sv_hibernate_when_empty 0").await.is_ok() {
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        // What the old preset set: its cvars and the first word of its command lines.
        let mut stale: Vec<String> = Vec::new();
        if let Some(o) = &old {
            let new: std::collections::HashSet<&str> = plan.cvars.iter().map(|(k, _)| k.as_str()).collect();
            // The lines a map vote adds (Plan::cfg) go with it.
            let voted = |p: &Plan| p.playlist.votes();
            let vote_lines = (voted(o) && !voted(&plan)).then_some(["mp_endmatch_votenextmap", "mp_match_restart_delay"]).into_iter().flatten();
            // And those of a versus draft; a vote that follows it sets its own.
            let (drafted, votes) = (o.playlist.drafts() && !plan.playlist.drafts(), voted(&plan));
            let draft_lines = crate::presets::DRAFT_LINES.iter().map(|(k, _)| *k).filter(|k| drafted && (!votes || *k == "mp_match_end_restart"));
            for k in o.cvars.iter().map(|(k, _)| k.as_str()).chain(o.commands.iter().filter_map(|c| c.split_whitespace().next())).chain(vote_lines).chain(draft_lines) {
                if crate::presets::valid_cvar_name(k) && !new.contains(k) && !stale.iter().any(|s| s == k) {
                    stale.push(k.to_string());
                }
            }
        }
        // Resets of earlier switches stay in the cfg (see Plan::resets) unless this preset sets the cvar itself.
        let mut resets: Vec<(String, String)> = old.as_ref().map(|o| o.resets.clone()).unwrap_or_default();
        resets.retain(|(k, _)| !plan.cvars.iter().any(|(c, _)| c == k) && !stale.contains(k));
        if old.as_ref().is_some_and(|o| o.sharptimer) && !plan.sharptimer && !plan.cvars.iter().any(|(k, _)| k == "sv_timebetweenducks") {
            resets.retain(|(k, _)| k != "sv_timebetweenducks");
            resets.push(("sv_timebetweenducks".into(), "0.4".into()));
        }
        if !stale.is_empty() {
            let defaults = self.cvar_defaults().await;
            let mut n = 0;
            for k in &stale {
                if let Some(d) = defaults.get(k) {
                    if d.chars().all(|c| !matches!(c, '"' | ';' | '\n' | '\r')) {
                        self.command(&format!("{k} \"{d}\"")).await?;
                        resets.push((k.clone(), d.clone()));
                        n += 1;
                    }
                }
            }
            if n > 0 {
                self.push("manager", format!("Switching gamemode: {n} setting{} of {} back to the default", if n == 1 { "" } else { "s" }, old.as_ref().map(|o| o.preset_name.as_str()).unwrap_or("the old preset")));
            }
        }
        plan.resets = resets;
        crate::presets::write_server_files(&cfg.install_dir, plan.alias(), Some(&plan))?;
        self.send_sharptimer(&cfg, &plan).await?;
        if let Some(c) = &plan.cheats {
            self.command(&format!("sv_cheats {c}")).await?;
        }
        let alias = plan.alias().to_string();
        self.send_game_mode(&alias).await?;
        self.push("manager", format!("Switching to gamemode {} ({}) on {}, players stay connected", plan.preset_name, plan.mode_name, plan.map));
        let change = plan.changelevel();
        let sleep = plan.cvars.iter().find(|(k, _)| k == "sv_hibernate_when_empty").map(|(_, v)| v.clone()).unwrap_or_else(|| "1".into());
        let (pid, mark) = {
            let mut g = self.inner.lock().unwrap();
            let mark = g.next_id;
            let r = g.run.as_mut().ok_or("the server is not running")?;
            r.map = plan.map.clone();
            r.rotation = rotation;
            r.plan = Some(plan);
            r.waiting.clear();
            r.next_alias = None;
            (r.pid, mark)
        };
        self.command(&change).await?;
        let hub = self.clone();
        tokio::spawn(async move {
            hub.check_game_mode(pid, mark, &alias, &change).await;
            hub.wait_loaded(pid, mark).await;
            if hub.inner.lock().unwrap().run.as_ref().map(|r| r.pid) == Some(pid) {
                let _ = hub.command(&format!("sv_hibernate_when_empty {sleep}")).await;
            }
        });
        Ok(())
    }

    /// Waits (at most two minutes) until no player who changed level since `mark` is still loading.
    async fn wait_loaded(&self, pid: u32, mark: u64) {
        for _ in 0..240 {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let g = self.inner.lock().unwrap();
            if g.run.as_ref().map(|r| r.pid) != Some(pid) {
                return;
            }
            let lines: Vec<&str> = g.log.iter().filter(|l| l.id >= mark && l.kind == "server").map(|l| l.text.as_str()).collect();
            if !clients_loading(&lines) {
                return;
            }
        }
    }

    /// An empty server hibernates, and hibernating resets every game setting to its default (the preset's infinite
    /// ammo, endless round...); nothing applies them again when a player joins (seen on a real server). When the server wakes,
    /// run the cfg files a map load runs, which end with the preset's cs2m/active.cfg.
    async fn reapply_on_wake(self: Arc<Self>, pid: u32, mark: u64) {
        let mut from = mark;
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let (woke, alias) = {
                let g = self.inner.lock().unwrap();
                let Some(r) = g.run.as_ref().filter(|r| r.pid == pid) else { return };
                let alias = r.plan.as_ref().map(|p| p.alias().to_string()).unwrap_or_else(|| g.cfg.game_alias.clone());
                let woke = g.log.iter().filter(|l| l.id >= from && l.kind == "server").any(|l| l.text.contains("Server waking up from hibernation"));
                from = g.next_id;
                (woke, alias)
            };
            if woke && GAME_ALIASES.contains(&alias.as_str()) {
                self.push("manager", "The server woke up: applying the gamemode's settings again");
                for f in ["server.cfg".to_string(), format!("{}.cfg", mode_cfg(&alias)), format!("{}_server.cfg", mode_cfg(&alias))] {
                    let _ = self.command(&format!("exec {f}")).await;
                }
            }
        }
    }

    async fn send_game_mode(&self, alias: &str) -> Result<(), String> {
        for (k, v) in game_type_lines(alias) {
            self.command(&format!("{k} {v}")).await?;
        }
        Ok(())
    }

    /// Leaving a Workshop map, unmounting the addon puts the game mode back to the launch one (seen on a real server; from
    /// a stock map it works). server.cfg sets it again in time (presets::write_server_files) and runs the right gamemode cfg.
    /// Should a map load without that cfg all the same, wait until the players have finished loading (a second change
    /// while a client still loads drops it: NETWORK_DISCONNECT_CREATE_SERVER_FAILED), then set the mode and load again.
    async fn check_game_mode(&self, pid: u32, mark: u64, alias: &str, change: &str) {
        let want = format!("execing {}.cfg", mode_cfg(alias));
        let mut wrong: Option<String> = None;
        let (mut waited, mut first) = (0, true);
        for _ in 0..360 {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let (seen, right, loading) = {
                let g = self.inner.lock().unwrap();
                if g.run.as_ref().map(|r| r.pid) != Some(pid) {
                    return;
                }
                let lines: Vec<&str> = g.log.iter().filter(|l| l.id >= mark && l.kind == "server").map(|l| l.text.as_str()).collect();
                let seen = lines.iter().find(|t| t.starts_with("execing gamemode_") && !t.contains("_server.cfg")).map(|t| t.trim_end().to_string());
                (seen, lines.iter().any(|t| t.trim_end() == want), clients_loading(&lines))
            };
            match (&seen, &wrong) {
                (Some(_), _) if right => return,
                (Some(_), None) if first => first = false,   // the right one may be the next line
                (Some(t), None) => {
                    self.push("manager", format!("The map loaded in the old game mode ({t}); loading it again as {alias} once the players are in"));
                    wrong = Some(t.clone());
                }
                _ => {}
            }
            if wrong.is_some() {
                waited += 1;
            }
            if wrong.is_some() && (!loading || waited > 120) {
                let _ = self.command("say Switching game mode: the map loads once more").await;
                tokio::time::sleep(Duration::from_secs(2)).await;
                if self.send_game_mode(alias).await.is_ok() {
                    let _ = self.command(change).await;
                }
                return;
            }
        }
    }

    /// The defaults of cvars that are not at theirs now, and of the plugin's.
    pub async fn cvar_defaults(&self) -> std::collections::HashMap<String, String> {
        let mut defaults = self.cvar_differences().await;
        for (k, v) in PLUGIN_CVARS.iter() {
            defaults.entry(k.to_string()).or_insert(v.to_string());
        }
        defaults
    }

    /// Sends `differences` and reads the table from the log: name -> default (empty when the server did not answer).
    async fn cvar_differences(&self) -> std::collections::HashMap<String, String> {
        let mark = self.inner.lock().unwrap().next_id;
        if self.command("differences").await.is_err() {
            return Default::default();
        }
        let (mut seen, mut quiet) = (0, 0);
        for _ in 0..30 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let n = self.inner.lock().unwrap().next_id;
            if n == seen && seen > mark + 2 {
                quiet += 1;
                if quiet >= 3 {
                    break;
                }
            } else {
                quiet = 0;
            }
            seen = n;
        }
        let lines: Vec<String> = self.inner.lock().unwrap().log.iter().filter(|l| l.id >= mark && l.kind == "server").map(|l| l.text.clone()).collect();
        parse_differences(&lines)
    }

    /// After the running preset (or its rules) changed: rewrite its cfg (used at the next map load), send the live lines
    /// and remember what waits for a map change or a restart. `resets`: cvars nothing sets any more, with the default.
    pub async fn apply_live(&self, plan: Plan, changes: &Changes, resets: Vec<(String, String)>) -> Result<(), String> {
        let cfg = self.cfg();
        let mut plan = plan;
        let mut next_alias = None;
        if let Some(old) = self.running_plan() {
            let mut all = old.resets;
            all.retain(|(k, _)| !resets.iter().any(|(r, _)| r == k));
            all.extend(resets);
            all.retain(|(k, _)| !plan.cvars.iter().any(|(c, _)| c == k));
            plan.resets = all;
            plan.map_alias = old.map_alias;   // the map that is on keeps its type
            if plan.game_alias != old.game_alias {
                next_alias = Some(std::mem::replace(&mut plan.game_alias, old.game_alias));
            }
        }
        crate::presets::write_server_files(&cfg.install_dir, plan.alias(), Some(&plan))?;
        if let Some(r) = self.inner.lock().unwrap().run.as_mut() {
            let old = r.plan.as_ref().map(|p| p.playlist.clone()).unwrap_or_default();
            if old != plan.playlist {
                r.rotation.update(&old, &plan.playlist, &r.map);
            }
            r.plan = Some(plan);
            r.next_alias = next_alias;
            r.note_changes(changes);
        }
        let console = &changes.console;
        for line in console {
            self.command(line).await?;
        }
        if let Some(p) = self.running_plan() {
            self.send_sharptimer(&cfg, &p).await?;
        }
        Ok(())
    }

    /// Saved changes that wait for a map change or a restart.
    pub fn waiting(&self) -> Value {
        self.inner.lock().unwrap().run.as_ref().map_or(json!([]), waiting_json)
    }

    // ---------------------------------------------------------------- playlist

    /// The playlist of the running server, for the UI and the plugin's !maps menu.
    pub fn playlist(&self) -> Value {
        let g = self.inner.lock().unwrap();
        match g.run.as_ref() {
            None => json!(null),
            Some(r) => {
                let ro = &r.rotation;
                json!({
                    "map": r.map,
                    "maps": ro.maps,
                    "index": ro.index,
                    "next": ro.next().filter(|_| ro.maps.len() > 1),
                    "nextAt": ro.next_at.filter(|_| ro.maps.len() > 1),
                    "minutes": ro.minutes,
                    "matchEnd": ro.match_end,
                    "vote": ro.votes(),
                    "draft": ro.draft,
                    // The map that is on plays as another game type than its entry says now: it has to load again.
                    "stale": r.plan.as_ref().is_some_and(|p| {
                        crate::presets::map_alias(&r.map, &ro.maps).as_deref().unwrap_or(r.next_alias.as_deref().unwrap_or(&p.game_alias)) != p.alias()
                    }),
                })
            }
        }
    }

    /// The tournament settings of the gamemode that runs; None without one.
    pub fn tournament(&self) -> Option<crate::tournament::Settings> {
        self.inner.lock().unwrap().run.as_ref()?.plan.as_ref()?.playlist.tournament()
    }

    /// The page changed the tournament: the plugin fetches it again. `start` has it start with everyone on a side.
    pub async fn tell_tournament(&self, start: bool) -> Result<(), String> {
        self.write_stdin(if start { "css_cs2m_tournament start" } else { "css_cs2m_tournament" }).await
    }

    /// Reorders the running playlist (the Server tab's Map queue): `order` lists every entry's current index once, in
    /// the new order. The map playing keeps playing; only this run changes, the gamemode's saved order stays.
    pub fn reorder_queue(&self, order: &[usize]) -> Result<(), String> {
        let mut g = self.inner.lock().unwrap();
        let run = g.run.as_mut().ok_or("the server is not running")?;
        let ro = &mut run.rotation;
        let mut seen = vec![false; ro.maps.len()];
        if order.len() != ro.maps.len() || order.iter().any(|&i| i >= seen.len() || std::mem::replace(&mut seen[i], true)) {
            return Err("the order must list every map of the playlist once".into());
        }
        let maps: Vec<PlaylistMap> = order.iter().map(|&i| ro.maps[i].clone()).collect();
        // Playing a map that is not in the list: the first one of the new order is next.
        let listed = ro.maps.get(ro.index).is_some_and(|m| m.map == run.map);
        ro.index = if listed { order.iter().position(|&i| i == ro.index).unwrap_or(0) } else { order.len().saturating_sub(1) };
        ro.maps = maps;
        Ok(())
    }

    /// Changes map now: `None` = the next in the playlist, `Some(i)` = playlist entry i, or any map by name or ID.
    /// The timer for the next timed change starts again.
    pub async fn change_map(self: &Arc<Self>, index: Option<usize>, map: Option<&str>) -> Result<String, String> {
        let (target, label, mode, pid, mark) = {
            let mut g = self.inner.lock().unwrap();
            let mark = g.next_id;
            let run = g.run.as_mut().ok_or("the server is not running")?;
            let ro = &mut run.rotation;
            let (target, label) = match (index, map) {
                (_, Some(m)) => {
                    let m = m.trim();
                    if !crate::presets::valid_map(m) {
                        return Err("a map name (de_mirage) or a Workshop ID".into());
                    }
                    if let Some(i) = ro.maps.iter().position(|x| x.map == m) {
                        ro.index = i;
                    }
                    (m.to_string(), ro.maps.iter().find(|x| x.map == m).map(map_label).unwrap_or_else(|| m.to_string()))
                }
                (Some(i), None) => {
                    let e = ro.maps.get(i).ok_or("no such map in the playlist")?.clone();
                    ro.index = i;
                    (e.map.clone(), map_label(&e))
                }
                (None, None) => {
                    if ro.maps.is_empty() {
                        return Err("this preset has no playlist".into());
                    }
                    ro.index = (ro.index + 1) % ro.maps.len();
                    let e = ro.maps[ro.index].clone();
                    (e.map.clone(), map_label(&e))
                }
            };
            ro.next_at = (ro.minutes > 0).then(|| now() + ro.minutes as u64 * minute());
            ro.warned = 0;
            ro.vote_until = None;
            run.map = target.clone();
            run.map_loaded();
            let own = crate::presets::map_alias(&target, &run.rotation.maps);
            let next = run.next_alias.take();
            let mode = run.plan.as_mut().and_then(|p| {
                let was = p.alias().to_string();
                if let Some(a) = next {
                    p.game_alias = a;
                }
                p.map_alias = own;
                (p.alias() != was).then(|| p.clone())
            });
            (target, label, mode, run.pid, mark)
        };
        self.push("manager", format!("Changing map to {label}"));
        if let Some(p) = &mode {
            crate::presets::write_server_files(&self.cfg().install_dir, p.alias(), Some(p))?;
            self.send_game_mode(p.alias()).await?;
        }
        let change = changelevel(&target);
        self.command(&change).await?;
        if let Some(p) = mode {
            let hub = self.clone();
            tokio::spawn(async move { hub.check_game_mode(pid, mark, p.alias(), &change).await });
        }
        Ok(label)
    }

    /// The plugin saw a match end: with "change at match end" on, go to the next map after the scoreboard.
    pub fn match_ended(self: &Arc<Self>) {
        let pid = {
            let g = self.inner.lock().unwrap();
            match g.run.as_ref() {
                // With a vote the plugin asks the players and changes the map itself.
                Some(r) if r.rotation.match_end && !r.rotation.vote && !r.rotation.draft && r.rotation.maps.len() > 1 => r.pid,
                _ => return,
            }
        };
        let hub = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(8)).await;
            if hub.inner.lock().unwrap().run.as_ref().is_some_and(|r| r.pid == pid) {
                let _ = hub.change_map(None, None).await;
            }
        });
    }

    /// Waits for "logged on to Steam" in this run's output (at most 3 minutes), then sends host_workshop_map, unless
    /// the server stopped or someone changed the map meanwhile.
    async fn load_workshop_when_ready(self: Arc<Self>, pid: u32, mark: u64, id: String) {
        let still = |hub: &Self| hub.inner.lock().unwrap().run.as_ref().is_some_and(|r| r.pid == pid && r.map == id);
        let deadline = now() + 180;
        let mut ready = false;
        while now() < deadline {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if !still(&self) {
                return;
            }
            let g = self.inner.lock().unwrap();
            if g.log.iter().any(|l| l.id >= mark && l.kind == "server" && l.text.contains("logged on to Steam")) {
                ready = true;
                break;
            }
        }
        if !still(&self) {
            return;
        }
        if !ready {
            self.push("manager", "The server did not report a Steam logon in 3 minutes; trying the Workshop map anyway");
        }
        let _ = self.command(&changelevel(&id)).await;
    }

    /// Every few seconds while this server runs: warn players before a timed map change, then change.
    async fn rotate_loop(self: Arc<Self>, pid: u32) {
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            let say = {
                let mut g = self.inner.lock().unwrap();
                let Some(run) = g.run.as_mut().filter(|r| r.pid == pid) else { return };
                let ro = &mut run.rotation;
                let (Some(at), Some(next)) = (ro.next_at, ro.next().map(map_label)) else { continue };
                if ro.maps.len() < 2 {
                    continue;
                }
                let left = at.saturating_sub(now());
                let votes = ro.votes();
                if left == 0 && votes && ro.vote_until.is_none() {
                    // The plugin runs the vote and changes the map; without it (or on an empty server) the next map
                    // comes when the vote should have been over.
                    ro.vote_until = Some(now() + (ro.vote_seconds as u64 + 15) * minute() / 60);
                    Some("css_cs2m_vote".into())
                } else if left == 0 && ro.vote_until.is_some_and(|t| now() < t) {
                    continue;
                } else if left == 0 {
                    None
                } else if votes && left <= 10 && ro.warned < 2 {
                    ro.warned = 2;
                    Some(format!("say Vote for the next map in {left} seconds"))
                } else if votes && left <= 60 && ro.warned < 1 {
                    ro.warned = 1;
                    Some("say Vote for the next map in 1 minute".into())
                } else if votes {
                    continue;
                } else if left <= 10 && ro.warned < 2 {
                    ro.warned = 2;
                    Some(format!("say Next map: {} in {left} seconds", say_safe(&next)))
                } else if left <= 60 && ro.warned < 1 {
                    ro.warned = 1;
                    Some(format!("say Next map: {} in 1 minute", say_safe(&next)))
                } else {
                    continue;
                }
            };
            match say {
                Some(line) => { let _ = self.command(&line).await; }
                None => { let _ = self.change_map(None, None).await; }
            }
        }
    }

    pub async fn command(&self, cmd: &str) -> Result<(), String> {
        let c = cmd.trim();
        if c.is_empty() || c.len() > 300 || c.chars().any(|ch| ch.is_control()) {
            return Err("enter a single console command (at most 300 characters)".into());
        }
        self.write_stdin(c).await?;
        self.push("manager", format!("> {c}"));
        Ok(())
    }

    /// Linux: the HOME that SteamCMD and the server run with, `<data>/steam-home`. SteamCMD keeps its Steam root under
    /// HOME (nixpkgs' wrapper hard-codes $HOME/.local/share/Steam, steamcmd.sh writes ~/.steam links), which is the
    /// desktop Steam client's folder: a SteamCMD run inside steam-run rewrote the client's libraryfolders.vdf with a
    /// sandbox-only path (/run/host/usr) and the user's real libraries disappeared. A HOME of its own keeps it away.
    #[cfg(unix)]
    fn steam_home(&self) -> PathBuf {
        self.data_dir.join("steam-home")
    }

    fn own_home(&self, cmd: &mut Command) {
        #[cfg(unix)]
        {
            let h = self.steam_home();
            let _ = std::fs::create_dir_all(&h);
            cmd.env("HOME", &h);
        }
        #[cfg(not(unix))]
        let _ = cmd;
    }

    /// Linux: the server looks for steamclient.so in ~/.steam/sdk64 (Valve's troubleshooting note), ~ being the
    /// manager's own steam_home(). Link SteamCMD's copy there (or, read-only, the desktop client's as a last resort).
    #[cfg(unix)]
    fn ensure_sdk64(&self, cfg: &ServerConfig) -> Option<String> {
        let home = self.steam_home();
        let target = home.join(".steam/sdk64/steamclient.so");
        if target.exists() {
            return None;
        }
        let user = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| home.clone());
        let mut dirs: Vec<PathBuf> = vec![home.join(".local/share/Steam"), home.join(".steam/steamcmd"), self.data_dir.join("steamcmd")];
        let sc = if cfg.steamcmd.is_empty() { find_in_path("steamcmd") } else { Some(PathBuf::from(&cfg.steamcmd)) };
        if let Some(p) = sc {
            if let Some(d) = p.parent() { dirs.push(d.to_path_buf()); }
            if let Some(d) = p.canonicalize().ok().and_then(|c| c.parent().map(Path::to_path_buf)) { dirs.push(d); }
        }
        dirs.push(user.join(".local/share/Steam"));
        dirs.push(user.join(".steam/steam"));
        let found = dirs.iter().map(|d| d.join("linux64/steamclient.so")).find(|p| p.is_file())?;
        std::fs::create_dir_all(target.parent()?).ok()?;
        match std::os::unix::fs::symlink(&found, &target) {
            Ok(()) => Some(format!("Linked {} to {}", target.display(), found.display())),
            Err(e) => Some(format!("Could not link steamclient.so into ~/.steam/sdk64: {e}")),
        }
    }
}

/// Streams a process pipe into the log, splitting on both \n and \r (SteamCMD redraws progress with \r).
async fn pump<R: AsyncRead + Unpin>(hub: Arc<ServerHub>, mut r: R, kind: &'static str, track_progress: bool) {
    let mut buf = [0u8; 4096];
    let mut cur: Vec<u8> = Vec::new();
    loop {
        let n = match r.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        for &b in &buf[..n] {
            if b == b'\n' || b == b'\r' {
                emit(&hub, kind, track_progress, &mut cur);
            } else {
                cur.push(b);
            }
        }
    }
    emit(&hub, kind, track_progress, &mut cur);
}

fn emit(hub: &ServerHub, kind: &'static str, track_progress: bool, cur: &mut Vec<u8>) {
    if cur.is_empty() {
        return;
    }
    let text = strip_ansi(&String::from_utf8_lossy(cur)).trim().to_string();
    cur.clear();
    // CS2 on Windows without a console says this every frame (spawn_direct).
    if text.is_empty() || text == "CTextConsoleWin::GetLine: !GetNumberOfConsoleInputEvents" {
        return;
    }
    if track_progress {
        let mut g = hub.inner.lock().unwrap();
        if let Some((p, self_update)) = parse_progress(&text) {
            g.install.percent = Some(p);
            g.install.bytes = if self_update { None } else { parse_bytes(&text) };
            g.install.phase = if self_update { "updating SteamCMD".into() } else if text.contains("verifying") || text.contains("validating") { "verifying".into() } else if text.contains("committing") { "finishing".into() } else { "downloading".into() };
            // progress lines are frequent and repetitive: log a self-update every 10 percent, the install on each whole percent
            let whole = p.floor() as i32;
            let log_it = if self_update { whole >= g.install.logged + 10 || whole == 100 && g.install.logged != 100 } else { whole != g.install.logged };
            if log_it {
                g.install.logged = whole;
            }
            if !log_it {
                return;
            }
        }
        if g.install.last == text {
            return; // SteamCMD repeats lines such as "Extracting package..."
        }
        g.install.last = text.clone();
    }
    hub.push(kind, text);
}

/// "(1234 / 5678)" at the end of SteamCMD's progress line: bytes done and in all.
fn parse_bytes(line: &str) -> Option<(u64, u64)> {
    let inner = line.rsplit_once('(')?.1.split(')').next()?;
    let (a, b) = inner.split_once(" / ")?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

/// SteamCMD prints "Update state (0x61) downloading, progress: 12.34 (1234 / 5678)" while installing and
/// "[ 12%] Downloading update (1,234 of 5,678 KB)..." while updating itself. Returns (percent, is_self_update).
fn parse_progress(line: &str) -> Option<(f32, bool)> {
    if let Some(rest) = line.split("progress: ").nth(1) {
        return rest.split(|c: char| !(c.is_ascii_digit() || c == '.')).next()?.parse().ok().map(|p| (p, false));
    }
    let inner = line.strip_prefix('[')?.split("%]").next()?;
    if line.contains("%]") && line.contains("Downloading update") {
        return inner.trim().parse().ok().map(|p| (p, true));
    }
    None
}

fn download_steamcmd(dir: &Path, url: &str) -> Result<PathBuf, String> {
    use std::io::Read;
    let resp = crate::http::get(url).timeout(Duration::from_secs(180)).call().map_err(|e| format!("could not download SteamCMD from {url}: {e}"))?;
    let mut buf = Vec::new();
    resp.into_reader().take(200 * 1024 * 1024).read_to_end(&mut buf).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    {
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(buf)).map_err(|e| format!("SteamCMD download is not a zip file: {e}"))?;
        z.extract(dir).map_err(|e| e.to_string())?;
        let p = dir.join("steamcmd.exe");
        return if p.is_file() { Ok(p) } else { Err("steamcmd.exe was not in the download".into()) };
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let gz = flate2::read::GzDecoder::new(std::io::Cursor::new(buf));
        let mut ar = tar::Archive::new(gz);
        ar.set_preserve_permissions(true);
        ar.unpack(dir).map_err(|e| format!("could not unpack SteamCMD: {e}"))?;
        let p = dir.join("steamcmd.sh");
        if !p.is_file() {
            return Err("steamcmd.sh was not in the download".into());
        }
        for f in [p.clone(), dir.join("linux32/steamcmd")] {
            if let Ok(m) = std::fs::metadata(&f) {
                let mut perm = m.permissions();
                perm.set_mode(perm.mode() | 0o755);
                let _ = std::fs::set_permissions(&f, perm);
            }
        }
        Ok(p)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_steamcmd_progress_bytes() {
        let l = "Update state (0x61) downloading, progress: 12.34 (8411234567 / 68049944727)";
        assert_eq!(parse_progress(l), Some((12.34, false)));
        assert_eq!(parse_bytes(l), Some((8411234567, 68049944727)));
        assert_eq!(parse_bytes("[ 13%] Downloading update (7,816 of 41,429 KB)..."), None);
    }

    #[test]
    fn strips_console_escapes() {
        assert_eq!(strip_ansi("\u{1b}[0mHost activate\u{1b}[K"), "Host activate");
        assert_eq!(strip_ansi("\u{1b}]0;C:\\cs2.exe\u{7}\u{1b}[?25lSV:  Spawn Server\u{1b}[?25h"), "SV:  Spawn Server");
        assert_eq!(strip_ansi("\u{1b}]0;title\u{1b}\\ok"), "ok");
        // Wine's pseudo console, word by word
        assert_eq!(strip_ansi("\u{1b}[?25lg\u{1b}[?25h\u{1b}[?25lo\u{1b}[?25h\u{1b}[?25lt\u{1b}[?25h:\u{1b}[K\u{1b}[1Cstatus\u{1b}[3Cx"), "got: status   x");
    }

    use super::*;

    #[test]
    fn an_edited_playlist_merges_into_the_running_queue() {
        let pl = |names: &[&str], shuffle: bool| Playlist { maps: names.iter().map(|n| PlaylistMap { map: n.to_string(), title: String::new(), game_alias: None }).collect(), shuffle, minutes: 10, ..Default::default() };
        // The maps in the order they come up, from the current one (or the next, when the current one is not listed).
        let coming = |r: &Rotation, cur: &str| {
            let n = r.maps.len();
            let first = if r.maps[r.index].map == cur { r.index } else { r.index + 1 };
            (0..n).map(|k| r.maps[(first + k) % n].map.clone()).collect::<Vec<_>>().join(" ")
        };
        let old = pl(&["a", "b", "c"], false);
        let start = |cur: &str| { let mut r = Rotation::new(&old, cur); r.next_at = Some(77); r.warned = 1; r };
        // Not reordered: the saved order counts, and the time goes on.
        let mut r = start("b");
        r.update(&old, &pl(&["a", "b", "c", "d"], false), "b");
        assert_eq!((coming(&r, "b").as_str(), r.next_at, r.warned), ("b c d a", Some(77), 1));
        // Dragged for this run: that order stays and new maps come last; removed ones drop out.
        let mut r = start("b");
        r.maps.swap(0, 2);   // c b a: b, then a, then c
        r.update(&old, &pl(&["a", "b", "c", "d"], false), "b");
        assert_eq!(coming(&r, "b"), "b a c d");
        r.update(&pl(&["a", "b", "c", "d"], false), &pl(&["b", "c", "d"], false), "b");
        assert_eq!(coming(&r, "b"), "b c d");
        // A new order in the edit wins.
        r.update(&pl(&["b", "c", "d"], false), &pl(&["d", "c", "b"], false), "b");
        assert_eq!(coming(&r, "b"), "b d c");
        // The current map is removed: the one after it is next.
        let mut r = start("b");
        r.update(&old, &pl(&["a", "c"], false), "b");
        assert_eq!((coming(&r, "b").as_str(), r.next().unwrap().map.as_str()), ("c a", "c"));
        // A shuffled run is not shuffled again.
        let (sh, more) = (pl(&["a", "b", "c", "d", "e", "f"], true), pl(&["a", "b", "c", "d", "e", "f", "g"], true));
        let mut r = Rotation::new(&sh, "");
        let (cur, was) = (r.maps[0].map.clone(), coming(&r, &r.maps[0].map));
        r.update(&sh, &more, &cur);
        assert_eq!(coming(&r, &cur), format!("{was} g"));
        // Another time limit starts counting from now.
        let mut r = start("a");
        r.update(&old, &Playlist { minutes: 20, ..old.clone() }, "a");
        assert_ne!(r.next_at, Some(77));
    }

    /// A plugin cvar missing here stays as it was when the next gamemode does not set it (god mode, after Practice).
    #[test]
    fn every_plugin_cvar_has_its_default() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugin/CaptureThrows");
        let mut found = 0;
        for f in std::fs::read_dir(dir).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|e| e == "cs")) {
            for line in std::fs::read_to_string(f.path()).unwrap().lines().filter(|l| l.contains("FakeConVar<")) {
                let Some(at) = line.find("new(\"cs2m_") else { continue };
                let name = line[at + 5..].split('"').next().unwrap();
                let default = line.trim_end().trim_end_matches(");").rsplit(", ").next().unwrap().trim_matches('"');
                assert!(PLUGIN_CVARS.contains(&(name, default)), "{name} \"{default}\" is not in PLUGIN_CVARS");
                found += 1;
            }
        }
        assert_eq!(found, PLUGIN_CVARS.len(), "PLUGIN_CVARS has a cvar the plugin does not");
    }

    #[test]
    fn differences_table_gives_defaults() {
        let lines: Vec<String> = [
            "> differences",
            "name                      value    default  flags                  help text",
            "_________________________ ________ ________ ______________________ __________",
            "sv_infinite_ammo          1        0        game replicated        Players have infinite ammo",
            "bot_quota_mode            fill     normal   game                   Determines the type of quota.",
            "hostname                  My box            game",
            "Server is hibernating",
        ].iter().map(|s| s.to_string()).collect();
        let d = parse_differences(&lines);
        assert_eq!(d.get("sv_infinite_ammo").map(String::as_str), Some("0"));
        assert_eq!(d.get("bot_quota_mode").map(String::as_str), Some("normal"));
        assert_eq!(d.get("hostname").map(String::as_str), Some(""));
        assert_eq!(d.len(), 3);
        assert!(parse_differences(&["nothing".to_string()]).is_empty());
    }

    #[test]
    fn cvarlist_rows() {
        let l: Vec<String> = [
            "cvar list", "--------------",
            "mp_roundtime                                       : 1                : sv, nf, rep, release             : How many minutes each round takes.",
            "css_plugins                                        : cmd              : sv                               : Counter-Strike Sharp plugin options.",
            "--------------", "3 convars/concommands for [mp_roundt]",
        ].iter().map(|s| s.to_string()).collect();
        let v = parse_cvarlist(&l);
        assert_eq!(v, vec![json!(["css_plugins", "Counter-Strike Sharp plugin options.", "cmd"]), json!(["mp_roundtime", "How many minutes each round takes.", "1"])]);
    }

    #[test]
    fn a2s_reply_counts_humans() {
        let mut d = b"\xff\xff\xff\xffI\x11Name\x00de_dust2\x00csgo\x00Counter-Strike 2\x00\xda\x02".to_vec();
        d.extend_from_slice(&[5, 16, 2, b'd', b'l']);
        assert_eq!(a2s_info_humans(&d), Some(3));
        assert_eq!(a2s_info_humans(b"\xff\xff\xff\xffA1234"), None);
        assert_eq!(a2s_info_humans(&d[..20]), None);
    }

    #[test]
    fn map_change_in_the_log() {
        assert_eq!(map_changed_to("Host activate: Changelevel (de_dust2)"), Some("de_dust2"));
        assert_eq!(map_changed_to("Host activate: Loading (de_dust2)"), None);
        assert_eq!(map_changed_to("Host activate: Changelevel (a b)"), None);
    }

    #[test]
    fn says_which_map_failed_to_load() {
        let log = ["Loading map \"de_dust2\"", "CHostStateMgr::QueueNewRequest( Loading (de_dust2), 2 )", "Failed loading resource \"maps/de_dust2/world.vrman_c\" (ERROR_FILEOPEN: File not found)", "WARNING: RESOURCE_TYPE_WORLD resource 'maps/de_dust2/world.vwrld' (75B7C1EAF17528BB) requested but is not in the system. (Missing from from a manifest?)", "SV:  Server shutting down: NETWORK_DISCONNECT_CREATE_SERVER_FAILED (58)"];
        let cs2 = load_failure(log.iter().rev().copied(), "cs2");
        assert!(cs2.starts_with("CS2 could not load de_dust2: it could not read maps/de_dust2/world.vwrld"), "{cs2}");
        assert!(cs2.contains("game/csgo/maps/de_dust2.vpk"), "{cs2}");
        assert!(!load_failure(log.iter().rev().copied(), "download").contains(".vpk"));
        assert!(load_failure(["Loading map \"de_dust2\""].into_iter(), "cs2").contains("The lines above say why"));
    }

    #[test]
    fn players_loading_after_a_map_change() {
        let a = ["Client 0 'Cat pillar' signon state SIGNONSTATE_FULL -> SIGNONSTATE_CHANGELEVEL", "Client 0 'Cat pillar' signon state SIGNONSTATE_CHANGELEVEL -> SIGNONSTATE_CONNECTED"];
        assert!(clients_loading(&a));
        let b = [a[0], a[1], "Client 0 'Cat pillar' signon state SIGNONSTATE_SPAWN -> SIGNONSTATE_FULL", "Client 1 'Bob' signon state SIGNONSTATE_CONNECTED -> SIGNONSTATE_NONE"];
        assert!(!clients_loading(&b));
        assert!(!clients_loading(&["execing gamemode_casual.cfg"]));
    }
}
