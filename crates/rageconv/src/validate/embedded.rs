//! Port of rageconv/validate/embedded.py: independent parser for a GTA VI embedded texture dictionary
//! (drawable shader group +0x08). Only what validation executes: `parse`, `_object` and `layout`
//! (`untile`/`decode` are used by rendering tools, not by `validate_bytes`).
use super::mem::{opts, Mem, PyResult};
use std::collections::HashMap;

/// DXGI -> (bytes per element, texels per element side, sRGB).
pub fn dxgi(fmt: u8) -> Option<(i64, i64, bool)> {
    Some(match fmt {
        2 => (16, 1, false),
        10 | 11 => (8, 1, false),
        24 | 28 => (4, 1, false),
        29 => (4, 1, true),
        35 => (4, 1, false),
        49 | 56 => (2, 1, false),
        61 | 65 => (1, 1, false),
        71 => (8, 4, false),
        72 => (8, 4, true),
        74 => (16, 4, false),
        75 => (16, 4, true),
        77 => (16, 4, false),
        78 => (16, 4, true),
        80 | 81 => (8, 4, false),
        83 | 84 => (16, 4, false),
        85 => (2, 1, false),
        87 => (4, 1, false),
        91 => (4, 1, true),
        95 | 96 | 98 => (16, 4, false),
        99 => (16, 4, true),
        _ => return None,
    })
}

const BLOCK: i64 = 4096;
const MAX_TAIL: i64 = 8;
const VIEW_DIM_2D: u64 = 0xFFFF_FFFF_FFFF_0241;

/// SW4K: element-index bit k comes from coordinate bit (axis, n). Bit 0 first.
fn bits(bpe: i64) -> Vec<(char, u32)> {
    let s = match bpe {
        1 => "x0 x1 x2 x3 y0 y1 y2 y3 y4 x4 y5 x5",
        2 => "x0 x1 x2 y0 y1 y2 x3 y3 x4 y4 x5",
        4 => "x0 x1 y0 y1 y2 x2 y3 x3 y4 x4",
        8 => "x0 y0 y1 x1 x2 y2 x3 y3 x4",
        _ => "y0 y1 x0 x1 y2 x2 y3 x3",
    };
    s.split(' ')
        .map(|t| (t.as_bytes()[0] as char, t[1..].parse().unwrap()))
        .collect()
}

fn block_dims(bpe: i64) -> (i64, i64) {
    let b = bits(bpe);
    (
        1 << b.iter().filter(|(a, _)| *a == 'x').count(),
        1 << b.iter().filter(|(a, _)| *a == 'y').count(),
    )
}

fn placement(bpe: i64, byte_offset: i64) -> (i64, i64) {
    let e = byte_offset / bpe;
    let (mut x, mut y) = (0, 0);
    for (k, (axis, n)) in bits(bpe).into_iter().enumerate() {
        if (e >> k) & 1 != 0 {
            if axis == 'x' {
                x |= 1 << n;
            } else {
                y |= 1 << n;
            }
        }
    }
    (x, y)
}

/// One mip level of `layout`: (level, ew, eh, offset, in_tail, tail_x, tail_y, pitch).
#[derive(Clone, Debug, PartialEq)]
pub struct Level {
    pub level: i64,
    pub ew: i64,
    pub eh: i64,
    pub offset: i64,
    pub in_tail: bool,
    pub tail_x: i64,
    pub tail_y: i64,
    pub pitch: i64,
}

fn ceil_div(a: i64, b: i64) -> i64 {
    -((-a).div_euclid(b))
}

/// `layout(width, height, dxgi, mips)` -> levels and the total size of one slice.
pub fn layout(width: i64, height: i64, fmt: u8, mips: i64) -> (Vec<Level>, i64) {
    let (bpe, blk, _) = dxgi(fmt).expect("known DXGI");
    let (bw, bh) = block_dims(bpe);
    let dims: Vec<(i64, i64)> = (0..mips)
        .map(|i| {
            (
                ceil_div((width >> i).max(1), blk),
                ceil_div((height >> i).max(1), blk),
            )
        })
        .collect();
    let mut first_tail = mips;
    if mips > 1 {
        for (i, &(ew, eh)) in dims.iter().enumerate() {
            if ew <= bw / 2 && eh <= bh && mips - i as i64 <= MAX_TAIL {
                first_tail = i as i64;
                break;
            }
        }
    }
    let mut out: Vec<Option<Level>> = vec![None; mips as usize];
    for i in first_tail..mips {
        let k = MAX_TAIL - 1 - (i - first_tail);
        let off = if k > 6 { 16 << k } else { k << 8 };
        let (tx, ty) = placement(bpe, off);
        let (ew, eh) = dims[i as usize];
        out[i as usize] = Some(Level {
            level: i,
            ew,
            eh,
            offset: 0,
            in_tail: true,
            tail_x: tx,
            tail_y: ty,
            pitch: bw,
        });
    }
    let mut pos = if first_tail < mips { BLOCK } else { 0 };
    for i in (0..first_tail).rev() {
        let (ew, eh) = dims[i as usize];
        let (pitch, rows) = (ceil_div(ew, bw) * bw, ceil_div(eh, bh) * bh);
        out[i as usize] = Some(Level {
            level: i,
            ew,
            eh,
            offset: pos,
            in_tail: false,
            tail_x: 0,
            tail_y: 0,
            pitch,
        });
        pos += pitch * rows * bpe;
    }
    (out.into_iter().map(Option::unwrap).collect(), pos)
}

/// A parsed dictionary entry.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub index: usize,
    pub joaat: u32,
    pub key: Option<u64>,
    pub width: u16,
    pub height: u16,
    pub dxgi: u8,
    pub mips: u8,
    pub data: Option<i64>,
    pub size: i64,
    pub object: i64,
}

#[derive(Clone, Debug, Default)]
pub struct Dictionary {
    pub by_joaat: HashMap<u32, usize>,
    pub by_key: HashMap<u64, usize>,
    pub entries: Vec<Entry>,
}

impl Dictionary {
    pub fn get_joaat(&self, h: u32) -> Option<&Entry> {
        self.by_joaat.get(&h).map(|&i| &self.entries[i])
    }
    pub fn get_key(&self, k: u64) -> Option<&Entry> {
        self.by_key.get(&k).map(|&i| &self.entries[i])
    }
}

/// `parse(m, td, where)`.
pub fn parse(m: &mut Mem, td: i64, where_: &str) -> PyResult<Dictionary> {
    let w = format!("{where_}.texture_dictionary");
    let mut res = Dictionary::default();
    if !m.claim('V', td, 0x40, "texture_dictionary", &w) {
        return Ok(res);
    }
    if m.u64(td)? != 0 {
        m.err("embedded.header", &w, "dictionary +0x00 is not zero");
    }
    if m.u32(td + 0x18)? != 1 {
        let v = m.u32(td + 0x18)?;
        m.warn(
            "embedded.header",
            &w,
            format!("dictionary +0x18 = {v} (1 on every native dictionary)"),
        );
    }
    let (nh, ch, nt, ct) = (
        m.u16(td + 0x28)?,
        m.u16(td + 0x2A)?,
        m.u16(td + 0x38)?,
        m.u16(td + 0x3A)?,
    );
    if nh != nt {
        m.err(
            "embedded.count",
            &w,
            format!("hash count {nh} != texture count {nt}"),
        );
        return Ok(res);
    }
    if nh > ch || nt > ct {
        m.err(
            "embedded.count",
            &w,
            format!("count {nt} exceeds capacity ({ch}, {ct})"),
        );
    }
    if nt == 0 {
        return Ok(res);
    }
    let nt = nt as i64;
    let hp = m.ptr(
        td + 0x20,
        &w,
        "embedded_hashes",
        opts().req(true).size(4 * nt).align(4),
    )?;
    let tp = m.ptr(
        td + 0x30,
        &w,
        "embedded_textures",
        opts().req(true).size(8 * nt).align(8),
    )?;
    let (Some(hp), Some(tp)) = (hp, tp) else {
        return Ok(res);
    };
    m.claim('V', hp, 4 * nt, "embedded_hashes", &w);
    m.claim('V', tp, 8 * nt, "embedded_texture*[]", &w);
    let hashes: Vec<u32> = (0..nt)
        .map(|i| m.u32(hp + 4 * i))
        .collect::<PyResult<_>>()?;
    if hashes.windows(2).any(|p| p[0] >= p[1]) {
        m.err(
            "embedded.hash_order",
            &w,
            "dictionary hashes are not strictly ascending",
        );
    }
    for (i, &h) in hashes.iter().enumerate() {
        let wi = format!("{w}[{i}]");
        let o = m.ptr(
            tp + 8 * i as i64,
            &wi,
            "embedded_texture",
            opts().req(true).size(0x70).align(16),
        )?;
        if let Some(o) = o {
            if let Some(e) = object(m, o, h, i, &wi)? {
                let idx = res.entries.len();
                let key = e.key;
                res.entries.push(e);
                res.by_joaat.insert(h, idx);
                if let Some(k) = key {
                    res.by_key.insert(k, idx);
                }
            }
        }
    }
    Ok(res)
}

fn object(m: &mut Mem, o: i64, h: u32, i: usize, w: &str) -> PyResult<Option<Entry>> {
    m.claim('V', o, 0x70, "embedded_texture", w);
    let mut ok = true;
    if m.u64(o)? != 0 {
        m.err("embedded.vtable", w, "texture object +0x00 is not zero");
    }
    if m.u32(o + 0x10)? != 0x980 {
        let v = m.u32(o + 0x10)?;
        m.err(
            "embedded.marker",
            w,
            format!("texture object +0x10 = 0x{v:X}, 0x980 expected"),
        );
        ok = false;
    }
    if m.u64(o + 0x28)? != 0x5000_0000 + o as u64 + 0x50 {
        m.err(
            "embedded.view",
            w,
            "+0x28 does not point at the object's own +0x50",
        );
    }
    if m.u8(o + 0x40)? != 5 {
        let v = m.u8(o + 0x40)?;
        m.err(
            "embedded.tile_mode",
            w,
            format!("tile mode {v} (only 5 = 4 KiB standard measured)"),
        );
        ok = false;
    }
    if m.u16(o + 0x46)? != 1 || m.u32(o + 0x4C)? != 2 {
        m.warn(
            "embedded.constants",
            w,
            "+0x46 / +0x4C differ from the native 1 / 2",
        );
    }
    if m.u64(o + 0x60)? != VIEW_DIM_2D {
        let v = m.u64(o + 0x60)?;
        m.warn("embedded.view_dim", w, format!("+0x60 = 0x{v:X}"));
    }
    let (width, height, depth) = (m.u16(o + 0x38)?, m.u16(o + 0x3A)?, m.u16(o + 0x3C)?);
    let (dim, fmt, mips, flags) = (
        m.u8(o + 0x3E)?,
        m.u8(o + 0x3F)?,
        m.u8(o + 0x42)?,
        m.u8(o + 0x43)?,
    );
    if dim != 1 || depth != 1 {
        m.err(
            "embedded.dimension",
            w,
            format!("dimension {dim} depth {depth}: only 2D single-slice is validated"),
        );
        ok = false;
    }
    let Some((bpe, _blk, srgb)) = dxgi(fmt) else {
        m.err("embedded.format", w, format!("DXGI {fmt} unknown"));
        return Ok(None);
    };
    if !((1..=16384).contains(&width) && (1..=16384).contains(&height)) {
        m.err("embedded.size", w, format!("size {width}x{height}"));
        return Ok(None);
    }
    let bitlen = 16 - width.max(height).leading_zeros() as u8;
    if !(1 <= mips && mips <= bitlen) {
        m.err(
            "embedded.mips",
            w,
            format!("mip count {mips} for {width}x{height}"),
        );
        return Ok(None);
    }
    if m.u16(o + 0x0C)? as i64 != bpe {
        let v = m.u16(o + 0x0C)?;
        m.err(
            "embedded.element_size",
            w,
            format!("element bytes {v} != {bpe} for DXGI {fmt}"),
        );
        ok = false;
    }
    if (flags & 0x80 != 0) != srgb {
        let s = if srgb { "True" } else { "False" };
        m.warn(
            "embedded.srgb_flag",
            w,
            format!("+0x43 = 0x{flags:X} but DXGI {fmt} sRGB={s} (natives: 0x80 iff sRGB)"),
        );
    }
    let (_, total) = layout(width as i64, height as i64, fmt, mips as i64);
    let size = m.u32(o + 0x08)? as i64 * m.u16(o + 0x0C)? as i64;
    if size != total {
        m.err(
            "embedded.data_size",
            w,
            format!("element count x bytes = {size}, tiled chain of {mips} mips = {total}"),
        );
        ok = false;
    }
    let data = m.ptr(
        o + 0x18,
        w,
        "embedded_texture_data",
        opts()
            .space(Some('P'))
            .req(true)
            .size(size.max(1))
            .align(4096),
    )?;
    match data {
        None => ok = false,
        Some(d) => {
            m.claim('P', d, size, "embedded_texture_data", w);
        }
    }
    let mut key = None;
    let rec = m.ptr(
        o + 0x30,
        w,
        "embedded_texture_record",
        opts().req(true).size(0x10).align(8),
    )?;
    if let Some(rec) = rec {
        let nxt = m.u64(rec)?;
        m.claim('V', rec, 0x10, "property_node", &format!("{w}.record"));
        if nxt & 7 != 5 {
            m.err(
                "embedded.record",
                w,
                "name record: first node is not a tag-5 key node",
            );
        } else {
            key = Some(m.u64(rec + 8)?);
            let b = m.ptr(
                rec,
                w,
                "embedded_texture_record",
                opts().tag(3).req(true).size(0x10).align(8),
            )?;
            if let Some(b) = b {
                m.claim('V', b, 0x10, "property_node", &format!("{w}.record"));
                if m.u64(b)? != 6 {
                    m.err(
                        "embedded.record",
                        w,
                        "name record: second node is not a terminal tag-6 node",
                    );
                } else if m.u32(b + 8)? != h {
                    let v = m.u32(b + 8)?;
                    m.err(
                        "embedded.key_mismatch",
                        w,
                        format!("record joaat {v:08X} != dictionary hash {h:08X}"),
                    );
                }
            }
        }
    }
    Ok(Some(Entry {
        index: i,
        joaat: h,
        key,
        width,
        height,
        dxgi: fmt,
        mips,
        data: if ok { data } else { None },
        size,
        object: o,
    }))
}
