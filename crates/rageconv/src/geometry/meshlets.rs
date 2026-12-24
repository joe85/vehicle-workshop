//! Port of rageconv/geometry/meshlets.py: GTA VI meshlet index block (decoder, validator, builder).
//!
//! The conversion builds meshlets with the pure-Python greedy builder (`greedy_meshlets`); the
//! meshoptimizer binding (geometry/meshopt.py, builder="meshopt") is never selected on the convert path
//! and is not ported.
use super::bounds::meshlet_words;
use crate::pyobj::ToValue;
use crate::value::{Dict, NdArray, Obj, Value};

pub const MAX_VERTS: usize = 128;
/// Largest triangle count and vertex list length of one geometry. Each meshlet stores where it starts in both as a
/// 16-bit number. Past this the start wraps to zero and the game draws the wrong triangles: shredded panels.
/// The largest of 4,004 stock geometries has 53,062 triangles and a list of 58,578.
pub const MAX_START: usize = u16::MAX as usize;
pub const MAX_TRIS: usize = 128;
pub const U16_PAD: u16 = 0x0000;

#[derive(Clone, Debug)]
pub struct MeshletBlock {
    pub head: u32,
    pub tri_count: u32,
    pub list_len: u32,
    /// (m, 4) A B C D
    pub records: Vec<[u32; 4]>,
    pub tri_words: Vec<u32>,
    pub vertex_list: Vec<u16>,
    pub per_meshlet: Option<Vec<u16>>,
    pub pad_words: Option<usize>,
}

impl MeshletBlock {
    pub fn count(&self) -> usize {
        (self.head & 0xFFFF) as usize
    }
    pub fn flag30(&self) -> bool {
        (self.head >> 30) & 1 == 1
    }
    pub fn counts(&self) -> (Vec<i64>, Vec<i64>) {
        let nv = self
            .records
            .iter()
            .map(|r| (r[0] & 0x7F) as i64 + 1)
            .collect();
        let nt = self
            .records
            .iter()
            .map(|r| ((r[0] >> 7) & 0x7F) as i64 + 1)
            .collect();
        (nv, nt)
    }
    /// Absolute (vertex-list, triangle) starts and whether the stored offsets agree.
    pub fn starts(&self) -> (Vec<i64>, Vec<i64>, bool) {
        let (nv, nt) = self.counts();
        let mut ev = Vec::with_capacity(nv.len());
        let mut et = Vec::with_capacity(nt.len());
        let (mut sv, mut st) = (0i64, 0i64);
        let mut ok = true;
        for (i, r) in self.records.iter().enumerate() {
            ev.push(sv);
            et.push(st);
            let b = r[1] as i64;
            if (sv & 0xFFFF) != (b & 0xFFFF) || (st & 0xFFFF) != (b >> 16) {
                ok = false;
            }
            sv += nv[i];
            st += nt[i];
        }
        (ev, et, ok)
    }
}

impl ToValue for MeshletBlock {
    fn to_value(&self) -> Value {
        let mut d = Dict::new();
        d.set("head", Value::Int(self.head as i128));
        d.set("tri_count", Value::Int(self.tri_count as i128));
        d.set("list_len", Value::Int(self.list_len as i128));
        let flat: Vec<u32> = self.records.iter().flatten().copied().collect();
        d.set(
            "records",
            Value::Nd(NdArray::from_u32(vec![self.records.len(), 4], &flat)),
        );
        d.set(
            "tri_words",
            Value::Nd(NdArray::from_u32(
                vec![self.tri_words.len()],
                &self.tri_words,
            )),
        );
        d.set(
            "vertex_list",
            Value::Nd(NdArray::from_u16(
                vec![self.vertex_list.len()],
                &self.vertex_list,
            )),
        );
        d.set(
            "per_meshlet",
            match &self.per_meshlet {
                Some(p) => Value::Nd(NdArray::from_u16(vec![p.len()], p)),
                None => Value::None,
            },
        );
        d.set(
            "pad_words",
            self.pad_words
                .map(|x| Value::Int(x as i128))
                .unwrap_or(Value::None),
        );
        Value::Obj(Box::new(Obj {
            class: "MeshletBlock".into(),
            fields: d,
        }))
    }
}

fn w32(data: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(data[4 * i..4 * i + 4].try_into().unwrap())
}

pub fn parse(data: &[u8]) -> Result<MeshletBlock, String> {
    if data.len() < 12 || data.len() % 4 != 0 {
        return Err("meshlet block too short / unaligned".into());
    }
    let nw = data.len() / 4;
    let (head, t, l) = (w32(data, 0), w32(data, 1) as usize, w32(data, 2) as usize);
    if head >> 31 == 0 {
        return Err("head bit 31 clear".into());
    }
    let m = (head & 0xFFFF) as usize;
    let flag = (head >> 30) & 1 == 1;
    let n16 = l + if flag { m } else { 0 };
    let need = 3 + 4 * m + t + (n16 + 1) / 2;
    if need > nw {
        return Err(format!(
            "block of {nw} words shorter than its counts need ({need})"
        ));
    }
    let mut o = 3;
    let records = (0..m)
        .map(|i| {
            [
                w32(data, o + 4 * i),
                w32(data, o + 4 * i + 1),
                w32(data, o + 4 * i + 2),
                w32(data, o + 4 * i + 3),
            ]
        })
        .collect();
    o += 4 * m;
    let tri_words = (0..t).map(|i| w32(data, o + i)).collect();
    o += t;
    let u16s: Vec<u16> = data[4 * o..4 * (o + (n16 + 1) / 2)]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let vertex_list = u16s[..l].to_vec();
    let per_meshlet = if flag {
        Some(u16s[l..l + m].to_vec())
    } else {
        None
    };
    o += (n16 + 1) / 2;
    Ok(MeshletBlock {
        head,
        tri_count: t as u32,
        list_len: l as u32,
        records,
        tri_words,
        vertex_list,
        per_meshlet,
        pad_words: Some(nw - o),
    })
}

/// Structural checks; returns a list of problems (empty = valid).
pub fn validate(b: &MeshletBlock, vertex_count: Option<usize>) -> Vec<String> {
    let mut errs = vec![];
    let m = b.count();
    let (nv, nt) = b.counts();
    let snv: i64 = nv.iter().sum();
    let snt: i64 = nt.iter().sum();
    if m > 0 && snv != b.list_len as i64 {
        errs.push(format!(
            "sum of meshlet vertex counts {snv} != list length {}",
            b.list_len
        ));
    }
    if m > 0 && snt != b.tri_count as i64 {
        errs.push(format!(
            "sum of meshlet triangle counts {snt} != triangle count {}",
            b.tri_count
        ));
    }
    if m == 0 && b.tri_count != 0 {
        errs.push("triangles without meshlets".into());
    }
    if !errs.is_empty() {
        return errs;
    }
    let (_, _, ok) = b.starts();
    if !ok {
        errs.push("meshlet B offsets are not the running sums (mod 65536)".into());
    }
    let mut mid = Vec::with_capacity(b.tri_words.len());
    for (i, &c) in nt.iter().enumerate() {
        mid.extend(std::iter::repeat(i).take(c as usize));
    }
    let (mut bad_local, mut bad_hi, mut degen) = (false, false, false);
    for (k, &tw) in b.tri_words.iter().enumerate() {
        let loc = [
            (tw & 0x7F) as i64,
            ((tw >> 7) & 0x7F) as i64,
            ((tw >> 14) & 0x7F) as i64,
        ];
        let i = mid[k];
        if loc.iter().any(|&x| x >= nv[i]) {
            bad_local = true;
        }
        if (tw >> 21) as usize != (i & 0x7FF) {
            bad_hi = true;
        }
        if loc[0] == loc[1] || loc[1] == loc[2] || loc[0] == loc[2] {
            degen = true;
        }
    }
    if bad_local {
        errs.push("local index >= meshlet vertex count".into());
    }
    if bad_hi {
        errs.push("triangle high bits != meshlet index & 0x7ff".into());
    }
    if degen {
        errs.push("degenerate triangle (repeated local index)".into());
    }
    if let Some(vc) = vertex_count {
        if let Some(&mx) = b.vertex_list.iter().max() {
            if mx as usize >= vc {
                errs.push(format!("vertex list entry {mx} >= vertex count {vc}"));
            }
        }
    }
    if let Some(pw) = b.pad_words {
        let l = b.list_len as usize + if b.flag30() { m } else { 0 };
        if 3 + 4 * m + b.tri_count as usize + (l + 1) / 2 + pw
            != block_words(m, b.tri_count as usize, b.list_len as usize, b.flag30())
        {
            errs.push("block size differs from the size its counts give".into());
        }
    }
    errs
}

/// (t,3) global vertex indices, in stored order.
pub fn triangles(b: &MeshletBlock) -> Result<Vec<[u32; 3]>, String> {
    let (nv, nt) = b.counts();
    let (sv, _, _) = b.starts();
    let mut out = Vec::with_capacity(b.tri_words.len());
    let mut k = 0;
    for i in 0..b.count() {
        for _ in 0..nt[i] {
            let tw = b.tri_words[k];
            k += 1;
            let loc = [
                (tw & 0x7F) as i64,
                ((tw >> 7) & 0x7F) as i64,
                ((tw >> 14) & 0x7F) as i64,
            ];
            if loc.iter().any(|&x| x >= nv[i]) {
                return Err("local index >= meshlet vertex count".into());
            }
            out.push(loc.map(|x| b.vertex_list[(sv[i] + x) as usize] as u32));
        }
    }
    Ok(out)
}

pub fn serialize(b: &MeshletBlock) -> Vec<u8> {
    let mut out = Vec::new();
    for w in [b.head, b.tri_count, b.list_len] {
        out.extend_from_slice(&w.to_le_bytes());
    }
    for r in &b.records {
        for w in r {
            out.extend_from_slice(&w.to_le_bytes());
        }
    }
    for w in &b.tri_words {
        out.extend_from_slice(&w.to_le_bytes());
    }
    let mut u16s = b.vertex_list.clone();
    if (b.head >> 30) & 1 == 1 {
        u16s.extend_from_slice(b.per_meshlet.as_deref().unwrap_or(&[]));
    }
    if u16s.len() % 2 == 1 {
        u16s.push(U16_PAD);
    }
    for h in u16s {
        out.extend_from_slice(&h.to_le_bytes());
    }
    let total = 4 * block_words(
        b.count(),
        b.tri_count as usize,
        b.list_len as usize,
        b.flag30(),
    );
    if total > out.len() {
        out.resize(total, 0);
    }
    out
}

/// Stored size in words (see meshlets.py).
pub fn block_words(m: usize, t: usize, l: usize, flag30: bool) -> usize {
    let n = 3 + 4 * m + t + (l + 1) / 2 + if flag30 { (m + 1) / 2 } else { 0 };
    (n + 3) & !3
}

// ------------------------------------------------------------------------------------------ building
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Meshlet {
    pub vertices: Vec<usize>,
    /// local index triples
    pub triangles: Vec<[usize; 3]>,
}

/// Cut triangles, in their order, into meshlets (vertex list order = first use).
pub fn greedy_meshlets(tris: &[[usize; 3]], max_verts: usize, max_tris: usize) -> Vec<Meshlet> {
    let mut out = vec![];
    let mut cur = Meshlet::default();
    // lut: vertex -> local index in the current meshlet, valid while stamp[v] == generation
    let size = tris.iter().flatten().max().map_or(0, |&m| m + 1);
    let mut stamp = vec![0usize; size];
    let mut local = vec![0usize; size];
    let mut gen = 1usize;
    for t in tris {
        let mut new = 0;
        for (j, &v) in t.iter().enumerate() {
            if stamp[v] != gen && !t[..j].contains(&v) {
                new += 1;
            }
        }
        if cur.triangles.len() == max_tris || cur.vertices.len() + new > max_verts {
            out.push(std::mem::take(&mut cur));
            gen += 1;
        }
        let mut loc = [0usize; 3];
        for (j, &v) in t.iter().enumerate() {
            if stamp[v] != gen {
                stamp[v] = gen;
                local[v] = cur.vertices.len();
                cur.vertices.push(v);
            }
            loc[j] = local[v];
        }
        cur.triangles.push(loc);
    }
    if !cur.triangles.is_empty() {
        out.push(cur);
    }
    out
}

/// Build a block. head_bits = bits 16-29 of w0; per_meshlet sets head bit 30.
pub fn build(
    meshlets: &[Meshlet],
    positions: &[[f32; 3]],
    per_meshlet: Option<&[u16]>,
    head_bits: u32,
) -> Result<MeshletBlock, String> {
    let m = meshlets.len();
    if m > 0xFFFF {
        return Err("more than 65535 meshlets".into());
    }
    let mut rec = Vec::with_capacity(m);
    let mut tw = vec![];
    let mut vl: Vec<usize> = vec![];
    let (mut so_v, mut so_t) = (0usize, 0usize);
    for (i, k) in meshlets.iter().enumerate() {
        let (nv, nt) = (k.vertices.len(), k.triangles.len());
        if !(1..=MAX_VERTS).contains(&nv) || !(1..=MAX_TRIS).contains(&nt) {
            return Err(format!(
                "meshlet {i}: {nv} vertices / {nt} triangles outside 1..128"
            ));
        }
        let gt: Vec<[usize; 3]> = k
            .triangles
            .iter()
            .map(|t| t.map(|x| k.vertices[x]))
            .collect();
        let (a_hi, c, d) = meshlet_words(positions, &gt, &k.vertices)?;
        rec.push([
            (nv as u32 - 1) | (nt as u32 - 1) << 7 | a_hi,
            (so_v as u32 & 0xFFFF) | (so_t as u32 & 0xFFFF) << 16,
            c,
            d,
        ]);
        let tag = ((i & 0x7FF) as u32) << 21;
        for t in &k.triangles {
            tw.push(t[0] as u32 | (t[1] as u32) << 7 | (t[2] as u32) << 14 | tag);
        }
        vl.extend_from_slice(&k.vertices);
        so_v += nv;
        so_t += nt;
    }
    if vl.iter().any(|&v| v > 0xFFFF) {
        return Err("vertex index > 65535 does not fit the u16 vertex list".into());
    }
    let mut head = 0x8000_0000u32 | (head_bits & 0x3FFF) << 16 | m as u32;
    if per_meshlet.is_some() {
        head |= 1 << 30;
    }
    Ok(MeshletBlock {
        head,
        tri_count: so_t as u32,
        list_len: so_v as u32,
        records: rec,
        tri_words: tw,
        vertex_list: vl.iter().map(|&v| v as u16).collect(),
        per_meshlet: per_meshlet.map(|p| p.to_vec()),
        pad_words: None,
    })
}
