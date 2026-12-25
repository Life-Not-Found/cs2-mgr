//! Reads CS2's compiled files (Source 2 resources) out of the server install: blocks, binary KV3 (versions 4 and 5),
//! meshoptimizer vertex and index buffers, LZ4. Only what viewmodel.rs needs. Every read is bounds-checked: a file from
//! a newer CS2 gives an error, never a panic.
//!
//! The formats follow ValveResourceFormat (https://github.com/ValveResourceFormat/ValveResourceFormat, MIT) and
//! meshoptimizer's vertexcodec.cpp / indexcodec.cpp (https://github.com/zeux/meshoptimizer, MIT).

use std::io::Read;

pub fn u16_at(b: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(o..o.checked_add(2)?)?.try_into().ok()?))
}

pub fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(o..o.checked_add(4)?)?.try_into().ok()?))
}

pub fn f32_at(b: &[u8], o: usize) -> Option<f32> {
    u32_at(b, o).map(f32::from_bits)
}

/// The blocks of a compiled resource: (name, bytes), in file order (other blocks point at them by that number).
pub fn blocks(file: &[u8]) -> Result<Vec<([u8; 4], &[u8])>, String> {
    let bad = || "bad block table".to_string();
    let first = 8 + u32_at(file, 8).ok_or_else(bad)? as usize;
    let count = u32_at(file, 12).ok_or_else(bad)? as usize;
    (0..count.min(4096))
        .map(|k| {
            let at = first + k * 12;
            let name: [u8; 4] = file.get(at..at + 4).ok_or_else(bad)?.try_into().map_err(|_| bad())?;
            let off = at + 4 + u32_at(file, at + 4).ok_or_else(bad)? as usize;
            let size = u32_at(file, at + 8).ok_or_else(bad)? as usize;
            Ok((name, file.get(off..off.saturating_add(size)).ok_or("block outside the file")?))
        })
        .collect()
}

pub fn block<'a>(blocks: &[([u8; 4], &'a [u8])], name: &[u8; 4]) -> Result<&'a [u8], String> {
    blocks.iter().find(|b| &b.0 == name).map(|b| b.1).ok_or_else(|| format!("no {} block", String::from_utf8_lossy(name)))
}

// ------------------------------------------------------------------ KV3

#[derive(Debug, Clone, PartialEq)]
pub enum V {
    Null,
    Bool(bool),
    Int(i64),
    Num(f64),
    Str(String),
    Blob(Vec<u8>),
    Arr(Vec<V>),
    Obj(Vec<(String, V)>),
}

static NULL: V = V::Null;

impl V {
    /// A member, or null.
    pub fn get(&self, key: &str) -> &V {
        match self {
            V::Obj(o) => o.iter().find(|(k, _)| k == key).map(|(_, v)| v).unwrap_or(&NULL),
            _ => &NULL,
        }
    }
    pub fn arr(&self) -> &[V] {
        match self {
            V::Arr(a) => a,
            _ => &[],
        }
    }
    pub fn str(&self) -> &str {
        match self {
            V::Str(s) => s,
            _ => "",
        }
    }
    pub fn int(&self) -> Option<i64> {
        match self {
            V::Int(i) => Some(*i),
            V::Num(n) => Some(*n as i64),
            V::Bool(b) => Some(*b as i64),
            _ => None,
        }
    }
    pub fn num(&self) -> f32 {
        match self {
            V::Int(i) => *i as f32,
            V::Num(n) => *n as f32,
            _ => 0.0,
        }
    }
    pub fn on(&self) -> bool {
        self.int().unwrap_or(0) != 0
    }
    /// A blob, or an array of small numbers, as bytes.
    pub fn bytes(&self) -> Vec<u8> {
        match self {
            V::Blob(b) => b.clone(),
            V::Arr(a) => a.iter().map(|v| v.int().unwrap_or(0) as u8).collect(),
            _ => Vec::new(),
        }
    }
    pub fn floats(&self) -> Vec<f32> {
        self.arr().iter().map(V::num).collect()
    }
}

/// What is left of one of KV3's lanes (values of one size, packed).
#[derive(Default, Clone, Copy)]
struct Lanes<'a> {
    b1: &'a [u8],
    b2: &'a [u8],
    b4: &'a [u8],
    b8: &'a [u8],
}

fn take<'a>(lane: &mut &'a [u8], n: usize) -> Result<&'a [u8], String> {
    if lane.len() < n {
        return Err("KV3 ends early".into());
    }
    let (a, b) = lane.split_at(n);
    *lane = b;
    Ok(a)
}

fn i4(lane: &mut &[u8]) -> Result<i32, String> {
    Ok(i32::from_le_bytes(take(lane, 4)?.try_into().unwrap()))
}

fn i8b(lane: &mut &[u8]) -> Result<[u8; 8], String> {
    Ok(take(lane, 8)?.try_into().unwrap())
}

fn zstd(src: &[u8], limit: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut src = src;
    let dec = ruzstd::decoding::StreamingDecoder::new(&mut src).map_err(|e| format!("zstd: {e}"))?;
    dec.take(limit as u64 + 1).read_to_end(&mut out).map_err(|e| format!("zstd: {e}"))?;
    Ok(out)
}

/// One LZ4 block.
pub fn lz4(src: &[u8], size: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(size.min(64 << 20));
    lz4_more(src, &mut out, size)?;
    if out.len() != size {
        return Err("bad LZ4 data".into());
    }
    Ok(out)
}

/// Adds a block to what is already unpacked (it may refer back to it), up to `size` bytes in all.
fn lz4_more(src: &[u8], out: &mut Vec<u8>, size: usize) -> Result<(), String> {
    let bad = || "bad LZ4 data".to_string();
    let mut p = 0;
    let more = |p: &mut usize, n: usize| -> Result<usize, String> {
        let mut n = n;
        if n == 15 {
            loop {
                let b = *src.get(*p).ok_or_else(bad)?;
                *p += 1;
                n += b as usize;
                if b != 255 {
                    break;
                }
            }
        }
        Ok(n)
    };
    while p < src.len() {
        let token = src[p] as usize;
        p += 1;
        let lit = more(&mut p, token >> 4)?;
        out.extend_from_slice(src.get(p..p.saturating_add(lit)).ok_or_else(bad)?);
        p += lit;
        if p >= src.len() {
            break;
        }
        let back = u16_at(src, p).ok_or_else(bad)? as usize;
        p += 2;
        let len = more(&mut p, token & 15)? + 4;
        if back == 0 || back > out.len() || out.len() + len > size {
            return Err(bad());
        }
        let from = out.len() - back;
        for k in 0..len {
            out.push(out[from + k]);
        }
    }
    if out.len() > size {
        return Err(bad());
    }
    Ok(())
}

struct Kv3<'a> {
    strings: Vec<String>,
    types: &'a [u8],
    objects: &'a [u8],
    main: Lanes<'a>,
    aux: Lanes<'a>,
    v5: bool,
    blobs: std::vec::IntoIter<Vec<u8>>,
    depth: usize,
}

/// Cuts a decompressed buffer into its lanes; gives them and where they end.
fn lanes(buf: &[u8], mut at: usize, n: [usize; 4]) -> Result<(Lanes<'_>, usize), String> {
    let mut out: [&[u8]; 4] = [&[]; 4];
    for (k, size) in [1usize, 2, 4, 8].into_iter().enumerate() {
        if n[k] > 0 {
            at = at.next_multiple_of(size);
            let end = n[k].checked_mul(size).and_then(|l| at.checked_add(l)).ok_or("bad KV3 sizes")?;
            out[k] = buf.get(at..end).ok_or("KV3 buffer too short")?;
            at = end;
        }
    }
    Ok((Lanes { b1: out[0], b2: out[1], b4: out[2], b8: out[3] }, at))
}

const KV3_LIMIT: usize = 256 << 20;

/// A binary KV3 block (version 4 or 5).
pub fn kv3(block: &[u8]) -> Result<V, String> {
    let magic = u32_at(block, 0).ok_or("empty KV3")?;
    let version = magic & 0xFF;
    if magic >> 8 != 0x4B_5633 || !(4..=5).contains(&version) {
        return Err("not KV3 version 4 or 5".into());
    }
    let v5 = version == 5;
    let method = u32_at(block, 20).ok_or("short KV3 header")?;
    if method > 2 {
        return Err(format!("KV3 compression {method} is not supported"));
    }
    let h = |o: usize| u32_at(block, o).map(|v| v as usize).ok_or("short KV3 header");
    // 24: dictionary id, frame size; 28..: counts
    let (n1, n4, n8, types, total, packed, blob_count, blob_total) = (h(28)?, h(32)?, h(36)?, h(40)?, h(48)?, h(52)?, h(56)?, h(60)?);
    let n2 = h(64)?;
    if total > KV3_LIMIT || blob_total > KV3_LIMIT || blob_count > 1 << 20 {
        return Err("KV3 too big".into());
    }
    let mut at: usize = if v5 { 120 } else { 72 };
    let read = |at: &mut usize, size: usize, packed: usize| -> Result<Vec<u8>, String> {
        let len = if method == 0 { size } else { packed };
        let src = block.get(*at..at.saturating_add(len)).ok_or("KV3 buffer outside the block")?;
        *at += len;
        match method {
            0 => Ok(src.to_vec()),
            1 => lz4(src, size),
            _ if size == 0 => Ok(Vec::new()),
            _ => zstd(src, KV3_LIMIT),
        }
    };
    let (size1, packed1) = if v5 { (h(72)?, h(76)?) } else { (total, packed) };
    let buf1 = read(&mut at, size1, packed1)?;
    let (mut l1, mut end) = lanes(&buf1, 0, [n1, n2, n4, n8])?;
    if !v5 && n8 == 0 {
        end = end.next_multiple_of(8);
    }
    let count = i4(&mut l1.b4)?.max(0) as usize;
    let mut strings = Vec::new();
    let mut text = if v5 { l1.b1 } else { buf1.get(end..).ok_or("KV3 buffer too short")? };
    let text_all = text.len();
    for _ in 0..count {
        let n = text.iter().position(|&c| c == 0).ok_or("KV3 strings end early")?;
        strings.push(String::from_utf8_lossy(&text[..n]).into_owned());
        text = &text[n + 1..];
    }
    let buf2;
    let (main, objects, type_lane, rest) = if v5 {
        l1.b1 = text;
        buf2 = read(&mut at, h(80)?, h(84)?)?;
        let objects = h(108)?.checked_mul(4).ok_or("bad KV3 sizes")?;
        let (l2, end) = lanes(&buf2, objects, [h(88)?, h(92)?, h(96)?, h(100)?])?;
        (l2, buf2.get(..objects).ok_or("KV3 buffer too short")?, buf2.get(end..end.saturating_add(types)).ok_or("KV3 buffer too short")?, &buf2[end + types..])
    } else {
        let used = text_all - text.len();
        let n = types.checked_sub(used).ok_or("bad KV3 sizes")?;
        (l1, &[][..], text.get(..n).ok_or("KV3 buffer too short")?, &text[n..])
    };
    let mut blobs = Vec::new();
    if blob_count > 0 {
        let sizes = (0..blob_count).map(|k| u32_at(rest, k * 4).map(|s| s as usize).ok_or("no blob sizes")).collect::<Result<Vec<_>, _>>()?;
        if sizes.iter().sum::<usize>() != blob_total {
            return Err("KV3 blob sizes do not add up".into());
        }
        let all = match method {
            0 => read(&mut at, blob_total, 0)?,
            2 if v5 => read(&mut at, blob_total, packed.checked_sub(packed1 + h(84)?).ok_or("bad KV3 sizes")?)?,
            2 => buf1.get(total..).ok_or("no blobs")?.to_vec(),
            // frames that refer back to the ones before; their packed sizes follow the blob sizes and an end mark
            _ => {
                let mut out = Vec::with_capacity(blob_total);
                let mut k = blob_count * 4 + 4;
                while out.len() < blob_total {
                    let packed = u16_at(rest, k).ok_or("no LZ4 frame sizes")? as usize;
                    k += 2;
                    let (src, had) = (block.get(at..at + packed).ok_or("KV3 blobs outside the block")?, out.len());
                    at += packed;
                    lz4_more(src, &mut out, blob_total)?;
                    if out.len() == had {
                        return Err("bad LZ4 data".into());
                    }
                }
                out
            }
        };
        let mut src = &all[..];
        for s in sizes {
            blobs.push(take(&mut src, s)?.to_vec());
        }
    }
    let mut k = Kv3 { strings, types: type_lane, objects, main, aux: l1, v5, blobs: blobs.into_iter(), depth: 0 };
    let t = k.kind()?;
    k.value(t, false)
}

impl Kv3<'_> {
    fn kind(&mut self) -> Result<u8, String> {
        let t = take(&mut self.types, 1)?[0];
        for bit in [0x80, 0x40] {
            if t & bit != 0 {
                take(&mut self.types, 1)?; // a flag (resource name, sound event, ...)
            }
        }
        Ok(t & 0x3F)
    }

    fn string(&mut self) -> Result<String, String> {
        let id = i4(&mut self.main.b4)?;
        Ok(usize::try_from(id).ok().and_then(|i| self.strings.get(i)).cloned().unwrap_or_default())
    }

    fn value(&mut self, t: u8, aux: bool) -> Result<V, String> {
        let l = if aux { &mut self.aux } else { &mut self.main };
        Ok(match t {
            1 => V::Null,
            2 => V::Bool(take(&mut l.b1, 1)?[0] != 0),
            3 => V::Int(i64::from_le_bytes(i8b(&mut l.b8)?)),
            4 => V::Int(u64::from_le_bytes(i8b(&mut l.b8)?) as i64),
            5 => V::Num(f64::from_le_bytes(i8b(&mut l.b8)?)),
            6 => V::Str(self.string()?),
            7 => V::Blob(self.blobs.next().ok_or("KV3 has fewer blobs than it uses")?),
            8 | 10 | 24 | 25 => {
                let n = if matches!(t, 8 | 10) { i4(&mut self.main.b4)?.max(0) as usize } else { take(&mut self.main.b1, 1)?[0] as usize };
                self.nest(|s| {
                    let of = if t == 8 { None } else { Some(s.kind()?) };
                    let mut a = Vec::with_capacity(n.min(1 << 16));
                    for _ in 0..n {
                        let e = match of {
                            Some(e) => e,
                            None => s.kind()?,
                        };
                        a.push(s.value(e, t == 25)?);
                    }
                    Ok(V::Arr(a))
                })?
            }
            9 => {
                let n = i4(if self.v5 { &mut self.objects } else { &mut self.main.b4 })?.max(0) as usize;
                self.nest(|s| {
                    let mut o = Vec::with_capacity(n.min(1 << 12));
                    for _ in 0..n {
                        let e = s.kind()?;
                        let name = s.string()?;
                        o.push((name, s.value(e, false)?));
                    }
                    Ok(V::Obj(o))
                })?
            }
            11 => V::Int(i4(&mut l.b4)? as i64),
            12 => V::Int(i4(&mut l.b4)? as u32 as i64),
            13 => V::Bool(true),
            14 => V::Bool(false),
            15 | 26 => V::Int(0),
            16 | 27 => V::Int(1),
            17 => V::Num(0.0),
            18 => V::Num(1.0),
            19 => V::Num(f32::from_bits(i4(&mut l.b4)? as u32) as f64),
            20 => V::Int(i16::from_le_bytes(take(&mut l.b2, 2)?.try_into().unwrap()) as i64),
            21 => V::Int(u16::from_le_bytes(take(&mut l.b2, 2)?.try_into().unwrap()) as i64),
            22 => V::Int(take(&mut l.b1, 1)?[0] as i8 as i64),
            23 => V::Int(take(&mut l.b1, 1)?[0] as i64),
            _ => return Err(format!("unknown KV3 type {t}")),
        })
    }

    fn nest(&mut self, f: impl FnOnce(&mut Self) -> Result<V, String>) -> Result<V, String> {
        if self.depth > 64 {
            return Err("KV3 nested too deep".into());
        }
        self.depth += 1;
        let r = f(self);
        self.depth -= 1;
        r
    }
}

// ------------------------------------------------------------------ meshoptimizer

/// One group of 16 bytes, `bits` each, the all-ones value standing for a byte that follows.
fn bytes_group(src: &mut &[u8], out: &mut [u8], bits: usize) -> Result<(), String> {
    match bits {
        0 => out[..16].fill(0),
        8 => out[..16].copy_from_slice(take(src, 16)?),
        _ => {
            let head = take(src, bits * 2)?;
            let full = (1u8 << bits) - 1;
            for (k, o) in out[..16].iter_mut().enumerate() {
                let b = head[k * bits / 8];
                // 1-bit groups run from the lowest bit, the others from the highest
                let at = k * bits % 8;
                let v = if bits == 1 { b >> at & 1 } else { b >> (8 - bits - at) & full };
                *o = if v == full { take(src, 1)?[0] } else { v };
            }
        }
    }
    Ok(())
}

/// A vertex buffer (meshopt_decodeVertexBuffer, versions 0 and 1).
pub fn vertices(count: usize, size: usize, src: &[u8]) -> Result<Vec<u8>, String> {
    if size == 0 || size > 256 || size % 4 != 0 || count > 1 << 22 {
        return Err("bad vertex size".into());
    }
    let head = *src.first().ok_or("empty vertex buffer")?;
    let version = head & 15;
    if head & 0xF0 != 0xA0 || version > 1 {
        return Err("not a meshoptimizer vertex buffer".into());
    }
    let mut src = &src[1..];
    let tail = size + if version == 0 { 0 } else { size / 4 };
    let start = src.len().checked_sub(tail).ok_or("vertex buffer too short")?;
    let mut last = src[start..start + size].to_vec();
    let channels = src[start + size..].to_vec();
    let block = ((8192 / size) & !15).min(256);
    let mut out = vec![0u8; count * size];
    let mut done = 0;
    while done < count {
        let n = block.min(count - done);
        let aligned = n.next_multiple_of(16);
        let control = if version == 0 { &[][..] } else { take(&mut src, size / 4)? };
        let mut buf = vec![0u8; aligned * 4 + 16];
        for k in (0..size).step_by(4) {
            for j in 0..4 {
                let ctrl = if version == 0 { 0 } else { control[k / 4] >> (j * 2) & 3 };
                let lane = &mut buf[j * n..j * n + aligned];
                match ctrl {
                    3 => lane[..n].copy_from_slice(take(&mut src, n)?),
                    2 => lane[..n].fill(0),
                    _ => {
                        let head = take(&mut src, (aligned / 16).div_ceil(4))?;
                        let bits: &[usize] = match (version, ctrl) {
                            (0, _) => &[0, 2, 4, 8],
                            (_, 0) => &[0, 1, 2, 4],
                            _ => &[1, 2, 4, 8],
                        };
                        for g in 0..aligned / 16 {
                            bytes_group(&mut src, &mut lane[g * 16..], bits[(head[g / 4] >> (g % 4 * 2) & 3) as usize])?;
                        }
                    }
                }
            }
            let ch = if version == 0 { 0 } else { channels[k / 4] };
            let step = match ch & 3 {
                0 => 1,
                1 => 2,
                2 => 4,
                _ => return Err("bad vertex channel".into()),
            };
            let word = |b: &[u8], at: usize, by: usize| (0..step).fold(0u32, |v, j| v | (b[at + by * j] as u32) << (8 * j));
            for part in (0..4).step_by(step) {
                let mut p = word(&last, k + part, 1);
                for i in 0..n {
                    let v = word(&buf, part * n + i, n);
                    p = match step {
                        1 => (((v as u8) >> 1) ^ 0u8.wrapping_sub(v as u8 & 1)).wrapping_add(p as u8) as u32,
                        2 => (((v as u16) >> 1) ^ 0u16.wrapping_sub(v as u16 & 1)).wrapping_add(p as u16) as u32,
                        _ => v.rotate_left((32 - (ch as u32 >> 4)) & 31) ^ p,
                    };
                    let at = (done + i) * size + k + part;
                    out[at..at + step].copy_from_slice(&p.to_le_bytes()[..step]);
                }
            }
        }
        done += n;
        last.copy_from_slice(&out[(done - 1) * size..done * size]);
    }
    Ok(out)
}

/// An index buffer of triangles (meshopt_decodeIndexBuffer, versions 0 and 1).
pub fn indices(count: usize, src: &[u8]) -> Result<Vec<u32>, String> {
    let short = || "index buffer too short".to_string();
    let head = *src.first().ok_or_else(short)?;
    if head & 0xF0 != 0xE0 || head & 15 > 1 || count % 3 != 0 {
        return Err("not a meshoptimizer index buffer".into());
    }
    let fecmax = if head & 15 >= 1 { 13 } else { 15 };
    let code = src.get(1..1 + count / 3).ok_or_else(short)?;
    let data = &src[1 + count / 3..];
    let table = &data[data.len().checked_sub(16).ok_or_else(short)?..];
    let mut p = 0usize;
    let mut edges = [(0u32, 0u32); 16];
    let mut verts = [0u32; 16];
    let (mut eo, mut vo) = (0usize, 0usize);
    let (mut next, mut last) = (0u32, 0u32);
    let mut out = Vec::with_capacity(count);
    let free = |last: &mut u32, p: &mut usize| -> Result<u32, String> {
        let (mut v, mut shift) = (0u32, 0);
        for _ in 0..5 {
            let b = *data.get(*p).ok_or("index buffer too short")? as u32;
            *p += 1;
            v |= (b & 127).wrapping_shl(shift);
            shift += 7;
            if b < 128 {
                break;
            }
        }
        *last = last.wrapping_add((v >> 1) ^ 0u32.wrapping_sub(v & 1));
        Ok(*last)
    };
    let back = |o: usize, n: usize| o.wrapping_sub(n) & 15;
    macro_rules! edge {
        ($a:expr, $b:expr) => {
            edges[eo] = ($a, $b);
            eo = (eo + 1) & 15;
        };
    }
    macro_rules! vert {
        ($v:expr, $keep:expr) => {
            verts[vo] = $v;
            vo = (vo + $keep as usize) & 15;
        };
    }
    for &c0 in code {
        if c0 < 0xF0 {
            let (a, b) = edges[back(eo, 1 + (c0 >> 4) as usize)];
            let fec = (c0 & 15) as usize;
            let c;
            if fec < fecmax {
                c = if fec == 0 { next } else { verts[back(vo, 1 + fec)] };
                next = next.wrapping_add((fec == 0) as u32);
                vert!(c, fec == 0);
            } else {
                c = if fec != 15 {
                    last = last.wrapping_add((fec as u32 * 2).wrapping_sub(27));
                    last
                } else {
                    free(&mut last, &mut p)?
                };
                vert!(c, true);
            }
            edge!(c, b);
            edge!(a, c);
            out.extend([a, b, c]);
            continue;
        }
        let (fea, aux) = if c0 < 0xFE {
            (0, table[(c0 & 15) as usize])
        } else {
            let x = *data.get(p).ok_or_else(short)?;
            p += 1;
            if x == 0 {
                next = 0;
            }
            (if c0 == 0xFE { 0 } else { 15 }, x)
        };
        let (feb, fec) = ((aux >> 4) as usize, (aux & 15) as usize);
        let slow = c0 >= 0xFE;
        let mut fresh = |f: usize| {
            if f == 0 {
                next = next.wrapping_add(1);
                Some(next.wrapping_sub(1))
            } else {
                None
            }
        };
        let mut a = fresh(fea).unwrap_or(0);
        let mut b = fresh(feb).unwrap_or(verts[back(vo, feb)]);
        let mut c = fresh(fec).unwrap_or(verts[back(vo, fec)]);
        if slow {
            if fea == 15 {
                a = free(&mut last, &mut p)?;
            }
            if feb == 15 {
                b = free(&mut last, &mut p)?;
            }
            if fec == 15 {
                c = free(&mut last, &mut p)?;
            }
        }
        vert!(a, true);
        vert!(b, feb == 0 || (slow && feb == 15));
        vert!(c, fec == 0 || (slow && fec == 15));
        edge!(b, a);
        edge!(c, b);
        edge!(a, c);
        out.extend([a, b, c]);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(v: &V, depth: usize, out: &mut String) {
        let pad = "  ".repeat(depth);
        match v {
            V::Obj(o) => {
                for (k, x) in o {
                    out.push_str(&format!("{pad}{k}: "));
                    if matches!(x, V::Obj(_) | V::Arr(_)) {
                        out.push('\n');
                    }
                    show(x, depth + 1, out);
                }
            }
            V::Arr(a) => {
                if a.iter().all(|x| matches!(x, V::Int(_) | V::Num(_) | V::Bool(_))) {
                    out.push_str(&format!("{pad}[{}] {:?}\n", a.len(), a.iter().take(16).map(V::num).collect::<Vec<_>>()));
                } else {
                    for (i, x) in a.iter().enumerate() {
                        out.push_str(&format!("{pad}- {i}\n"));
                        show(x, depth + 1, out);
                    }
                }
            }
            V::Blob(b) => out.push_str(&format!("<{} bytes>\n", b.len())),
            x => out.push_str(&format!("{x:?}\n")),
        }
    }

    /// S2_VPK=<pak01_dir.vpk> S2_FILE=<path in it> S2_OUT=<text file> cargo test s2_dump -- --ignored
    #[test]
    #[ignore]
    fn s2_dump() {
        let var = |k: &str| std::env::var(k).unwrap();
        let mut out = String::new();
        for name in var("S2_FILE").split(',') {
            let f = crate::bombdamage::vpk_file(std::path::Path::new(&var("S2_VPK")), name).unwrap().expect("not in the vpk");
            out.push_str(&format!("==== {name} {}\n", f.len()));
            for (i, (n, b)) in blocks(&f).unwrap().iter().enumerate() {
                out.push_str(&format!("== {i} {} {} bytes\n", String::from_utf8_lossy(n), b.len()));
                match kv3(b) {
                    Ok(v) => show(&v, 1, &mut out),
                    Err(e) => out.push_str(&format!("  ({e})\n")),
                }
            }
        }
        std::fs::write(var("S2_OUT"), out).unwrap();
    }
}
