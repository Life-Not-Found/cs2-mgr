//! Bots worth playing against: CS2's own Expert bots miss two shots of three. The server reads the skills of its bots from
//! `botprofile.db` as it starts, and only out of a .vpk (a loose file loses against pak01). So the manager's own file goes
//! into a pack of its own in `game/csgo/addons/cs2m-bots`, a search path in gameinfo.gi (addons.rs) ahead of the game's.

use std::path::Path;

/// The search path, next to Metamod's: that one is taken out again by Metamod as it loads.
pub const LINE: &str = "csgo/addons/cs2m-bots";
const PROFILES: &str = include_str!("../defaults/botprofile.db");

/// Writes the pack; true when it changed.
pub fn write(csgo: &Path) -> Result<bool, String> {
    let dir = csgo.join("addons/cs2m-bots");
    let path = dir.join("pak01_dir.vpk");
    let new = pack("db", "botprofile", PROFILES.as_bytes());
    if std::fs::read(&path).is_ok_and(|old| old == new) {
        return Ok(false);
    }
    let tmp = path.with_extension("vpk.cs2m-tmp");
    std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&tmp, &new)).and_then(|_| std::fs::rename(&tmp, &path)).map_err(|e| format!("could not write {}: {e}", path.display()))?;
    Ok(true)
}

/// A .vpk (version 1) with one file in its root: the index, then the file.
fn pack(ext: &str, name: &str, data: &[u8]) -> Vec<u8> {
    let mut tree = format!("{ext}\0 \0{name}\0").into_bytes();
    tree.extend(crc32(data).to_le_bytes());
    tree.extend(0u16.to_le_bytes()); // nothing of it in the index itself
    tree.extend(0x7fffu16.to_le_bytes()); // in this file, not in a numbered part
    tree.extend(0u32.to_le_bytes());
    tree.extend((data.len() as u32).to_le_bytes());
    tree.extend(0xffffu16.to_le_bytes());
    tree.extend([0, 0, 0]); // end of the names, the folders, the extensions
    let mut out = Vec::with_capacity(12 + tree.len() + data.len());
    out.extend(0x55aa_1234u32.to_le_bytes());
    out.extend(1u32.to_le_bytes());
    out.extend((tree.len() as u32).to_le_bytes());
    out.extend(tree);
    out.extend(data);
    out
}

fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |crc, b| (0..8).fold(crc ^ *b as u32, |c, _| (c >> 1) ^ (0xedb8_8320 & (c & 1).wrapping_neg())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_the_profiles() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        let p = pack("db", "botprofile", b"abc");
        assert!(p[12..].starts_with(b"db\0 \0botprofile\0"));
        assert!(p.ends_with(b"\0\0\0abc"));
        assert_eq!(u32::from_le_bytes(p[8..12].try_into().unwrap()) as usize, p.len() - 12 - 3);
    }

    #[test]
    fn every_level_has_enough_bots() {
        for level in ["Easy", "Normal", "Hard", "Expert"] {
            assert!(PROFILES.contains(&format!("Difficulty = {}", level.to_uppercase())));
            assert!(PROFILES.lines().filter(|l| l.starts_with(&format!("{level}+"))).count() >= 16, "{level}");
        }
        assert_eq!(PROFILES.lines().filter(|l| l.trim() == "End").count(), PROFILES.lines().filter(|l| l.starts_with(|c: char| c.is_ascii_uppercase()) && *l != "End").count());
    }

    #[test]
    fn writes_once() {
        let dir = std::env::temp_dir().join(format!("cs2m-bots-{}", std::process::id()));
        assert!(write(&dir).unwrap());
        assert!(!write(&dir).unwrap());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
