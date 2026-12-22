//! Source RCON (Valve's remote console over TCP, on the game port with -usercon) to a server on this PC. On Windows
//! the manager sends console commands this way: CS2's Windows server is a windowed program and reads typed commands
//! only from a console of its own, which neither pipes nor a pseudo console give it reliably (real Windows PC, 2026-12-22).
//! Each start gets a new random password; replies arrive as server output.
//!
//! Packet: size (i32, the bytes after it), id (i32), type (i32), body, NUL, NUL; little-endian. Types: 3 log in,
//! 2 run a command (and, from the server, the login answer), 0 command output. A login answer with id -1 = refused.

use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::TcpStream;
use tokio::sync::mpsc::UnboundedSender;

const LOGIN: i32 = 3;
const COMMAND: i32 = 2;
const OUTPUT: i32 = 0;

pub enum Error {
    /// Nothing listening yet (the server is still starting), or it went away.
    Unreachable,
    /// The server refused the password: stop trying (it bans an address after repeated failures).
    Refused,
}

pub struct Rcon {
    w: OwnedWriteHalf,
    next: i32,
}

/// Logs in to 127.0.0.1:`port`; command output then goes to `out` as it arrives.
pub async fn connect(addr: std::net::SocketAddr, password: &str, out: UnboundedSender<String>) -> Result<Rcon, Error> {
    let s = tokio::time::timeout(Duration::from_secs(1), TcpStream::connect(addr)).await.map_err(|_| Error::Unreachable)?.map_err(|_| Error::Unreachable)?;
    let _ = s.set_nodelay(true);
    let (mut r, mut w) = s.into_split();
    write_packet(&mut w, 1, LOGIN, password).await.map_err(|_| Error::Unreachable)?;
    loop {
        let (id, kind, _) = tokio::time::timeout(Duration::from_secs(3), read_packet(&mut r)).await.map_err(|_| Error::Unreachable)?.map_err(|_| Error::Unreachable)?;
        if kind == COMMAND {
            if id == -1 {
                return Err(Error::Refused);
            }
            break;
        }
    }
    tokio::spawn(async move {
        while let Ok((_, kind, body)) = read_packet(&mut r).await {
            if kind == OUTPUT && !body.trim().is_empty() && out.send(body).is_err() {
                break;
            }
        }
    });
    Ok(Rcon { w, next: 10 })
}

impl Rcon {
    /// Sends one command; its output comes through the channel given to `connect`.
    pub async fn exec(&mut self, command: &str) -> std::io::Result<()> {
        self.next = self.next.wrapping_add(1).max(10);
        write_packet(&mut self.w, self.next, COMMAND, command).await
    }
}

async fn write_packet(w: &mut OwnedWriteHalf, id: i32, kind: i32, body: &str) -> std::io::Result<()> {
    let b = body.as_bytes();
    let mut p = Vec::with_capacity(b.len() + 14);
    p.extend(((b.len() + 10) as i32).to_le_bytes());
    p.extend(id.to_le_bytes());
    p.extend(kind.to_le_bytes());
    p.extend(b);
    p.extend([0, 0]);
    w.write_all(&p).await?;
    w.flush().await
}

async fn read_packet(r: &mut OwnedReadHalf) -> std::io::Result<(i32, i32, String)> {
    let size = r.read_i32_le().await?;
    if !(10..=4 << 20).contains(&size) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "bad RCON packet size"));
    }
    let mut buf = vec![0u8; size as usize];
    r.read_exact(&mut buf).await?;
    let id = i32::from_le_bytes(buf[0..4].try_into().unwrap());
    let kind = i32::from_le_bytes(buf[4..8].try_into().unwrap());
    let body = String::from_utf8_lossy(&buf[8..buf.len() - 2]).to_string();
    Ok((id, kind, body))
}

/// A password nobody can guess: 32 hex digits from the system's randomly keyed hasher, the time and a counter.
pub fn new_password() -> String {
    use sha2::{Digest, Sha256};
    use std::hash::{BuildHasher, Hasher};
    let mut h = Sha256::new();
    for i in 0..4u64 {
        let mut x = std::collections::hash_map::RandomState::new().build_hasher();
        x.write_u64(i);
        x.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
        x.write_u32(std::process::id());
        h.update(x.finish().to_le_bytes());
    }
    h.finalize().iter().take(16).map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn logs_in_runs_commands_and_reads_output() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (s, _) = l.accept().await.unwrap();
            let (mut r, mut w) = s.into_split();
            let (id, kind, pw) = read_packet(&mut r).await.unwrap();
            assert_eq!(kind, LOGIN);
            write_packet(&mut w, id, OUTPUT, "").await.unwrap();
            write_packet(&mut w, if pw == "secret" { id } else { -1 }, COMMAND, "").await.unwrap();
            while let Ok((id, _, cmd)) = read_packet(&mut r).await {
                write_packet(&mut w, id, OUTPUT, &format!("got: {cmd}\n")).await.unwrap();
            }
        });
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut c = connect(([127, 0, 0, 1], port).into(), "secret", tx).await.ok().expect("logs in");
        c.exec("status").await.unwrap();
        assert_eq!(rx.recv().await.unwrap(), "got: status\n");
        assert!(matches!(connect(([127, 0, 0, 1], 1).into(), "x", tokio::sync::mpsc::unbounded_channel().0).await, Err(Error::Unreachable)));
        let p = new_password();
        assert!(p.len() == 32 && p != new_password());
    }
}
