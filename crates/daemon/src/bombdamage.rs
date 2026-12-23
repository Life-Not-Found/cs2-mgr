//! Bomb damage for the plugin's /bomb display. CS2 bakes each map's bomb damage into
//! maps/<map>/baked_bomb_damage.vdata_c inside the map's vpk (KV3 v5, generic_data_type CS2_BOMB_DAMAGE_DATA):
//! per bomb site its box and the value where the damage is exactly 100, a grid of points (10 units apart, a few units
//! over the floor) and per point and site a 4-byte value whose low 16 bits give the damage. The damage depends only on
//! where the player stands and on which site the bomb is, not where in the site (measured with bots). The formula is the
//! server's own (libserver.so, the function that reads these values): see `damage`. The other 16 bits are two angles
//! (the blast's direction), not used here.
//!
//! GET /api/bombdamage/{map} serves the damage of every point and the outline of the area where the blast kills a
//! player with full health and no armor (damage 100 or more), as polylines over the floor.

use serde_json::{json, Value};
use std::collections::HashMap;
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
    /// Per site, the same before it is cut to a whole number: the outline follows it between points.
    pub exact: Vec<Vec<f32>>,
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

#[cfg(test)]
fn damage(v: u16, at100: f32) -> u8 {
    byte(damage_exact(v, at100))
}

fn u16_at(b: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(o..o + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?))
}

fn f32_at(b: &[u8], o: usize) -> Option<f32> {
    Some(f32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?))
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
    let exact: Vec<Vec<f32>> = (0..k)
        .map(|s| (0..n).map(|i| damage_exact(u16_at(values, (s * n + i) * 4).unwrap_or(0), sites[s].at100)).collect())
        .collect();
    let damage = exact.iter().map(|d| d.iter().map(|&x| byte(x)).collect()).collect();
    Ok(Data { sites, points, damage, exact })
}

// ------------------------------------------------------------------ vpk

/// One file out of a vpk (version 1 or 2): `dir` is the single-file vpk (maps/de_inferno.vpk) or the *_dir.vpk of a
/// split one (the Workshop's).
pub fn vpk_file(dir: &Path, want: &str) -> Result<Option<Vec<u8>>, String> {
    let b = std::fs::read(dir).map_err(|e| e.to_string())?;
    if u32_at(&b, 0) != Some(0x55AA_1234) {
        return Err("not a vpk".into());
    }
    let ver = u32_at(&b, 4).unwrap_or(0);
    let tree = u32_at(&b, 8).unwrap_or(0) as usize;
    let mut at = if ver == 2 { 28 } else { 12 };
    let data_start = at + tree;
    let cstr = |at: &mut usize| -> Option<String> {
        let end = *at + b.get(*at..)?.iter().position(|&c| c == 0)?;
        let s = String::from_utf8_lossy(&b[*at..end]).into_owned();
        *at = end + 1;
        Some(s)
    };
    let (want_dir, want_file) = want.rsplit_once('/').unwrap_or(("", want));
    let (want_name, want_ext) = want_file.rsplit_once('.').unwrap_or((want_file, ""));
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
                let preload = u16_at(&b, at + 4).ok_or("vpk entry ends early")? as usize;
                let archive = u16_at(&b, at + 6).ok_or("vpk entry ends early")?;
                let off = u32_at(&b, at + 8).ok_or("vpk entry ends early")? as usize;
                let len = u32_at(&b, at + 12).ok_or("vpk entry ends early")? as usize;
                let pre = b.get(at + 18..at + 18 + preload).ok_or("vpk entry ends early")?.to_vec();
                at += 18 + preload;
                if ext != want_ext || name != want_name || d.trim_matches('/') != want_dir {
                    continue;
                }
                let mut out = pre;
                if len > 0 {
                    if archive == 0x7FFF {
                        out.extend_from_slice(b.get(data_start + off..data_start + off + len).ok_or("vpk data outside the file")?);
                    } else {
                        let stem = dir.file_name().and_then(|f| f.to_str()).unwrap_or("").trim_end_matches("_dir.vpk").to_string();
                        let part = dir.with_file_name(format!("{stem}_{archive:03}.vpk"));
                        let mut f = std::fs::File::open(&part).map_err(|e| format!("{}: {e}", part.display()))?;
                        use std::io::Seek;
                        f.seek(std::io::SeekFrom::Start(off as u64)).map_err(|e| e.to_string())?;
                        let mut buf = vec![0; len];
                        f.read_exact(&mut buf).map_err(|e| e.to_string())?;
                        out.extend_from_slice(&buf);
                    }
                }
                return Ok(Some(out));
            }
        }
    }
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

// ------------------------------------------------------------------ the outline of the lethal area

/// The grid: points by column (x and y over 10), so neighbours on the same floor can be found.
struct Grid<'a> {
    points: &'a [[i16; 3]],
    cols: HashMap<(i32, i32), Vec<usize>>,
}

const STEP: i32 = 10;
/// How far up or down a neighbouring point may be and still be the same floor (stairs climb 18 in a step).
const SAME_FLOOR: i32 = 24;

impl<'a> Grid<'a> {
    fn new(points: &'a [[i16; 3]]) -> Self {
        let mut cols: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
        for (i, p) in points.iter().enumerate() {
            cols.entry(((p[0] as i32).div_euclid(STEP), (p[1] as i32).div_euclid(STEP))).or_default().push(i);
        }
        Grid { points, cols }
    }

    fn col(&self, p: &[i16; 3]) -> (i32, i32) {
        ((p[0] as i32).div_euclid(STEP), (p[1] as i32).div_euclid(STEP))
    }

    /// The point next to i in direction (dx, dy) on the same floor.
    fn next(&self, i: usize, dx: i32, dy: i32) -> Option<usize> {
        let p = &self.points[i];
        let (cx, cy) = self.col(p);
        self.cols
            .get(&(cx + dx, cy + dy))?
            .iter()
            .copied()
            .filter(|&j| (self.points[j][2] as i32 - p[2] as i32).abs() <= SAME_FLOOR)
            .min_by_key(|&j| (self.points[j][2] as i32 - p[2] as i32).abs())
    }
}

/// Polylines along damage == limit (marching squares over the grid, one floor at a time). Ends where the floor ends.
pub fn outline(points: &[[i16; 3]], dmg: &[f32], limit: f32) -> Vec<Vec<[f32; 3]>> {
    let g = Grid::new(points);
    let pos = |i: usize| [points[i][0] as f32, points[i][1] as f32, points[i][2] as f32];
    let cross = |a: usize, b: usize| -> [f32; 3] {
        let (da, db) = (dmg[a], dmg[b]);
        let t = if (db - da).abs() < 1e-6 { 0.5 } else { ((limit - da) / (db - da)).clamp(0.0, 1.0) };
        let (pa, pb) = (pos(a), pos(b));
        [pa[0] + (pb[0] - pa[0]) * t, pa[1] + (pb[1] - pa[1]) * t, pa[2] + (pb[2] - pa[2]) * t]
    };
    let key = |a: usize, b: usize| if a < b { (a, b) } else { (b, a) };
    // Segments between edge crossings, an edge named by its two points.
    let mut segs: Vec<((usize, usize), (usize, usize))> = Vec::new();
    for i in 0..points.len() {
        let (Some(r), Some(u)) = (g.next(i, 1, 0), g.next(i, 0, 1)) else { continue };
        let (Some(ru), Some(ur)) = (g.next(r, 0, 1), g.next(u, 1, 0)) else { continue };
        if ru != ur {
            continue;
        }
        // Corners counterclockwise: i, r, ru, u; edges between them.
        let c = [i, r, ru, u];
        let inside: Vec<bool> = c.iter().map(|&k| dmg[k] >= limit).collect();
        let edges: Vec<(usize, usize)> = (0..4).filter(|&e| inside[e] != inside[(e + 1) % 4]).map(|e| key(c[e], c[(e + 1) % 4])).collect();
        match edges.len() {
            2 => segs.push((edges[0], edges[1])),
            4 => {
                // A saddle: the middle decides which corners join.
                let mid = c.iter().map(|&k| dmg[k]).sum::<f32>() / 4.0 >= limit;
                if mid == inside[0] {
                    segs.push((edges[0], edges[3]));
                    segs.push((edges[1], edges[2]));
                } else {
                    segs.push((edges[0], edges[1]));
                    segs.push((edges[2], edges[3]));
                }
            }
            _ => {}
        }
    }
    // Join segments that share an edge crossing into polylines.
    let mut by_edge: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    for (k, (a, b)) in segs.iter().enumerate() {
        by_edge.entry(*a).or_default().push(k);
        by_edge.entry(*b).or_default().push(k);
    }
    let mut used = vec![false; segs.len()];
    let mut lines = Vec::new();
    let other = |k: usize, e: (usize, usize)| if segs[k].0 == e { segs[k].1 } else { segs[k].0 };
    for start in 0..segs.len() {
        if used[start] {
            continue;
        }
        used[start] = true;
        let mut chain = std::collections::VecDeque::from([segs[start].0, segs[start].1]);
        for front in [false, true] {
            loop {
                let end = if front { *chain.front().unwrap() } else { *chain.back().unwrap() };
                let Some(&k) = by_edge.get(&end).and_then(|v| v.iter().find(|&&k| !used[k])) else { break };
                used[k] = true;
                let next = other(k, end);
                if front { chain.push_front(next) } else { chain.push_back(next) }
            }
        }
        lines.push(chain.into_iter().map(|(a, b)| cross(a, b)).collect::<Vec<_>>());
    }
    lines
}

fn length(line: &[[f32; 3]]) -> f32 {
    line.windows(2).map(|w| dist(w[0], w[1])).sum()
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// Douglas-Peucker: the fewest points that stay within `tol` of the line.
fn simplify(line: &[[f32; 3]], tol: f32) -> Vec<[f32; 3]> {
    if line.len() < 3 {
        return line.to_vec();
    }
    let (a, b) = (line[0], line[line.len() - 1]);
    let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let len2 = ab[0] * ab[0] + ab[1] * ab[1] + ab[2] * ab[2];
    let off = |p: [f32; 3]| {
        if len2 < 1e-6 {
            return dist(p, a);
        }
        let t = (((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1] + (p[2] - a[2]) * ab[2]) / len2).clamp(0.0, 1.0);
        dist(p, [a[0] + ab[0] * t, a[1] + ab[1] * t, a[2] + ab[2] * t])
    };
    let (k, d) = line[1..line.len() - 1].iter().enumerate().map(|(k, &p)| (k + 1, off(p))).fold((0, 0.0), |m, x| if x.1 > m.1 { x } else { m });
    if d <= tol {
        return vec![a, b];
    }
    let mut left = simplify(&line[..=k], tol);
    left.pop();
    left.extend(simplify(&line[k..], tol));
    left
}

/// Most beams the outline may take in game (each is an entity).
pub const MAX_LINES: usize = 400;

/// The outline as few straight lines as stay within a few units of it: islands under 60 units are left out, and the
/// tolerance grows until it fits in MAX_LINES lines.
pub fn lethal_lines(points: &[[i16; 3]], dmg: &[f32]) -> Vec<Vec<[f32; 3]>> {
    let raw: Vec<_> = outline(points, dmg, 100.0).into_iter().filter(|l| length(l) >= 60.0).collect();
    let mut tol = 4.0;
    loop {
        let out: Vec<_> = raw.iter().map(|l| simplify(l, tol)).collect();
        if out.iter().map(|l| l.len().saturating_sub(1)).sum::<usize>() <= MAX_LINES || tol > 200.0 {
            return out;
        }
        tol *= 1.5;
    }
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            s.push(if k <= c.len() { B64[(n >> (18 - 6 * k) & 63) as usize] as char } else { '=' });
        }
    }
    s
}

/// `{ map, sites: [{ mins, maxs, at100, lethal: [[[x, y, z], ...], ...] }], points: base64 of int16 x y z per point,
/// damage: [base64 of one byte per point, per site] }`. Site 0 is A, 1 is B (the order of the file, as the game's).
pub fn to_json(map: &str, d: &Data) -> Value {
    let round = |p: &[f32; 3]| json!([(p[0] * 10.0).round() / 10.0, (p[1] * 10.0).round() / 10.0, (p[2] * 10.0).round() / 10.0]);
    let sites: Vec<Value> = d
        .sites
        .iter()
        .enumerate()
        .map(|(s, site)| {
            let lines: Vec<Value> = lethal_lines(&d.points, &d.exact[s]).iter().map(|l| Value::Array(l.iter().map(round).collect())).collect();
            json!({ "mins": site.mins, "maxs": site.maxs, "at100": site.at100, "lethal": lines })
        })
        .collect();
    let pts: Vec<u8> = d.points.iter().flat_map(|p| p.iter().flat_map(|c| c.to_le_bytes())).collect();
    json!({
        "map": map,
        "sites": sites,
        "points": base64(&pts),
        "damage": d.damage.iter().map(|v| base64(v)).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn outline_of_a_round_area() {
        // A flat 41 x 41 grid with damage falling from 200 in the middle: the 100 line is a ring of radius 100.
        let mut points = Vec::new();
        let mut dmg = Vec::new();
        for x in -20..=20 {
            for y in -20..=20 {
                points.push([(x * 10 + 5) as i16, (y * 10 + 5) as i16, 0]);
                let r = (((x * 10 + 5) as f32).powi(2) + ((y * 10 + 5) as f32).powi(2)).sqrt();
                dmg.push(200.0 - r);
            }
        }
        let lines = outline(&points, &dmg, 100.0);
        assert_eq!(lines.len(), 1, "one closed ring");
        for p in &lines[0] {
            let r = (p[0] * p[0] + p[1] * p[1]).sqrt();
            assert!((r - 100.0).abs() < 1.0, "{p:?} is {r} from the middle");
        }
        let short = simplify(&lines[0], 4.0);
        assert!(short.len() < lines[0].len() / 2 && short.len() > 8, "{} of {}", short.len(), lines[0].len());
    }

    #[test]
    fn floors_stay_apart() {
        // Two floors 128 apart over the same columns: the upper one all lethal, the lower one nowhere: no line at all.
        let mut points = Vec::new();
        let mut dmg = Vec::new();
        for x in 0..10 {
            for y in 0..10 {
                points.push([(x * 10 + 5) as i16, (y * 10 + 5) as i16, 0]);
                dmg.push(20.0);
                points.push([(x * 10 + 5) as i16, (y * 10 + 5) as i16, 128]);
                dmg.push(180.0);
            }
        }
        assert!(outline(&points, &dmg, 100.0).is_empty());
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
        let lines = lethal_lines(&d.points, &d.exact[0]);
        let n: usize = lines.iter().map(|l| l.len() - 1).sum();
        assert!(n > 10 && n <= MAX_LINES, "{n} lines");
    }
}
