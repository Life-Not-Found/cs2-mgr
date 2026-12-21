//! Plain files in the data directory. Writes go to a temp file first and are renamed into place,
//! so a crash never leaves a half written db.json. Swap this for SQLite later without touching the API layer.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Clone)]
pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn open(dir: &Path) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        Ok(Self { dir: dir.to_path_buf() })
    }

    pub fn read_sync(&self, name: &str) -> Option<Vec<u8>> {
        std::fs::read(self.dir.join(name)).ok()
    }

    pub async fn read(&self, name: &str) -> std::io::Result<Option<Vec<u8>>> {
        match tokio::fs::read(self.dir.join(name)).await {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub async fn write(&self, name: &str, bytes: &[u8]) -> std::io::Result<()> {
        let tmp = self.dir.join(format!("{name}.tmp"));
        tokio::fs::write(&tmp, bytes).await?;
        tokio::fs::rename(&tmp, self.dir.join(name)).await
    }

    /// Keep a copy of `name` as `name.bak`, refreshed at most every `min_age`.
    pub async fn backup(&self, name: &str, min_age: Duration) {
        let (src, dst) = (self.dir.join(name), self.dir.join(format!("{name}.bak")));
        if tokio::fs::metadata(&src).await.is_err() {
            return;
        }
        let stale = match tokio::fs::metadata(&dst).await.and_then(|m| m.modified()) {
            Ok(t) => t.elapsed().map(|e| e >= min_age).unwrap_or(true),
            Err(_) => true,
        };
        if stale {
            let _ = tokio::fs::copy(&src, &dst).await;
        }
    }
}
