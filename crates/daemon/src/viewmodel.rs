//! The Tools tab's viewmodel preview: CS2's own weapon in CS2's own hands. Read out of the installed server (pak01),
//! nothing of it ships with the manager: the weapon model, the agent's first-person gloves, arms and sleeves, and the
//! pose of the weapon's idle animation. The bones are applied here, so the page only has to draw: it moves the whole
//! thing by viewmodel_offset_* and projects it with viewmodel_fov, as CS2 does.
//!
//! GET /api/viewmodel lists the weapons; GET /api/viewmodel/{weapon}?side=t|ct gives one, in view space (x right,
//! y forward, z up, game units, the eye at 0 0 0).

use crate::bombdamage::{base64, vpk_file_in};
use crate::s2::{self, f32_at, u16_at, u32_at, V};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// (id, name, model, idle animation: both without extension). The animations are the ones CS2's viewmodel graphs use.
const WEAPONS: [(&str, &str, &str, &str); 17] = [
    ("ak47", "AK-47", "ak47/weapon_rif_ak47", "rifle/rifle_ak/idle_ak"),
    ("m4a4", "M4A4", "m4a4/weapon_rif_m4a4", "rifle/rifle_m4a4/idle_m4a4"),
    ("m4a1s", "M4A1-S", "m4a1_silencer/weapon_rif_m4a1_silencer", "rifle/_default_rifle/idle_rifle"),
    ("awp", "AWP", "awp/weapon_snip_awp", "rifle/rifle_awp/idle_awp"),
    ("ssg08", "SSG 08", "ssg08/weapon_snip_ssg08", "rifle/rifle_ssg08/idle_ssg08"),
    ("galil", "Galil AR", "galilar/weapon_rif_galilar", "rifle/rifle_galilar/idle_galilar"),
    ("famas", "FAMAS", "famas/weapon_rif_famas", "rifle/rifle_famas/idle_famas"),
    ("mac10", "MAC-10", "mac10/weapon_smg_mac10", "rifle/rifle_mac10/idle_mac10"),
    ("mp9", "MP9", "mp9/weapon_smg_mp9", "rifle/rifle_mp9/idle_mp9"),
    ("deagle", "Desert Eagle", "deagle/weapon_pist_deagle", "pistol/pistol_deagle/idle_deagle"),
    ("usp", "USP-S", "usp_silencer/weapon_pist_usp_silencer", "pistol/_default_pistol/idle_pistol"),
    ("glock", "Glock-18", "glock18/weapon_pist_glock18", "pistol/pistol_glock18/idle_glock"),
    ("p250", "P250", "p250/weapon_pist_p250", "pistol/pistol_p250/idle_p250"),
    ("fiveseven", "Five-SeveN", "fiveseven/weapon_pist_fiveseven", "pistol/pistol_fiveseven/idle_fiveseven"),
    ("tec9", "Tec-9", "tec9/weapon_pist_tec9", "pistol/pistol_tec9/idle_tec9"),
    ("smoke", "Smoke grenade", "grenade/smokegrenade/weapon_smokegrenade", "grenade/grenade_smokegrenade/idle_smoke"),
    ("knife", "Knife", "knife/knife_default_t/weapon_knife_default_t", "knife/knife_default_t/idle_default_t"),
];
/// The counter-terrorists' own knife.
const KNIFE_CT: (&str, &str) = ("knife/knife_default_ct/weapon_knife_default_ct", "knife/_default_knife/idle_knife");

const AGENTS: [(&str, &str); 2] = [("t", "agents/models/tm_phoenix/tm_phoenix.vmdl_c"), ("ct", "agents/models/ctm_sas/ctm_sas.vmdl_c")];
const SKELETON: &str = "animation/skeletons/characters/viewmodel.vnmskel_c";
/// Textures are sent no bigger than this (CS2's are up to 4096).
const TEXTURE: u32 = 1024;

pub fn pak(install_dir: &Path) -> PathBuf {
    crate::addons::csgo_dir(install_dir).join("pak01_dir.vpk")
}

/// GET /api/viewmodel
pub fn list(install_dir: &Path) -> Value {
    json!({ "ready": pak(install_dir).is_file(), "weapons": WEAPONS.map(|w| json!({ "id": w.0, "name": w.1 })) })
}

// ------------------------------------------------------------------ bones

/// A 3x4 matrix, rows first (what Source calls matrix3x4_t).
type M = [f32; 12];
const ONE: M = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];

fn mul(a: &M, b: &M) -> M {
    let mut o = [0.0; 12];
    for r in 0..3 {
        for c in 0..4 {
            o[r * 4 + c] = (0..3).map(|k| a[r * 4 + k] * b[k * 4 + c]).sum::<f32>() + if c == 3 { a[r * 4 + 3] } else { 0.0 };
        }
    }
    o
}

/// The inverse of a turn and a move (no scale).
fn inv(a: &M) -> M {
    let mut o = [0.0; 12];
    for r in 0..3 {
        for c in 0..3 {
            o[r * 4 + c] = a[c * 4 + r];
        }
        o[r * 4 + 3] = -(0..3).map(|k| a[k * 4 + r] * a[k * 4 + 3]).sum::<f32>();
    }
    o
}

fn point(m: &M, p: [f32; 3], w: f32) -> [f32; 3] {
    [0, 1, 2].map(|r| m[r * 4] * p[0] + m[r * 4 + 1] * p[1] + m[r * 4 + 2] * p[2] + m[r * 4 + 3] * w)
}

/// From a quaternion (x y z w) and a position.
fn turn(q: [f32; 4], p: [f32; 3]) -> M {
    let [x, y, z, w] = q;
    [
        1.0 - 2.0 * (y * y + z * z),
        2.0 * (x * y - z * w),
        2.0 * (x * z + y * w),
        p[0],
        2.0 * (x * y + z * w),
        1.0 - 2.0 * (x * x + z * z),
        2.0 * (y * z - x * w),
        p[1],
        2.0 * (x * z - y * w),
        2.0 * (y * z + x * w),
        1.0 - 2.0 * (x * x + y * y),
        p[2],
    ]
}

fn quat(d: [u16; 3]) -> [f32; 4] {
    let part = |v: u16| -std::f32::consts::FRAC_1_SQRT_2 + v as f32 * (std::f32::consts::SQRT_2 / 32767.0);
    let v = [part(d[0] & 0x7FFF), part(d[1] & 0x7FFF), part(d[2])];
    let big = (1.0 - v.iter().map(|a| a * a).sum::<f32>()).max(0.0).sqrt();
    // the biggest part is left out; its place is in the two top bits
    let at = (d[0] >> 14 & 2 | d[1] >> 15) as usize;
    let mut q = [0.0; 4];
    let mut rest = v.into_iter();
    for (k, o) in q.iter_mut().enumerate() {
        *o = if k == at { big } else { rest.next().unwrap_or(0.0) };
    }
    q
}

/// The first frame of a clip: every bone of the viewmodel's skeleton, by name, in view space (Source axes).
fn pose(skeleton: &V, clip: &V) -> Result<HashMap<String, M>, String> {
    let names: Vec<&str> = skeleton.get("m_boneIDs").arr().iter().map(V::str).collect();
    let parents: Vec<i64> = skeleton.get("m_parentIndices").arr().iter().map(|v| v.int().unwrap_or(-1)).collect();
    let tracks = clip.get("m_trackCompressionSettings").arr();
    if names.is_empty() || parents.len() != names.len() || tracks.len() < names.len() {
        return Err("the animation does not fit the skeleton".into());
    }
    let data = clip.get("m_compressedPoseData").bytes();
    let mut at = clip.get("m_compressedPoseOffsets").arr().first().and_then(V::int).unwrap_or(0) as usize * 2;
    let mut next = || {
        at += 2;
        u16_at(&data, at - 2).ok_or("the animation ends early")
    };
    let mut out: Vec<M> = Vec::new();
    for (k, t) in tracks.iter().take(names.len()).enumerate() {
        let q = t.get("m_constantRotation").floats();
        let mut rot: [f32; 4] = q.try_into().map_err(|_| "bad bone rotation")?;
        if !t.get("m_bIsRotationStatic").on() {
            rot = quat([next()?, next()?, next()?]);
        }
        let ranges = ["m_translationRangeX", "m_translationRangeY", "m_translationRangeZ"].map(|r| t.get(r));
        let mut pos = ranges.map(|r| r.get("m_flRangeStart").num());
        if !t.get("m_bIsTranslationStatic").on() {
            for (p, r) in pos.iter_mut().zip(ranges) {
                *p += next()? as f32 / 65535.0 * r.get("m_flRangeLength").num();
            }
        }
        if !t.get("m_bIsScaleStatic").on() {
            next()?;
        }
        let own = turn(rot, pos);
        out.push(match usize::try_from(parents[k]).ok().and_then(|p| out.get(p)) {
            Some(p) => mul(p, &own),
            None => own,
        });
    }
    Ok(names.into_iter().map(String::from).zip(out).collect())
}

// ------------------------------------------------------------------ meshes

struct Part {
    material: String,
    /// x y z, normal x y z, u v per corner
    verts: Vec<f32>,
    index: Vec<u32>,
}

struct Mesh<'a> {
    name: String,
    index: usize,
    data: V,
    ctrl: &'a V,
}

fn normal(v: u32) -> [f32; 3] {
    let (x, y) = ((v >> 12 & 0x3FF) as f32 / 1023.0 * 2.0 - 1.0, (v >> 22 & 0x3FF) as f32 / 1023.0 * 2.0 - 1.0);
    let z = 1.0 - x.abs() - y.abs();
    let over = (-z).clamp(0.0, 1.0);
    let n = [x + if x >= 0.0 { -over } else { over }, y + if y >= 0.0 { -over } else { over }, z];
    let l = n.iter().map(|a| a * a).sum::<f32>().sqrt().max(1e-6);
    n.map(|a| a / l)
}

fn half(v: u16) -> f32 {
    let (s, e, m) = (if v >> 15 == 1 { -1.0 } else { 1.0 }, (v >> 10 & 31) as i32, (v & 1023) as f32);
    s * if e == 0 { m / 1024.0 * 2f32.powi(-14) } else { (1.0 + m / 1024.0) * 2f32.powi(e - 15) }
}

type Blocks<'a> = Vec<([u8; 4], &'a [u8])>;

/// One of a mesh's buffers, unpacked.
fn buffer(blocks: &Blocks, b: &V) -> Result<(usize, usize, Vec<u8>), String> {
    let n = |k: &str| b.get(k).int().and_then(|v| usize::try_from(v).ok()).ok_or_else(|| format!("mesh buffer without {k}"));
    let (count, size) = (n("m_nElementCount")?, n("m_nElementSizeInBytes")?);
    let raw = blocks.get(n("m_nBlockIndex")?).ok_or("mesh buffer in a missing block")?.1;
    if b.get("m_bCompressedZSTD").on() || b.get("m_bMeshoptIndexSequence").on() {
        return Err("mesh buffer packed in a way this version does not know".into());
    }
    Ok((count, size, raw.to_vec()))
}

fn vertex_buffer(blocks: &Blocks, b: &V) -> Result<(usize, Vec<u8>), String> {
    let (count, size, raw) = buffer(blocks, b)?;
    let data = if b.get("m_bMeshoptCompressed").on() { s2::vertices(count, size, &raw)? } else { raw };
    if data.len() < count * size {
        return Err("vertex buffer too short".into());
    }
    Ok((size, data))
}

fn index_buffer(blocks: &Blocks, b: &V) -> Result<Vec<u32>, String> {
    let (count, size, raw) = buffer(blocks, b)?;
    if b.get("m_bMeshoptCompressed").on() {
        return s2::indices(count, &raw);
    }
    Ok(match size {
        2 => raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]]) as u32).collect(),
        _ => raw.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect(),
    })
}

fn meshes<'a>(blocks: &Blocks, ctrl: &'a V) -> Result<Vec<Mesh<'a>>, String> {
    let list = ctrl.get("embedded_meshes").arr();
    list.iter()
        .map(|m| {
            let at = m.get("m_nDataBlock").int().unwrap_or(-1) as usize;
            Ok(Mesh {
                name: m.get("m_Name").str().to_string(),
                index: m.get("m_nMeshIndex").int().unwrap_or(0) as usize,
                data: s2::kv3(blocks.get(at).ok_or("mesh in a missing block")?.1)?,
                ctrl: m,
            })
        })
        .collect()
}

/// Which bone of the model's skeleton each of a mesh's bone numbers means.
fn remap(data: &V, mesh: usize) -> Vec<usize> {
    let table: Vec<usize> = data.get("m_remappingTable").arr().iter().map(|v| v.int().unwrap_or(0) as usize).collect();
    let starts: Vec<usize> = data.get("m_remappingTableStarts").arr().iter().map(|v| v.int().unwrap_or(0) as usize).collect();
    let from = starts.get(mesh).copied().unwrap_or(0).min(table.len());
    let to = starts.get(mesh + 1).copied().unwrap_or(table.len()).clamp(from, table.len());
    table[from..to].to_vec()
}

/// The mesh's parts with `bones` (per bone of the model, bind pose to view) applied.
fn skinned(blocks: &Blocks, mesh: &Mesh, map: &[usize], bones: &[M]) -> Result<Vec<Part>, String> {
    let vbs = mesh.ctrl.get("m_vertexBuffers").arr();
    let ibs = mesh.ctrl.get("m_indexBuffers").arr();
    let mut out = Vec::new();
    for object in mesh.data.get("m_sceneObjects").arr() {
        for d in object.get("m_drawCalls").arr() {
            let material = d.get("m_material").str().to_string();
            if material.contains("sticker") {
                continue;
            }
            let n = |v: &V| v.int().and_then(|v| usize::try_from(v).ok()).unwrap_or(0);
            let vb = vbs.get(n(d.get("m_vertexBuffers").arr().first().unwrap_or(&V::Null).get("m_hBuffer"))).ok_or("missing vertex buffer")?;
            let ib = ibs.get(n(d.get("m_indexBuffer").get("m_hBuffer"))).ok_or("missing index buffer")?;
            let (size, data) = vertex_buffer(blocks, vb)?;
            let index = index_buffer(blocks, ib)?;
            let (start, count, base) = (n(d.get("m_nStartIndex")), n(d.get("m_nIndexCount")), n(d.get("m_nBaseVertex")) as u32);
            let index = index.get(start..start + count).ok_or("draw call outside its index buffer")?;
            let field = |name: &str| {
                vb.get("m_inputLayoutFields").arr().iter().find(|f| f.get("m_pSemanticName").str().eq_ignore_ascii_case(name) && f.get("m_nSemanticIndex").int() == Some(0)).map(|f| (n(f.get("m_nOffset")), n(f.get("m_Format"))))
            };
            let (pos, _) = field("POSITION").ok_or("mesh without positions")?;
            let (nrm, uv, idx, wgt) = (field("NORMAL"), field("TEXCOORD"), field("BLENDINDICES"), field("BLENDWEIGHT"));
            // only the corners this part uses, renumbered
            let mut seen: HashMap<u32, u32> = HashMap::new();
            let mut verts: Vec<f32> = Vec::new();
            let mut renum = Vec::with_capacity(count);
            for i in index {
                let i = i.wrapping_add(base);
                if let Some(k) = seen.get(&i) {
                    renum.push(*k);
                    continue;
                }
                let at = i as usize * size;
                let v = data.get(at..at + size).ok_or("index outside the vertex buffer")?;
                let f = |o: usize| f32_at(v, o).ok_or("bad vertex layout");
                let p = [f(pos)?, f(pos + 4)?, f(pos + 8)?];
                let nn = nrm.and_then(|(o, _)| u32_at(v, o)).map(normal).unwrap_or([0.0, 0.0, 1.0]);
                let t = match uv {
                    Some((o, 34)) => [half(u16_at(v, o).unwrap_or(0)), half(u16_at(v, o + 2).unwrap_or(0))],
                    Some((o, 35)) => [0, 2].map(|k| u16_at(v, o + k).unwrap_or(0) as f32 / 65535.0),
                    Some((o, 37)) => [0, 2].map(|k| (u16_at(v, o + k).unwrap_or(0) as i16 as f32 / 32767.0).max(-1.0)),
                    Some((o, 16)) => [f(o)?, f(o + 4)?],
                    _ => [0.0, 0.0],
                };
                let bone = |k: usize| -> &M {
                    let j = match idx {
                        Some((o, 30)) => v.get(o + k).copied().unwrap_or(0) as usize,
                        Some((o, _)) => u16_at(v, o + k * 2).unwrap_or(0) as usize,
                        None => 0,
                    };
                    map.get(j).and_then(|b| bones.get(*b)).unwrap_or(&ONE)
                };
                let mut sum = [[0.0f32; 3]; 2];
                for k in 0..if wgt.is_some() { 4 } else { 1 } {
                    let w = wgt.map(|(o, _)| v.get(o + k).copied().unwrap_or(0) as f32 / 255.0).unwrap_or(1.0);
                    if w > 0.0 {
                        let (a, b) = (point(bone(k), p, 1.0), point(bone(k), nn, 0.0));
                        for c in 0..3 {
                            sum[0][c] += a[c] * w;
                            sum[1][c] += b[c] * w;
                        }
                    }
                }
                let k = (verts.len() / 8) as u32;
                // Source's x forward, y left, z up to x right, y forward, z up
                let [a, b] = sum;
                verts.extend([-a[1], a[0], a[2], -b[1], b[0], b[2], t[0], t[1]]);
                seen.insert(i, k);
                renum.push(k);
            }
            out.push(Part { material, verts, index: renum });
        }
    }
    Ok(out)
}

/// Per bone of a model: what takes its bind pose to `pose`. Bones the pose does not have follow their parent stiffly.
fn bones(data: &V, pose: &HashMap<String, M>) -> Result<Vec<M>, String> {
    let sk = data.get("m_modelSkeleton");
    let names = sk.get("m_boneName").arr();
    let (parents, pos, rot) = (sk.get("m_nParent").arr(), sk.get("m_bonePosParent").arr(), sk.get("m_boneRotParent").arr());
    if names.is_empty() || parents.len() != names.len() || pos.len() != names.len() || rot.len() != names.len() {
        return Err("model without a skeleton".into());
    }
    let (mut bind, mut out): (Vec<M>, Vec<M>) = (Vec::new(), Vec::new());
    for k in 0..names.len() {
        let p: [f32; 3] = pos[k].floats().try_into().map_err(|_| "bad bone position")?;
        let q: [f32; 4] = rot[k].floats().try_into().map_err(|_| "bad bone rotation")?;
        let own = turn(q, p);
        let parent = parents[k].int().and_then(|p| usize::try_from(p).ok()).filter(|p| *p < k);
        let b = parent.map(|p| mul(&bind[p], &own)).unwrap_or(own);
        let to = match (pose.get(names[k].str()), parent) {
            (Some(m), _) => mul(m, &inv(&b)),
            (None, Some(p)) => out[p],
            (None, None) => ONE,
        };
        bind.push(b);
        out.push(to);
    }
    Ok(out)
}

// ------------------------------------------------------------------ textures

/// A .vtex_c from the biggest level no larger than TEXTURE down: {w, h, format, levels}.
fn texture(file: &[u8]) -> Result<Value, String> {
    let short = "texture header ends early";
    let blocks = s2::blocks(file)?;
    let head = s2::block(&blocks, b"DATA")?;
    let (w, h) = (u16_at(head, 20).ok_or(short)? as u32, u16_at(head, 22).ok_or(short)? as u32);
    let (format, mips) = (*head.get(26).ok_or(short)?, *head.get(27).ok_or(short)? as usize);
    let (name, unit) = match format {
        1 => ("bc1", 8),
        2 => ("bc3", 16),
        20 => ("bc7", 16),
        4 => ("rgba", 0),
        _ => return Err(format!("texture format {format} is not supported")),
    };
    let level = |k: usize| ((w >> k).max(1), (h >> k).max(1));
    let size = |k: usize| {
        let (w, h) = level(k);
        if unit == 0 { (w * h * 4) as usize } else { (w.div_ceil(4) * h.div_ceil(4)) as usize * unit }
    };
    // extra data: the packed size of each level
    let (extra, count) = (32 + u32_at(head, 32).ok_or(short)? as usize, u32_at(head, 36).ok_or(short)? as usize);
    let mut packed: Option<Vec<usize>> = None;
    for k in 0..count.min(16) {
        let at = extra + k * 12;
        if u32_at(head, at) == Some(4) {
            let at = at + 4 + u32_at(head, at + 4).ok_or(short)? as usize;
            let list = at + 4 + u32_at(head, at + 4).ok_or(short)? as usize;
            if u32_at(head, at) == Some(1) {
                packed = Some((0..mips).map(|m| u32_at(head, list + m * 4).unwrap_or(0) as usize).collect());
            } else if u32_at(head, at) != Some(0) {
                return Err("texture packed in a way this version does not know".into());
            }
        }
    }
    let want = (0..mips.max(1)).find(|k| level(*k).0.max(level(*k).1) <= TEXTURE).ok_or("no small enough texture level")?;
    // the levels follow the blocks, smallest first
    let from = head.as_ptr() as usize - file.as_ptr() as usize + head.len();
    let stored = |k: usize| packed.as_ref().and_then(|p| p.get(k)).map(|p| (*p).min(size(k))).unwrap_or(size(k));
    let mut levels = Vec::new();
    for k in want..mips.max(1) {
        let start = from + (k + 1..mips).map(stored).sum::<usize>();
        let raw = file.get(start..start + stored(k)).ok_or("texture data ends early")?;
        levels.push(base64(&if raw.len() < size(k) { s2::lz4(raw, size(k))? } else { raw.to_vec() }));
    }
    let (w, h) = level(want);
    Ok(json!({ "w": w, "h": h, "format": name, "levels": levels }))
}

// ------------------------------------------------------------------ all of it

struct Pak {
    path: PathBuf,
    dir: Vec<u8>,
}

impl Pak {
    fn file(&self, name: &str) -> Result<Vec<u8>, String> {
        vpk_file_in(&self.path, &self.dir, name)?.ok_or_else(|| format!("{name} is not in pak01"))
    }
}

fn kv_of(file: &[u8]) -> Result<V, String> {
    s2::kv3(s2::block(&s2::blocks(file)?, b"DATA")?)
}

/// A model's parts, posed: the meshes `pick` says (its name, is it one shown by default).
fn model(pak: &Pak, file: &str, pose: &HashMap<String, M>, pick: impl Fn(&str, bool) -> bool) -> Result<Vec<Part>, String> {
    let bytes = pak.file(file)?;
    let blocks = s2::blocks(&bytes)?;
    let data = s2::kv3(s2::block(&blocks, b"DATA")?)?;
    let ctrl = s2::kv3(s2::block(&blocks, b"CTRL")?)?;
    let masks = data.get("m_refMeshGroupMasks").arr();
    let shown = data.get("m_nDefaultMeshGroupMask").int().unwrap_or(1);
    let bones = bones(&data, pose)?;
    let mut out = Vec::new();
    for m in meshes(&blocks, &ctrl)? {
        if pick(&m.name, masks.get(m.index).and_then(V::int).map_or(true, |k| k & shown != 0)) {
            out.extend(skinned(&blocks, &m, &remap(&data, m.index), &bones)?);
        }
    }
    Ok(out)
}

fn build(install_dir: &Path, weapon: &str, side: &str) -> Result<Value, String> {
    let (_, name, gun, idle) = WEAPONS.iter().find(|w| w.0 == weapon).ok_or("no such weapon")?;
    let (gun, idle) = if (weapon, side) == ("knife", "ct") { KNIFE_CT } else { (*gun, *idle) };
    let (_, agent) = AGENTS.iter().find(|a| a.0 == side).ok_or("side is t or ct")?;
    let path = pak(install_dir);
    let dir = std::fs::read(&path).map_err(|_| "CS2's files are not here yet: set up the server first".to_string())?;
    let pak = Pak { path, dir };
    let pose = pose(&kv_of(&pak.file(SKELETON)?)?, &kv_of(&pak.file(&format!("animation/anims/viewmodel/{idle}.vnmclip_c"))?)?)?;
    let hold = pose.get("wpn").ok_or("the skeleton has no weapon bone")?;
    // the weapon's root bone sits on the hands' weapon bone; its own moving parts stay as modelled
    let mut parts = model(&pak, &format!("weapons/models/{gun}.vmdl_c"), &HashMap::from([("weapon".to_string(), *hold)]), |_, shown| shown)?;
    parts.extend(model(&pak, agent, &pose, |name, _| name.starts_with("firstperson_"))?);
    let mut textures = serde_json::Map::new();
    for p in &parts {
        if textures.contains_key(&p.material) {
            continue;
        }
        // a texture that cannot be read leaves its part in a plain colour
        let t = pak.file(&format!("{}_c", p.material)).and_then(|f| kv_of(&f)).and_then(|m| {
            let color = m.get("m_textureParams").arr().iter().find(|t| t.get("m_name").str() == "g_tColor").map(|t| t.get("m_pValue").str().to_string());
            texture(&pak.file(&format!("{}_c", color.ok_or("no colour texture")?))?)
        });
        textures.insert(p.material.clone(), t.unwrap_or_else(|e| json!({ "error": e })));
    }
    let floats = |v: &[f32]| base64(&v.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>());
    let parts: Vec<Value> = parts
        .iter()
        .map(|p| {
            let index: Vec<u8> = p.index.iter().flat_map(|i| (*i as u16).to_le_bytes()).collect();
            // 16-bit numbers when they fit (they do in every CS2 weapon), else none
            json!({ "material": p.material, "verts": floats(&p.verts), "index": if p.verts.len() / 8 <= 65536 { base64(&index) } else { String::new() } })
        })
        .collect();
    Ok(json!({ "weapon": weapon, "name": name, "side": side, "parts": parts, "textures": textures }))
}

static CACHE: Mutex<Vec<(String, Value)>> = Mutex::new(Vec::new());

/// GET /api/viewmodel/{weapon}?side=
pub fn get(install_dir: &Path, weapon: &str, side: &str) -> Result<Value, String> {
    let stamp = std::fs::metadata(pak(install_dir)).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
    let key = format!("{weapon} {side} {stamp}");
    if let Some((_, v)) = CACHE.lock().unwrap().iter().find(|(k, _)| *k == key) {
        return Ok(v.clone());
    }
    let v = build(install_dir, weapon, side)?;
    let mut c = CACHE.lock().unwrap();
    c.push((key, v.clone()));
    if c.len() > 4 {
        c.remove(0);
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bone_maths() {
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let m = turn([0.0, 0.0, half, half], [1.0, 2.0, 3.0]); // a quarter turn to the left
        let p = point(&m, [1.0, 0.0, 0.0], 1.0);
        assert!(p.iter().zip([1.0, 3.0, 3.0]).all(|(a, b)| (a - b).abs() < 1e-5), "{p:?}");
        let one = mul(&m, &inv(&m));
        assert!(one.iter().zip(ONE).all(|(a, b)| (a - b).abs() < 1e-5), "{one:?}");
    }

    #[test]
    fn packed_numbers() {
        // three zeros (the middle of the range) and the biggest part last: no turn
        let q = quat([0x4000 | 0x8000, 0x4000 | 0x8000, 0x4000]);
        assert!(q[3] > 0.999 && q[..3].iter().all(|v| v.abs() < 1e-3), "{q:?}");
        assert!(quat([0x4000, 0x4000, 0x4000])[0] > 0.999, "the biggest part first");
        assert_eq!((half(0x3C00), half(0xC000), half(0x3800), half(0)), (1.0, -2.0, 0.5, 0.0));
        let n = normal(511 << 12 | 511 << 22);
        assert!(n[2] > 0.99, "{n:?}");
        for v in [0u32, u32::MAX, 0x1234_5678, 1023 << 12] {
            assert!((normal(v).iter().map(|a| a * a).sum::<f32>() - 1.0).abs() < 1e-4);
        }
    }

    #[test]
    fn nothing_installed() {
        let dir = Path::new("/nonexistent-cs2");
        assert_eq!(list(dir)["ready"], false);
        assert!(get(dir, "ak47", "t").unwrap_err().contains("set up the server"));
        assert!(get(dir, "../../x", "t").unwrap_err().contains("no such weapon"));
        assert!(get(dir, "ak47", "x").unwrap_err().contains("t or ct"));
    }

    #[test]
    fn broken_files_are_errors() {
        for n in [0, 3, 16, 40, 200] {
            let junk: Vec<u8> = (0..n).map(|k| (k * 37 % 251) as u8).collect();
            assert!(texture(&junk).is_err() && kv_of(&junk).is_err());
        }
        assert!(pose(&V::Null, &V::Null).is_err() && bones(&V::Null, &HashMap::new()).is_err());
    }

    /// CS2_DIR=<server folder> cargo test viewmodels_of_the_installed_cs2 -- --ignored
    #[test]
    #[ignore]
    fn viewmodels_of_the_installed_cs2() {
        let dir = PathBuf::from(std::env::var("CS2_DIR").unwrap());
        for (w, ..) in WEAPONS {
            for (side, _) in AGENTS {
                let t = std::time::Instant::now();
                match build(&dir, w, side) {
                    Ok(v) => {
                        let tex: Vec<String> = v["textures"].as_object().unwrap().iter().map(|(k, t)| format!("{} {}", k.rsplit('/').next().unwrap(), t.get("error").map(|e| e.to_string()).unwrap_or(format!("{}x{} {}", t["w"], t["h"], t["format"])))).collect();
                        println!("{w} {side}: {} parts, {} KB, {:?}, {}", v["parts"].as_array().unwrap().len(), v.to_string().len() / 1024, t.elapsed(), tex.join("; "));
                        if let Ok(out) = std::env::var("VM_OUT") {
                            std::fs::write(format!("{out}/{w}_{side}.json"), v.to_string()).unwrap();
                        }
                    }
                    Err(e) => println!("{w} {side}: FAILED {e}"),
                }
            }
        }
    }
}
