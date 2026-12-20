//! Port of rageconv/geometry/vertexblock.py: GTA VI vertex block (GPU) and vertex declaration (CPU).
//!
//! Ported: parse, decode_indices, to_vertexdata, default_layout, encode, build_declaration,
//! parse_declaration (the parts the conversion runs). `validate`, `validate_declaration` and
//! `reencode_native` are research/validation helpers not on the `convert` path.
use super::formats as F;
use super::formats::Quant;
use super::npx::{ncols, rint, rows_f32, rows_f64};
use crate::ir::VertexData;
use crate::pyobj::ToValue;
use crate::value::{Dict, NdArray, Obj, Value};

pub const POS_WORD: u32 = 0x4042;
pub const HEADER_SIZE: usize = 0x80;
pub const DECL_SIZE: usize = 0x140;

pub fn slot_channel(s: u32) -> Option<usize> {
    Some(match s {
        0 => 0,
        1 => 24,
        2 => 4,
        3 => 28,
        4 => 29,
        5 => 8,
        6 => 16,
        7 => 17,
        8 => 20,
        9 => 21,
        10 => 12,
        11 => 9,
        12 => 25,
        13 => 26,
        14 => 30,
        15 => 31,
        16 => 32,
        17 => 33,
        18 => 10,
        19 => 11,
        _ => return None,
    })
}

pub const UV_SLOTS: [u32; 4] = [3, 4, 14, 15];
pub const COLOR_SLOTS: [u32; 3] = [1, 12, 13];
pub const TANGENT_SLOTS: [u32; 3] = [11, 18, 19];

pub fn slot_name(s: u32) -> String {
    match s {
        1 => "color0",
        2 => "normal_tangent",
        3 => "uv0",
        4 => "uv1",
        6 => "weights0",
        7 => "weights1",
        8 => "indices0",
        9 => "indices1",
        11 => "tangent_s11",
        12 => "color1",
        13 => "color2",
        14 => "uv2",
        15 => "uv3",
        17 => "slot17",
        18 => "tangent_s18",
        19 => "tangent_s19",
        _ => return format!("slot{s}"),
    }
    .to_string()
}

fn err<T>(m: impl Into<String>) -> Result<T, String> {
    Err(m.into())
}

/// Ordered `dict` with Python assignment semantics (re-assigning a key keeps its position).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OrderedMap<V>(pub Vec<(u32, V)>);

impl<V: Clone> OrderedMap<V> {
    pub fn set(&mut self, k: u32, v: V) {
        if let Some(e) = self.0.iter_mut().find(|e| e.0 == k) {
            e.1 = v;
        } else {
            self.0.push((k, v));
        }
    }
    pub fn get(&self, k: u32) -> Option<&V> {
        self.0.iter().find(|e| e.0 == k).map(|e| &e.1)
    }
    pub fn contains(&self, k: u32) -> bool {
        self.0.iter().any(|e| e.0 == k)
    }
}

/// slot -> format byte (target layout request)
pub type Layout = OrderedMap<u8>;
/// slot -> (fmt, byte offset, element size)
pub type OutLayout = OrderedMap<(u8, usize, usize)>;

pub fn layout_to_value(l: &OutLayout) -> Value {
    let mut d = Dict::new();
    for (s, (f, o, e)) in &l.0 {
        d.0.push((
            Value::Int(*s as i128),
            Value::Tuple(vec![
                Value::Int(*f as i128),
                Value::Int(*o as i128),
                Value::Int(*e as i128),
            ]),
        ));
    }
    Value::Dict(d)
}

pub fn layout_from_value(v: &Value) -> Result<Layout, String> {
    let d = v.as_dict().ok_or("layout: expected dict")?;
    let mut out = Layout::default();
    for (k, x) in d.iter() {
        out.set(
            k.as_int().ok_or("layout key")? as u32,
            x.as_int().ok_or("layout fmt")? as u8,
        );
    }
    Ok(out)
}

pub fn quant_to_value(offset: [f32; 3], scale: [f32; 3], k: usize) -> Value {
    Value::Tuple(vec![
        Value::Nd(NdArray::from_f32(vec![3], &offset)),
        Value::Nd(NdArray::from_f32(vec![3], &scale)),
        Value::Int(k as i128),
    ])
}

pub fn quant_from_value(v: &Value) -> Result<Quant, String> {
    let s = v.as_seq().ok_or("quant: expected tuple")?;
    let f3 = |x: &Value| -> Result<[f32; 3], String> {
        let a = x.as_nd().ok_or("quant: expected array")?;
        let v: Vec<f64> = a.as_f64_vec();
        Ok([v[0] as f32, v[1] as f32, v[2] as f32])
    };
    let extent = match s.get(3) {
        Some(x) => {
            let a = x.as_nd().ok_or("quant extent")?.as_f64_vec();
            Some([a[0], a[1], a[2]])
        }
        None => None,
    };
    Ok(Quant {
        offset: f3(&s[0])?,
        scale: f3(&s[1])?,
        k: s[2].as_int().ok_or("quant k")? as usize,
        extent,
    })
}

// ------------------------------------------------------------------------------------------ parse
#[derive(Clone, Debug)]
pub struct VertexBlock {
    pub count: usize,
    pub offset: [f32; 3],
    pub scale: [f32; 3],
    pub axis: usize,
    pub q: Vec<[u32; 3]>,
    /// slot -> (fmt, wide, raw bytes), in stream (offset) order
    pub slots: OrderedMap<(u8, bool, Vec<u8>)>,
    pub layout: OrderedMap<usize>,
    pub trailing: Vec<u8>,
}

impl VertexBlock {
    pub fn positions(&self) -> Vec<[f32; 3]> {
        F::dequantise(&self.q, self.offset, self.scale, self.axis)
    }
}

fn u32_at(d: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(d[o..o + 4].try_into().unwrap())
}
fn f32_at(d: &[u8], o: usize) -> f32 {
    f32::from_le_bytes(d[o..o + 4].try_into().unwrap())
}

pub fn parse(data: &[u8], declaration: Option<&[u8]>) -> Result<VertexBlock, String> {
    if data.len() < HEADER_SIZE {
        return err("vertex block shorter than its header");
    }
    let w: Vec<u32> = (0..23).map(|i| u32_at(data, 4 * i)).collect();
    if w[0] != POS_WORD {
        return err(format!(
            "position word 0x{:X} != 0x4042 (0x3063 float blocks not in fixtures)",
            w[0]
        ));
    }
    if u32_at(data, 0x5C) != 0x200 {
        return err("word at 0x5C != 0x200");
    }
    if f32_at(data, 0x7C) != 4.0 {
        return err("float at 0x7C != 4.0");
    }
    let k = u32_at(data, 0x6C);
    if k > 2 {
        return err(format!("axis code {k} > 2"));
    }
    let mut slots: Vec<(u32, usize, u8)> = w[1..]
        .iter()
        .enumerate()
        .filter(|(_, &x)| x != 0)
        .map(|(i, &x)| (i as u32 + 1, (x >> 8) as usize * 2, (x & 0xFF) as u8))
        .collect();
    if slots.is_empty() {
        return err("no attribute slots");
    }
    slots.sort_by_key(|t| t.1);
    let nv = match declaration {
        Some(d) => (u64::from_le_bytes(d[0x138..0x140].try_into().unwrap()) >> 10) as usize,
        None => (slots[0].1 as i64 - HEADER_SIZE as i64).div_euclid(8) as usize,
    };
    if HEADER_SIZE + 8 * nv > slots[0].1 {
        return err("first stream overlaps the positions");
    }
    let mut out = OrderedMap::default();
    let mut layout = OrderedMap::default();
    let mut ends = vec![];
    for (i, &(s, off, f)) in slots.iter().enumerate() {
        let (wide, es) = if f == 0 {
            let wide = match declaration {
                Some(d) => d[0x104 + slot_channel(s).unwrap()] == F::FMT0_U16,
                None => {
                    let nxt = if i + 1 < slots.len() {
                        slots[i + 1].1
                    } else {
                        data.len()
                    };
                    nxt as i64 - off as i64 >= 2 * nv as i64
                }
            };
            (wide, if wide { 2 } else { 1 })
        } else {
            let es = F::elem_size(f, false);
            if es == 0 {
                return err(format!("slot {s}: format 0x{f:02X} has no element size"));
            }
            (false, es)
        };
        let end = off + es * nv;
        if end > data.len() {
            return err(format!(
                "slot {s} stream runs past the block ({end} > {})",
                data.len()
            ));
        }
        if i + 1 < slots.len() && slots[i + 1].1 < end {
            return err(format!("slot {s} stream overlaps slot {}", slots[i + 1].0));
        }
        out.set(s, (f, wide, data[off..end].to_vec()));
        layout.set(s, off);
        ends.push(end);
    }
    let q = F::unpack_q(&data[HEADER_SIZE..HEADER_SIZE + 8 * nv], nv);
    let max_end = *ends.iter().max().unwrap();
    Ok(VertexBlock {
        count: nv,
        offset: [f32_at(data, 0x60), f32_at(data, 0x64), f32_at(data, 0x68)],
        scale: [f32_at(data, 0x70), f32_at(data, 0x74), f32_at(data, 0x78)],
        axis: k as usize,
        q,
        slots: out,
        layout,
        trailing: data[max_end..].to_vec(),
    })
}

/// Blend indices of slot `s` as (n, k) u16 rows (flat, k columns).
pub fn decode_indices(b: &VertexBlock, s: u32) -> Result<(Vec<u16>, usize), String> {
    let (f, wide, raw) = b.slots.get(s).unwrap();
    let n = b.count;
    Ok(match *f {
        0 => {
            if *wide {
                (
                    raw[..2 * n]
                        .chunks_exact(2)
                        .map(|c| u16::from_le_bytes([c[0], c[1]]))
                        .collect(),
                    1,
                )
            } else {
                (raw[..n].iter().map(|&x| x as u16).collect(), 1)
            }
        }
        0x25 => (raw[..4 * n].iter().map(|&x| x as u16).collect(), 4),
        0x4A => (
            raw[..8 * n]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect(),
            4,
        ),
        0x8C => (
            raw[..16 * n]
                .chunks_exact(4)
                .map(|c| (u32::from_le_bytes(c.try_into().unwrap()) & 0xFF) as u16)
                .collect(),
            4,
        ),
        _ => return err(format!("slot {s}: unknown blend index format 0x{f:02X}")),
    })
}

fn hconcat(a: &NdArray, b: &NdArray) -> NdArray {
    let n = a.shape[0];
    let (ka, kb) = (ncols(a), ncols(b));
    let es = a.dtype.size();
    assert_eq!(a.dtype, b.dtype);
    let mut data = Vec::with_capacity(a.data.len() + b.data.len());
    for i in 0..n {
        data.extend_from_slice(&a.data[i * ka * es..(i + 1) * ka * es]);
        data.extend_from_slice(&b.data[i * kb * es..(i + 1) * kb * es]);
    }
    NdArray {
        dtype: a.dtype,
        shape: vec![n, ka + kb],
        data,
        descr: None,
    }
}

/// Decode every slot into IR (to_vertexdata without the re-encode meta).
pub fn to_vertexdata(b: &VertexBlock) -> Result<VertexData, String> {
    let n = b.count;
    let pos = b.positions();
    let mut vd = VertexData {
        positions: super::npx::f32_array(&pos),
        ..Default::default()
    };
    let mut uvs: Vec<Option<NdArray>> = vec![None; 4];
    let mut cols: Vec<Option<NdArray>> = vec![None; 3];
    for (s, (f, _wide, raw)) in &b.slots.0 {
        let (s, f) = (*s, *f);
        if s == 2 && f == 0x21 {
            let mut nr = Vec::with_capacity(3 * n);
            let mut tg = Vec::with_capacity(4 * n);
            for i in 0..n {
                let (a, t) = F::frame_decode(u32_at(raw, 4 * i));
                nr.extend_from_slice(&a);
                tg.extend_from_slice(&t);
            }
            vd.normals = Some(NdArray::from_f32(vec![n, 3], &nr));
            vd.tangents = Some(NdArray::from_f32(vec![n, 4], &tg));
        } else if TANGENT_SLOTS.contains(&s) && f == 0x27 {
            let mut v = Vec::with_capacity(4 * n);
            for i in 0..n {
                let (a, w2) = F::unorm10_decode(u32_at(raw, 4 * i));
                v.extend_from_slice(&a);
                v.push(w2 as f32);
            }
            vd.extra_tangents
                .insert(format!("slot{s}"), NdArray::from_f32(vec![n, 4], &v));
        } else if UV_SLOTS.contains(&s) && (f == 0x28 || f == 0x42) {
            let i = UV_SLOTS.iter().position(|&x| x == s).unwrap();
            let flat: Vec<f32> = if f == 0x28 {
                F::uv28_decode(raw, n).into_iter().flatten().collect()
            } else {
                F::f32_decode(raw, n, 2)
            };
            uvs[i] = Some(NdArray::from_f32(vec![n, 2], &flat));
        } else if COLOR_SLOTS.contains(&s) && f == 0x26 {
            let i = COLOR_SLOTS.iter().position(|&x| x == s).unwrap();
            cols[i] = Some(NdArray::from_u8(vec![n, 4], &raw[..4 * n]));
        } else if s == 8 || s == 9 {
            let (idx, k) = decode_indices(b, s)?;
            let idx = NdArray::from_u16(vec![n, k], &idx);
            vd.blend_indices = Some(match vd.blend_indices.take() {
                None => idx,
                Some(prev) => {
                    if s == 9 {
                        hconcat(&prev, &idx)
                    } else {
                        hconcat(&idx, &prev)
                    }
                }
            });
            if f == 0x8C {
                let hi: Vec<u32> = raw[..16 * n]
                    .chunks_exact(4)
                    .map(|c| u32::from_le_bytes(c.try_into().unwrap()) >> 8)
                    .collect();
                vd.extra_streams
                    .insert(format!("slot{s}_hi"), NdArray::from_u32(vec![n, 4], &hi));
            }
        } else if (s == 6 || s == 7) && f == 0x26 {
            let wts = NdArray::from_u8(vec![n, 4], &raw[..4 * n]);
            vd.blend_weights = Some(match vd.blend_weights.take() {
                None => wts,
                Some(prev) => {
                    if s == 7 {
                        hconcat(&prev, &wts)
                    } else {
                        hconcat(&wts, &prev)
                    }
                }
            });
        } else {
            let es = if n > 0 { raw.len() / n } else { 0 };
            vd.extra_streams
                .insert(format!("slot{s}"), NdArray::from_u8(vec![n, es], raw));
        }
    }
    if let (Some(bi), None) = (&vd.blend_indices, &vd.blend_weights) {
        let k = ncols(bi);
        vd.blend_weights = Some(NdArray::from_u8(vec![n, k], &vec![255u8; n * k]));
    }
    vd.uvs = if uvs.iter().any(|u| u.is_some()) {
        uvs
    } else {
        vec![]
    };
    while matches!(vd.uvs.last(), Some(None)) {
        vd.uvs.pop();
    }
    vd.colors = if cols.iter().any(|c| c.is_some()) {
        cols
    } else {
        vec![]
    };
    while matches!(vd.colors.last(), Some(None)) {
        vd.colors.pop();
    }
    Ok(vd)
}

// ------------------------------------------------------------------------------------------ encode
#[derive(Clone, Debug)]
pub struct EncodedVertices {
    pub block: Vec<u8>,
    pub declaration: Vec<u8>,
    pub count: usize,
    pub layout: OutLayout,
    pub quant: ([f32; 3], [f32; 3], usize),
    pub report: Vec<String>,
}

impl ToValue for EncodedVertices {
    fn to_value(&self) -> Value {
        let mut d = Dict::new();
        d.set("block", Value::Bytes(self.block.clone()));
        d.set("declaration", Value::Bytes(self.declaration.clone()));
        d.set("count", Value::Int(self.count as i128));
        d.set("layout", layout_to_value(&self.layout));
        d.set(
            "quant",
            quant_to_value(self.quant.0, self.quant.1, self.quant.2),
        );
        d.set(
            "report",
            Value::List(self.report.iter().map(|s| Value::Str(s.clone())).collect()),
        );
        Value::Obj(Box::new(Obj {
            class: "EncodedVertices".into(),
            fields: d,
        }))
    }
}

fn all_first_255(w: &NdArray) -> bool {
    let k = ncols(w);
    (0..w.shape[0]).all(|i| w.get_int(i * k) == 255)
}

/// slot -> format chosen from the attributes present (native conventions).
pub fn default_layout(vd: &VertexData, palette_count: Option<i64>) -> Layout {
    let mut lay = Layout::default();
    if vd.normals.is_some() {
        lay.set(2, 0x21);
    }
    for (name, _) in vd.extra_tangents.iter() {
        lay.set(name[4..].parse().unwrap(), 0x27);
    }
    for (i, uv) in vd.uvs.iter().enumerate() {
        if let Some(uv) = uv {
            lay.set(
                UV_SLOTS[i],
                if F::uv28_fits(&rows_f32::<2>(uv)) {
                    0x28
                } else {
                    0x42
                },
            );
        }
    }
    for (i, c) in vd.colors.iter().enumerate() {
        if c.is_some() {
            lay.set(COLOR_SLOTS[i], 0x26);
        }
    }
    if let Some(bi) = &vd.blend_indices {
        let k = ncols(bi);
        let single = vd.blend_weights.as_ref().map_or(true, all_first_255);
        let mx = (0..bi.size())
            .map(|i| bi.get_int(i))
            .max()
            .unwrap_or(0)
            .max(0);
        let big = mx > 255 || palette_count.unwrap_or(0) > 256;
        if k == 1 || single {
            lay.set(8, 0);
        } else {
            lay.set(6, 0x26);
            lay.set(8, if big { 0x4A } else { 0x25 });
            if k > 4 {
                lay.set(7, 0x26);
                lay.set(9, if big { 0x4A } else { 0x25 });
            }
        }
    }
    if vd.extra_streams.get("slot17").is_some() {
        lay.set(17, 0x42);
    }
    lay
}

fn need(cond: bool, what: &str) -> Result<(), String> {
    if cond {
        Ok(())
    } else {
        err(format!("layout needs {what} but the vertex data has none"))
    }
}

/// Columns lo..lo+4 of an (n, k) integer array as i64 rows padded with zeros to 4 (and the real width).
fn int_cols4(a: &NdArray, lo: usize) -> (Vec<[i64; 4]>, usize) {
    let n = a.shape[0];
    let k = ncols(a);
    let w = k.saturating_sub(lo).min(4);
    let rows = (0..n)
        .map(|i| {
            let mut r = [0i64; 4];
            for j in 0..w {
                r[j] = a.get_int(i * k + lo + j) as i64;
            }
            r
        })
        .collect();
    (rows, w)
}

/// Encode IR vertices into a native vertex block + declaration (see vertexblock.py `encode`).
pub fn encode(
    vd: &VertexData,
    layout: Option<&Layout>,
    quant: Option<&Quant>,
    q: Option<&[[u32; 3]]>,
    palette_count: Option<i64>,
    fmt0_wide: Option<bool>,
    frame_form: Option<&[bool]>,
) -> Result<EncodedVertices, String> {
    let n = vd.count();
    let mut report: Vec<String> = vec![];
    let lay = match layout {
        Some(l) => l.clone(),
        None => default_layout(vd, palette_count),
    };
    let positions = rows_f32::<3>(&vd.positions);
    let quant = match quant {
        Some(q) => q.clone(),
        None => F::quant_params(&positions),
    };
    let (off, sc, k) = (quant.offset, quant.scale, quant.k);
    let q: Vec<[u32; 3]> = match q {
        Some(q) => q.to_vec(),
        None => F::quantise(&positions, &quant),
    };
    let mut streams: OrderedMap<Vec<u8>> = OrderedMap::default();
    let mut wide_map: OrderedMap<bool> = OrderedMap::default();
    for &(s, f) in &lay.0 {
        if s == 2 {
            need(vd.normals.is_some(), "normals")?;
            let t = match &vd.tangents {
                Some(t) => t,
                None => {
                    return err("format 0x21 needs tangents; supply them (no silent regeneration)")
                }
            };
            let nr = rows_f64::<3>(vd.normals.as_ref().unwrap());
            let tt = rows_f64::<3>(t);
            let sign: Vec<f64> = if ncols(t) > 3 {
                let k = ncols(t);
                (0..n).map(|i| t.get_f64(i * k + 3)).collect()
            } else {
                vec![1.0; n]
            };
            let words = F::frame_encode(&nr, &tt, &sign, frame_form);
            streams.set(s, words.iter().flat_map(|w| w.to_le_bytes()).collect());
        } else if TANGENT_SLOTS.contains(&s) {
            let key = format!("slot{s}");
            need(vd.extra_tangents.get(&key).is_some(), &key)?;
            let a = vd.extra_tangents.get(&key).unwrap();
            let v = rows_f64::<3>(a);
            let ka = ncols(a);
            let mut out = Vec::with_capacity(4 * n);
            for i in 0..n {
                let w = a.get_f64(i * ka + 3) as f32;
                let w2 = rint(w as f64) as u32;
                out.extend_from_slice(&F::unorm10_encode(v[i], w2).to_le_bytes());
            }
            streams.set(s, out);
        } else if UV_SLOTS.contains(&s) {
            let i = UV_SLOTS.iter().position(|&x| x == s).unwrap();
            need(i < vd.uvs.len() && vd.uvs[i].is_some(), &format!("uv{i}"))?;
            let uv = rows_f32::<2>(vd.uvs[i].as_ref().unwrap());
            if f == 0x28 {
                streams.set(s, F::uv28_encode(&uv)?);
            } else if f == 0x42 {
                streams.set(
                    s,
                    uv.iter().flatten().flat_map(|x| x.to_le_bytes()).collect(),
                );
            } else {
                return err(format!("uv slot {s}: unsupported format 0x{f:02X}"));
            }
        } else if COLOR_SLOTS.contains(&s) {
            let i = COLOR_SLOTS.iter().position(|&x| x == s).unwrap();
            need(
                i < vd.colors.len() && vd.colors[i].is_some(),
                &format!("color{i}"),
            )?;
            let c = vd.colors[i].as_ref().unwrap();
            streams.set(s, (0..c.size()).map(|j| c.get_int(j) as u8).collect());
        } else if s == 6 || s == 7 {
            need(vd.blend_weights.is_some(), "blend weights")?;
            let (w, _) = int_cols4(
                vd.blend_weights.as_ref().unwrap(),
                if s == 6 { 0 } else { 4 },
            );
            streams.set(s, w.iter().flatten().map(|&x| x as u8).collect());
        } else if s == 8 || s == 9 {
            need(vd.blend_indices.is_some(), "blend indices")?;
            let bi = vd.blend_indices.as_ref().unwrap();
            let (idx, _) = int_cols4(bi, if s == 8 { 0 } else { 4 });
            if f == 0 {
                if let Some(bw) = &vd.blend_weights {
                    if !all_first_255(bw) {
                        return err("format 0x00 holds one bone per vertex; weights are not rigid");
                    }
                    let kw = ncols(bw);
                    if ncols(bi) > 1 && (0..n).any(|i| (1..kw).any(|j| bw.get_int(i * kw + j) != 0))
                    {
                        return err("format 0x00: secondary influences with weight");
                    }
                }
                let mx = idx.iter().flatten().max().copied().unwrap_or(0).max(0);
                let wide = fmt0_wide.unwrap_or(mx > 255);
                wide_map.set(s, wide);
                let bytes = if wide {
                    idx.iter()
                        .flat_map(|r| (r[0] as u16).to_le_bytes())
                        .collect()
                } else {
                    idx.iter().map(|r| r[0] as u8).collect()
                };
                streams.set(s, bytes);
            } else if f == 0x25 {
                if idx.iter().flatten().max().copied().unwrap_or(0).max(0) > 255 {
                    return err("format 0x25 holds u8 indices; palette index > 255");
                }
                streams.set(s, idx.iter().flatten().map(|&x| x as u8).collect());
            } else if f == 0x4A {
                streams.set(
                    s,
                    idx.iter()
                        .flatten()
                        .flat_map(|&x| (x as u16).to_le_bytes())
                        .collect(),
                );
            } else if f == 0x8C {
                let hi = vd.extra_streams.get(&format!("slot{s}_hi"));
                let mut out = Vec::with_capacity(16 * n);
                for (i, r) in idx.iter().enumerate() {
                    for j in 0..4 {
                        let mut v = r[j] as u32;
                        if let Some(h) = hi {
                            v |= (h.get_int(i * 4 + j) as u32) << 8;
                        }
                        out.extend_from_slice(&v.to_le_bytes());
                    }
                }
                streams.set(s, out);
            } else {
                return err(format!("blend index format 0x{f:02X} unsupported"));
            }
        } else {
            let key = format!("slot{s}");
            need(vd.extra_streams.get(&key).is_some(), &key)?;
            let arr = vd.extra_streams.get(&key).unwrap();
            let es = F::elem_size(f, false);
            let k = if arr.shape.len() > 1 {
                arr.shape[1..].iter().product()
            } else {
                1
            };
            if arr.shape[0] != n || k != es || arr.dtype.size() != 1 {
                return err(format!(
                    "{key}: raw stream shape ({}, {k}) != ({n}, {es})",
                    arr.shape[0]
                ));
            }
            streams.set(s, (0..arr.size()).map(|j| arr.get_int(j) as u8).collect());
        }
    }
    // attributes present but not written
    let mut present: OrderedMap<bool> = OrderedMap::default();
    present.set(2, vd.normals.is_some());
    present.set(
        6,
        vd.blend_weights.is_some()
            && vd.blend_indices.is_some()
            && !all_first_255(vd.blend_weights.as_ref().unwrap()),
    );
    present.set(8, vd.blend_indices.is_some());
    for (i, uv) in vd.uvs.iter().enumerate() {
        present.set(UV_SLOTS[i], uv.is_some());
    }
    for (i, c) in vd.colors.iter().enumerate() {
        present.set(COLOR_SLOTS[i], c.is_some());
    }
    for (kname, _) in vd.extra_tangents.iter() {
        present.set(kname[4..].parse().unwrap(), true);
    }
    for (kname, _) in vd.extra_streams.iter() {
        if kname.starts_with("slot")
            && kname.len() > 4
            && kname[4..].bytes().all(|b| b.is_ascii_digit())
        {
            present.set(kname[4..].parse().unwrap(), true);
        }
    }
    for &(s, p) in &present.0 {
        if p && !lay.contains(s) {
            report.push(format!(
                "dropped: {} present in source but not in target layout",
                slot_name(s)
            ));
        }
    }
    // assemble
    let mut order: Vec<u32> = streams.0.iter().map(|e| e.0).collect();
    order.sort_by_key(|&s| slot_channel(s).unwrap());
    let mut hdr = vec![0u8; HEADER_SIZE];
    hdr[0..4].copy_from_slice(&POS_WORD.to_le_bytes());
    let mut body = F::pack_q(&q);
    let mut pos = HEADER_SIZE + body.len();
    let mut out_layout = OutLayout::default();
    for s in order {
        let pad = (4 - pos % 4) % 4;
        body.extend(std::iter::repeat(0u8).take(pad));
        pos += pad;
        if pos / 2 > 0xFFFFFF {
            return err("stream offset exceeds the 24-bit slot field");
        }
        let f = *lay.get(s).unwrap();
        let word = ((pos / 2) as u32) << 8 | f as u32;
        hdr[4 * s as usize..4 * s as usize + 4].copy_from_slice(&word.to_le_bytes());
        let es = if f == 0 {
            if *wide_map.get(s).unwrap_or(&false) {
                2
            } else {
                1
            }
        } else {
            F::elem_size(f, false)
        };
        out_layout.set(s, (f, pos, es));
        let st = streams.get(s).unwrap();
        body.extend_from_slice(st);
        pos += st.len();
    }
    hdr[0x5C..0x60].copy_from_slice(&0x200u32.to_le_bytes());
    for i in 0..3 {
        hdr[0x60 + 4 * i..0x64 + 4 * i].copy_from_slice(&off[i].to_le_bytes());
        hdr[0x70 + 4 * i..0x74 + 4 * i].copy_from_slice(&sc[i].to_le_bytes());
    }
    hdr[0x6C..0x70].copy_from_slice(&(k as u32).to_le_bytes());
    hdr[0x7C..0x80].copy_from_slice(&4.0f32.to_le_bytes());
    let mut block = hdr;
    block.extend_from_slice(&body);
    let tail = (4 - block.len() % 4) % 4;
    block.extend(std::iter::repeat(0u8).take(tail));
    let decl = build_declaration(&out_layout, n)?;
    Ok(EncodedVertices {
        block,
        declaration: decl,
        count: n,
        layout: out_layout,
        quant: (off, sc, k),
        report,
    })
}

pub fn build_declaration(layout: &OutLayout, n: usize) -> Result<Vec<u8>, String> {
    let mut d = vec![0u8; DECL_SIZE];
    for c in 0..52 {
        d[4 * c..4 * c + 4].copy_from_slice(&(HEADER_SIZE as u32).to_le_bytes());
    }
    d[0xD0] = 8;
    d[0x104] = 0x10;
    let mut total = 8usize;
    for &(s, (f, off, es)) in &layout.0 {
        let c = slot_channel(s).unwrap();
        d[4 * c..4 * c + 4].copy_from_slice(&(off as u32).to_le_bytes());
        d[0xD0 + c] = es as u8;
        d[0x104 + c] = if f == 0 {
            if es == 2 {
                F::FMT0_U16
            } else {
                F::FMT0_U8
            }
        } else {
            F::fmt_dxgi(f).ok_or_else(|| format!("KeyError: {f}"))?
        };
        total += es;
    }
    if total > 0xFF {
        return err("vertex size exceeds the 8-bit declaration field");
    }
    let packed: u64 = 1 | (total as u64) << 2 | (n as u64) << 10;
    d[0x138..0x140].copy_from_slice(&packed.to_le_bytes());
    Ok(d)
}

#[derive(Clone, Debug)]
pub struct Declaration {
    pub count: u64,
    pub size: u64,
    pub soa: u64,
    pub bit1: u64,
    /// channel -> (offset, size, DXGI code)
    pub channels: Vec<(usize, (u32, u8, u8))>,
}

pub fn parse_declaration(d: &[u8]) -> Declaration {
    let packed = u64::from_le_bytes(d[0x138..0x140].try_into().unwrap());
    let channels = (0..52)
        .filter(|&c| d[0x104 + c] != 0)
        .map(|c| (c, (u32_at(d, 4 * c), d[0xD0 + c], d[0x104 + c])))
        .collect();
    Declaration {
        count: packed >> 10,
        size: (packed >> 2) & 0xFF,
        soa: packed & 1,
        bit1: (packed >> 1) & 1,
        channels,
    }
}
