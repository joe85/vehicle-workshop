//! Port of rageconv/textures/tiling.py: GTA VI Xbox Series (AMD GFX10-style) texture tiling (untile / tile).
//!
//! One slice ("chain") holds, from offset 0: the tail tile with every small level, then the explicit levels
//! smallest first, level 0 last; each level is whole tiles laid row by row.
use super::formats::FormatInfo;

pub const SLOTS_4K: [i64; 7] = [0x800, 0x600, 0x500, 0x400, 0x300, 0x200, 0x100];
pub const SLOTS_64K: [i64; 8] = [0x8000, 0x4000, 0x2000, 0x1000, 0x800, 0x600, 0x500, 0x400];

fn pattern(large: bool, element: i64) -> (&'static str, &'static [i64]) {
    match (large, element) {
        (false, 1) => ("x0 x1 x2 x3 y0 y1 y2 y3 y4 x4 y5 x5", &SLOTS_4K),
        (true, 1) => (
            "x0 x1 x2 y1 y0 y2 x3 y3 y4 x4 y5 x5 y6 x6 y7 x7",
            &SLOTS_64K[..6],
        ),
        (false, 2) => ("x0 x1 x2 y0 y1 y2 x3 y3 x4 y4 x5", &[]),
        (true, 2) => ("x0 x1 x2 y0 y1 y2 x3 y3 x4 y4 x5 y5 x6 y6 x7", &[]),
        (false, 4) => ("x0 x1 y0 y1 y2 x2 y3 x3 y4 x4", &SLOTS_4K),
        (true, 4) => ("x0 x1 y0 y1 x2 y2 y3 x3 y4 x4 y5 x5 y6 x6", &SLOTS_64K[..5]),
        (false, 8) => ("x0 y0 y1 x1 x2 y2 x3 y3 x4", &SLOTS_4K),
        (true, 8) => ("x0 y0 x1 x2 y1 y2 x3 y3 x4 y4 x5 y5 x6", &SLOTS_64K[..7]),
        (false, _) => ("y0 y1 x0 x1 y2 x2 y3 x3", &SLOTS_4K[..6]),
        (true, _) => ("x0 y0 x1 y1 y2 x2 y3 x3 y4 x4 y5 x5", &SLOTS_64K),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    pub pattern: &'static str,
    pub width: i64,
    pub height: i64,
    pub element: i64,
    pub slots: Vec<i64>,
    pub large: bool,
    ax: Vec<i64>,
    ay: Vec<i64>,
}

fn ceil_div(a: i64, b: i64) -> i64 {
    -((-a).div_euclid(b))
}

impl Tile {
    pub fn bytes(&self) -> i64 {
        self.width * self.height * self.element
    }
    pub fn holds_in_tail(&self, ew: i64, eh: i64) -> bool {
        ew <= self.width / 2 && eh <= self.height
    }
    pub fn tiles_bytes(&self, ew: i64, eh: i64) -> i64 {
        ceil_div(ew, self.width) * ceil_div(eh, self.height) * self.bytes()
    }
}

pub fn tile_of(element: i64, large: bool) -> Tile {
    let e = if matches!(element, 1 | 2 | 4 | 8) {
        element
    } else {
        16
    };
    let (pat, slots) = pattern(large, e);
    let nx = pat
        .split_whitespace()
        .filter(|t| t.starts_with('x'))
        .count();
    let ny = pat
        .split_whitespace()
        .filter(|t| t.starts_with('y'))
        .count();
    let (w, h) = (1i64 << nx, 1i64 << ny);
    let mut ax = vec![0i64; w as usize];
    let mut ay = vec![0i64; h as usize];
    for (bit, tok) in pat.split_whitespace().enumerate() {
        let frm: u32 = tok[1..].parse().unwrap();
        let arr = if tok.starts_with('x') {
            &mut ax
        } else {
            &mut ay
        };
        for (c, v) in arr.iter_mut().enumerate() {
            *v |= (((c as i64) >> frm) & 1) << bit;
        }
    }
    Tile {
        pattern: pat,
        width: w,
        height: h,
        element,
        slots: slots.to_vec(),
        large,
        ax,
        ay,
    }
}

/// Byte offset of every element (row-major over (eh, ew)).
fn offsets(at: i64, ew: i64, eh: i64, tile: &Tile) -> Vec<i64> {
    let across = ceil_div(ew, tile.width);
    let mut out = Vec::with_capacity((ew * eh).max(0) as usize);
    for y in 0..eh {
        for x in 0..ew {
            let ti = (y / tile.height) * across + (x / tile.width);
            let idx = tile.ax[(x % tile.width) as usize] | tile.ay[(y % tile.height) as usize];
            out.push(at + ti * tile.bytes() + idx * tile.element);
        }
    }
    out
}

pub fn untile(memory: &[u8], at: i64, ew: i64, eh: i64, tile: &Tile) -> Result<Vec<u8>, String> {
    let off = offsets(at, ew, eh, tile);
    if let Some(&m) = off.iter().max() {
        if m + tile.element > memory.len() as i64 {
            return Err("tiled level extends past memory".into());
        }
    }
    let e = tile.element as usize;
    let mut out = Vec::with_capacity(off.len() * e);
    for o in off {
        out.extend_from_slice(&memory[o as usize..o as usize + e]);
    }
    Ok(out)
}

pub fn place(
    memory: &mut [u8],
    at: i64,
    ew: i64,
    eh: i64,
    elements: &[u8],
    tile: &Tile,
) -> Result<(), String> {
    if elements.len() as i64 != ew * eh * tile.element {
        return Err(format!(
            "level has {} bytes, expected {}",
            elements.len(),
            ew * eh * tile.element
        ));
    }
    let off = offsets(at, ew, eh, tile);
    if let Some(&m) = off.iter().max() {
        if m + tile.element > memory.len() as i64 {
            return Err("tiled level extends past memory".into());
        }
    }
    let e = tile.element as usize;
    for (i, o) in off.into_iter().enumerate() {
        memory[o as usize..o as usize + e].copy_from_slice(&elements[i * e..(i + 1) * e]);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Level {
    /// first tile, or slot within the tail tile
    pub at: i64,
    pub ew: i64,
    pub eh: i64,
    pub tail: bool,
    /// bytes of its tiles (or of the tail tile)
    pub length: i64,
}

impl Level {
    pub fn start(&self) -> i64 {
        if self.tail {
            0
        } else {
            self.at
        }
    }
}

pub fn level_elems(width: i64, height: i64, fmt: &FormatInfo, level: i64) -> (i64, i64) {
    let (w, h) = ((width >> level).max(1), (height >> level).max(1));
    (ceil_div(w, fmt.block), ceil_div(h, fmt.block))
}

pub fn level_count(width: i64, height: i64) -> i64 {
    super::formats::max_mips(width, height)
}

/// Levels a slice chain of `unit` bytes holds, top first (OpenRAGE `chain`).
pub fn chain(
    width: i64,
    height: i64,
    fmt: &FormatInfo,
    tile: &Tile,
    lone: bool,
    unit: i64,
) -> Option<Vec<Level>> {
    let count = level_count(width, height);
    let mut levels = vec![];
    let mut end = unit;
    for level in 0..count {
        let (ew, eh) = level_elems(width, height, fmt, level);
        if tile.holds_in_tail(ew, eh) {
            if end != tile.bytes() {
                return None;
            }
            let slots: Vec<i64> = if level == 0 && lone {
                vec![0]
            } else {
                tile.slots.clone()
            };
            for (at, lv) in slots.into_iter().zip(level..count) {
                let (w2, h2) = level_elems(width, height, fmt, lv);
                levels.push(Level {
                    at,
                    ew: w2,
                    eh: h2,
                    tail: true,
                    length: tile.bytes(),
                });
            }
            return Some(levels);
        }
        let ln = tile.tiles_bytes(ew, eh);
        end -= ln;
        if end < 0 {
            return None;
        }
        levels.push(Level {
            at: end,
            ew,
            eh,
            tail: false,
            length: ln,
        });
        if end == 0 {
            return Some(levels);
        }
    }
    None
}

pub fn chain_lengths(width: i64, height: i64, fmt: &FormatInfo, tile: &Tile) -> Vec<i64> {
    let mut out = vec![];
    let mut total = 0;
    for level in 0..level_count(width, height) {
        let (ew, eh) = level_elems(width, height, fmt, level);
        if tile.holds_in_tail(ew, eh) {
            out.push(total + tile.bytes());
            break;
        }
        total += tile.tiles_bytes(ew, eh);
        out.push(total);
    }
    out
}

/// Chain length needed to hold `mips` top levels (inverse of `chain`).
pub fn chain_unit_for_mips(
    width: i64,
    height: i64,
    fmt: &FormatInfo,
    tile: &Tile,
    mips: i64,
) -> i64 {
    let mut total = 0;
    for level in 0..mips.min(level_count(width, height)) {
        let (ew, eh) = level_elems(width, height, fmt, level);
        if tile.holds_in_tail(ew, eh) {
            return total + tile.bytes();
        }
        total += tile.tiles_bytes(ew, eh);
    }
    total
}

#[allow(clippy::too_many_arguments)]
pub fn read_chain(
    memory: &[u8],
    levels: &[Level],
    base: i64,
    tile: &Tile,
    slices: i64,
    slice_index: i64,
    piece_major: bool,
    unit: i64,
) -> Result<Vec<Vec<u8>>, String> {
    let mut out = vec![];
    for lv in levels {
        let start = lv.start();
        let b = if piece_major {
            slices * start + slice_index * lv.length
        } else {
            slice_index * unit + start
        };
        out.push(untile(
            memory,
            base + b + (lv.at - start),
            lv.ew,
            lv.eh,
            tile,
        )?);
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
pub fn write_chain(
    memory: &mut [u8],
    levels: &[Level],
    mips: &[Vec<u8>],
    tile: &Tile,
    slices: i64,
    slice_index: i64,
    piece_major: bool,
    unit: i64,
) -> Result<(), String> {
    for (lv, data) in levels.iter().zip(mips) {
        let start = lv.start();
        let b = if piece_major {
            slices * start + slice_index * lv.length
        } else {
            slice_index * unit + start
        };
        place(memory, b + (lv.at - start), lv.ew, lv.eh, data, tile)?;
    }
    Ok(())
}
