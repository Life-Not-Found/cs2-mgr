//! The server host (Linux and macOS): a small process, this same binary run as
//! `cs2-manager __host <run dir> -- <program> <args…>`, that owns the CS2 server so the manager can exit and start
//! again without stopping it.
//!
//! In `<data>/run/`:
//! - `host.json`  {host, server, port, started}: written once the server runs.
//! - `out.log`    everything the server prints (through a pseudo-terminal, so it is flushed line by line). The manager
//!   tails it.
//! - `cmd`        a FIFO: each line written to it goes to the server's console. The host keeps it open for reading
//!   and writing itself, so it never sees end of file when a manager goes away.
//! - `attached`   touched every two seconds by a running manager. When no manager was seen for GRACE seconds (a
//!   manager that closes removes it; the grace still runs, so a restart finds the server) the host asks Steam's server query who is on, and quits the server once nobody
//!   is (or nothing answers three times in a row).
//! - `exit.json`  {code}: written when the server has exited; the host then ends.
//! - `state.json` written by the manager (its gamemode, map and playlist), so a manager that starts later can pick
//!   the server up.

use std::{
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime},
};

/// Seconds without a manager before the host looks after the server itself.
fn grace() -> u64 {
    std::env::var("CS2M_HOST_GRACE").ok().and_then(|v| v.parse().ok()).unwrap_or(6)
}

fn note(run: &Path, msg: &str) {
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(run.join("host.log")) {
        let t = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let _ = writeln!(f, "{t} {msg}");
    }
}

fn write_json(path: &Path, v: &serde_json::Value) {
    let tmp = path.with_extension("tmp");
    if fs::write(&tmp, v.to_string()).is_ok() {
        let _ = fs::rename(&tmp, path);
    }
}

/// Seconds since the manager last touched `attached`; None when it is gone.
fn manager_age(run: &Path) -> Option<u64> {
    let m = fs::metadata(run.join("attached")).ok()?.modified().ok()?;
    Some(m.elapsed().map_or(0, |d| d.as_secs()))
}

pub fn main(args: &[String]) -> i32 {
    let (Some(run), Some("--"), Some(prog)) = (args.first(), args.get(1).map(String::as_str), args.get(2)) else {
        eprintln!("usage: cs2-manager __host <run dir> -- <program> [args…]");
        return 2;
    };
    let run = PathBuf::from(run);
    match host(&run, prog, &args[3..]) {
        Ok(code) => {
            write_json(&run.join("exit.json"), &serde_json::json!({ "code": code }));
            0
        }
        Err(e) => {
            note(&run, &format!("could not start the server: {e}"));
            write_json(&run.join("exit.json"), &serde_json::json!({ "code": null, "error": e }));
            1
        }
    }
}

fn host(run: &Path, prog: &str, args: &[String]) -> Result<Option<i32>, String> {
    use std::os::unix::process::CommandExt;
    fs::create_dir_all(run).map_err(|e| e.to_string())?;
    let fifo = run.join("cmd");
    let _ = fs::remove_file(&fifo);
    let c = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())?;
    // SAFETY: mkfifo only creates a file from a valid C string.
    if unsafe { libc::mkfifo(c.as_ptr(), 0o600) } != 0 {
        return Err(format!("mkfifo {}: {}", fifo.display(), std::io::Error::last_os_error()));
    }
    let cmd_in = OpenOptions::new().read(true).write(true).open(&fifo).map_err(|e| e.to_string())?;
    let mut out = File::create(run.join("out.log")).map_err(|e| e.to_string())?;

    let mut cmd = Command::new(prog);
    cmd.args(args).stdin(Stdio::piped()).process_group(0);
    let pty = if std::env::var_os("CS2M_NO_PTY").is_none() { crate::servers::open_pty() } else { None };
    let master = match pty {
        Some((master, slave)) => {
            let (a, b) = (slave.try_clone().map_err(|e| e.to_string())?, slave);
            cmd.stdout(Stdio::from(a)).stderr(Stdio::from(b));
            Some(master)
        }
        None => {
            cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
            None
        }
    };
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    drop(cmd);   // the slave ends: only the server holds the terminal now
    let server = child.id() as i32;
    let port: u16 = std::env::var("CS2M_HOST_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(27015);

    // output -> out.log
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    let mut readers: Vec<Box<dyn Read + Send>> = Vec::new();
    if let Some(m) = master { readers.push(Box::new(m)); }
    if let Some(s) = child.stdout.take() { readers.push(Box::new(s)); }
    if let Some(s) = child.stderr.take() { readers.push(Box::new(s)); }
    for mut r in readers {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            while let Ok(n) = r.read(&mut buf) {
                if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
    }
    drop(tx);
    let writer = std::thread::spawn(move || {
        for chunk in rx {
            let _ = out.write_all(&chunk);
            let _ = out.flush();
        }
    });

    // cmd FIFO -> the server's console
    let stdin = Arc::new(Mutex::new(child.stdin.take()));
    {
        let stdin = stdin.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(cmd_in).lines() {
                let Ok(line) = line else { break };
                if let Some(s) = stdin.lock().unwrap().as_mut() {
                    let _ = writeln!(s, "{line}");
                    let _ = s.flush();
                }
            }
        });
    }
    let started = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    write_json(&run.join("host.json"), &serde_json::json!({ "host": std::process::id(), "server": server, "port": port, "started": started }));

    // Look after the server while no manager does.
    let mut last_check = Instant::now() - Duration::from_secs(60);
    let mut silent = 0;
    let mut quit_at: Option<Instant> = None;
    let mut alone = false;
    // When a manager was last seen: a manager that closes removes `attached`, and a restart must still find the
    // server, so the grace runs from here, not from the file going away.
    let mut seen = Instant::now();
    let status = loop {
        if let Ok(Some(st)) = child.try_wait() {
            break Some(st);
        }
        std::thread::sleep(Duration::from_millis(500));
        if let Some(a) = manager_age(run).filter(|&a| a <= grace()) {
            seen = seen.max(Instant::now().checked_sub(Duration::from_secs(a)).unwrap_or(seen));
        }
        let gone = seen.elapsed().as_secs() > grace();
        if gone != alone {
            alone = gone;
            note(run, if gone { "no manager: the server stops once nobody is on it" } else { "a manager is back" });
            silent = 0;
            quit_at = None;
        }
        if !alone {
            continue;
        }
        if let Some(t) = quit_at {
            let waited = t.elapsed().as_secs();
            // SAFETY: kill only sends a signal to the server's own process group.
            if waited >= 25 {
                unsafe { libc::kill(-server, libc::SIGKILL); }
            } else if waited >= 15 {
                unsafe { libc::kill(-server, libc::SIGTERM); }
            }
            continue;
        }
        if last_check.elapsed() < Duration::from_secs(5) {
            continue;
        }
        last_check = Instant::now();
        let empty = match crate::servers::a2s_humans(port) {
            Some(0) => true,
            Some(_) => { silent = 0; false }
            None => { silent += 1; silent >= 3 }
        };
        if empty {
            note(run, "nobody is on and no manager is running: quitting the server");
            if let Some(s) = stdin.lock().unwrap().as_mut() {
                let _ = writeln!(s, "quit");
                let _ = s.flush();
            }
            quit_at = Some(Instant::now());
        }
    };
    // SAFETY: sweep whatever the server left in its process group.
    unsafe { libc::kill(-server, libc::SIGKILL); }
    let _ = writer.join();
    let _ = fs::remove_file(&fifo);
    Ok(status.and_then(|s| s.code()))
}
