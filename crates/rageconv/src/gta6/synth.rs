//! Port of rageconv/gta6/synth.py (Gta6Synthesizer: build a NEW GTA VI fragment resource graph).
//!
//! Private copies of other areas' code used here (to be de-duplicated by the lead):
//! - skeleton::vi_skeleton: sibling_links, build_tag_map, tag_capacity_for, encode_local, encode_inverse,
//!   signatures, pose_counts, build_name_trie (+ bind_worlds for missing inverse binds);
//! - geometry::encode: holder_word, the positions/uvs part of permute_vertexdata;
//! - skeleton::translate::JOINT_LIMITS_HEAD.
//! numpy.linalg.eigh (LAPACK dsyevd, lower) is ported in `lapack` below for the PCA boxes of the streaming table.
use super::graph::Graph;
use super::layout::{r, ropt, ArrType, Body, Node, NodeId, Part, Ref, Schema, FV, COOKIE};
use super::reader::{bound_schema, descriptor_schema, matrix_set_schema, page_map_schema, COLLISION_TREE,
                    FRAG_CHILD, FRAG_GROUP, GEOMETRY_TABLE, VERTEX_BUFFER};
use super::schemas as S;
use super::writer::{build_parts, write_resource, Built};
use crate::hashes::{bone_tag, joaat};
use crate::ir;
use crate::npcompat::{pairwise_sum, round_half_even};
use crate::value::{Dict, NdArray, Value};

pub const SUB: &str = "gta6.synth";
pub const BUFFER_VIEW_10: i128 = 0xFFFFFFFFFFFF0214;
pub const TEXREF_40: [u8; 16] = [0xff, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
pub const TABLE_VERSION: i128 = 3;
/// skeleton::translate::JOINT_LIMITS_HEAD (private copy)
const JOINT_LIMITS_HEAD: usize = 0x70;

// ------------------------------------------------------------------------------------------- value helpers
/// Python truthiness of a plain value.
fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::None) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Int(i)) => *i != 0,
        Some(Value::Float(f)) => *f != 0.0,
        Some(Value::Str(s)) => !s.is_empty(),
        Some(Value::Bytes(b)) => !b.is_empty(),
        Some(Value::List(x)) | Some(Value::Tuple(x)) | Some(Value::Set(x)) => !x.is_empty(),
        Some(Value::Dict(d)) => !d.is_empty(),
        Some(Value::Np(a)) => a.get_f64(0) != 0.0,
        Some(_) => true,
    }
}

/// `dict((extras or {}).get(key) or {})`
fn plain(extras: &Dict, key: &str) -> Dict {
    match extras.get(key) {
        Some(Value::Dict(d)) => d.clone(),
        _ => Dict::new(),
    }
}

fn get_int(d: &Dict, k: &str, default: i128) -> i128 {
    match d.get(k) {
        Some(v) => v.as_int().unwrap_or(default),
        None => default,
    }
}

/// `d.get(k, default)` as a field value (missing -> default; a present None stays None).
fn get_fv(d: &Dict, k: &str, default: FV) -> FV {
    match d.get(k) {
        Some(v) => FV::from_value(v),
        None => default,
    }
}

/// `list(d.get(k) or default)`
fn list_or(d: &Dict, k: &str, default: FV) -> FV {
    if truthy(d.get(k)) {
        FV::from_value(d.get(k).unwrap())
    } else {
        default
    }
}

fn f64s(v: &Value) -> Vec<f64> {
    match v {
        Value::Nd(a) | Value::Np(a) => a.as_f64_vec(),
        Value::List(x) | Value::Tuple(x) => x.iter().map(|e| e.as_f64().expect("number")).collect(),
        other => panic!("expected numbers, got {}", other.kind()),
    }
}

fn ints(v: &Value) -> Vec<i128> {
    match v {
        Value::Nd(a) | Value::Np(a) => (0..a.size()).map(|i| a.get_int(i)).collect(),
        Value::List(x) | Value::Tuple(x) => x.iter().map(|e| e.as_int().expect("int")).collect(),
        other => panic!("expected ints, got {}", other.kind()),
    }
}

fn pack_f32(out: &mut Vec<u8>, v: f64) {
    out.extend_from_slice(&(v as f32).to_le_bytes());
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = flate2::Crc::new();
    c.update(data);
    c.sum()
}

// ------------------------------------------------------------------------------------------- node helpers
/// synth.new: schema defaults, then plain values of `base`, then keyword values.
pub fn new(schema: &Schema, base: Option<&Dict>, kw: Vec<(&str, FV)>) -> Node {
    let mut f = schema.defaults();
    if let Some(base) = base {
        for (i, (_, n, t)) in schema.fields.iter().enumerate() {
            let Some(v) = base.get(n) else { continue };
            if !t.is_ptr() && !matches!(v, Value::Dict(_)) {
                f[i] = FV::from_value(v);
            } else if *t == super::layout::FType::OPtr && v.as_int().is_some() && !matches!(v, Value::Np(_)) {
                f[i] = FV::Int(v.as_int().unwrap());
            }
        }
    }
    for (k, v) in kw {
        let i = schema.idx(k).unwrap_or_else(|| panic!("{} has no field {k}", schema.name));
        f[i] = v;
    }
    Node::new(&schema.name, Part::Cpu, Some(schema.clone()), Body::Struct(f), schema.align)
}

/// synth.items: an array of structs from row updates (keys not in the schema are ignored, as in encode).
pub fn items(schema: &Schema, rows: Vec<Vec<(String, FV)>>, kind: Option<&str>, align: Option<usize>) -> Node {
    let full: Vec<Vec<FV>> = rows
        .into_iter()
        .map(|r| {
            let mut d = schema.defaults();
            for (k, v) in r {
                if let Some(i) = schema.idx(&k) {
                    d[i] = v;
                }
            }
            d
        })
        .collect();
    let kind = kind.map(String::from).unwrap_or_else(|| format!("{}[]", schema.name));
    Node::new(&kind, Part::Cpu, Some(schema.clone()), Body::Items(full), align.unwrap_or(schema.align))
}

pub fn arr(typ: &str, values: Vec<FV>, kind: &str, align: usize) -> Node {
    Node::new(kind, Part::Cpu, None, Body::Array { typ: ArrType::parse(typ), items: values }, align)
}

pub fn blob(data: Vec<u8>, kind: &str, align: usize, part: Part, ptrs: Vec<(usize, FV)>) -> Node {
    Node::new(kind, part, None, Body::Blob { data, ptrs }, align)
}

/// Offset of the pointer from the list of lamp surfaces back to its own start.
const LAMP_AREA_OWNER: usize = 0x58;

/// The list of lamp surfaces as in the stock skeletons: one item with two columns, the bones and their surface. All
/// offsets count from the field that holds them.
fn lamp_area_block(rows: &[(u32, f32)], id: u32) -> Vec<u8> {
    const LAMPS: u32 = 0xdb82b1cc;
    const AREAS: u32 = 0xfae1878f;
    const WHOLE: u32 = 0xffff;
    let n = rows.len() as u32;
    let mut words: Vec<u32> = vec![
        // List: one item, 8 bytes further on.
        0, 0, 0, 0, 0, 0, 1, 1, 8, 0,
        // Item at 0x28: two columns at 0x78, the start of the list, and the kind of the item.
        0, 0, 0, 0, 0, 0, 1, 0, 2, 2, 0x28, 0, 0, 0, WHOLE << 16 | 1, id, LAMPS, 0, 0, 0,
        // Columns: name, type, number of rows and the offset of the data.
        LAMPS, WHOLE << 16 | 0x18, 0, 0, n, n, 0x28, 0,
        AREAS, WHOLE << 16 | 0x17, 0, 0, n, n, 0x08 + 4 * n, 0,
    ];
    words.extend(rows.iter().map(|row| row.0));
    words.extend(rows.iter().map(|row| row.1.to_bits()));
    words.into_iter().flat_map(u32::to_le_bytes).collect()
}

pub fn cstr(text: &str, pad: usize) -> Node {
    // latin-1 encoding of the (ASCII) names
    let t: Vec<u8> = text.chars().map(|c| c as u32 as u8).collect();
    Node::new("cstr", Part::Cpu, None, Body::CStr { text: t, pad }, 1)
}

fn rd(node: Option<NodeId>, delta: i64) -> FV {
    node.map(|t| FV::Ref(Ref { target: t, delta, tag: 0 })).unwrap_or(FV::Null)
}

fn ints_fv<T: Copy + Into<i128>>(v: &[T]) -> Vec<FV> {
    v.iter().map(|&x| FV::Int(x.into())).collect()
}

// ------------------------------------------------------------------------------------------- Synthesis
pub struct Synthesis {
    pub graph: Graph,
    /// insertion-ordered: bones, derived_content_keys, derived_bound_keys, carried_nodes
    pub stats: Dict,
    /// per geometry (drawable order): new vertex i = input remap[i]
    pub remaps: Vec<Option<NdArray>>,
}

impl Synthesis {
    pub fn build(&mut self, order: &str) -> Result<Built, String> {
        build_parts(&mut self.graph, order)
    }
    /// Synthesis.write: stored RPF9 resource bytes.
    pub fn write(&mut self, order: &str, level: u32) -> Result<Vec<u8>, String> {
        write_resource(&mut self.graph, order, level)
    }
}

// ------------------------------------------------------------------------------------------- derivations
/// Model +0x28 on vehicles: per geometry u32[36], bit i = skeleton bone i.
pub fn bone_masks(palettes: &[Vec<i128>]) -> Result<Vec<u32>, String> {
    let mut out = vec![];
    for pal in palettes {
        let mut w = [0u32; 36];
        for &b in pal {
            if !(0..36 * 32).contains(&b) {
                return Err(format!("bone index {b} does not fit the 1152-bit mask"));
            }
            w[(b >> 5) as usize] |= 1 << (b & 31);
        }
        out.extend_from_slice(&w);
    }
    Ok(out)
}

pub type Box3 = ([f64; 3], [f64; 3]);

/// Model +0x18 boxes (w lane repeats x); n > 1: the union box first.
pub fn geometry_boxes(boxes: &[Box3]) -> Vec<f64> {
    let row = |lo: [f64; 3], hi: [f64; 3]| vec![lo[0], lo[1], lo[2], lo[0], hi[0], hi[1], hi[2], hi[0]];
    let mut out = vec![];
    if boxes.len() > 1 {
        let mut lo = boxes[0].0;
        let mut hi = boxes[0].1;
        for b in &boxes[1..] {
            for k in 0..3 {
                lo[k] = np_min(lo[k], b.0[k]);
                hi[k] = np_max(hi[k], b.1[k]);
            }
        }
        out.extend(row(lo, hi));
    }
    for b in boxes {
        out.extend(row(b.0, b.1));
    }
    out
}

/// numpy minimum/maximum (NaN propagates)
fn np_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if b < a {
        b
    } else {
        a
    }
}
fn np_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if b > a {
        b
    } else {
        a
    }
}

fn col_min_max(p: &[[f64; 3]]) -> Box3 {
    let mut lo = p[0];
    let mut hi = p[0];
    for x in &p[1..] {
        for k in 0..3 {
            lo[k] = np_min(lo[k], x[k]);
            hi[k] = np_max(hi[k], x[k]);
        }
    }
    (lo, hi)
}

fn rd_u32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
fn rd_f32(b: &[u8], o: usize) -> f64 {
    f32::from_le_bytes(b[o..o + 4].try_into().unwrap()) as f64
}

/// Positions as stored in the vertex block (0x4042 lanes), decoded in float64.
pub fn block_positions(vblock: &[u8], n: usize) -> Option<Vec<[f64; 3]>> {
    if vblock.len() < 0x80 + 8 * n || rd_u32(vblock, 0) & 0xFFFF != 0x4042 {
        return None;
    }
    let off = [rd_f32(vblock, 0x60), rd_f32(vblock, 0x64), rd_f32(vblock, 0x68)];
    let k = rd_u32(vblock, 0x6C);
    let sc = [rd_f32(vblock, 0x70), rd_f32(vblock, 0x74), rd_f32(vblock, 0x78)];
    let order = match k {
        0 => [2, 1, 0],
        1 => [1, 2, 0],
        2 => [0, 1, 2],
        _ => return None,
    };
    Some(
        (0..n)
            .map(|i| {
                let w0 = rd_u32(vblock, 0x80 + 8 * i) as u64;
                let w1 = rd_u32(vblock, 0x84 + 8 * i) as u64;
                let q = [(w0 >> 8) as f64, ((w0 & 0xFF) | ((w1 & 0xFFFF) << 8)) as f64, (w1 >> 16) as f64];
                let v = [q[0] * sc[0] + off[0], q[1] * sc[1] + off[1], q[2] * sc[2] + off[2]];
                [v[order[0]], v[order[1]], v[order[2]]]
            })
            .collect(),
    )
}

/// Model box of one geometry from its stored positions (grid-snapped when the origin lies on the grid).
pub fn snap_box(p: &[[f64; 3]], vblock: Option<&[u8]>, grid: f64) -> Box3 {
    let (lo, hi) = col_min_max(p);
    if let Some(vb) = vblock {
        if vb.len() >= 0x6C {
            let off = [rd_f32(vb, 0x60), rd_f32(vb, 0x64), rd_f32(vb, 0x68)];
            if off.iter().all(|&o| o * grid == round_half_even(o * grid)) {
                let s = |v: [f64; 3]| v.map(|x| round_half_even(x * grid) / grid);
                return (s(lo), s(hi));
            }
        }
    }
    (lo, hi)
}

/// Sum of triangle world areas / sum of UV areas, 0 where either is 0.
pub fn area_ratio(p: &[[f64; 3]], t: &[[usize; 3]], uv: Option<&[[f64; 2]]>) -> f64 {
    let Some(u) = uv else { return 0.0 };
    if t.is_empty() {
        return 0.0;
    }
    let norms: Vec<f64> = t
        .iter()
        .map(|tr| {
            let (a, b, c) = (p[tr[0]], p[tr[1]], p[tr[2]]);
            let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let e2 = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
            let cr = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
            pairwise_sum(&[cr[0] * cr[0], cr[1] * cr[1], cr[2] * cr[2]]).sqrt()
        })
        .collect();
    let a = pairwise_sum(&norms) / 2.0;
    let uvs: Vec<f64> = t
        .iter()
        .map(|tr| {
            let (a, b, c) = (u[tr[0]], u[tr[1]], u[tr[2]]);
            let d1 = [b[0] - a[0], b[1] - a[1]];
            let d2 = [c[0] - a[0], c[1] - a[1]];
            (d1[0] * d2[1] - d1[1] * d2[0]).abs()
        })
        .collect();
    let us = pairwise_sum(&uvs) / 2.0;
    if a > 0.0 && us > 0.0 {
        a / us
    } else {
        0.0
    }
}

/// `(n,3) @ (3,3)` in float64 as numpy/Accelerate evaluates it: fma(a2, b2, fma(a1, b1, a0*b0)).
fn mat_n3(p: &[f64; 3], m: &[[f64; 3]; 3], j: usize) -> f64 {
    // element j of p @ m (m indexed [k][j])
    p[2].mul_add(m[2][j], p[1].mul_add(m[1][j], p[0] * m[0][j]))
}

/// Row 4 element (0x50): min, max on three orthonormal axes, then the axes.
#[path = "accel.rs"]
mod accel;

pub fn oriented_box(p: &[[f64; 3]]) -> Vec<u8> {
    let n = p.len();
    let mut axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    if n >= 3 {
        // np.cov((P - P.mean(0)).T)
        let mut s = [-0.0f64; 3];
        for x in p {
            for k in 0..3 {
                s[k] += x[k];
            }
        }
        let mean = s.map(|v| v / n as f64);
        let x0: Vec<[f64; 3]> = p.iter().map(|x| [x[0] - mean[0], x[1] - mean[1], x[2] - mean[2]]).collect();
        let mut s2 = [-0.0f64; 3];
        for x in &x0 {
            for k in 0..3 {
                s2[k] += x[k];
            }
        }
        let avg = s2.map(|v| v / n as f64);
        let x: Vec<[f64; 3]> = x0.iter().map(|v| [v[0] - avg[0], v[1] - avg[1], v[2] - avg[2]]).collect();
        let fact = 1.0 / (n as f64 - 1.0);
        let mut c = [0.0f64; 9]; // column-major, symmetric
        // np.dot(X, X.T) through Accelerate's dgemm reduction order (accel.rs)
        let cols: [Vec<f64>; 3] = std::array::from_fn(|k| x.iter().map(|v| v[k]).collect());
        for i in 0..3 {
            for j in 0..=i {
                let v = accel::dot(&cols[i], &cols[j]) * fact;
                c[i + 3 * j] = v;
                c[j + 3 * i] = v;
            }
        }
        let vecs = lapack::eigh_lower3(&mut c);
        // v[:, ::-1].T : rows = eigenvectors, largest eigenvalue first
        for (rr, col) in (0..3).rev().enumerate() {
            axes[rr] = [vecs[3 * col], vecs[3 * col + 1], vecs[3 * col + 2]];
        }
        if det3(&axes) < 0.0 {
            axes[2] = axes[2].map(|v| -v);
        }
    }
    // loc = P @ axes.T
    let at = [
        [axes[0][0], axes[1][0], axes[2][0]],
        [axes[0][1], axes[1][1], axes[2][1]],
        [axes[0][2], axes[1][2], axes[2][2]],
    ];
    let loc: Vec<[f64; 3]> = p.iter().map(|x| [mat_n3(x, &at, 0), mat_n3(x, &at, 1), mat_n3(x, &at, 2)]).collect();
    let (mut lo, mut hi) = col_min_max(&loc);
    let (alo, ahi) = col_min_max(p);
    let prod = |a: [f64; 3], b: [f64; 3]| ((b[0] - a[0]) * (b[1] - a[1])) * (b[2] - a[2]);
    if prod(alo, ahi) <= prod(lo, hi) * 1.0001 {
        axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        lo = alo;
        hi = ahi;
    }
    let mut out = vec![];
    for v in [lo, hi].iter().chain(axes.iter()) {
        for &x in v {
            pack_f32(&mut out, x);
        }
        out.extend_from_slice(&[0; 4]);
    }
    out
}

fn det3(m: &[[f64; 3]; 3]) -> f64 {
    m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
}

/// Per-geometry input of the streaming table.
pub struct GeoInfo {
    pub positions: Vec<[f64; 3]>,
    pub triangles: Vec<[usize; 3]>,
    pub uvs: Vec<Option<Vec<[f64; 2]>>>,
    pub bx: Box3,
}

pub struct StreamingTable {
    pub rows: [Vec<u8>; 5],
    pub counts: [usize; 5],
}

/// Drawable +0xB0 rows from LOD -> model -> geometry infos.
pub fn streaming_table(lods: &[Vec<Vec<GeoInfo>>]) -> StreamingTable {
    let (mut row0, mut row1, mut row2, mut row3, mut row4) = (vec![], vec![], vec![], vec![], vec![]);
    let (mut m0, mut p0, mut e0) = (0u16, 0u16, 0u16);
    let (mut n0, mut n1, mut n2, mut n3) = (0, 0, 0, 0);
    let u16s = |v: &mut Vec<u8>, a: u16, b: u16| {
        v.extend_from_slice(&a.to_le_bytes());
        v.extend_from_slice(&b.to_le_bytes());
    };
    for models in lods {
        u16s(&mut row1, m0, m0 + models.len() as u16);
        n1 += 1;
        m0 += models.len() as u16;
        for geos in models {
            u16s(&mut row2, p0, p0 + geos.len() as u16);
            n2 += 1;
            p0 += geos.len() as u16;
            for g in geos {
                for k in 0..4 {
                    let uv = g.uvs.get(k).and_then(|u| u.as_deref());
                    pack_f32(&mut row0, area_ratio(&g.positions, &g.triangles, uv));
                    n0 += 1;
                }
                u16s(&mut row3, e0, e0 + 1);
                n3 += 1;
                e0 += 1;
                row4.extend(oriented_box(&g.positions));
            }
        }
    }
    StreamingTable { rows: [row0, row1, row2, row3, row4], counts: [n0, n1, n2, n3, e0 as usize] }
}

/// Bound geometry octant map.
pub fn octant_lists(v: &[[i64; 3]]) -> Vec<Vec<u32>> {
    let mut out = vec![];
    for k in 0..8 {
        let sg = [if k & 1 != 0 { -1 } else { 1 }, if k & 2 != 0 { -1 } else { 1 }, if k & 4 != 0 { -1 } else { 1 }];
        let w: Vec<[i64; 3]> = v.iter().map(|x| [x[0] * sg[0], x[1] * sg[1], x[2] * sg[2]]).collect();
        let mut keep = vec![];
        'outer: for i in 0..w.len() {
            for (j, o) in w.iter().enumerate() {
                let d = [o[0] - w[i][0], o[1] - w[i][1], o[2] - w[i][2]];
                let dom = d.iter().all(|&x| x >= 0) && d.iter().any(|&x| x > 0);
                let eq = j < i && d.iter().all(|&x| x == 0);
                if dom || eq {
                    continue 'outer;
                }
            }
            keep.push(i as u32);
        }
        out.push(keep);
    }
    out
}

pub fn polygon_vertices(rec: &[u8], nv: usize) -> Vec<usize> {
    let h = |o: usize| u16::from_le_bytes([rec[o], rec[o + 1]]) as usize;
    let vs: Vec<usize> = match rec[3] {
        0 => (0..3).map(|i| h(4 + 2 * i) & 0x7FFF).collect(),
        1 => vec![h(0)],
        2 | 4 => vec![h(0), h(8)],
        3 => (0..4).map(|i| h(4 + 2 * i) & 0x7FFF).collect(),
        _ => vec![],
    };
    vs.into_iter().filter(|&v| v < nv).collect()
}

/// Bound geometry +0x108: per vertex the highest index of a polygon using it.
pub fn vertex_polygon_map(polygons: &[u8], nv: usize) -> Vec<u16> {
    let mut out = vec![0u16; nv];
    for i in 0..polygons.len() / 16 {
        for v in polygon_vertices(&polygons[16 * i..16 * i + 16], nv) {
            out[v] = i as u16;
        }
    }
    out
}

/// Composite +0x90 open-addressed child map.
pub fn swiss_map(keys: &[u64]) -> Result<(u32, Vec<u8>), String> {
    let mut ng = 2usize;
    while ng * 14 < keys.len() {
        ng *= 2;
    }
    let mut d = vec![];
    for _ in 0..ng {
        d.extend_from_slice(&[0x80u8; 16]);
        d.extend_from_slice(&[0u8; 128]);
    }
    for (i, &k) in keys.iter().enumerate() {
        let mut g = ((k >> 7) % ng as u64) as usize;
        let mut slot = None;
        for _ in 0..ng {
            if let Some(s) = (0..16).find(|&j| d[g * 0x90 + j] == 0x80) {
                slot = Some(s);
                break;
            }
            g = (g + 1) % ng;
        }
        let s = slot.ok_or("composite child map full")?;
        d[g * 0x90 + s] = (k & 0x7F) as u8;
        let o = g * 0x90 + 16 + 8 * s;
        d[o..o + 4].copy_from_slice(&((k & 0xFFFF_FFFF) as u32).to_le_bytes());
        d[o + 4..o + 8].copy_from_slice(&(i as u32).to_le_bytes());
    }
    Ok((ng as u32, d))
}

pub struct Bvh {
    pub min: [f64; 3],
    pub max: [f64; 3],
    pub centre: [f64; 3],
    pub quantum: [f64; 3],
    pub nodes: Vec<u8>,
    pub count: usize,
}

/// Composite BVH: top-down median split on the longest axis of the item centres.
pub fn build_bvh(boxes: &[Box3]) -> Bvh {
    let leaf_items = 1;
    let mut lo = boxes[0].0;
    let mut hi = boxes[0].1;
    for b in &boxes[1..] {
        for k in 0..3 {
            lo[k] = np_min(lo[k], b.0[k]);
            hi[k] = np_max(hi[k], b.1[k]);
        }
    }
    let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
    let half = [0, 1, 2].map(|k| np_max((hi[k] - lo[k]) / 2.0, 1e-6));
    let quantum = half.map(|h| h / 32767.0);
    let q = |v: [f64; 3], up: bool| -> [i16; 3] {
        [0, 1, 2].map(|k| {
            let x = (v[k] - centre[k]) / quantum[k];
            let x = if up { x.ceil() } else { x.floor() };
            x.clamp(-32767.0, 32767.0) as i64 as i16
        })
    };
    let mut nodes: Vec<Option<([i16; 3], [i16; 3], usize, usize)>> = vec![];
    fn rec(
        idx: &[usize],
        boxes: &[Box3],
        nodes: &mut Vec<Option<([i16; 3], [i16; 3], usize, usize)>>,
        q: &dyn Fn([f64; 3], bool) -> [i16; 3],
        leaf_items: usize,
    ) {
        let mut blo = boxes[idx[0]].0;
        let mut bhi = boxes[idx[0]].1;
        for &i in &idx[1..] {
            for k in 0..3 {
                blo[k] = np_min(blo[k], boxes[i].0[k]);
                bhi[k] = np_max(bhi[k], boxes[i].1[k]);
            }
        }
        let me = nodes.len();
        nodes.push(None);
        if idx.len() <= leaf_items {
            nodes[me] = Some((q(blo, false), q(bhi, true), idx[0], idx.len()));
            return;
        }
        let c: Vec<[f64; 3]> =
            idx.iter().map(|&i| [0, 1, 2].map(|k| (boxes[i].0[k] + boxes[i].1[k]) / 2.0)).collect();
        let (cl, ch) = col_min_max(&c);
        let ext = [0, 1, 2].map(|k| ch[k] - cl[k]);
        let mut ax = 0;
        for k in 1..3 {
            if ext[k] > ext[ax] {
                ax = k;
            }
        }
        let mut perm: Vec<usize> = (0..idx.len()).collect();
        perm.sort_by(|&a, &b| c[a][ax].partial_cmp(&c[b][ax]).unwrap_or(std::cmp::Ordering::Equal));
        let srt: Vec<usize> = perm.iter().map(|&j| idx[j]).collect();
        let h = srt.len() / 2;
        rec(&srt[..h], boxes, nodes, q, leaf_items);
        rec(&srt[h..], boxes, nodes, q, leaf_items);
        nodes[me] = Some((q(blo, false), q(bhi, true), nodes.len() - me, 0));
    }
    let order: Vec<usize> = (0..boxes.len()).collect();
    rec(&order, boxes, &mut nodes, &q, leaf_items);
    let mut raw = vec![];
    for n in &nodes {
        let (a, b, e, c) = n.unwrap();
        for v in a.iter().chain(b.iter()) {
            raw.extend_from_slice(&v.to_le_bytes());
        }
        raw.extend_from_slice(&(e as u16).to_le_bytes());
        raw.extend_from_slice(&(c as u16).to_le_bytes());
    }
    Bvh { min: lo, max: hi, centre, quantum, nodes: raw, count: nodes.len() }
}

// ------------------------------------------------------------------------------------------- vi_skeleton (copy)
struct ViBone {
    name: String,
    name_hash: u32,
    tag: u32,
    parent: i64,
    rotation: [f32; 4],
    translation: [f32; 3],
    scale: [f32; 3],
    flags: u32,
    attach_hash: u32,
    next_sibling: i64,
    subtree_end: i64,
    mirror: i64,
    inverse_bind: Option<[[f64; 4]; 4]>,
}

fn sibling_links(parents: &[i64]) -> (Vec<i64>, Vec<i64>) {
    let n = parents.len();
    let mut size = vec![1i64; n];
    for i in (1..n).rev() {
        if parents[i] >= 0 {
            size[parents[i] as usize] += size[i];
        }
    }
    let mut nxt = vec![-1i64; n];
    let mut last_child: std::collections::HashMap<i64, usize> = Default::default();
    for i in 0..n {
        let p = parents[i];
        if let Some(&l) = last_child.get(&p) {
            nxt[l] = i as i64;
        }
        last_child.insert(p, i);
    }
    (nxt, (0..n).map(|i| i as i64 + size[i]).collect())
}

/// Slots for the two keys of each bone: the table doubles once it is more than 3/4 full, as in the game's own vehicles.
/// The game probes until it meets the key or an empty slot, so looking up a missing bone in a full table never returns.
fn tag_capacity_for(n: usize) -> usize {
    let mut c = 32;
    while 4 * 2 * n > 3 * c {
        c *= 2;
    }
    c
}

fn build_tag_map(bones: &[ViBone], capacity: usize) -> Result<Vec<(u32, u32)>, String> {
    let mut table = vec![(0xFFFF_FFFFu32, 0u32); capacity];
    let mut used = 0;
    for (i, b) in bones.iter().enumerate() {
        for key in [b.tag, b.name_hash] {
            if used >= capacity {
                return Err("tag map capacity exhausted".into());
            }
            let mut k = key as usize % capacity;
            while table[k].0 != 0xFFFF_FFFF {
                k = (k + 1) % capacity;
            }
            table[k] = (key, i as u32);
            used += 1;
        }
    }
    Ok(table)
}

fn quat_to_matrix(q: [f32; 4]) -> [[f64; 3]; 3] {
    let (x, y, z, w) = (q[0] as f64, q[1] as f64, q[2] as f64, q[3] as f64);
    [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w)],
        [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w)],
        [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y)],
    ]
}

fn local_affine(b: &ViBone) -> [[f64; 4]; 4] {
    let r = quat_to_matrix(b.rotation);
    let mut m = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    for i in 0..3 {
        for j in 0..3 {
            m[i][j] = r[i][j] * b.scale[j] as f64;
        }
        m[i][3] = b.translation[i] as f64;
    }
    m
}

fn encode_local(b: &ViBone) -> Vec<u8> {
    let m = local_affine(b);
    let qw = b.rotation[3];
    let lanes = [0.0f32, 4.0f32 * qw * qw, 1.0f32 - 4.0f32 * qw * qw];
    let mut out = vec![];
    for (c, lane) in lanes.iter().enumerate() {
        for row in m.iter().take(3) {
            pack_f32(&mut out, row[c]);
        }
        out.extend_from_slice(&lane.to_le_bytes());
    }
    for row in m.iter().take(3) {
        pack_f32(&mut out, row[3]);
    }
    out.extend_from_slice(&b.name_hash.to_le_bytes());
    out
}

fn encode_inverse(inv: &[[f64; 4]; 4]) -> Vec<u8> {
    let mut out = vec![];
    for c in 0..4 {
        for row in inv.iter().take(3) {
            pack_f32(&mut out, row[c]);
        }
        out.extend_from_slice(&[0; 4]);
    }
    out
}

fn bone_record_vectors(b: &ViBone) -> Vec<u8> {
    let mut v = vec![];
    for x in b.rotation {
        v.extend_from_slice(&x.to_le_bytes());
    }
    for x in b.translation {
        v.extend_from_slice(&x.to_le_bytes());
    }
    v.extend_from_slice(&b.name_hash.to_le_bytes());
    for x in b.scale {
        v.extend_from_slice(&x.to_le_bytes());
    }
    v.extend_from_slice(&b.attach_hash.to_le_bytes());
    v
}

fn pose_counts(bones: &[ViBone]) -> [u32; 5] {
    [0, 1, 2, 3, 4].map(|mode| bones.iter().filter(|b| b.flags & (0x4000 << mode) != 0).count() as u32)
}

fn signatures(bones: &[ViBone]) -> (u32, u32) {
    let mut a = vec![];
    let mut s2 = vec![];
    for b in bones {
        a.extend_from_slice(&b.flags.to_le_bytes());
        a.extend_from_slice(&b.name_hash.to_le_bytes());
        let v = bone_record_vectors(b);
        s2.extend_from_slice(&b.flags.to_le_bytes());
        s2.extend_from_slice(&b.name_hash.to_le_bytes());
        s2.extend_from_slice(&v[0x10..0x20]);
        s2.extend_from_slice(&v[0x00..0x10]);
        s2.extend_from_slice(&v[0x20..0x30]);
    }
    (crc32(&a), crc32(&s2))
}

struct TrieNode {
    frag: String,
    terminal: Option<usize>,
    children: Vec<usize>,
}

fn common(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut n = 0;
    while n < a.len() && n < b.len() && a[n].to_lowercase().eq(b[n].to_lowercase()) {
        n += 1;
    }
    n
}

fn char_slice(s: &str, from: usize, to: Option<usize>) -> String {
    let c: Vec<char> = s.chars().collect();
    c[from..to.unwrap_or(c.len())].iter().collect()
}

fn trie_insert(t: &mut Vec<TrieNode>, siblings: usize, roots: &mut Vec<usize>, name: &str, index: usize)
               -> Result<(), String> {
    // siblings == usize::MAX: the root list
    let list: Vec<usize> = if siblings == usize::MAX { roots.clone() } else { t[siblings].children.clone() };
    for nd in list {
        let c = common(&t[nd].frag, name);
        if c == 0 {
            continue;
        }
        let flen = t[nd].frag.chars().count();
        if c < flen {
            let rest = TrieNode {
                frag: char_slice(&t[nd].frag, c, None),
                terminal: t[nd].terminal,
                children: std::mem::take(&mut t[nd].children),
            };
            t.push(rest);
            let ri = t.len() - 1;
            t[nd].frag = char_slice(&t[nd].frag, 0, Some(c));
            t[nd].terminal = None;
            t[nd].children = vec![ri];
        }
        if c == name.chars().count() {
            if t[nd].terminal.is_some() {
                return Err(format!("duplicate bone name {name:?} (case-insensitive)"));
            }
            t[nd].terminal = Some(index);
        } else {
            trie_insert(t, nd, roots, &char_slice(name, c, None), index)?;
        }
        return Ok(());
    }
    t.push(TrieNode { frag: name.into(), terminal: Some(index), children: vec![] });
    let ni = t.len() - 1;
    if siblings == usize::MAX {
        roots.push(ni);
    } else {
        t[siblings].children.push(ni);
    }
    Ok(())
}

fn build_name_trie(names: &[String]) -> Result<Vec<u8>, String> {
    if names.is_empty() {
        return Err("empty skeleton".into());
    }
    let mut t: Vec<TrieNode> = vec![];
    let mut roots: Vec<usize> = vec![];
    for (i, nm) in names.iter().enumerate() {
        if nm.is_empty() || nm.contains('\0') {
            return Err(format!("bone {i} name not encodable"));
        }
        trie_insert(&mut t, usize::MAX, &mut roots, nm, i)?;
    }
    let mut order = vec![];
    let mut first_slot = vec![0usize; t.len()];
    fn pre(t: &[TrieNode], nodes: &[usize], order: &mut Vec<usize>, fs: &mut [usize]) {
        for &nd in nodes {
            fs[nd] = order.len();
            if let Some(x) = t[nd].terminal {
                order.push(x);
            }
            pre(t, &t[nd].children, order, fs);
        }
    }
    pre(&t, &roots, &mut order, &mut first_slot);
    let mut groups = vec![roots.clone()];
    let mut pos = vec![0usize; t.len()];
    let mut cur = 4;
    let mut gi = 0;
    while gi < groups.len() {
        let g = groups[gi].clone();
        for &nd in &g {
            pos[nd] = cur;
            cur += 6 + t[nd].frag.len() + 1;
        }
        for &nd in &g {
            if !t[nd].children.is_empty() {
                groups.push(t[nd].children.clone());
            }
        }
        gi += 1;
    }
    let size = cur;
    if size > 0xFFFF {
        return Err("name trie exceeds 64 KiB".into());
    }
    let mut out = vec![0u8; size];
    out[0..2].copy_from_slice(&(names.len() as u16).to_le_bytes());
    out[2..4].copy_from_slice(&(size as u16).to_le_bytes());
    for g in &groups {
        for (k, &nd) in g.iter().enumerate() {
            let p = pos[nd];
            let nxt = if k + 1 < g.len() { pos[g[k + 1]] - p } else { 0 };
            let ch = if let Some(&c0) = t[nd].children.first() { pos[c0] - p } else { 0 };
            let slot = (size + 2 * first_slot[nd]) as i64;
            let z = if t[nd].terminal.is_some() { slot - p as i64 } else { -(slot - p as i64) };
            if !(-0x8000..=0x7FFF).contains(&z) {
                return Err("name trie offset out of i16 range".into());
            }
            out[p..p + 2].copy_from_slice(&(nxt as u16).to_le_bytes());
            out[p + 2..p + 4].copy_from_slice(&(ch as u16).to_le_bytes());
            out[p + 4..p + 6].copy_from_slice(&(z as i16).to_le_bytes());
            let fb = t[nd].frag.as_bytes();
            out[p + 6..p + 6 + fb.len()].copy_from_slice(fb);
        }
    }
    for x in order {
        out.extend_from_slice(&(x as u16).to_le_bytes());
    }
    Ok(out)
}

fn mat4_mul(a: &[[f64; 4]; 4], b: &[[f64; 4]; 4]) -> [[f64; 4]; 4] {
    // M4@M4 float64 (numpy/Accelerate): fma(a2,b2,p0) + fma(a3,b3,p1)
    let mut o = [[0.0; 4]; 4];
    for i in 0..4 {
        for j in 0..4 {
            let p0 = a[i][0] * b[0][j];
            let p1 = a[i][1] * b[1][j];
            o[i][j] = a[i][2].mul_add(b[2][j], p0) + a[i][3].mul_add(b[3][j], p1);
        }
    }
    o
}

/// LU with partial pivoting (LAPACK getrf/getri order is not reproduced bit for bit; documented).
fn inv4(m: &[[f64; 4]; 4]) -> [[f64; 4]; 4] {
    let mut a = *m;
    let mut inv = [[0.0; 4]; 4];
    for (i, row) in inv.iter_mut().enumerate() {
        row[i] = 1.0;
    }
    for c in 0..4 {
        let mut p = c;
        for rr in c + 1..4 {
            if a[rr][c].abs() > a[p][c].abs() {
                p = rr;
            }
        }
        a.swap(c, p);
        inv.swap(c, p);
        let d = a[c][c];
        for k in 0..4 {
            a[c][k] /= d;
            inv[c][k] /= d;
        }
        for rr in 0..4 {
            if rr != c {
                let f = a[rr][c];
                for k in 0..4 {
                    a[rr][k] -= f * a[c][k];
                    inv[rr][k] -= f * inv[c][k];
                }
            }
        }
    }
    inv
}

// ------------------------------------------------------------------------------------------- synthesiser
// Match both encoded blocks byte for byte within one drawable. The level
// planner can already have repeated a source mesh before we fill empty slots.
type GeometryBlocks<'a> = std::collections::HashMap<(&'a [u8], &'a [u8]), (NodeId, NodeId)>;

pub struct Gta6Synthesizer<'r> {
    pub report: &'r mut ir::ConversionReport,
    pub payload: bool,
    pub remaps: Vec<Option<NdArray>>,
    pub graph: Graph,
    pub nodes: Vec<NodeId>,
    pub stats: Dict,
    fname: Option<NodeId>,
}

fn stat_inc(stats: &mut Dict, k: &str) {
    let v = stats.get(k).and_then(|v| v.as_int()).unwrap_or(0);
    stats.set(k, Value::Int(v + 1));
}

impl<'r> Gta6Synthesizer<'r> {
    pub fn new(report: &'r mut ir::ConversionReport, payload: bool) -> Self {
        Gta6Synthesizer {
            report,
            payload,
            remaps: vec![],
            graph: Graph::default(),
            nodes: vec![],
            stats: Dict::new(),
            fname: None,
        }
    }

    fn add(&mut self, n: Node) -> NodeId {
        let id = self.graph.alloc(n);
        self.nodes.push(id);
        id
    }

    fn node(&mut self, id: NodeId) -> &mut Node {
        self.graph.node_mut(id)
    }

    fn frag_name_node(&mut self, dname: &str) -> NodeId {
        if self.fname.is_none() {
            self.fname = Some(self.add(cstr(dname, 0)));
        }
        self.fname.unwrap()
    }

    fn note(&mut self, severity: &str, msg: impl Into<String>) {
        self.report.add(severity, SUB, msg);
    }

    // ------------------------------------------------------------------ shaders
    fn texture_ref(&mut self, key64: Option<u64>, name_hash: Option<i128>) -> NodeId {
        let b = self.add(new(&S::PROP_NODE, None, vec![
            ("next", FV::Int(6)),
            ("payload", FV::Int(name_hash.unwrap_or(0) & 0xFFFF_FFFF)),
        ]));
        let a = self.add(new(&S::PROP_NODE, None, vec![
            ("next", FV::Ref(Ref { target: b, delta: 0, tag: 5 })),
            ("payload", FV::Int(key64.unwrap_or(0) as i128)),
        ]));
        self.add(new(&S::TEXTURE_REF, None, vec![
            ("marker", FV::Int(0x980)),
            ("unk_3c", FV::ints(&[1i32, 1])),
            ("unk_40", FV::Bytes(TEXREF_40.to_vec())),
            ("props", r(a)),
        ]))
    }

    fn shader(&mut self, sh: &ir::Shader) -> Result<NodeId, String> {
        let desc_raw: Vec<u8>;
        let buffers: Vec<Vec<u8>>;
        let mut texs: Vec<Option<(Option<u64>, Option<i128>)>> = vec![];
        let bucket: i128;
        let name_hash: i128;
        if let Some(mat) = &sh.material {
            desc_raw = mat.schema.descriptor.clone();
            buffers = mat.buffers.clone();
            for t in &mat.textures {
                let Some(t) = t else {
                    texs.push(None);
                    continue;
                };
                let k: Option<u64> = match t.get("key64") {
                    Some(Value::Str(s)) => {
                        Some(u64::from_str_radix(s, 16).map_err(|e| format!("invalid literal for int(): {e}"))?)
                    }
                    Some(v) if !v.is_none() => Some(v.as_int().ok_or("key64")? as u64),
                    _ => None,
                };
                if k.is_none() {
                    let src = match t.get("source_texture") {
                        Some(Value::Str(s)) => s.clone(),
                        _ => "None".into(),
                    };
                    self.note("unsupported", format!(
                        "shader {}: texture {} has no 64-bit key yet (TextureDatabaseWriter); reference written with key 0",
                        mat.schema.label(), src));
                }
                let nh = t.get("name_hash").and_then(|v| v.as_int());
                texs.push(Some((k, nh)));
            }
            bucket = mat.draw_bucket as i128;
            name_hash = mat.schema.hash as i128;
        } else {
            name_hash = sh.name_hash as i128;
            let mut ents: Vec<u32> = vec![];
            let (mut nb, mut nt) = (0i128, 0i128);
            let word = |p: &ir::ShaderParam| p.extras.get("word").and_then(|w| w.as_int()).expect("param word");
            for p in &sh.params {
                let w = word(p);
                ents.push(p.name_hash as u32);
                ents.push(w as u32);
                if p.kind == "value" {
                    nb = nb.max(((w >> 2) & 0x3F) + 1);
                } else {
                    nt = nt.max(((w >> 2) & 0x3F) + 1);
                }
            }
            nb = nb.max(get_int(&sh.extras, "cbuffer_count", nb));
            nt = nt.max(get_int(&sh.extras, "texture_count", nt));
            let mut d = vec![nb as u8, nt as u8, 0, 0];
            d.extend_from_slice(&(sh.params.len() as u16).to_le_bytes());
            d.extend_from_slice(&(get_int(&sh.extras, "descriptor_version", 0x800) as u16).to_le_bytes());
            for e in &ents {
                d.extend_from_slice(&e.to_le_bytes());
            }
            desc_raw = d;
            let mut sizes = vec![0i128; nb as usize];
            for p in &sh.params {
                if p.kind == "value" {
                    let w = word(p);
                    let i = ((w >> 2) & 0x3F) as usize;
                    sizes[i] = sizes[i].max(((w >> 8) & 0xFFF) + (w >> 20));
                }
            }
            let mut bufs: Vec<Vec<u8>> = sizes.iter().map(|&s| vec![0u8; ((s + 15) / 16 * 16) as usize]).collect();
            texs = vec![None; nt as usize];
            for p in &sh.params {
                let w = word(p);
                let i = ((w >> 2) & 0x3F) as usize;
                if p.kind == "value" {
                    let o = ((w >> 8) & 0xFFF) as usize;
                    let vals = f64s(&p.value);
                    let v: Vec<u8> = vals.iter().flat_map(|&x| (x as f32).to_le_bytes()).collect();
                    bufs[i][o..o + v.len()].copy_from_slice(&v);
                } else if !p.value.is_none() {
                    let k = p.value.get("key64").and_then(|v| v.as_int()).map(|x| x as u64);
                    let h = p.value.get("name_hash").and_then(|v| v.as_int());
                    texs[i] = Some((k, h));
                }
            }
            buffers = bufs;
            bucket = sh.draw_bucket as i128;
        }
        let n = u16::from_le_bytes([desc_raw[4], desc_raw[5]]) as usize;
        let ds = descriptor_schema(n);
        let desc_fields = ds.decode_fv(&desc_raw, 0)?;
        let ntex = desc_fields[ds.idx("texture_count").unwrap()].int().unwrap() as usize;
        let desc = self.add(Node::new(&ds.name, Part::Cpu, Some(ds.clone()), Body::Struct(desc_fields), ds.align));
        let cbp = if !buffers.is_empty() {
            let cbs: Vec<NodeId> =
                buffers.iter().map(|b| self.add(blob(b.clone(), "CBuffer", 8, Part::Cpu, vec![]))).collect();
            let p = self.add(arr("ptr", cbs.iter().map(|&c| r(c)).collect(), "CBufferPtrs", 8));
            for c in cbs {
                self.node(c).glue_prev = true;
            }
            p
        } else {
            self.add(blob(vec![0; 0x20], "ShaderEmptyArrays", 16, Part::Cpu, vec![]))
        };
        let mut tp = None;
        if ntex > 0 {
            let mut refs = vec![];
            for t in texs.iter().take(ntex) {
                refs.push(match t {
                    None => FV::Null,
                    Some((k, h)) => r(self.texture_ref(*k, *h)),
                });
            }
            while refs.len() < ntex {
                refs.push(FV::Null);
            }
            let id = self.add(arr("ptr", refs, "TextureRefPtrs", 8));
            let nd = self.node(id);
            nd.tail = vec![0; 0x20];
            nd.glue_prev = !buffers.is_empty();
            tp = Some(id);
        }
        let data_size = 8 * buffers.len() + buffers.iter().map(|b| b.len()).sum::<usize>() + 8 * ntex + 32;
        let g = plain(&sh.extras, "gta6");
        Ok(self.add(new(&S::SHADER, Some(&g), vec![
            ("name_hash", FV::Int(name_hash)),
            ("magic", FV::Int(S::SHADER_MAGIC)),
            ("cbuffers", r(cbp)),
            ("textures", ropt(tp)),
            ("descriptor", r(desc)),
            ("draw_bucket", FV::Int(bucket)),
            ("cbuffer_size", FV::Int(data_size as i128)),
            ("bucket_mask", FV::Int(0xFF00 | (1 << (bucket & 7)))),
        ])))
    }

    // ------------------------------------------------------------------ skeleton
    fn skeleton(&mut self, sk: &ir::Skeleton) -> Result<NodeId, String> {
        let bones = &sk.bones;
        let parents: Vec<i64> = bones.iter().map(|b| b.parent).collect();
        let (nxt, end) = sibling_links(&parents);
        let mut vb = vec![];
        let f3 = |a: &NdArray| -> [f32; 3] {
            let v = a.as_f64_vec();
            [v[0] as f32, v[1] as f32, v[2] as f32]
        };
        for (i, b) in bones.iter().enumerate() {
            let g = plain(&b.extras, "gta6");
            let rot = b.rotation.as_f64_vec();
            let inv = b.inverse_bind.as_ref().map(|m| {
                let v = m.as_f64_vec();
                let mut o = [[0.0; 4]; 4];
                for rr in 0..4 {
                    for c in 0..4 {
                        o[rr][c] = v[4 * rr + c];
                    }
                }
                o
            });
            let attach = if truthy(g.get("attach_hash")) { get_int(&g, "attach_hash", 0) } else { 0 };
            vb.push(ViBone {
                name: b.name.clone(),
                name_hash: joaat(&b.name.to_lowercase()),
                tag: if i == 0 { 0 } else { bone_tag(&b.name) },
                parent: b.parent,
                rotation: [rot[0] as f32, rot[1] as f32, rot[2] as f32, rot[3] as f32],
                translation: f3(&b.translation),
                scale: f3(&b.scale),
                flags: b.flags as u32,
                attach_hash: attach as u32,
                next_sibling: nxt[i],
                subtree_end: end[i],
                mirror: get_int(&g, "mirror", i as i128) as i64,
                inverse_bind: inv,
            });
        }
        if vb.iter().any(|v| v.inverse_bind.is_none()) {
            let mut worlds: Vec<[[f64; 4]; 4]> = vec![];
            for (i, v) in vb.iter().enumerate() {
                let l = local_affine(v);
                if v.parent < 0 {
                    worlds.push(l);
                } else {
                    if v.parent as usize >= i {
                        return Err(format!("bone {i} parent {} does not come before it", v.parent));
                    }
                    worlds.push(mat4_mul(&worlds[v.parent as usize], &l));
                }
            }
            for (v, w) in vb.iter_mut().zip(worlds) {
                if v.inverse_bind.is_none() {
                    v.inverse_bind = Some(inv4(&w));
                }
            }
            self.note("info", "skeleton: inverse binds derived from the bind pose");
        }
        let n = vb.len();
        let cap = tag_capacity_for(n);
        let tmap = build_tag_map(&vb, cap)?;
        let (s0, s2) = signatures(&vb);
        let mut s1: Option<i128> = None;
        let gsk = plain(&sk.extras, "gta6");
        let sig = gsk.get("signatures");
        let sigv: Option<Vec<Option<i128>>> =
            sig.and_then(|v| v.as_seq()).map(|x| x.iter().map(|e| e.as_int()).collect());
        if truthy(sig) && sigv.as_ref().map(|v| v[0] == Some(s0 as i128) && v[2] == Some(s2 as i128)) == Some(true) {
            s1 = sigv.as_ref().unwrap()[1];
        } else if let Some(v) = &sigv {
            if v[1].is_some() && (v[0], v[2]) != (Some(s0 as i128), Some(s2 as i128)) {
                self.note("info", "skeleton: signatures 0/2 recomputed for the new bone data");
            }
        }
        if s1.is_none() {
            let x = get_int(&sk.extras, "signature1", 0);
            s1 = Some(x);
            if x == 0 {
                self.note("approximation", "skeleton: signature 1 rule unknown (UN); written as 0");
            }
        }
        let names: Vec<NodeId> = vb.iter().map(|v| v.name.clone()).collect::<Vec<_>>().iter()
            .map(|nm| self.add(cstr(nm, 0))).collect();
        let mut rows = vec![];
        for (i, v) in vb.iter().enumerate() {
            rows.push(vec![
                ("rotation".into(), FV::floats(&v.rotation.map(|x| x as f64))),
                ("translation".into(), FV::floats(&v.translation.map(|x| x as f64))),
                ("name_hash".into(), FV::Int(v.name_hash as i128)),
                ("scale".into(), FV::floats(&v.scale.map(|x| x as f64))),
                ("attach_hash".into(), FV::Int(v.attach_hash as i128)),
                ("name".into(), r(names[i])),
                ("flags".into(), FV::Int(v.flags as i128)),
                ("next_sibling".into(), FV::Int(v.next_sibling as i128)),
                ("parent".into(), FV::Int(v.parent as i128)),
                ("index".into(), FV::Int(i as i128)),
                ("tag".into(), FV::Int(v.tag as i128)),
                ("mirror".into(), FV::Int(v.mirror as i128)),
                ("unk_4e".into(), FV::Int(v.subtree_end as i128)),
            ]);
        }
        let mut bones_n = items(&S::BONE, rows, Some("Bone[]"), None);
        bones_n.cookie = true;
        let bones_n = self.add(bones_n);
        let tm = self.add(arr("u32", tmap.iter().flat_map(|&(k, v)| [FV::Int(k as i128), FV::Int(v as i128)]).collect(),
                              "BoneTagMap", 16));
        let mut invb: Vec<u8> = vb.iter().flat_map(|v| encode_inverse(v.inverse_bind.as_ref().unwrap())).collect();
        for (i, b) in bones.iter().enumerate() {
            if let Some(lane) = b.extras.get("inverse_lane15") {
                if truthy(Some(lane)) {
                    let x = lane.as_int().unwrap() as u32;
                    invb[64 * i + 60..64 * i + 64].copy_from_slice(&x.to_le_bytes());
                }
            }
        }
        let inv = self.add(blob(invb, "Skeleton.inverse_binds", 16, Part::Cpu, vec![]));
        let loc = self.add(blob(vb.iter().flat_map(encode_local).collect(), "Skeleton.local_transforms", 16,
                                Part::Cpu, vec![]));
        let par = self.add(arr("i16", ints_fv(&parents), "Skeleton.parents", 2));
        let trie = self.add(blob(build_name_trie(&vb.iter().map(|v| v.name.clone()).collect::<Vec<_>>())?,
                                 "BoneNameTree", 16, Part::Cpu, vec![]));
        if sk.extras.get("carry_unk_50").is_some_and(|v| !v.is_none()) {
            return Err("skeleton +0x50 carried subgraph (native re-synthesis input) is not supported by the Rust port"
                .into());
        }
        let lamps = self.lamp_areas(sk);
        let counts = pose_counts(&vb);
        let node = self.add(new(&S::SKELETON, None, vec![
            ("unk_10", FV::Int(1)),
            ("tag_capacity", FV::Int(cap as i128)),
            ("tag_count", FV::Int(2 * n as i128)),
            ("tag_map", r(tm)),
            ("bones", FV::Ref(Ref { target: bones_n, delta: COOKIE as i64, tag: 0 })),
            ("inverse_binds", r(inv)),
            ("local_transforms", r(loc)),
            ("parents", r(par)),
            ("name_tree", r(trie)),
            ("lamp_areas", ropt(lamps)),
            ("signatures", FV::List(vec![FV::Int(s0 as i128), FV::Int(s1.unwrap_or(0)), FV::Int(s2 as i128)])),
            ("bone_count", FV::Int(n as i128)),
            ("bone_count2", FV::Int(counts[0] as i128)),
            ("unk_70", FV::List(vec![FV::Int(counts[1] as i128), FV::Int(counts[2] as i128)])),
            ("unk_74", FV::Int((counts[3] | (counts[4] << 16)) as i128)),
        ]));
        self.stats.set("bones", Value::Int(n as i128));
        Ok(node)
    }

    /// The surface of every lamp that glows with the light of its joint, as rows of (bone, square metres) in the extras
    /// of the skeleton. Without this list the game leaves the animated lamp material dark.
    fn lamp_areas(&mut self, sk: &ir::Skeleton) -> Option<NodeId> {
        let rows: Vec<(u32, f32)> = sk.extras.get("lamp_areas")?.as_seq()?.iter().filter_map(|row| {
            let row = row.as_seq()?;
            Some((row.first()?.as_int()? as u32, row.get(1)?.as_f64()? as f32))
        }).collect();
        if rows.is_empty() {
            return None;
        }
        // Every stock file has another number here, and the game does not read it.
        let id = crc32(&rows.iter().flat_map(|(b, a)| [b.to_le_bytes(), a.to_le_bytes()].concat()).collect::<Vec<_>>());
        let node = self.add(blob(lamp_area_block(&rows, id), "Skeleton.lamp_areas", 16, Part::Cpu, vec![]));
        if let Body::Blob { ptrs, .. } = &mut self.node(node).body {
            ptrs.push((LAMP_AREA_OWNER, r(node)));
        }
        Some(node)
    }

    // ------------------------------------------------------------------ geometry
    fn geometry<'a>(
        &mut self,
        g: &'a ir::Geometry,
        palette_count: i128,
        gpu_blocks: &mut GeometryBlocks<'a>,
    ) -> Result<(NodeId, GeoInfo), String> {
        if self.payload {
            return Err("payload=True (native GPU payload reuse) is not ported".into());
        }
        let enc = g.encoded.as_ref().ok_or(
            "geometry without extras['encoded']: encode_geometry inside the synthesizer is not ported")?;
        let hd = &enc.holder;
        let hget = |k: &str| hd.get(k).and_then(|v| v.as_int()).unwrap_or_else(|| panic!("holder {k}"));
        // geometry.encode.holder_word (private copy)
        let word = (hget("low_byte") | (hget("vertex_list_length") & 0x7FFFFF) << 8 | hget("flag30") << 31) & 0xFFFF_FFFF;
        self.remaps.push(Some(enc.remap.clone()));
        let remap: Vec<usize> = (0..enc.remap.size()).map(|i| enc.remap.get_int(i) as usize).collect();
        let mut invr = vec![0usize; remap.len()];
        for (i, &x) in remap.iter().enumerate() {
            invr[x] = i;
        }
        let vblock = &enc.vertex_block;
        let mblock = &enc.meshlet_block;
        if vblock.len() % 4 != 0 || mblock.len() % 4 != 0 {
            return Err("GPU blocks must be whole words".into());
        }
        // Only the immutable payload is shared. Buffer views and draw records
        // remain independent so the game can initialize each slot separately.
        let (vdata, mdata) = *gpu_blocks.entry((vblock, mblock)).or_insert_with(|| {
            let vertices = self.add(blob(vblock.clone(), "VertexBlock", 16, Part::Gpu, vec![]));
            let meshlets = self.add(blob(mblock.clone(), "MeshletBlock", 16, Part::Gpu, vec![]));
            (vertices, meshlets)
        });
        let decl = S::VERTEX_DECL.decode_fv(&enc.declaration, 0)?;
        let dnode = self.add(Node::new(&S::VERTEX_DECL.name, Part::Cpu, Some(S::VERTEX_DECL.clone()),
                                       Body::Struct(decl), S::VERTEX_DECL.align));
        let vview = self.add(new(&S::BUFFER_VIEW, None, vec![("unk_10", FV::Int(BUFFER_VIEW_10))]));
        let mview = self.add(new(&S::BUFFER_VIEW, None, vec![("unk_10", FV::Int(BUFFER_VIEW_10))]));
        let vbo = self.add(new(&VERTEX_BUFFER, None, vec![
            ("size_words", FV::Int(vblock.len() as i128 / 4)),
            ("element_size", FV::Int(4)),
            ("flags", FV::Int(9)),
            ("type", FV::Int(S::BUFFER_VERTICES)),
            ("data", r(vdata)),
            ("view", r(vview)),
            ("declaration", r(dnode)),
        ]));
        let mbo = self.add(new(&S::BUFFER, None, vec![
            ("size_words", FV::Int(mblock.len() as i128 / 4)),
            ("element_size", FV::Int(4)),
            ("flags", FV::Int(8)),
            ("type", FV::Int(S::BUFFER_MESHLETS)),
            ("data", r(mdata)),
            ("view", r(mview)),
        ]));
        let rec = self.add(new(&S::MESHLET_RECORD, None, vec![
            ("buffer", r(mbo)),
            ("meshlet_count", FV::Int(hget("meshlet_count") & 0xFFFF)),
            ("triangle_count_lo", FV::Int(hget("triangle_count") & 0xFFFF)),
            ("counts", FV::Int(word)),
        ]));
        let gx = plain(&g.extras, "gta6");
        let key = if truthy(gx.get("content_key")) {
            gx.get("content_key").unwrap().as_int().unwrap()
        } else {
            stat_inc(&mut self.stats, "derived_content_keys");
            (((crc32(vblock) as u64) << 32 | crc32(mblock) as u64) & 0xFFFF_FFFF_FFFF_0000) as i128
        };
        let node = self.add(new(&S::GEOMETRY, None, vec![
            ("vertex_buffer", r(vbo)),
            ("meshlets", r(rec)),
            ("palette_count", FV::Int(palette_count)),
            ("content_key", FV::Int(key)),
        ]));
        // permuted positions / uvs (geometry.encode.permute_vertexdata), triangles in the new order
        let pos = g.vertices.positions.as_f64_vec();
        let positions: Vec<[f64; 3]> = remap.iter().map(|&i| [pos[3 * i], pos[3 * i + 1], pos[3 * i + 2]]).collect();
        let uvs: Vec<Option<Vec<[f64; 2]>>> = g
            .vertices
            .uvs
            .iter()
            .map(|u| {
                u.as_ref().map(|a| {
                    let v = a.as_f64_vec();
                    remap.iter().map(|&i| [v[2 * i], v[2 * i + 1]]).collect()
                })
            })
            .collect();
        let idx = &g.indices;
        let triangles: Vec<[usize; 3]> = (0..idx.size() / 3)
            .map(|t| [0, 1, 2].map(|k| invr[idx.get_int(3 * t + k) as usize]))
            .collect();
        let q = block_positions(vblock, positions.len());
        let bx = snap_box(q.as_deref().unwrap_or(&positions), Some(vblock), 2048.0);
        Ok((node, GeoInfo { positions, triangles, uvs, bx }))
    }

    // ------------------------------------------------------------------ drawable
    pub fn wheel(mut self, d:&ir::Drawable, name:&str) -> Result<Synthesis,String> {
        let pms=page_map_schema(2);
        let mut fields=pms.defaults();
        for key in ["cpu_pages","gpu_pages"] { fields[pms.idx(key).unwrap()]=FV::Int(1); }
        let pm=self.add(Node::new("PageMap",Part::Cpu,Some(pms),Body::Struct(fields),16));
        let root=self.drawable(d,name,false,Some(pm))?;
        self.graph.root=root;
        self.graph.nodes=std::iter::once(root).chain(self.nodes.into_iter().filter(|&n|n!=root)).collect();
        self.graph.page_map=Some(pm);
        self.graph.meta.set("synthesized",Value::Bool(true));
        Ok(Synthesis{graph:self.graph,stats:self.stats,remaps:self.remaps})
    }

    fn drawable(&mut self, d: &ir::Drawable, name: &str, physical: bool, wheel:Option<NodeId>) -> Result<NodeId, String> {
        let mut sg_shaders = vec![];
        for s in &d.shaders {
            sg_shaders.push(self.shader(s)?);
        }
        let sp = self.add(arr("ptr", sg_shaders.iter().map(|&s| r(s)).collect(), "ShaderPtrs", 8));
        let sg = self.add(new(&S::SHADER_GROUP, None, vec![
            ("shaders", r(sp)),
            ("shader_count", FV::Int(sg_shaders.len() as i128)),
            ("shader_capacity", FV::Int(sg_shaders.len() as i128)),
        ]));
        let skn = match &d.skeleton {
            Some(sk) => Some(self.skeleton(sk)?),
            None => None,
        };
        let nbones = d.skeleton.as_ref().map(|s| s.bones.len()).unwrap_or(0) as i128;
        let mut lod_nodes: Vec<Option<NodeId>> = vec![];
        let mut table_in: Vec<Vec<Vec<GeoInfo>>> = vec![];
        let mut all_boxes: Vec<Box3> = vec![];
        let mut dist = [9998.0f64; 4];
        let mut masks = [0i128; 4];
        // Leave no empty LOD slot after a filled one. The 1.0.2.1 title draws the level it is handed
        // without an empty-check (game code +0x5575bae, crashing ~15-30 m from the vehicle), so fill
        // each gap from the preceding authored level. Wheels only have high and medium slots.
        let slots = if wheel.is_some() { 2 } else { 4 };
        let mut gpu_blocks = GeometryBlocks::new();
        let mut source = None;
        for li in 0..slots {
            if let Some(lod) = d.lods.get(li).and_then(Option::as_ref) {
                source = Some(lod);
                dist[li] = lod.distance;
            }
            let Some(lod) = source else {
                lod_nodes.push(None);
                continue;
            };
            let mut mnodes = vec![];
            let mut tl = vec![];
            for m in &lod.models {
                let gx = plain(&m.extras, "gta6");
                let pc = get_int(&gx, "palette_count", 0);
                let pal_count = if pc != 0 { pc } else if nbones != 0 { nbones } else { 1 };
                let mut geos = vec![];
                let mut infos = vec![];
                for g in &m.geometries {
                    let (gn, info) = self.geometry(g, pal_count, &mut gpu_blocks)?;
                    geos.push(gn);
                    all_boxes.push(info.bx);
                    infos.push(info);
                }
                let gp = self.add(arr("ptr", geos.iter().map(|&x| r(x)).collect(), "GeometryPtrs", 8));
                let boxes: Vec<Box3> = infos.iter().map(|i| i.bx).collect();
                let bx = self.add(arr("f32", geometry_boxes(&boxes).into_iter().map(FV::F).collect(), "GeometryBoxes", 16));
                let si = self.add(arr("u16", m.geometries.iter().map(|g| FV::Int(g.shader_index as i128)).collect(),
                                      "ShaderIndices", 2));
                tl.push(infos);
                let pals: Vec<Option<&Vec<i64>>> = m.geometries.iter().map(|g| g.bone_palette.as_ref()).collect();
                let joaat_form = m.geometries[0].extras.get("bone_palette_form").and_then(|v| v.as_str()) == Some("joaat");
                let pal = if wheel.is_some(){FV::Null}else{r(if pals.iter().all(|p| p.is_some()) && joaat_form && m.geometries.len() == 1 {
                    self.add(arr("u32", ints_fv(pals[0].unwrap()), "BonePalette", 16))
                } else {
                    if pals.iter().any(|p| p.is_none()) {
                        self.note("approximation", "model: geometry without bone palette given bone 0 only");
                    }
                    let pl: Vec<Vec<i128>> = pals
                        .iter()
                        .map(|p| p.map(|v| v.iter().map(|&x| x as i128).collect()).unwrap_or(vec![0]))
                        .collect();
                    self.add(arr("u32", ints_fv(&bone_masks(&pl)?), "BoneMasks", 16))
                })};
                let n = geos.len() as i128;
                let skin = get_int(&gx, "skin_flag", if m.skinned { 0x39 } else { 0x31 });
                mnodes.push(self.add(new(&S::MODEL, Some(&gx), vec![
                    ("geometries", r(gp)),
                    ("geometry_count", FV::Int(n)),
                    ("geometry_capacity", FV::Int(n)),
                    ("geometry_count2", FV::Int(n)),
                    ("palette_count", FV::Int(pal_count)),
                    ("palette_byte", FV::Int(pal_count & 0xFF)),
                    ("geometry_boxes", r(bx)),
                    ("shader_indices", r(si)),
                    ("bone_palette", pal),
                    ("skin_flag", FV::Int(skin)),
                    ("render_mask", FV::Int(if m.render_mask != 0 { m.render_mask as i128 } else { 0xFF })),
                    ("unk_35", FV::Int(if wheel.is_some(){3}else{1})),
                ])));
                for g in &m.geometries {
                    masks[li] |= 0xFF00 | (1 << (d.shaders[g.shader_index as usize].draw_bucket & 7));
                }
            }
            let mp = self.add(arr("ptr", mnodes.iter().map(|&x| r(x)).collect(), "ModelPtrs", 8));
            lod_nodes.push(Some(self.add(new(&S::LOD, None, vec![
                ("models", r(mp)),
                ("model_count", FV::Int(mnodes.len() as i128)),
                ("model_capacity", FV::Int(mnodes.len() as i128)),
            ]))));
            if lod.render_bucket_mask != 0 {
                masks[li] = lod.render_bucket_mask as i128;
            }
            table_in.push(tl);
        }
        while lod_nodes.len() < 4 {
            lod_nodes.push(None);
        }
        let t = streaming_table(&table_in);
        let names = ["row0", "row1", "row2", "row3", "row4"];
        let mut tf: Vec<(String, FV)> = vec![];
        for (i, (row, cnt)) in t.rows.iter().zip(t.counts).enumerate() {
            let al = if (1..=3).contains(&i) { 2 } else { 16 };
            let rn = self.add(blob(row.clone(), &format!("GeometryTable.{}", names[i]), al, Part::Cpu, vec![]));
            let o = 0x10 * i;
            tf.push((format!("slot_{o:02x}"), r(rn)));
            tf.push((format!("slot_{o:02x}_count"), FV::Int(cnt as i128)));
            tf.push((format!("slot_{o:02x}_capacity"), FV::Int(cnt as i128)));
        }
        let table = self.add(new(&GEOMETRY_TABLE, None, tf.iter().map(|(k, v)| (k.as_str(), v.clone())).collect()));
        self.note("approximation", "streaming table row 0: area ratio with power-of-4 factor 1 (source-tool factor not \
                   in the file, SI); row 4: one PCA/axis box per geometry (SI)");
        let (mut lo, mut hi) = if all_boxes.is_empty() {
            return Err("zero-size array to reduction operation minimum which has no identity".into());
        } else {
            let mut lo = all_boxes[0].0;
            let mut hi = all_boxes[0].1;
            for b in &all_boxes[1..] {
                for k in 0..3 {
                    lo[k] = np_min(lo[k], b.0[k]);
                    hi[k] = np_max(hi[k], b.1[k]);
                }
            }
            (lo, hi)
        };
        if let (Some(a), Some(b)) = (&d.bbox_min, &d.bbox_max) {
            let (a, b) = (a.as_f64_vec(), b.as_f64_vec());
            lo = [a[0], a[1], a[2]];
            hi = [b[0], b[1], b[2]];
        }
        let sphere: Vec<f64> = if let Some(s) = &d.bounding_sphere {
            s.as_f64_vec()
        } else {
            let c = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
            let v = [0, 1, 2].map(|k| hi[k] - c[k]);
            // np.linalg.norm of a 1-D float64 vector: sqrt(dot(v, v)) = sqrt((p0 + p1) + p2)
            let rad = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            vec![c[0], c[1], c[2], rad]
        };
        let gd = plain(&d.extras, "gta6");
        let joints = self.joint_limits(d)?;
        let nm = self.add(cstr(name, 0));
        if let Some(pm)=wheel {
            return Ok(self.add(new(&S::WHEEL_DRAWABLE, None, vec![
                ("page_map", r(pm)), ("shader_group",r(sg)), ("skeleton",ropt(skn)),
                ("bsphere", FV::floats(&sphere)),
                ("bbox_min", FV::floats(&[lo[0],lo[1],lo[2],0.])),
                ("bbox_max", FV::floats(&[hi[0],hi[1],hi[2],0.])),
                ("lod_high", ropt(lod_nodes[0])), ("lod_med", ropt(lod_nodes[1])),
                ("lod_dist", FV::floats(&dist)),
                ("render_mask", FV::List(masks.iter().map(|&m| FV::Int(m)).collect())),
                ("name", r(nm)), ("geometry_table",r(table)), ("level_word",FV::Int(0x103)),
                ("unk_e0", FV::Int(S::WHEEL_DRAWABLE_E0)),
            ])));
        }
        let skel = self.add(cstr("skel", 0));
        Ok(self.add(new(&S::FRAG_DRAWABLE, Some(&gd), vec![
            ("shader_group", r(sg)),
            ("skeleton", ropt(skn)),
            ("bsphere", FV::floats(&sphere)),
            ("bbox_min", FV::floats(&[lo[0], lo[1], lo[2], 0.0])),
            ("bbox_max", FV::floats(&[hi[0], hi[1], hi[2], 0.0])),
            ("lod_high", ropt(lod_nodes[0])),
            ("lod_med", ropt(lod_nodes[1])),
            ("lod_low", ropt(lod_nodes[2])),
            ("lod_vlow", ropt(lod_nodes[3])),
            ("lod_dist", FV::floats(&dist)),
            ("render_mask", FV::List(masks.iter().map(|&m| FV::Int(m)).collect())),
            ("unk_90", ropt(joints)),
            ("name", r(nm)),
            ("geometry_table", r(table)),
            ("level_word", get_fv(&gd, "level_word", FV::Int(TABLE_VERSION))),
            ("unk_c8", FV::Int(1)),
            ("unk_e8", r(skel)),
            ("unk_100", get_fv(&gd, "unk_100", FV::Int(if physical { 0x3F190003 } else { 6 }))),
        ])))
    }

    fn joint_limits(&mut self, d: &ir::Drawable) -> Result<Option<NodeId>, String> {
        let Some(lim) = d.extras.get("joint_limits") else { return Ok(None) };
        if !truthy(Some(lim)) {
            return Ok(None);
        }
        let pi = std::f32::consts::PI;
        let mut data = vec![];
        let lim = lim.as_seq().ok_or("joint_limits is not a list")?;
        for j in lim {
            let mn = f64s(j.at("min"));
            let mx = f64s(j.at("max"));
            for x in &mn[..3] {
                pack_f32(&mut data, *x);
            }
            data.extend_from_slice(&(-pi).to_le_bytes());
            for x in &mx[..3] {
                pack_f32(&mut data, *x);
            }
            data.extend_from_slice(&pi.to_le_bytes());
            data.extend_from_slice(&(j.at("bone_hash").as_int().unwrap() as u32).to_le_bytes());
            data.extend_from_slice(&[0; 12]);
        }
        let ent = self.add(blob(data, "JointLimits", 16, Part::Cpu, vec![]));
        let mut head = vec![0u8; JOINT_LIMITS_HEAD];
        head[0x10..0x14].copy_from_slice(&1u32.to_le_bytes());
        head[0x28..0x2C].copy_from_slice(&(lim.len() as u32).to_le_bytes());
        head[0x2C..0x30].copy_from_slice(&(lim.len() as u32).to_le_bytes());
        Ok(Some(self.add(blob(head, "JointLimitsHead", 16, Part::Cpu, vec![(0x30, r(ent))]))))
    }

    // ------------------------------------------------------------------ physics
    fn bound(&mut self, b: &ir::Bound, key_seed: &str) -> Result<NodeId, String> {
        let g = plain(&b.extras, "gta6");
        let empty = Dict::new();
        let a = b.extras.get("arrays").and_then(|v| v.as_dict()).unwrap_or(&empty);
        let dflt = match b.kind.as_str() {
            "composite" => 6,
            "geometry" => 4,
            "bvh" => 5,
            _ => 3,
        };
        let t = get_int(&g, "type", dflt) as i64;
        let sch = bound_schema(t)?;
        let mut node = new(&sch, Some(&g), vec![]);
        if !truthy(g.get("unk_18")) && t != 6 {
            node.set("unk_18", FV::Int(joaat(key_seed) as i128));
            stat_inc(&mut self.stats, "derived_bound_keys");
        }
        if t == 6 {
            let mut kids = vec![];
            for (i, c) in b.children.iter().enumerate() {
                kids.push(self.bound(c, &format!("{key_seed}/{i}"))?);
            }
            let n = kids.len();
            let cl = self.add(arr("ptr", kids.iter().map(|&k| r(k)).collect(), "Composite.children", 16));
            let mut raw: Option<Vec<u8>> = a.get("transforms_raw").and_then(|v| v.as_bytes()).map(|x| x.to_vec());
            if raw.is_none() && !b.transforms.is_empty() {
                raw = Some(b.transforms.iter().flat_map(|m| m.as_f64_vec().into_iter().flat_map(|x| (x as f32).to_le_bytes())).collect());
            }
            let raw = raw.filter(|x| !x.is_empty());
            let mats: Vec<f64> = raw
                .as_ref()
                .map(|x| x.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap()) as f64).collect())
                .unwrap_or_default();
            let tr = raw.as_ref().map(|x| self.add(blob(x.clone(), "Composite.transforms", 16, Part::Cpu, vec![])));
            let fln = match a.get("child_flags") {
                Some(v) if !v.is_none() => {
                    Some(self.add(arr("u64", ints(v).into_iter().map(FV::Int).collect(), "Composite.child_flags", 16)))
                }
                _ => None,
            };
            let keys: Vec<u64> = kids.iter().map(|&k| self.graph.node(k).get("unk_18").int().unwrap() as u64).collect();
            let (ng, table) = swiss_map(&keys)?;
            let tb = self.add(blob(table, "Composite.map", 16, Part::Cpu, vec![]));
            let mut head = ng.to_le_bytes().to_vec();
            head.extend_from_slice(&(n as u32).to_le_bytes());
            head.extend_from_slice(&[0; 8]);
            let mh = self.add(blob(head, "Composite.mapHead", 16, Part::Cpu, vec![(8, r(tb))]));
            let mut bvh = None;
            if truthy(a.get("bvh")) || truthy(g.get("unk_a0")) {
                let boxes: Vec<Box3> = kids
                    .iter()
                    .map(|&k| {
                        let nd = self.graph.node(k);
                        let lo = nd.get("box_min").list().iter().map(|x| x.f64()).collect::<Vec<_>>();
                        let hi = nd.get("box_max_margin").list().iter().map(|x| x.f64()).collect::<Vec<_>>();
                        ([lo[0], lo[1], lo[2]], [hi[0], hi[1], hi[2]])
                    })
                    .collect();
                let mut tb_ = vec![];
                for (i, (blo, bhi)) in boxes.iter().enumerate() {
                    if tr.is_some() {
                        let mm = &mats[16 * i..16 * i + 16];
                        let m3 = [[mm[0], mm[1], mm[2]], [mm[4], mm[5], mm[6]], [mm[8], mm[9], mm[10]]];
                        let t3 = [mm[12], mm[13], mm[14]];
                        let mut cs = vec![];
                        for x in [blo[0], bhi[0]] {
                            for y in [blo[1], bhi[1]] {
                                for z in [blo[2], bhi[2]] {
                                    cs.push([x, y, z]);
                                }
                            }
                        }
                        let w: Vec<[f64; 3]> = cs
                            .iter()
                            .map(|c| [0, 1, 2].map(|j| mat_n3(c, &m3, j) + t3[j]))
                            .collect();
                        tb_.push(col_min_max(&w));
                    } else {
                        tb_.push((*blo, *bhi));
                    }
                }
                let bv = build_bvh(&tb_);
                let nodes_b = self.add(blob(bv.nodes.clone(), "Composite.bvhNodes", 16, Part::Cpu, vec![]));
                let mut rec = vec![];
                for x in bv.min {
                    pack_f32(&mut rec, x);
                }
                rec.extend_from_slice(&2u32.to_le_bytes());
                for v in [bv.max, bv.centre, bv.quantum.map(|q| 1.0 / q), bv.quantum] {
                    for x in v {
                        pack_f32(&mut rec, x);
                    }
                    pack_f32(&mut rec, 0.0);
                }
                rec.extend_from_slice(&[0; 8]);
                rec.extend_from_slice(&(bv.count as u32).to_le_bytes());
                rec.extend_from_slice(&(bv.count as u32).to_le_bytes());
                rec.extend_from_slice(&[0; 0x10]);
                bvh = Some(self.add(blob(rec, "Composite.bvh", 16, Part::Cpu, vec![(0x50, r(nodes_b))])));
                self.note("approximation", format!("composite BVH rebuilt ({} nodes, own median split; native split \
                                                    order not reproduced, SI)", bv.count));
            }
            for (k, v) in [
                ("children", r(cl)),
                ("transforms", ropt(tr)),
                ("transforms2", ropt(tr)),
                ("child_flags", ropt(fln)),
                ("unk_90", r(mh)),
                ("child_count", FV::Int(n as i128)),
                ("child_capacity", FV::Int(n as i128)),
                ("unk_a0", ropt(bvh)),
                ("unk_a8", FV::Null),
            ] {
                node.set(k, v);
            }
        } else if t == 4 || t == 5 {
            let vflat = ints(a.get("vertices").ok_or("'vertices'")?);
            let v: Vec<[i64; 3]> = vflat.chunks_exact(3).map(|c| [c[0] as i64, c[1] as i64, c[2] as i64]).collect();
            let polys = a.get("polygons").and_then(|p| p.as_bytes()).ok_or("'polygons'")?.to_vec();
            let (nv, npl) = (v.len(), polys.len() / 16);
            let vn = self.add(arr("i16", vflat.iter().map(|&x| FV::Int(x)).collect(), "BoundGeom.vertices", 16));
            let pn = self.add(blob(polys.clone(), "BoundGeom.polygons", 16, Part::Cpu, vec![]));
            let mats: Vec<i128> = a.get("materials").map(ints).unwrap_or(vec![0]);
            let mn = self.add(arr("u64", mats.iter().map(|&x| FV::Int(x)).collect(), "BoundGeom.materials", 16));
            let pm: Vec<i128> = a.get("polygon_materials").map(ints).unwrap_or(vec![0; npl]);
            let pmn = self.add(arr("u8", pm.into_iter().map(FV::Int).collect(), "BoundGeom.polygon_materials",
                                   if t == 5 { 16 } else { 1 }));
            for (k, x) in [
                ("polygons", r(pn)),
                ("vertices", r(vn)),
                ("vertex_count", FV::Int(nv as i128)),
                ("polygon_count", FV::Int(npl as i128)),
                ("materials", r(mn)),
                ("polygon_materials", r(pmn)),
                ("material_count", FV::Int(mats.len() as i128)),
            ] {
                node.set(k, x);
            }
            if t == 5 {
                if node.get("group_count").truthy() || node.get("run_count").truthy() {
                    return Err("Cannot discard BVH group tables".into());
                }
                let raw = a.get("bvh_nodes").and_then(|x| x.as_bytes()).ok_or("'bvh_nodes'")?.to_vec();
                let capacity = raw.len() / 16;
                let count = get_int(a, "bvh_count", capacity as i128);
                if raw.len() % 16 != 0 || !(0 < count && count <= capacity as i128) {
                    return Err("Invalid collision BVH node array".into());
                }
                let nodes = self.add(blob(raw, "CollisionTree.nodes", 16, Part::Cpu, vec![]));
                let quantum = node.get("quantum").clone();
                let scale = FV::List(quantum.list().iter().map(|q| FV::F(1.0 / q.f64())).collect());
                let head = self.add(new(&COLLISION_TREE, None, vec![
                    ("minimum", node.get("box_min").clone()),
                    ("kind", FV::Int(1)),
                    ("maximum", node.get("box_max_margin").clone()),
                    ("center", node.get("centre").clone()),
                    ("scale", scale),
                    ("quantum", quantum),
                    ("nodes", r(nodes)),
                    ("count", FV::Int(count)),
                    ("capacity", FV::Int(capacity as i128)),
                ]));
                node.set("shrunk_count", FV::Int(nv as i128));
                node.set("bvh", r(head));
                return Ok(self.add(node));
            }
            let sflat: Vec<i128> = a.get("shrunk_vertices").map(ints).unwrap_or(vflat.clone());
            let sv: Vec<[i64; 3]> = sflat.chunks_exact(3).map(|c| [c[0] as i64, c[1] as i64, c[2] as i64]).collect();
            let sn = self.add(arr("i16", sflat.iter().map(|&x| FV::Int(x)).collect(), "BoundGeom.shrunk_vertices", 16));
            let vp = self.add(arr("u16", ints_fv(&vertex_polygon_map(&polys, nv)), "BoundGeom.vertexPolygons", 16));
            let mut vh = vec![0u8; 0x10];
            vh.extend_from_slice(&(nv as u32).to_le_bytes());
            vh.extend_from_slice(&(nv as u32).to_le_bytes());
            vh.extend_from_slice(&[0; 0x18]);
            let vph = self.add(blob(vh, "BoundGeom.vertexPolygonsHead", 16, Part::Cpu, vec![(0x18, r(vp))]));
            let (mut octs, mut octn) = (None, None);
            if node.get("flags").int().unwrap_or(0) & 2 != 0 {
                let lists = octant_lists(&sv);
                let ln: Vec<NodeId> = lists
                    .iter()
                    .map(|l| self.add(arr("u32", ints_fv(l), "BoundGeom.octantList", 4)))
                    .collect();
                octn = Some(self.add(arr("u32", lists.iter().map(|l| FV::Int(l.len() as i128)).collect(),
                                         "BoundGeom.octants", 16)));
                octs = Some(self.add(arr("ptr", ln.iter().map(|&x| r(x)).collect(), "BoundGeom.octantItems", 16)));
            }
            for k in ["unk_f8", "unk_100", "unk_110"] {
                if matches!(node.get(k), FV::Int(_)) {
                    continue;
                }
                node.set(k, FV::Null);
            }
            if b.extras.get("carry_unk_f8").is_some_and(|v| !v.is_none()) {
                return Err("bound +0xF8 carried subgraph (native re-synthesis input) is not supported by the Rust port"
                    .into());
            }
            node.set("shrunk_vertices", r(sn));
            node.set("shrunk_count", FV::Int(sv.len() as i128));
            node.set("octants", ropt(octn));
            node.set("octant_items", ropt(octs));
            node.set("unk_108", r(vph));
        } else {
            let fields: Vec<(String, super::layout::FType)> =
                sch.fields.iter().map(|(_, n, t)| (n.clone(), *t)).collect();
            for (nm, ty) in fields {
                if matches!(ty, super::layout::FType::Ptr | super::layout::FType::TPtr)
                    && !matches!(node.get(&nm), FV::Ref(_))
                {
                    node.set(&nm, FV::Null);
                }
            }
        }
        Ok(self.add(node))
    }

    // ------------------------------------------------------------------ fragment
    pub fn fragment(mut self, frag: &ir::Fragment) -> Result<Synthesis, String> {
        let name = frag
            .name
            .clone()
            .filter(|s| !s.is_empty())
            .or_else(|| frag.drawable.name.clone().filter(|s| !s.is_empty()))
            .unwrap_or_else(|| "converted.#ft".into());
        let mut dname = frag.drawable.name.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| name.clone());
        if !dname.ends_with(".#ft") {
            dname = if dname.ends_with(".yft") || dname.ends_with(".#dr") {
                dname.rsplit_once('.').unwrap().0.to_string() + ".#ft"
            } else {
                dname + ".#ft"
            };
        }
        let physical = frag.bound.is_some();
        let gr = plain(&frag.extras, "gta6");
        let pms = page_map_schema(2);
        let mut pmf = pms.defaults();
        pmf[pms.idx("cpu_pages").unwrap()] = FV::Int(1);
        pmf[pms.idx("gpu_pages").unwrap()] = FV::Int(1);
        let pm = self.add(Node::new("PageMap", Part::Cpu, Some(pms.clone()), Body::Struct(pmf), 16));
        let dr = self.drawable(&frag.drawable, &dname, physical,None)?;
        let frag_name = frag.name.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| dname.replace(".#ft", ""));
        let (mut arch, mut groups, mut children) = (None, None, None);
        let mut root_groups = 0;
        if let Some(fb) = &frag.bound {
            let bn = self.bound(fb, &format!("{name}/bound"))?;
            let ga = match frag.archetype.get("gta6") {
                Some(Value::Dict(d)) => d.clone(),
                _ => Dict::new(),
            };
            let mass = match frag.archetype.get("mass") {
                Some(v) if truthy(Some(v)) => v.as_f64().unwrap(),
                _ => 1.0,
            };
            let inert: Vec<f64> = match frag.archetype.get("angular_inertia") {
                Some(v) => f64s(v).into_iter().take(3).collect(),
                None => vec![1.0, 1.0, 1.0],
            };
            let aim = if truthy(ga.get("angular_inertia_mass")) {
                FV::from_value(ga.get("angular_inertia_mass").unwrap())
            } else {
                let mut v = inert.clone();
                v.push(mass);
                FV::floats(&v)
            };
            let inv = if truthy(ga.get("inv_angular_inertia_mass")) {
                FV::from_value(ga.get("inv_angular_inertia_mass").unwrap())
            } else {
                FV::List(aim.list().iter().map(|x| FV::F(if x.truthy() { 1.0 / x.f64() } else { 0.0 })).collect())
            };
            let nmn = self.frag_name_node(&frag_name);
            arch = Some(self.add(new(&S::ARCHETYPE, Some(&ga), vec![
                ("type", FV::Int(2)),
                ("name", r(nmn)),
                ("bound", r(bn)),
                ("type_flags", get_fv(&ga, "type_flags", FV::Int(63))),
                ("unk_30", list_or(&ga, "unk_30", FV::ints(&[0xFFFFFFFFi64, 0xFFFFFFFF, 0x10000, 0xFFFF]))),
                ("angular_inertia_mass", aim),
                ("inv_angular_inertia_mass", inv),
                ("gravity_maxspeed_maxang_buoyancy",
                 list_or(&ga, "gravity_maxspeed_maxang_buoyancy", FV::floats(&[1.0, 150.0, 6.2832, 1.0]))),
                ("damping", list_or(&ga, "damping", FV::floats(&[
                    0.02, 0.02, 0.02, 0.0, 0.02, 0.02, 0.02, 0.0, 0.01, 0.01, 0.01, 0.0, 0.02, 0.02, 0.02, 0.0,
                    0.02, 0.02, 0.02, 0.0, 0.02, 0.02, 0.02, 0.0]))),
            ])));
            let mut rows = vec![];
            for gp in &frag.groups {
                let mut x = plain(&gp.extras, "gta6");
                let set_default = |x: &mut Dict, k: &str, v: Value| {
                    if !x.contains(k) {
                        x.set(k, v);
                    }
                };
                set_default(&mut x, "parent", Value::Int(if gp.parent_index < 0 { 0xFFFF } else { gp.parent_index as i128 }));
                // The game reads a parent for every group after these.
                root_groups += i128::from(get_int(&x, "parent", 0xFFFF) == 0xFFFF);
                let ci = gp.child_index as i128;
                let ce = ci + gp.child_count as i128;
                set_default(&mut x, "child_ends", Value::List([ci, ce, ci, ce].map(Value::Int).to_vec()));
                set_default(&mut x, "unk_22", Value::Int(0xFFFF));
                set_default(&mut x, "unk_24", Value::Int(0xFFFF_FFFF));
                rows.push(
                    x.iter()
                        .filter(|(_, v)| !matches!(v, Value::Dict(_)))
                        .map(|(k, v)| (k.as_str().unwrap().to_string(), FV::from_value(v)))
                        .collect::<Vec<_>>(),
                );
            }
            if !rows.is_empty() {
                groups = Some(self.add(items(&FRAG_GROUP, rows, Some("FragGroup[]"), Some(8))));
            }
            let kids_bounds: Vec<FV> = match self.graph.node(bn).try_get("children") {
                Some(FV::Ref(rf)) => match &self.graph.node(rf.target).body {
                    Body::Array { items, .. } => items.clone(),
                    _ => vec![],
                },
                _ => vec![],
            };
            let mut rows = vec![];
            for (i, ch) in frag.children.iter().enumerate() {
                let x = plain(&ch.extras, "gta6");
                let mut row: Vec<(String, FV)> = x
                    .iter()
                    .filter(|(_, v)| !matches!(v, Value::Dict(_)))
                    .map(|(k, v)| (k.as_str().unwrap().to_string(), FV::from_value(v)))
                    .collect();
                let ci = get_int(&x, "composite_index", i as i128) as usize;
                let bound = kids_bounds.get(ci).cloned().unwrap_or(FV::Null);
                row.retain(|(k, _)| k != "bound");
                row.push(("bound".into(), bound));
                let has = |k: &str| x.contains(k);
                if !has("mass") {
                    row.push(("mass".into(), FV::F(ch.mass)));
                }
                if !has("group") {
                    row.push(("group".into(), FV::Int(ch.group_index as i128)));
                }
                if !has("type_flags") {
                    row.push(("type_flags".into(), FV::Int(62)));
                }
                if !has("include_flags") {
                    row.push(("include_flags".into(), FV::Int(137572335168)));
                }
                rows.push(row);
            }
            if !rows.is_empty() {
                let mut c = items(&FRAG_CHILD, rows, Some("FragChild[]"), None);
                c.cookie = true;
                children = Some(self.add(c));
            }
        }
        for k in ["carry_lattice", "carry_vehicle_record", "carry_vehicle_glass", "carry_bone_bounds"] {
            if frag.extras.get(k).is_some_and(|v| !v.is_none()) {
                return Err(format!("{k}: carried subgraphs (native re-synthesis input) are not supported by the Rust port"));
            }
        }
        for (k, label) in [("had_lattice", "lattice"), ("had_vehicle_record", "vehicle record"),
                           ("had_vehicle_glass", "vehicle glass")] {
            if truthy(frag.extras.get(k)) {
                self.note("unsupported", format!("fragment {label}: not derivable; omitted (runtime risk)"));
            }
        }
        let mut ms = None;
        if let Some(mats) = frag.extras.get("matrix_set").filter(|v| !v.is_none()) {
            let m = f64s(mats);
            let n = m.len() / 12;
            let sch = matrix_set_schema(n);
            let mut kw = vec![("count", FV::Int(n as i128)), ("capacity", FV::Int(n as i128))];
            if n > 0 {
                kw.push(("matrices", FV::from_value(mats)));
            }
            ms = Some(self.add(new(&sch, None, kw)));
        }
        let glass = frag.extras.get("vehicle_glass_raw").filter(|_| physical)
            .and_then(Value::as_bytes)
            .map(|data| self.add(blob(data.to_vec(), "VehicleGlass", 16, Part::Cpu, vec![])));
        let mut bone_bounds = None;
        if physical {
            let rows = match frag.extras.get("panel_bounds") {
                Some(Value::List(rows)) => rows.as_slice(),
                _ => &[],
            };
            let rim = frag.extras.get("steering_rim");
            let rider = match frag.extras.get("rider_bounds") {
                Some(Value::List(rows)) => rows.as_slice(),
                _ => &[],
            };
            if !rows.is_empty() || rim.is_some() || !rider.is_empty() {
                let mut entries = Vec::new();
                let mut links = Vec::new();
                for (i,row) in rows.iter().enumerate() {
                    let key = joaat(&format!("{frag_name}/panel/{i}"));
                    let (entry, shape) = super::damage::encode(row.as_bytes().ok_or("invalid panel bound")?, key)?;
                    let id = self.add(blob(shape, "PanelBox", 16, Part::Cpu, vec![]));
                    links.push((entries.len()+0x20, r(id)));
                    entries.extend(entry);
                }
                if let Some(rim) = rim {
                    for (entry, shape) in super::damage::steering(rim)? {
                        let id = self.add(blob(shape, "SteeringBound", 16, Part::Cpu, vec![]));
                        links.push((entries.len()+0x20, r(id)));
                        entries.extend(entry);
                    }
                }
                for row in rider {
                    let data = row.as_bytes().filter(|b| matches!(b.len(), 208 | 320))
                        .ok_or("invalid motorcycle rider bound")?;
                    let (entry, shape) = data.split_at(64);
                    let id = self.add(blob(shape.to_vec(), "RiderBound", 16, Part::Cpu, vec![]));
                    links.push((entries.len()+0x20, r(id)));
                    entries.extend_from_slice(entry);
                }
                let count = links.len() as u32;
                let array = self.add(blob(entries, "BoneBounds", 16, Part::Cpu, links));
                let mut header = vec![0; 24];
                header[12] = 16;
                header[16..20].copy_from_slice(&count.to_le_bytes());
                bone_bounds = Some(self.add(blob(header, "BoneBoundList", 16, Part::Cpu, vec![(0,r(array))])));
            }
        }
        let dfields = self.graph.node(dr);
        let d_bbox_min = dfields.get("bbox_min").clone();
        let d_bsphere = dfields.get("bsphere").clone();
        let nmn = self.frag_name_node(&frag_name);
        let root = self.add(new(&S::FRAG_ROOT, Some(&gr), vec![
            ("page_map", r(pm)),
            ("archetype", ropt(arch)),
            ("drawable", r(dr)),
            ("groups", ropt(groups)),
            ("children", rd(children, COOKIE as i64)),
            ("child_set_count", FV::Int(1)),
            ("root_group_count", FV::Int(root_groups)),
            ("group_count", FV::Int(if physical { frag.groups.len() as i128 } else { 0 })),
            ("child_count", FV::Int(if physical { frag.children.len() as i128 } else { 0 })),
            ("bone_bounds", ropt(bone_bounds)),
            ("bbox_min", list_or(&gr, "bbox_min", d_bbox_min)),
            ("bbox_max", list_or(&gr, "bbox_max", d_bsphere)),
            ("matrix_set", ropt(ms)),
            ("lattice", FV::Null),
            ("name", r(nmn)),
            ("flags_b8", get_fv(&gr, "flags_b8", FV::Int(0x40000021))),
            ("unk_bc", list_or(&gr, "unk_bc", FV::floats(if physical { &[0.0, -1.0, -1.0, -1.0] } else { &[-1.0; 4] }))),
            ("unk_cc", get_fv(&gr, "unk_cc", FV::Int(0x3F800000))),
            ("unk_d0", get_fv(&gr, "unk_d0", FV::F(0.7))),
            ("unk_d8", get_fv(&gr, "unk_d8", FV::Int(0xFFFF))),
            ("vehicle_record", FV::Null),
            ("vehicle_glass", ropt(glass)),
        ]));
        let mut nodes = vec![root];
        nodes.extend(self.nodes.iter().copied().filter(|&n| n != root));
        let mut graph = std::mem::take(&mut self.graph);
        graph.root = root;
        graph.nodes = nodes;
        graph.page_map = Some(pm);
        graph.meta.set("synthesized", Value::Bool(true));
        Ok(Synthesis { graph, stats: self.stats, remaps: self.remaps })
    }
}

/// synth.synthesize
pub fn synthesize(frag: &ir::Fragment, report: &mut ir::ConversionReport) -> Result<Synthesis, String> {
    Gta6Synthesizer::new(report, false).fragment(frag)
}

// ------------------------------------------------------------------------------------------- LAPACK
/// numpy.linalg.eigh = LAPACK dsyevd('V', 'L') for a 3x3 matrix, ported from reference LAPACK
/// (dsyevd -> dsytd2 -> dstedc -> dsteqr -> dorm2r; dnrm2 of 3.9.1, dlartg of >= 3.10: the 3.9.1 dlartg
/// flips eigenvector signs against numpy in ~8% of random cases, the new one matched 3000/3000). BLAS level-2 helpers follow the
/// reference loops; Apple Accelerate may order their sums differently (ulp-level only: the PCA axes are written as
/// float32, so such differences do not reach the output).
mod lapack {
    const EPS: f64 = 1.1102230246251565e-16; // dlamch('E') = 2^-53
    const SAFMIN: f64 = f64::MIN_POSITIVE; // dlamch('S') = 2^-1022

    fn sign(a: f64, b: f64) -> f64 {
        a.abs().copysign(b)
    }

    fn dlapy2(x: f64, y: f64) -> f64 {
        if x.is_nan() {
            return x;
        }
        if y.is_nan() {
            return y;
        }
        let (xa, ya) = (x.abs(), y.abs());
        let w = xa.max(ya);
        let z = xa.min(ya);
        if z == 0.0 || w > f64::MAX {
            w
        } else {
            w * (1.0 + (z / w) * (z / w)).sqrt()
        }
    }

    /// dnrm2 of reference BLAS 3.9.1 (scale/ssq).
    fn dnrm2(x: &[f64]) -> f64 {
        let n = x.len();
        if n < 1 {
            return 0.0;
        }
        if n == 1 {
            return x[0].abs();
        }
        let mut scale = 0.0f64;
        let mut ssq = 1.0f64;
        for &v in x {
            if v != 0.0 {
                let a = v.abs();
                if scale < a {
                    ssq = 1.0 + ssq * (scale / a) * (scale / a);
                    scale = a;
                } else {
                    ssq += (a / scale) * (a / scale);
                }
            }
        }
        scale * ssq.sqrt()
    }

    /// dlartg of LAPACK >= 3.10 (la_xlartg).
    fn dlartg(f: f64, g: f64) -> (f64, f64, f64) {
        let safmax = 1.0 / SAFMIN;
        let rtmin = SAFMIN.sqrt();
        let rtmax = (safmax / 2.0).sqrt();
        let (f1, g1) = (f.abs(), g.abs());
        if g == 0.0 {
            (1.0, 0.0, f)
        } else if f == 0.0 {
            (0.0, sign(1.0, g), g1)
        } else if f1 > rtmin && f1 < rtmax && g1 > rtmin && g1 < rtmax {
            let d = (f * f + g * g).sqrt();
            let c = f1 / d;
            let r = sign(d, f);
            (c, g / r, r)
        } else {
            let u = safmax.min(SAFMIN.max(f1).max(g1));
            let (fs, gs) = (f / u, g / u);
            let d = (fs * fs + gs * gs).sqrt();
            let c = fs.abs() / d;
            let r = sign(d, f);
            (c, gs / r, r * u)
        }
    }

    /// dlaev2: eigen decomposition of [[a, b], [b, c]] -> (rt1, rt2, cs1, sn1)
    fn dlaev2(a: f64, b: f64, c: f64) -> (f64, f64, f64, f64) {
        let sm = a + c;
        let df = a - c;
        let adf = df.abs();
        let tb = b + b;
        let ab = tb.abs();
        let (acmx, acmn) = if a.abs() > c.abs() { (a, c) } else { (c, a) };
        let rt = if adf > ab {
            adf * (1.0 + (ab / adf) * (ab / adf)).sqrt()
        } else if adf < ab {
            ab * (1.0 + (adf / ab) * (adf / ab)).sqrt()
        } else if adf == ab {
            ab * 2f64.sqrt()
        } else {
            adf + ab
        };
        let (rt1, rt2, sgn1);
        if sm < 0.0 {
            rt1 = 0.5 * (sm - rt);
            sgn1 = -1;
            rt2 = (acmx / rt1) * acmn - (b / rt1) * b;
        } else if sm > 0.0 {
            rt1 = 0.5 * (sm + rt);
            sgn1 = 1;
            rt2 = (acmx / rt1) * acmn - (b / rt1) * b;
        } else {
            rt1 = 0.5 * rt;
            rt2 = -0.5 * rt;
            sgn1 = 1;
        }
        let (cs, sgn2) = if df >= 0.0 { (df + rt, 1) } else { (df - rt, -1) };
        let acs = cs.abs();
        let (mut cs1, mut sn1);
        if acs > ab {
            let ct = -tb / cs;
            sn1 = 1.0 / (1.0 + ct * ct).sqrt();
            cs1 = ct * sn1;
        } else if ab == 0.0 {
            cs1 = 1.0;
            sn1 = 0.0;
        } else {
            let tn = -cs / tb;
            cs1 = 1.0 / (1.0 + tn * tn).sqrt();
            sn1 = tn * cs1;
        }
        if sgn1 == sgn2 {
            let tn = cs1;
            cs1 = -sn1;
            sn1 = tn;
        }
        (rt1, rt2, cs1, sn1)
    }

    /// dlarfg(n, alpha, x): returns (beta, tau); x is overwritten with v(2:n).
    fn dlarfg(alpha: f64, x: &mut [f64]) -> (f64, f64) {
        if x.is_empty() {
            return (alpha, 0.0);
        }
        let mut alpha = alpha;
        let mut xnorm = dnrm2(x);
        if xnorm == 0.0 {
            return (alpha, 0.0);
        }
        let mut beta = -sign(dlapy2(alpha, xnorm), alpha);
        let safmin = SAFMIN / EPS;
        let mut knt = 0;
        if beta.abs() < safmin {
            let rsafmn = 1.0 / safmin;
            loop {
                knt += 1;
                for v in x.iter_mut() {
                    *v *= rsafmn;
                }
                beta *= rsafmn;
                alpha *= rsafmn;
                if !(beta.abs() < safmin && knt < 20) {
                    break;
                }
            }
            xnorm = dnrm2(x);
            beta = -sign(dlapy2(alpha, xnorm), alpha);
        }
        let tau = (beta - alpha) / beta;
        let s = 1.0 / (alpha - beta);
        for v in x.iter_mut() {
            *v *= s;
        }
        for _ in 0..knt {
            beta *= safmin;
        }
        (beta, tau)
    }

    /// Eigenvectors (column-major 3x3, columns ascending by eigenvalue) of the symmetric `a` (column-major,
    /// lower triangle used).
    pub fn eigh_lower3(a: &mut [f64; 9]) -> [f64; 9] {
        const N: usize = 3;
        let at = |i: usize, j: usize| i + N * j;
        // dsyevd scaling
        let smlnum = SAFMIN / (EPS * 2.0);
        let bignum = 1.0 / smlnum;
        let (rmin, rmax) = (smlnum.sqrt(), bignum.sqrt());
        let mut anrm = 0.0f64;
        for j in 0..N {
            for i in j..N {
                let v = a[at(i, j)].abs();
                if v > anrm || v.is_nan() {
                    anrm = v;
                }
            }
        }
        let sigma = if anrm > 0.0 && anrm < rmin {
            Some(rmin / anrm)
        } else if anrm > rmax {
            Some(rmax / anrm)
        } else {
            None
        };
        if let Some(s) = sigma {
            for v in a.iter_mut() {
                *v *= s;
            }
        }
        // dsytd2 lower
        let mut d = [0.0f64; N];
        let mut e = [0.0f64; N - 1];
        let mut tau = [0.0f64; N - 1];
        for i in 0..N - 1 {
            let m = N - i - 1;
            let alpha = a[at(i + 1, i)];
            let mut x: Vec<f64> = (i + 2..N).map(|k| a[at(k, i)]).collect();
            let (beta, taui) = dlarfg(alpha, &mut x);
            for (k, v) in (i + 2..N).zip(&x) {
                a[at(k, i)] = *v;
            }
            a[at(i + 1, i)] = beta;
            e[i] = beta;
            if taui != 0.0 {
                a[at(i + 1, i)] = 1.0;
                let v: Vec<f64> = (0..m).map(|k| a[at(i + 1 + k, i)]).collect();
                let s = |p: usize, q: usize| at(i + 1 + p, i + 1 + q);
                // dsymv lower: y = taui * A * v
                let mut y = vec![0.0f64; m];
                for j in 0..m {
                    let temp1 = taui * v[j];
                    let mut temp2 = 0.0;
                    y[j] += temp1 * a[s(j, j)];
                    for k in j + 1..m {
                        y[k] += temp1 * a[s(k, j)];
                        temp2 += a[s(k, j)] * v[k];
                    }
                    y[j] += taui * temp2;
                }
                // alpha = -1/2 tau (y . v)
                let mut dot = 0.0;
                for k in 0..m {
                    dot += y[k] * v[k];
                }
                let alpha2 = -0.5 * taui * dot;
                for k in 0..m {
                    y[k] += alpha2 * v[k];
                }
                // dsyr2 lower, alpha = -1
                for j in 0..m {
                    if v[j] != 0.0 || y[j] != 0.0 {
                        let temp1 = -y[j];
                        let temp2 = -v[j];
                        for k in j..m {
                            a[s(k, j)] = (a[s(k, j)] + v[k] * temp1) + y[k] * temp2;
                        }
                    }
                }
                a[at(i + 1, i)] = e[i];
            }
            d[i] = a[at(i, i)];
            tau[i] = taui;
        }
        d[N - 1] = a[at(N - 1, N - 1)];
        // dsteqr('I')
        let mut z = [0.0f64; 9];
        dsteqr(&mut d, &mut e, &mut z);
        // dormtr('L', 'L', 'N'): dorm2r on rows 1.. of z with the reflectors below the subdiagonal
        for i in (0..N - 1).rev() {
            let t = tau[i];
            if t == 0.0 {
                continue;
            }
            // v = [1, a(i+2.., i)] acting on rows i+1..N of z
            let mut v = vec![1.0];
            v.extend((i + 2..N).map(|k| a[at(k, i)]));
            let r0 = i + 1;
            let mut w = [0.0f64; N];
            for (j, wj) in w.iter_mut().enumerate() {
                let mut temp = 0.0;
                for (k, vk) in v.iter().enumerate() {
                    temp += z[at(r0 + k, j)] * vk;
                }
                *wj = temp;
            }
            for (j, wj) in w.iter().enumerate() {
                if *wj != 0.0 {
                    let temp = -t * wj;
                    for (k, vk) in v.iter().enumerate() {
                        z[at(r0 + k, j)] += vk * temp;
                    }
                }
            }
        }
        // eigenvalue rescaling does not touch the vectors
        z
    }

    /// dsteqr with compz = 'I' (z starts as the identity), 0-based port of the 1-based reference code.
    fn dsteqr(d: &mut [f64; 3], e: &mut [f64; 2], z: &mut [f64; 9]) {
        const N: usize = 3;
        let n = N as i64;
        // 1-based accessors
        let zi = |i: i64, j: i64| ((i - 1) + n * (j - 1)) as usize;
        macro_rules! D { ($i:expr) => { d[($i - 1) as usize] }; }
        macro_rules! E { ($i:expr) => { e[($i - 1) as usize] }; }
        let eps = EPS;
        let eps2 = eps * eps;
        let safmin = SAFMIN;
        let safmax = 1.0 / safmin;
        let ssfmax = safmax.sqrt() / 3.0;
        let ssfmin = safmin.sqrt() / eps2;
        for v in z.iter_mut() {
            *v = 0.0;
        }
        for i in 0..N {
            z[i + N * i] = 1.0;
        }
        let mut work = [0.0f64; 2 * N];
        let nmaxit = n * 30;
        let mut jtot = 0i64;
        let mut l1 = 1i64;
        let nm1 = n - 1;
        // dlasr('R', 'V', dir, N, mm, c=work[cbase..], s=work[sbase..], Z(1, col0))
        fn dlasr(z: &mut [f64; 9], forward: bool, mm: i64, c: &[f64], s: &[f64], col0: i64) {
            let n = 3i64;
            let zi = |i: i64, j: i64| ((i - 1) + n * (j - 1)) as usize;
            let js: Vec<i64> = if forward { (1..mm).collect() } else { (1..mm).rev().collect() };
            for j in js {
                let ct = c[(j - 1) as usize];
                let st = s[(j - 1) as usize];
                if ct != 1.0 || st != 0.0 {
                    for i in 1..=n {
                        let a = zi(i, col0 + j);
                        let b = zi(i, col0 + j - 1);
                        let temp = z[a];
                        z[a] = ct * temp - st * z[b];
                        z[b] = st * temp + ct * z[b];
                    }
                }
            }
        }
        let dlanst = |d: &[f64; 3], e: &[f64; 2], l: i64, lend: i64| -> f64 {
            let mut anorm = 0.0f64;
            for i in l..=lend {
                let v = d[(i - 1) as usize].abs();
                if anorm < v || v.is_nan() {
                    anorm = v;
                }
            }
            for i in l..lend {
                let v = e[(i - 1) as usize].abs();
                if anorm < v || v.is_nan() {
                    anorm = v;
                }
            }
            anorm
        };
        let scale = |d: &mut [f64; 3], e: &mut [f64; 2], l: i64, lend: i64, from: f64, to: f64| {
            // dlascl('G') multiplies by to/from (carefully); a plain multiply is enough in range
            let mul = to / from;
            for i in l..=lend {
                d[(i - 1) as usize] *= mul;
            }
            for i in l..lend {
                e[(i - 1) as usize] *= mul;
            }
        };
        'outer: loop {
            // label 10
            if l1 > n {
                break 'outer;
            }
            if l1 > 1 {
                E!(l1 - 1) = 0.0;
            }
            let mut m = n;
            if l1 <= nm1 {
                let mut mm = l1;
                let mut found = false;
                while mm <= nm1 {
                    let tst = E!(mm).abs();
                    if tst == 0.0 {
                        found = true;
                        break;
                    }
                    if tst <= (D!(mm).abs().sqrt() * D!(mm + 1).abs().sqrt()) * eps {
                        E!(mm) = 0.0;
                        found = true;
                        break;
                    }
                    mm += 1;
                }
                if found {
                    m = mm;
                }
            }
            let mut l = l1;
            let lsv = l;
            let mut lend = m;
            let lendsv = lend;
            l1 = m + 1;
            if lend == l {
                continue 'outer;
            }
            let anorm = dlanst(d, e, l, lend);
            let mut iscale = 0;
            if anorm == 0.0 {
                continue 'outer;
            }
            if anorm > ssfmax {
                iscale = 1;
                scale(d, e, l, lend, anorm, ssfmax);
            } else if anorm < ssfmin {
                iscale = 2;
                scale(d, e, l, lend, anorm, ssfmin);
            }
            if D!(lend).abs() < D!(l).abs() {
                lend = lsv;
                l = lendsv;
            }
            if lend > l {
                // QL iteration
                'ql: loop {
                    // label 40
                    let mut m = lend;
                    if l != lend {
                        let mut mm = l;
                        while mm <= lend - 1 {
                            let tst = E!(mm).abs().powi(2);
                            if tst <= (eps2 * D!(mm).abs()) * D!(mm + 1).abs() + safmin {
                                break;
                            }
                            mm += 1;
                        }
                        m = mm.min(lend);
                    }
                    if m < lend {
                        E!(m) = 0.0;
                    }
                    let mut p = D!(l);
                    if m == l {
                        // label 80
                        D!(l) = p;
                        l += 1;
                        if l <= lend {
                            continue 'ql;
                        }
                        break 'ql;
                    }
                    if m == l + 1 {
                        let (rt1, rt2, c, s) = dlaev2(D!(l), E!(l), D!(l + 1));
                        work[(l - 1) as usize] = c;
                        work[(n - 1 + l - 1) as usize] = s;
                        let (cw, sw) = (vec![c], vec![s]);
                        dlasr(z, false, 2, &cw, &sw, l);
                        D!(l) = rt1;
                        D!(l + 1) = rt2;
                        E!(l) = 0.0;
                        l += 2;
                        if l <= lend {
                            continue 'ql;
                        }
                        break 'ql;
                    }
                    if jtot == nmaxit {
                        break 'ql;
                    }
                    jtot += 1;
                    let mut g = (D!(l + 1) - p) / (2.0 * E!(l));
                    let mut r = dlapy2(g, 1.0);
                    g = D!(m) - p + (E!(l) / (g + sign(r, g)));
                    let mut s = 1.0;
                    let mut c = 1.0;
                    p = 0.0;
                    let mm1 = m - 1;
                    let mut i = mm1;
                    while i >= l {
                        let f = s * E!(i);
                        let b = c * E!(i);
                        let (cc, ss, rr) = dlartg(g, f);
                        c = cc;
                        s = ss;
                        r = rr;
                        if i != m - 1 {
                            E!(i + 1) = r;
                        }
                        g = D!(i + 1) - p;
                        r = (D!(i) - g) * s + 2.0 * c * b;
                        p = s * r;
                        D!(i + 1) = g + p;
                        g = c * r - b;
                        work[(i - 1) as usize] = c;
                        work[(n - 1 + i - 1) as usize] = -s;
                        i -= 1;
                    }
                    let mm = m - l + 1;
                    let cw: Vec<f64> = (0..mm).map(|k| work[(l - 1 + k) as usize]).collect();
                    let sw: Vec<f64> = (0..mm).map(|k| work[(n - 1 + l - 1 + k) as usize]).collect();
                    dlasr(z, false, mm, &cw, &sw, l);
                    D!(l) -= p;
                    E!(l) = g;
                }
            } else {
                // QR iteration
                'qr: loop {
                    // label 90
                    let mut m = lend;
                    if l != lend {
                        let mut mm = l;
                        while mm >= lend + 1 {
                            let tst = E!(mm - 1).abs().powi(2);
                            if tst <= (eps2 * D!(mm).abs()) * D!(mm - 1).abs() + safmin {
                                break;
                            }
                            mm -= 1;
                        }
                        m = mm.max(lend);
                    }
                    if m > lend {
                        E!(m - 1) = 0.0;
                    }
                    let mut p = D!(l);
                    if m == l {
                        D!(l) = p;
                        l -= 1;
                        if l >= lend {
                            continue 'qr;
                        }
                        break 'qr;
                    }
                    if m == l - 1 {
                        let (rt1, rt2, c, s) = dlaev2(D!(l - 1), E!(l - 1), D!(l));
                        work[(m - 1) as usize] = c;
                        work[(n - 1 + m - 1) as usize] = s;
                        let (cw, sw) = (vec![c], vec![s]);
                        dlasr(z, true, 2, &cw, &sw, l - 1);
                        D!(l - 1) = rt1;
                        D!(l) = rt2;
                        E!(l - 1) = 0.0;
                        l -= 2;
                        if l >= lend {
                            continue 'qr;
                        }
                        break 'qr;
                    }
                    if jtot == nmaxit {
                        break 'qr;
                    }
                    jtot += 1;
                    let mut g = (D!(l - 1) - p) / (2.0 * E!(l - 1));
                    let mut r = dlapy2(g, 1.0);
                    g = D!(m) - p + (E!(l - 1) / (g + sign(r, g)));
                    let mut s = 1.0;
                    let mut c = 1.0;
                    p = 0.0;
                    let lm1 = l - 1;
                    let mut i = m;
                    while i <= lm1 {
                        let f = s * E!(i);
                        let b = c * E!(i);
                        let (cc, ss, rr) = dlartg(g, f);
                        c = cc;
                        s = ss;
                        r = rr;
                        if i != m {
                            E!(i - 1) = r;
                        }
                        g = D!(i) - p;
                        r = (D!(i + 1) - g) * s + 2.0 * c * b;
                        p = s * r;
                        D!(i) = g + p;
                        g = c * r - b;
                        work[(i - 1) as usize] = c;
                        work[(n - 1 + i - 1) as usize] = s;
                        i += 1;
                    }
                    let mm = l - m + 1;
                    let cw: Vec<f64> = (0..mm).map(|k| work[(m - 1 + k) as usize]).collect();
                    let sw: Vec<f64> = (0..mm).map(|k| work[(n - 1 + m - 1 + k) as usize]).collect();
                    dlasr(z, true, mm, &cw, &sw, m);
                    D!(l) -= p;
                    E!(lm1) = g;
                }
            }
            // label 140
            if iscale == 1 {
                scale(d, e, lsv, lendsv, ssfmax, anorm);
            } else if iscale == 2 {
                scale(d, e, lsv, lendsv, ssfmin, anorm);
            }
            if jtot >= nmaxit {
                return;
            }
        }
        // label 160: selection sort, ascending
        for ii in 2..=n {
            let i = ii - 1;
            let mut k = i;
            let mut p = D!(i);
            for j in ii..=n {
                if D!(j) < p {
                    k = j;
                    p = D!(j);
                }
            }
            if k != i {
                D!(k) = D!(i);
                D!(i) = p;
                for r in 1..=n {
                    z.swap(zi(r, i), zi(r, k));
                }
            }
        }
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn diagonal() {
            let mut a = [3.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 2.0];
            let z = super::eigh_lower3(&mut a);
            // ascending eigenvalues 1, 2, 3 -> columns e1, e2, e0
            assert_eq!(z[1].abs(), 1.0);
            assert_eq!(z[3 + 2].abs(), 1.0);
            assert_eq!(z[6].abs(), 1.0);
        }
    }
}

/// numpy-equivalent eigh for tests: (eigenvector matrix rows = numpy columns) for a symmetric row-major 3x3.
pub fn eigh3_vectors(c: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut a = [0.0; 9];
    for i in 0..3 {
        for j in 0..3 {
            a[i + 3 * j] = c[i][j];
        }
    }
    let z = lapack::eigh_lower3(&mut a);
    // numpy v[i][j] = z(i, j)
    let mut v = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            v[i][j] = z[i + 3 * j];
        }
    }
    v
}

#[test]
fn repeated_lods_share_gpu_blocks_but_keep_independent_draw_records() {
    use crate::geometry::encode::encode_geometry;

    let mut g = ir::Geometry {
        vertices: ir::VertexData {
            positions: NdArray::from_f32(vec![3, 3], &[0., 0., 0., 1., 0., 0., 0., 1., 1.]),
            ..Default::default()
        },
        indices: NdArray::from_u32(vec![1, 3], &[0, 1, 2]),
        ..Default::default()
    };
    g.encoded = Some(Box::new(encode_geometry(&g.vertices, &g.indices, &Default::default()).unwrap()));
    let level = |distance| ir::Lod {
        models: vec![ir::Model { geometries: vec![g.clone()], ..Default::default() }],
        distance,
        ..Default::default()
    };
    let mut lower = level(60.);
    let geo = &mut lower.models[0].geometries[0];
    geo.vertices.positions = NdArray::from_f32(vec![3, 3], &[0., 0., 0., 2., 0., 0., 0., 1., 1.]);
    geo.encoded = Some(Box::new(encode_geometry(&geo.vertices, &geo.indices, &Default::default()).unwrap()));
    for (lods, wheel, expected) in [
        (vec![Some(level(15.))], false, vec![0, 0, 0, 0]),
        (vec![Some(level(15.)), Some(level(30.))], false, vec![0, 0, 0, 0]),
        (vec![Some(level(15.)), None, Some(lower)], false, vec![0, 0, 2, 2]),
        (vec![Some(level(15.))], true, vec![0, 0]),
    ] {
        let draw = ir::Drawable { lods, shaders: vec![Default::default()], ..Default::default() };
        let mut report = ir::ConversionReport::default();
        let mut synth = Gta6Synthesizer::new(&mut report, false);
        let pm = wheel.then(|| synth.add(blob(vec![0; 32], "PageMap", 16, Part::Cpu, vec![])));
        let root = synth.drawable(&draw, "test", false, pm).unwrap();
        let node = synth.graph.node(root);
        let slots = ["lod_high", "lod_med", "lod_low", "lod_vlow"];
        for (i, &source) in expected.iter().enumerate() {
            assert!(node.get(slots[i]).as_ref().is_some());
            let distance = draw.lods.get(i).and_then(Option::as_ref).map_or(9998., |l| l.distance);
            assert_eq!(node.get("lod_dist").list()[i].f64(), distance);
            assert_eq!(node.get("render_mask").list()[i].int(), node.get("render_mask").list()[source].int());
        }
        for kind in ["VertexBufferObject", "BufferObject"] {
            let blocks: Vec<_> = synth.graph.arena.iter().filter(|n| n.kind == kind)
                .map(|n| n.get("data").as_ref().unwrap().target).collect();
            assert_eq!(blocks.len(), expected.len());
            for (i, &source) in expected.iter().enumerate() {
                assert_eq!(blocks[i], blocks[source]);
                if source > 0 {
                    assert_ne!(blocks[i], blocks[0]);
                }
            }
        }
    }
}

#[test]
fn lamp_surfaces_are_found_through_the_offsets_of_the_list() {
    let rows = [(7u32, 0.004f32), (9, 0.012), (30, 0.0065)];
    let b = lamp_area_block(&rows, 0x1234_5678);
    let word = |at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
    let follow = |at: usize| at + word(at) as usize;
    let item = follow(0x20);
    assert_eq!((word(0x18), word(0x1c), item), (1, 1, 0x28));
    assert_eq!((word(item + 0x20), word(item + 0x3c), item + 0x30), (2, 0x1234_5678, LAMP_AREA_OWNER));
    let columns = follow(item + 0x28);
    let column = |k: usize| {
        let at = columns + 0x20 * k;
        assert_eq!((word(at + 0x10), word(at + 0x14)), (3, 3));
        let data = follow(at + 0x18);
        (word(at), [0, 1, 2].map(|i| word(data + 4 * i)))
    };
    assert_eq!(column(0), (0xdb82b1cc, rows.map(|r| r.0)));
    assert_eq!(column(1), (0xfae1878f, rows.map(|r| r.1.to_bits())));
    assert_eq!(b.len(), 0xb8 + 8 * rows.len());
}
