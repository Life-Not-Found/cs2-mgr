//! Bomb damage for the plugin's /bomb display. CS2 bakes each map's bomb damage into
//! maps/<map>/baked_bomb_damage.vdata_c inside the map's vpk (KV3 v5, generic_data_type CS2_BOMB_DAMAGE_DATA):
//! per bomb site its box and the value where the damage is exactly 100, a grid of points (10 units apart, a few units
//! over the floor) and per point and site a 4-byte value whose low 16 bits give the damage. The damage depends only on
//! where the player stands and on which site the bomb is, not where in the site (measured with bots). The formula is the
//! server's own (libserver.so, the function that reads these values): see `damage`. The other 16 bits are the yaw
//! and pitch (bytes, / 255 * 360) of the pressure wave's direction there; the plugin turns the damage by how the player
//! faces it (BombView.cs Felt).
//!
//! GET /api/bombdamage/{map} serves the points and the damage of each per site; the plugin draws it (BombView.cs).

use crate::s2::{f32_at, u16_at, u32_at};
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub struct Site {
    pub mins: [f32; 3],
    pub maxs: [f32; 3],
    /// The value where the damage is exactly 100.
    pub at100: f32,
}

pub struct Data {
    pub sites: Vec<Site>,
    pub points: Vec<[i16; 3]>,
    /// Per site, the damage at each point (0-255, the game clamps it to a byte).
    pub damage: Vec<Vec<u8>>,
    /// Per site, the wave's yaw and pitch byte at each point (two bytes a point).
    pub dirs: Vec<Vec<u8>>,
}

/// The server's formula (libserver.so): 0 = right by the bomb, exactly 100; up to 1800 the damage is 100 * at100 / v;
/// beyond, it falls 1 for every 18 and is 0 at at100 + 1800. Cut to a whole number and kept within 0-255.
pub fn damage_exact(v: u16, at100: f32) -> f32 {
    if v == 0 {
        return 100.0;
    }
    let v = v as f32;
    let den = if v <= 1800.0 { v } else { 1800.0 };
    100.0 - 100.0 * (v - at100) / den
}

/// What the game hands on: a whole number, 0-255.
fn byte(x: f32) -> u8 {
    x.clamp(0.0, 255.0) as u8
}

fn damage(v: u16, at100: f32) -> u8 {
    byte(damage_exact(v, at100))
}

/// The DATA block of a compiled resource (.vdata_c).
fn data_block(file: &[u8]) -> Result<&[u8], String> {
    let first = 8 + u32_at(file, 8).ok_or("not a resource file")? as usize;
    let count = u32_at(file, 12).ok_or("not a resource file")? as usize;
    for k in 0..count.min(64) {
        let at = first + k * 12;
        if file.get(at..at + 4) == Some(b"DATA") {
            let off = at + 4 + u32_at(file, at + 4).ok_or("bad block table")? as usize;
            let size = u32_at(file, at + 8).ok_or("bad block table")? as usize;
            return file.get(off..off + size).ok_or_else(|| "DATA block outside the file".into());
        }
    }
    Err("no DATA block".into())
}

/// The binary blobs of a KV3 v5 block (zstd), in the order they appear in it.
fn kv3_blobs(block: &[u8]) -> Result<Vec<Vec<u8>>, String> {
    if u32_at(block, 0) != Some(0x4B56_3305) {
        return Err("not KV3 version 5".into());
    }
    if u32_at(block, 20) != Some(2) {
        return Err(format!("KV3 compression {} is not supported (only zstd)", u32_at(block, 20).unwrap_or(0)));
    }
    let blob_count = u32_at(block, 56).ok_or("short KV3 header")? as usize;
    let blob_total = u32_at(block, 60).ok_or("short KV3 header")? as usize;
    let start = block.windows(4).position(|w| w == [0x28, 0xB5, 0x2F, 0xFD]).ok_or("no zstd frame")?;
    // Frames one after another: the KV3 buffers, then one with every blob; a 4-byte end mark 00 DD EE FF after them.
    let mut src = &block[start..];
    let mut frames = Vec::new();
    while src.len() >= 4 && src[..4] == [0x28, 0xB5, 0x2F, 0xFD] && frames.len() < 8 {
        let mut out = Vec::new();
        let mut dec = ruzstd::decoding::StreamingDecoder::new(&mut src).map_err(|e| format!("zstd: {e}"))?;
        dec.read_to_end(&mut out).map_err(|e| format!("zstd: {e}"))?;
        frames.push(out);
    }
    // Blob sizes: the last blob_count numbers before a buffer's end mark.
    let mut sizes = None;
    for f in &frames {
        if f.len() >= 4 + 4 * blob_count && f[f.len() - 4..] == [0x00, 0xDD, 0xEE, 0xFF] {
            let at = f.len() - 4 - 4 * blob_count;
            let s: Vec<usize> = (0..blob_count).map(|k| u32_at(f, at + 4 * k).unwrap_or(0) as usize).collect();
            if s.iter().sum::<usize>() == blob_total {
                sizes = Some(s);
            }
        }
    }
    let sizes = sizes.ok_or("no blob sizes")?;
    let blobs = frames.iter().find(|f| f.len() == blob_total).ok_or("no blob data")?;
    let mut out = Vec::new();
    let mut at = 0;
    for s in sizes {
        out.push(blobs[at..at + s].to_vec());
        at += s;
    }
    Ok(out)
}

pub fn parse(file: &[u8]) -> Result<Data, String> {
    let blobs = kv3_blobs(data_block(file)?)?;
    let [sites, points, values] = blobs.as_slice() else {
        return Err(format!("{} blobs, expected bombsites, positions, damage_values", blobs.len()));
    };
    if sites.is_empty() || sites.len() % 28 != 0 || points.len() % 6 != 0 {
        return Err("bombsites or positions have an odd size".into());
    }
    let k = sites.len() / 28;
    let n = points.len() / 6;
    if values.len() != 4 * k * n {
        return Err(format!("{} damage values for {k} sites and {n} points", values.len() / 4));
    }
    let sites: Vec<Site> = (0..k)
        .map(|s| {
            let f = |i: usize| f32_at(sites, s * 28 + i * 4).unwrap_or(0.0);
            Site { mins: [f(0), f(1), f(2)], maxs: [f(3), f(4), f(5)], at100: f(6) }
        })
        .collect();
    let points = (0..n)
        .map(|i| {
            let c = |j: usize| u16_at(points, i * 6 + j * 2).unwrap_or(0) as i16;
            [c(0), c(1), c(2)]
        })
        .collect();
    let damage = (0..k).map(|s| (0..n).map(|i| damage(u16_at(values, (s * n + i) * 4).unwrap_or(0), sites[s].at100)).collect()).collect();
    let dirs = (0..k).map(|s| (0..n).flat_map(|i| values.get((s * n + i) * 4 + 2..(s * n + i) * 4 + 4).unwrap_or(&[0, 0]).to_vec()).collect()).collect();
    Ok(Data { sites, points, damage, dirs })
}

// ------------------------------------------------------------------ vpk

/// One file out of a vpk (version 1 or 2): `dir` is the single-file vpk (maps/de_inferno.vpk) or the *_dir.vpk of a
/// split one (the Workshop's).
pub fn vpk_file(dir: &Path, want: &str) -> Result<Option<Vec<u8>>, String> {
    vpk_file_in(dir, &std::fs::read(dir).map_err(|e| e.to_string())?, want)
}

/// The same with the vpk's index (`dir`'s bytes) already read, for more than one file.
pub fn vpk_file_in(dir: &Path, b: &[u8], want: &str) -> Result<Option<Vec<u8>>, String> {
    let (want_dir, want_file) = want.rsplit_once('/').unwrap_or(("", want));
    let (want_name, want_ext) = want_file.rsplit_once('.').unwrap_or((want_file, ""));
    let data_start = index_len(b)?;
    let Some(e) = find_entry(b, |dir, name, ext| ext == want_ext && name == want_name && dir == want_dir)? else { return Ok(None) };
    let mut out = e.preload;
    if e.len > 0 {
        if e.archive == 0x7FFF {
            out.extend_from_slice(b.get(data_start + e.off..data_start + e.off + e.len).ok_or("vpk data outside the file")?);
        } else {
            out.extend(read_at(&part_of(dir, e.archive), e.off, e.len)?);
        }
    }
    Ok(Some(out))
}

/// The numbered part of a split vpk.
fn part_of(dir: &Path, archive: u16) -> PathBuf {
    let stem = dir.file_name().and_then(|f| f.to_str()).unwrap_or("").trim_end_matches("_dir.vpk").to_string();
    dir.with_file_name(format!("{stem}_{archive:03}.vpk"))
}

fn read_at(path: &Path, off: usize, len: usize) -> Result<Vec<u8>, String> {
    use std::io::Seek;
    let mut f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    f.seek(std::io::SeekFrom::Start(off as u64)).map_err(|e| e.to_string())?;
    let mut buf = vec![0; len];
    f.read_exact(&mut buf).map_err(|e| e.to_string())?;
    Ok(buf)
}

/// Where a vpk's index ends and its data begins.
fn index_len(b: &[u8]) -> Result<usize, String> {
    if u32_at(b, 0) != Some(0x55AA_1234) {
        return Err("not a vpk".into());
    }
    Ok(if u32_at(b, 4) == Some(2) { 28 } else { 12 } + u32_at(b, 8).unwrap_or(0) as usize)
}

struct Entry {
    preload: Vec<u8>,
    /// 0x7FFF: in this file, after the index.
    archive: u16,
    off: usize,
    len: usize,
}

/// The first file of the index the caller wants, by folder, name and extension.
fn find_entry(b: &[u8], want: impl Fn(&str, &str, &str) -> bool) -> Result<Option<Entry>, String> {
    index_len(b)?;
    let mut at = if u32_at(b, 4) == Some(2) { 28 } else { 12 };
    let cstr = |at: &mut usize| -> Option<String> {
        let end = *at + b.get(*at..)?.iter().position(|&c| c == 0)?;
        let s = String::from_utf8_lossy(&b[*at..end]).into_owned();
        *at = end + 1;
        Some(s)
    };
    loop {
        let ext = cstr(&mut at).ok_or("vpk tree ends early")?;
        if ext.is_empty() {
            return Ok(None);
        }
        loop {
            let d = cstr(&mut at).ok_or("vpk tree ends early")?;
            if d.is_empty() {
                break;
            }
            loop {
                let name = cstr(&mut at).ok_or("vpk tree ends early")?;
                if name.is_empty() {
                    break;
                }
                let preload = u16_at(b, at + 4).ok_or("vpk entry ends early")? as usize;
                let archive = u16_at(b, at + 6).ok_or("vpk entry ends early")?;
                let off = u32_at(b, at + 8).ok_or("vpk entry ends early")? as usize;
                let len = u32_at(b, at + 12).ok_or("vpk entry ends early")? as usize;
                let pre = b.get(at + 18..at + 18 + preload).ok_or("vpk entry ends early")?.to_vec();
                at += 18 + preload;
                if want(d.trim_matches('/'), &name, &ext) {
                    return Ok(Some(Entry { preload: pre, archive, off, len }));
                }
            }
        }
    }
}

/// The index of the vpk that starts at `off` in this file.
fn index_at(path: &Path, off: usize) -> Result<Vec<u8>, String> {
    let n = index_len(&read_at(path, off, 12)?)?;
    read_at(path, off, n)
}

/// How big the navigation mesh in a map's vpk is; a Workshop one has the map's own vpk inside. 0 = the map has none.
fn nav_size(vpk: &Path) -> Result<usize, String> {
    let size = |e: Option<Entry>| e.map_or(0, |e| e.preload.len() + e.len);
    let index = index_at(vpk, 0)?;
    let nav = |_: &str, _: &str, ext: &str| ext == "nav";
    let Some(map) = find_entry(&index, |dir, name, ext| dir == "maps" && ext == "vpk" && !name.contains("skybox"))? else { return Ok(size(find_entry(&index, nav)?)) };
    let inner = if map.archive == 0x7FFF { index_at(vpk, index.len() + map.off)? } else { index_at(&part_of(vpk, map.archive), map.off)? };
    Ok(size(find_entry(&inner, nav)?))
}

/// Whether bots can join this map: they need a navigation mesh. None: not known, the map is not on the server yet.
/// Maps made without one still carry an empty file (up to 4 KB seen; the smallest real one 53 KB).
pub fn bots_can_play(install_dir: &Path, map: &str) -> Option<bool> {
    static KNOWN: Mutex<Vec<(PathBuf, bool)>> = Mutex::new(Vec::new());
    if !valid_map(map) {
        return None;
    }
    let mut files = vec![crate::addons::csgo_dir(install_dir).join("maps").join(format!("{map}.vpk"))];
    if map.bytes().all(|c| c.is_ascii_digit()) {
        files = ["linuxsteamrt64", "win64"].map(|bin| install_dir.join("game/bin").join(bin).join("steamapps/workshop/content/730").join(map)).iter().flat_map(|d| [d.join(format!("{map}_dir.vpk")), d.join(format!("{map}.vpk"))]).collect();
    }
    let file = files.into_iter().find(|f| f.is_file())?;
    if let Some((_, can)) = KNOWN.lock().unwrap().iter().find(|(f, _)| *f == file) {
        return Some(*can);
    }
    let can = nav_size(&file).ok()? > 5000;
    KNOWN.lock().unwrap().push((file, can));
    Some(can)
}

/// The map's vpks to look in: game/csgo/maps/<map>.vpk, then the server's Workshop downloads.
fn vpks(install_dir: &Path, map: &str) -> Vec<PathBuf> {
    let mut out = vec![crate::addons::csgo_dir(install_dir).join("maps").join(format!("{map}.vpk"))];
    for bin in ["linuxsteamrt64", "win64"] {
        let ws = install_dir.join("game/bin").join(bin).join("steamapps/workshop/content/730");
        for item in std::fs::read_dir(ws).into_iter().flatten().flatten() {
            for f in std::fs::read_dir(item.path()).into_iter().flatten().flatten() {
                let name = f.file_name().to_string_lossy().into_owned();
                if name.ends_with("_dir.vpk") || (name.ends_with(".vpk") && !name.contains('_')) {
                    out.push(f.path());
                }
            }
        }
    }
    out
}

fn valid_map(map: &str) -> bool {
    !map.is_empty() && map.len() <= 64 && map.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

static CACHE: Mutex<Vec<(String, Value)>> = Mutex::new(Vec::new());

/// The answer for GET /api/bombdamage/{map}: Err((404 or 400, why)).
pub fn for_map(install_dir: &Path, map: &str) -> Result<Value, (u16, String)> {
    if !valid_map(map) {
        return Err((400, "not a map name".into()));
    }
    if let Some((_, v)) = CACHE.lock().unwrap().iter().find(|(m, _)| m == map) {
        return Ok(v.clone());
    }
    let want = format!("maps/{map}/baked_bomb_damage.vdata_c");
    let mut file = None;
    for vpk in vpks(install_dir, map) {
        if !vpk.is_file() {
            continue;
        }
        if let Ok(Some(b)) = vpk_file(&vpk, &want) {
            file = Some(b);
            break;
        }
    }
    let file = file.ok_or_else(|| (404, format!("{map} has no baked bomb damage")))?;
    let data = parse(&file).map_err(|e| (404, format!("{map}: {e}")))?;
    let v = to_json(map, &data);
    let mut c = CACHE.lock().unwrap();
    c.retain(|(m, _)| m != map);
    c.push((map.to_string(), v.clone()));
    if c.len() > 4 {
        c.remove(0);
    }
    Ok(v)
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            s.push(if k <= c.len() { B64[(n >> (18 - 6 * k) & 63) as usize] as char } else { '=' });
        }
    }
    s
}

/// `{ map, sites: [{ mins, maxs, at100 }], points: base64 of int16 x y z per point, damage: [base64 of one byte per
/// point, per site], dirs: [base64 of the wave's yaw and pitch byte per point, per site] }`. Site 0 is A, 1 is B (the
/// order of the file, as the game's).
pub fn to_json(map: &str, d: &Data) -> Value {
    let sites: Vec<Value> = d.sites.iter().map(|site| json!({ "mins": site.mins, "maxs": site.maxs, "at100": site.at100 })).collect();
    let pts: Vec<u8> = d.points.iter().flat_map(|p| p.iter().flat_map(|c| c.to_le_bytes())).collect();
    json!({
        "map": map,
        "sites": sites,
        "points": base64(&pts),
        "damage": d.damage.iter().map(|v| base64(v)).collect::<Vec<_>>(),
        "dirs": d.dirs.iter().map(|v| base64(v)).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A vpk (version 1) with one file.
    fn pack(dir: &str, name: &str, ext: &str, data: &[u8]) -> Vec<u8> {
        let mut tree = format!("{ext}\0{dir}\0{name}\0").into_bytes();
        tree.extend([0; 6]);
        tree.extend(0x7fffu16.to_le_bytes());
        tree.extend(0u32.to_le_bytes());
        tree.extend((data.len() as u32).to_le_bytes());
        tree.extend([0xff, 0xff, 0, 0, 0]);
        let mut out = [0x55aa_1234u32, 1, tree.len() as u32].iter().flat_map(|n| n.to_le_bytes()).collect::<Vec<_>>();
        out.extend(tree);
        out.extend(data);
        out
    }

    #[test]
    fn bots_need_a_navigation_mesh() {
        let root = std::env::temp_dir().join(format!("cs2m-nav-{}", std::process::id()));
        let ws = root.join("game/bin/linuxsteamrt64/steamapps/workshop/content/730");
        let maps = root.join("game/csgo/maps");
        std::fs::create_dir_all(&maps).unwrap();
        for (id, size) in [("111", 60_000), ("222", 300)] {
            std::fs::create_dir_all(ws.join(id)).unwrap();
            std::fs::write(ws.join(id).join(format!("{id}_dir.vpk")), pack("maps", "aim_x", "vpk", &pack("maps", "aim_x", "nav", &vec![7; size]))).unwrap();
        }
        std::fs::write(maps.join("de_x.vpk"), pack("maps", "de_x", "nav", &[7; 9000])).unwrap();
        std::fs::write(maps.join("surf_x.vpk"), pack("maps", "surf_x", "txt", b"no mesh")).unwrap();
        let can = |m| bots_can_play(&root, m);
        assert_eq!([can("111"), can("222"), can("333"), can("de_x"), can("surf_x"), can("../x")], [Some(true), Some(false), None, Some(true), Some(false), None]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn formula_matches_the_game() {
        // de_inferno site A (at100 4043) and B (2437), measured with bots on the server.
        assert_eq!(damage(0, 4043.0), 100);
        assert_eq!(damage(1789, 4043.0), 225);   // measured 226: the game's lookup point is ~36 units over the feet
        assert_eq!(damage(4043, 4043.0), 100);
        assert_eq!(damage(5500, 4043.0), 19);   // measured 20
        assert_eq!(damage(1025, 2437.0), 237);   // measured 237
        assert_eq!(damage(2040, 2437.0), 122);   // measured 122
        assert_eq!(damage(9000, 2437.0), 0);
        assert_eq!(damage(100, 4043.0), 255);
    }

    #[test]
    fn base64_like_everyone_elses() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    /// The real file, when this machine has a server with de_inferno (read only).
    #[test]
    fn inferno_from_the_server_install() {
        let Some(home) = std::env::var_os("HOME") else { return };
        let vpk = Path::new(&home).join(".local/share/cs2-manager/servers/default/game/csgo/maps/de_inferno.vpk");
        if !vpk.is_file() {
            return;
        }
        let file = vpk_file(&vpk, "maps/de_inferno/baked_bomb_damage.vdata_c").unwrap().expect("the file is in the vpk");
        let d = parse(&file).unwrap();
        assert_eq!(d.sites.len(), 2);
        assert_eq!(d.sites[0].at100, 4043.0);
        assert_eq!(d.sites[0].mins, [1792.0, 182.0, 160.0]);
        assert_eq!(d.points.len(), 65783);
        // Measured with bots: 166 at 1425 705 135 from A (lookup point 36 over the feet picks the same point there).
        let i = d.points.iter().position(|p| *p == [1425, 705, 135]).unwrap();
        assert_eq!(d.damage[0][i], 166);
        assert_eq!(d.dirs[0].len(), 2 * d.points.len());
    }
}
