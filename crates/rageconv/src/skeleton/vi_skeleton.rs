//! Port of rageconv/skeleton/vi_skeleton.py: GTA VI skeleton (crSkeletonData, 0x80) semantic model, independent
//! reader and derived-data builders (tag map, name trie, locals, signatures).
use crate::hashes::{bone_tag, joaat};
use crate::ir;
use crate::pyobj::{field, obj, FromValue, NotByte, ToValue};
use crate::skeleton::la::{self, M4};
use crate::value::{Dict, NdArray, Obj, Value};

pub const CPU_BASE: u64 = 0x5000_0000;
pub const FLAG_HAS_CHILDREN: i64 = 0x1000;
pub const FLAG_LIMIT_ROTATION: i64 = 0x8;
pub const FLAGS_VI_CONSTANT: i64 = 0x3C000;
pub const FLAG_VI_DRIVEN: i64 = 0x40000;

// ------------------------------------------------------------------------------------------- value helpers
pub fn nd_f32(shape: Vec<usize>, v: &[f32]) -> Value {
    Value::Nd(NdArray::from_f32(shape, v))
}
pub fn nd_f64(shape: Vec<usize>, v: &[f64]) -> Value {
    Value::Nd(NdArray::from_f64(shape, v))
}
pub fn m4_value(m: &M4) -> Value {
    let flat: Vec<f64> = m.iter().flatten().copied().collect();
    nd_f64(vec![4, 4], &flat)
}
/// Any numeric array/sequence value as f64s.
pub fn f64s(v: &Value) -> Result<Vec<f64>, String> {
    match v {
        Value::Nd(a) | Value::Np(a) => Ok(a.as_f64_vec()),
        Value::List(s) | Value::Tuple(s) => s
            .iter()
            .map(|x| x.as_f64().ok_or_else(|| format!("expected number, got {}", x.kind())))
            .collect(),
        _ => Err(format!("expected array, got {}", v.kind())),
    }
}
pub fn arr<const K: usize>(v: &Value) -> Result<[f64; K], String> {
    let f = f64s(v)?;
    if f.len() < K {
        return Err(format!("expected {K} values, got {}", f.len()));
    }
    let mut o = [0.0; K];
    o.copy_from_slice(&f[..K]);
    Ok(o)
}
pub fn arr_f32<const K: usize>(v: &Value) -> Result<[f32; K], String> {
    let a = arr::<K>(v)?;
    Ok(a.map(|x| x as f32))
}
pub fn m4_of(v: &Value) -> Result<M4, String> {
    let f = f64s(v)?;
    if f.len() != 16 {
        return Err(format!("expected 4x4 matrix, got {} values", f.len()));
    }
    let mut m = [[0.0; 4]; 4];
    for i in 0..4 {
        for j in 0..4 {
            m[i][j] = f[4 * i + j];
        }
    }
    Ok(m)
}
pub fn m4_of_nd(a: &NdArray) -> M4 {
    let mut m = [[0.0; 4]; 4];
    for i in 0..4 {
        for j in 0..4 {
            m[i][j] = a.get_f64(4 * i + j);
        }
    }
    m
}
fn int_of(v: &Value) -> i64 {
    v.as_int().unwrap_or(0) as i64
}

// ------------------------------------------------------------------------------------------- types
/// Anything with local TRS and a parent index (ViBone, ir::Bone).
pub trait Trs {
    fn parent(&self) -> i64;
    fn rot(&self) -> [f64; 4];
    fn trans(&self) -> [f64; 3];
    fn scl(&self) -> [f64; 3];
}

impl Trs for ir::Bone {
    fn parent(&self) -> i64 {
        self.parent
    }
    fn rot(&self) -> [f64; 4] {
        [0, 1, 2, 3].map(|i| self.rotation.get_f64(i))
    }
    fn trans(&self) -> [f64; 3] {
        [0, 1, 2].map(|i| self.translation.get_f64(i))
    }
    fn scl(&self) -> [f64; 3] {
        [0, 1, 2].map(|i| self.scale.get_f64(i))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViBone {
    pub name: String,
    pub name_hash: i64,
    pub tag: i64,
    pub parent: i64,
    pub rotation: [f32; 4],
    pub translation: [f32; 3],
    pub scale: [f32; 3],
    pub flags: i64,
    pub attach_hash: i64,
    pub next_sibling: i64,
    pub subtree_end: i64,
    pub mirror: i64,
    pub inverse_bind: Option<M4>,
    pub local_raw: Option<Vec<u8>>,
    pub inverse_raw: Option<Vec<u8>>,
}
impl NotByte for ViBone {}

impl ViBone {
    pub fn new(name: &str, name_hash: i64, tag: i64, parent: i64, rotation: [f32; 4], translation: [f32; 3],
               scale: [f32; 3], flags: i64) -> ViBone {
        ViBone {
            name: name.into(),
            name_hash,
            tag,
            parent,
            rotation,
            translation,
            scale,
            flags,
            attach_hash: 0,
            next_sibling: -1,
            subtree_end: 0,
            mirror: 0,
            inverse_bind: None,
            local_raw: None,
            inverse_raw: None,
        }
    }
}

impl Trs for ViBone {
    fn parent(&self) -> i64 {
        self.parent
    }
    fn rot(&self) -> [f64; 4] {
        self.rotation.map(|x| x as f64)
    }
    fn trans(&self) -> [f64; 3] {
        self.translation.map(|x| x as f64)
    }
    fn scl(&self) -> [f64; 3] {
        self.scale.map(|x| x as f64)
    }
}

impl ToValue for ViBone {
    fn to_value(&self) -> Value {
        let mut d = Dict::new();
        d.set("name", self.name.clone());
        d.set("name_hash", self.name_hash);
        d.set("tag", self.tag);
        d.set("parent", self.parent);
        d.set("rotation", nd_f32(vec![4], &self.rotation));
        d.set("translation", nd_f32(vec![3], &self.translation));
        d.set("scale", nd_f32(vec![3], &self.scale));
        d.set("flags", self.flags);
        d.set("attach_hash", self.attach_hash);
        d.set("next_sibling", self.next_sibling);
        d.set("subtree_end", self.subtree_end);
        d.set("mirror", self.mirror);
        d.set("inverse_bind", self.inverse_bind.as_ref().map(m4_value).unwrap_or(Value::None));
        d.set("local_raw", self.local_raw.clone().map(Value::Bytes).unwrap_or(Value::None));
        d.set("inverse_raw", self.inverse_raw.clone().map(Value::Bytes).unwrap_or(Value::None));
        Value::Obj(Box::new(Obj { class: "ViBone".into(), fields: d }))
    }
}

impl FromValue for ViBone {
    fn from_value(v: &Value) -> Result<Self, String> {
        let o = obj(v, "ViBone")?;
        let g = |k: &str| o.fields.get(k).cloned().unwrap_or(Value::None);
        let ib = g("inverse_bind");
        Ok(ViBone {
            name: field(o, "ViBone", "name")?,
            name_hash: int_of(&g("name_hash")),
            tag: int_of(&g("tag")),
            parent: int_of(&g("parent")),
            rotation: arr_f32::<4>(&g("rotation"))?,
            translation: arr_f32::<3>(&g("translation"))?,
            scale: arr_f32::<3>(&g("scale"))?,
            flags: int_of(&g("flags")),
            attach_hash: int_of(&g("attach_hash")),
            next_sibling: int_of(&g("next_sibling")),
            subtree_end: int_of(&g("subtree_end")),
            mirror: int_of(&g("mirror")),
            inverse_bind: if ib.is_none() { None } else { Some(m4_of(&ib)?) },
            local_raw: g("local_raw").as_bytes().map(|b| b.to_vec()),
            inverse_raw: g("inverse_raw").as_bytes().map(|b| b.to_vec()),
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViSkeleton {
    pub bones: Vec<ViBone>,
    pub tag_capacity: i64,
    pub signatures: (i64, Option<i64>, i64),
    pub tag_map: Vec<(u32, u32)>,
    pub name_trie: Vec<u8>,
    pub header_raw: Vec<u8>,
    pub unk_50_present: bool,
}
impl NotByte for ViSkeleton {}

impl ViSkeleton {
    pub fn names(&self) -> Vec<String> {
        self.bones.iter().map(|b| b.name.clone()).collect()
    }
}

impl ToValue for ViSkeleton {
    fn to_value(&self) -> Value {
        let mut d = Dict::new();
        d.set("bones", self.bones.to_value());
        d.set("tag_capacity", self.tag_capacity);
        d.set(
            "signatures",
            Value::Tuple(vec![
                self.signatures.0.into(),
                self.signatures.1.into(),
                self.signatures.2.into(),
            ]),
        );
        d.set(
            "tag_map",
            Value::List(
                self.tag_map
                    .iter()
                    .map(|&(k, v)| Value::Tuple(vec![k.into(), v.into()]))
                    .collect(),
            ),
        );
        d.set("name_trie", Value::Bytes(self.name_trie.clone()));
        d.set("header_raw", Value::Bytes(self.header_raw.clone()));
        d.set("unk_50_present", self.unk_50_present);
        Value::Obj(Box::new(Obj { class: "ViSkeleton".into(), fields: d }))
    }
}

impl FromValue for ViSkeleton {
    fn from_value(v: &Value) -> Result<Self, String> {
        let o = obj(v, "ViSkeleton")?;
        let g = |k: &str| o.fields.get(k).cloned().unwrap_or(Value::None);
        let sig = g("signatures");
        let s = sig.as_seq().ok_or("signatures")?;
        let tm = g("tag_map");
        Ok(ViSkeleton {
            bones: field(o, "ViSkeleton", "bones")?,
            tag_capacity: int_of(&g("tag_capacity")),
            signatures: (int_of(&s[0]), s[1].as_int().map(|x| x as i64), int_of(&s[2])),
            tag_map: tm
                .as_seq()
                .unwrap_or(&[])
                .iter()
                .map(|t| (int_of(t.idx(0)) as u32, int_of(t.idx(1)) as u32))
                .collect(),
            name_trie: g("name_trie").as_bytes().unwrap_or(&[]).to_vec(),
            header_raw: g("header_raw").as_bytes().unwrap_or(&[]).to_vec(),
            unk_50_present: g("unk_50_present").as_bool().unwrap_or(false),
        })
    }
}

// --------------------------------------------------------------------------------------------- math
pub fn quat_to_matrix(q: [f64; 4]) -> la::M3 {
    let [x, y, z, w] = q;
    [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w)],
        [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w)],
        [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y)],
    ]
}

/// `local_affine(b)`: rotation * scale (per column), translation, float64.
pub fn local_affine_parts(rot: [f64; 4], trans: [f64; 3], scale: [f64; 3]) -> M4 {
    let r = quat_to_matrix(rot);
    let mut m = la::EYE4;
    for i in 0..3 {
        for j in 0..3 {
            m[i][j] = r[i][j] * scale[j];
        }
        m[i][3] = trans[i];
    }
    m
}

pub fn local_affine<T: Trs>(b: &T) -> M4 {
    local_affine_parts(b.rot(), b.trans(), b.scl())
}

pub fn bind_worlds<T: Trs>(bones: &[T]) -> Result<Vec<M4>, String> {
    let mut out: Vec<M4> = Vec::with_capacity(bones.len());
    for (i, b) in bones.iter().enumerate() {
        let l = local_affine(b);
        if b.parent() < 0 {
            out.push(l);
        } else {
            if b.parent() >= i as i64 {
                return Err(format!("bone {i} parent {} does not come before it", b.parent()));
            }
            let w = la::matmul4(&out[b.parent() as usize], &l);
            out.push(w);
        }
    }
    Ok(out)
}

fn f32le(x: f32) -> [u8; 4] {
    x.to_le_bytes()
}

/// 64 bytes: column-major Mat34V with the VI w-lane conventions.
pub fn encode_local(b: &ViBone) -> Vec<u8> {
    let m = local_affine(b);
    let qw = b.rotation[3];
    let lanes = [0.0f32, 4.0f32 * qw * qw, 1.0f32 - 4.0f32 * qw * qw];
    let mut out = Vec::with_capacity(64);
    for (c, lane) in lanes.iter().enumerate() {
        for r in 0..3 {
            out.extend_from_slice(&f32le(m[r][c] as f32));
        }
        out.extend_from_slice(&f32le(*lane));
    }
    for r in 0..3 {
        out.extend_from_slice(&f32le(m[r][3] as f32));
    }
    out.extend_from_slice(&(b.name_hash as u32).to_le_bytes());
    out
}

pub fn encode_inverse(inv: &M4) -> Vec<u8> {
    let mut out = Vec::with_capacity(64);
    for c in 0..4 {
        for r in 0..3 {
            out.extend_from_slice(&f32le(inv[r][c] as f32));
        }
        out.extend_from_slice(&[0, 0, 0, 0]);
    }
    out
}

pub fn decode_matrix(raw: &[u8]) -> M4 {
    let f: Vec<f32> = raw[..64]
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
        .collect();
    let mut m = [[0.0; 4]; 4];
    for r in 0..4 {
        for c in 0..4 {
            m[c][r] = f[4 * r + c] as f64;
        }
    }
    m[3] = [0.0, 0.0, 0.0, 1.0];
    m
}

// --------------------------------------------------------------------------------------------- derived data
pub fn tag_capacity_for(n: usize) -> i64 {
    let mut c = 32;
    while c < 2 * n as i64 {
        c *= 2;
    }
    c
}

pub fn build_tag_map(bones: &[ViBone], capacity: i64) -> Result<Vec<(u32, u32)>, String> {
    let cap = capacity as usize;
    let mut table = vec![(0xFFFF_FFFFu32, 0u32); cap];
    let mut used = 0;
    for (i, b) in bones.iter().enumerate() {
        for key in [b.tag, b.name_hash] {
            if used >= cap {
                return Err("tag map capacity exhausted".into());
            }
            let key = key as u64;
            let mut k = (key % cap as u64) as usize;
            while table[k].0 != 0xFFFF_FFFF {
                k = (k + 1) % cap;
            }
            table[k] = (key as u32, i as u32);
            used += 1;
        }
    }
    Ok(table)
}

pub fn encode_tag_map(table: &[(u32, u32)]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 * table.len());
    for &(k, v) in table {
        out.extend_from_slice(&k.to_le_bytes());
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

pub fn lookup_tag_map(table: &[(u32, u32)], key: u32) -> Option<u32> {
    let cap = table.len();
    let mut k = key as usize % cap;
    for _ in 0..cap {
        let (kk, v) = table[k];
        if kk == 0xFFFF_FFFF {
            return None;
        }
        if kk == key {
            return Some(v);
        }
        k = (k + 1) % cap;
    }
    None
}

/// next sibling (-1 none) and end of subtree (exclusive), for a pre-order bone list.
pub fn sibling_links(parents: &[i64]) -> (Vec<i64>, Vec<i64>) {
    let n = parents.len();
    let mut size = vec![1i64; n];
    for i in (1..n).rev() {
        if parents[i] >= 0 {
            size[parents[i] as usize] += size[i];
        }
    }
    let mut nxt = vec![-1i64; n];
    let mut last_child: Vec<(i64, usize)> = Vec::new();
    for (i, &p) in parents.iter().enumerate() {
        if let Some(slot) = last_child.iter_mut().find(|(q, _)| *q == p) {
            nxt[slot.1] = i as i64;
            slot.1 = i;
        } else {
            last_child.push((p, i));
        }
    }
    let end = (0..n).map(|i| i as i64 + size[i]).collect();
    (nxt, end)
}

/// Bytes 0x00..0x30 of the bone record.
pub fn bone_record_vectors(b: &ViBone) -> Vec<u8> {
    let mut v = Vec::with_capacity(48);
    for x in b.rotation {
        v.extend_from_slice(&f32le(x));
    }
    for x in b.translation {
        v.extend_from_slice(&f32le(x));
    }
    v.extend_from_slice(&(b.name_hash as u32).to_le_bytes());
    for x in b.scale {
        v.extend_from_slice(&f32le(x));
    }
    v.extend_from_slice(&(b.attach_hash as u32).to_le_bytes());
    v
}

pub fn pose_counts(bones: &[ViBone]) -> [i64; 5] {
    let mut out = [0i64; 5];
    for (mode, o) in out.iter_mut().enumerate() {
        *o = bones.iter().filter(|b| b.flags & (0x4000 << mode) != 0).count() as i64;
    }
    out
}

pub fn crc32(data: &[u8]) -> u32 {
    let mut c = flate2::Crc::new();
    c.update(data);
    c.sum()
}

pub fn signatures(bones: &[ViBone]) -> (i64, Option<i64>, i64) {
    let mut a = Vec::with_capacity(8 * bones.len());
    let mut s2 = Vec::with_capacity(56 * bones.len());
    for b in bones {
        a.extend_from_slice(&(b.flags as u32).to_le_bytes());
        a.extend_from_slice(&(b.name_hash as u32).to_le_bytes());
        let v = bone_record_vectors(b);
        s2.extend_from_slice(&(b.flags as u32).to_le_bytes());
        s2.extend_from_slice(&(b.name_hash as u32).to_le_bytes());
        s2.extend_from_slice(&v[0x10..0x20]);
        s2.extend_from_slice(&v[0x00..0x10]);
        s2.extend_from_slice(&v[0x20..0x30]);
    }
    (crc32(&a) as i64, None, crc32(&s2) as i64)
}

pub fn gta5_signatures(bones: &[ViBone]) -> (i64, Option<i64>, i64) {
    let mut a = Vec::new();
    let mut s2 = Vec::new();
    for b in bones {
        a.extend_from_slice(&(b.flags as u32).to_le_bytes());
        a.extend_from_slice(&(b.tag as u32).to_le_bytes());
        s2.extend_from_slice(&(b.flags as u32).to_le_bytes());
        s2.extend_from_slice(&(b.tag as u32).to_le_bytes());
        for x in b.translation {
            s2.extend_from_slice(&f32le(x));
        }
        s2.extend_from_slice(&f32le(0.0));
        for x in b.rotation {
            s2.extend_from_slice(&f32le(x));
        }
        for x in b.scale {
            s2.extend_from_slice(&f32le(x));
        }
        s2.extend_from_slice(&f32le(1.0));
    }
    (crc32(&a) as i64, None, crc32(&s2) as i64)
}

// --------------------------------------------------------------------------------------------- name trie
struct Node {
    frag: Vec<char>,
    terminal: Option<usize>,
    children: Vec<usize>,
}

fn lower_char(c: char) -> String {
    c.to_lowercase().collect()
}

fn common(a: &[char], b: &[char]) -> usize {
    let mut n = 0;
    while n < a.len() && n < b.len() && lower_char(a[n]) == lower_char(b[n]) {
        n += 1;
    }
    n
}

fn insert(nodes: &mut Vec<Node>, siblings: Vec<usize>, parent: Option<usize>, roots: &mut Vec<usize>,
          name: &[char], index: usize) -> Result<(), String> {
    for nd in siblings {
        let c = common(&nodes[nd].frag, name);
        if c == 0 {
            continue;
        }
        if c < nodes[nd].frag.len() {
            let rest = Node {
                frag: nodes[nd].frag[c..].to_vec(),
                terminal: nodes[nd].terminal,
                children: std::mem::take(&mut nodes[nd].children),
            };
            nodes.push(rest);
            let ri = nodes.len() - 1;
            nodes[nd].frag.truncate(c);
            nodes[nd].terminal = None;
            nodes[nd].children = vec![ri];
        }
        if c == name.len() {
            if nodes[nd].terminal.is_some() {
                let s: String = name.iter().collect();
                return Err(format!("duplicate bone name {} (case-insensitive)", py_repr_str(&s)));
            }
            nodes[nd].terminal = Some(index);
        } else {
            let kids = nodes[nd].children.clone();
            insert(nodes, kids, Some(nd), roots, &name[c..], index)?;
        }
        return Ok(());
    }
    nodes.push(Node { frag: name.to_vec(), terminal: Some(index), children: vec![] });
    let ni = nodes.len() - 1;
    match parent {
        Some(p) => nodes[p].children.push(ni),
        None => roots.push(ni),
    }
    Ok(())
}

/// Python `repr(str)`: quote choice and escapes of non-printable characters (Latin-1 range rules; other
/// characters are assumed printable).
pub fn py_repr_str(s: &str) -> String {
    let q = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut out = String::new();
    out.push(q);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c if c == q => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || (0x7F..=0xA0).contains(&(c as u32)) || c as u32 == 0xAD => {
                out.push_str(&format!("\\x{:02x}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push(q);
    out
}

/// Bone-name radix trie (skeleton +0x48), byte-exact with every native sample.
pub fn build_name_trie(names: &[String]) -> Result<Vec<u8>, String> {
    if names.is_empty() {
        return Err("empty skeleton".into());
    }
    let mut nodes: Vec<Node> = Vec::new();
    let mut roots: Vec<usize> = Vec::new();
    for (i, nm) in names.iter().enumerate() {
        if nm.is_empty() || nm.contains('\0') {
            return Err(format!("bone {i} name not encodable"));
        }
        let chars: Vec<char> = nm.chars().collect();
        let r = roots.clone();
        insert(&mut nodes, r, None, &mut roots, &chars, i)?;
    }
    let mut order: Vec<usize> = Vec::new();
    let mut first_slot = vec![0usize; nodes.len()];
    fn pre(nodes: &[Node], list: &[usize], order: &mut Vec<usize>, first: &mut [usize]) {
        for &nd in list {
            first[nd] = order.len();
            if let Some(t) = nodes[nd].terminal {
                order.push(t);
            }
            pre(nodes, &nodes[nd].children, order, first);
        }
    }
    pre(&nodes, &roots, &mut order, &mut first_slot);
    let mut groups: Vec<Vec<usize>> = vec![roots.clone()];
    let mut pos = vec![0usize; nodes.len()];
    let mut cur = 4usize;
    let mut gi = 0;
    while gi < groups.len() {
        let g = groups[gi].clone();
        for &nd in &g {
            pos[nd] = cur;
            cur += 6 + nodes[nd].frag.iter().collect::<String>().len() + 1;
        }
        for &nd in &g {
            if !nodes[nd].children.is_empty() {
                groups.push(nodes[nd].children.clone());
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
            let ch = if let Some(&c) = nodes[nd].children.first() { pos[c] - p } else { 0 };
            let slot = (size + 2 * first_slot[nd]) as i64;
            let z = if nodes[nd].terminal.is_some() { slot - p as i64 } else { -(slot - p as i64) };
            if !(-0x8000..=0x7FFF).contains(&z) {
                return Err("name trie offset out of i16 range".into());
            }
            out[p..p + 2].copy_from_slice(&(nxt as u16).to_le_bytes());
            out[p + 2..p + 4].copy_from_slice(&(ch as u16).to_le_bytes());
            out[p + 4..p + 6].copy_from_slice(&(z as i16).to_le_bytes());
            let fb: String = nodes[nd].frag.iter().collect();
            out[p + 6..p + 6 + fb.len()].copy_from_slice(fb.as_bytes());
        }
    }
    for o in order {
        out.extend_from_slice(&(o as u16).to_le_bytes());
    }
    Ok(out)
}

fn u16_at(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
fn i16_at(b: &[u8], o: usize) -> i16 {
    i16::from_le_bytes([b[o], b[o + 1]])
}
fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
fn u64_at(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}
fn f32_at(b: &[u8], o: usize) -> f32 {
    f32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

/// Independent decoder: returns {name (fragment case as stored): bone index}, in discovery order.
pub fn parse_name_trie(blob: &[u8], n: usize) -> Result<Vec<(String, usize)>, String> {
    let cnt = u16_at(blob, 0) as usize;
    let size = u16_at(blob, 2) as usize;
    if cnt != n {
        return Err("name trie count differs from bone count".into());
    }
    let perm: Vec<usize> = (0..n).map(|i| u16_at(blob, size + 2 * i) as usize).collect();
    let mut out: Vec<(String, usize)> = Vec::new();
    let mut stack = vec![(4usize, String::new())];
    let mut seen = 0;
    while let Some((mut p, prefix)) = stack.pop() {
        loop {
            seen += 1;
            if seen > 4 * n + 16 {
                return Err("name trie does not terminate".into());
            }
            let nxt = u16_at(blob, p) as usize;
            let ch = u16_at(blob, p + 2) as usize;
            let z = i16_at(blob, p + 4) as i64;
            let e = blob[p + 6..].iter().position(|&c| c == 0).ok_or("unterminated")? + p + 6;
            let full = format!("{prefix}{}", String::from_utf8_lossy(&blob[p + 6..e]));
            if z > 0 {
                let slot = p as i64 + z - size as i64;
                if slot % 2 != 0 || !(0..n as i64).contains(&(slot / 2)) {
                    return Err("name trie slot out of range".into());
                }
                let v = perm[(slot / 2) as usize];
                if let Some(s) = out.iter_mut().find(|(k, _)| *k == full) {
                    s.1 = v;
                } else {
                    out.push((full.clone(), v));
                }
            }
            if ch != 0 {
                stack.push((p + ch, full.clone()));
            }
            if nxt == 0 {
                break;
            }
            p += nxt;
        }
    }
    Ok(out)
}

// --------------------------------------------------------------------------------------------- reader
fn cstr(cpu: &[u8], o: usize) -> String {
    let e = cpu[o..].iter().position(|&c| c == 0).map(|x| x + o).unwrap_or(cpu.len());
    String::from_utf8_lossy(&cpu[o..e]).into_owned()
}

/// Independent reader of a VI skeleton at CPU offset `at`.
pub fn read_vi_skeleton(cpu: &[u8], at: usize) -> Result<ViSkeleton, String> {
    let p = |o: usize| -> Result<Option<usize>, String> {
        let v = u64_at(cpu, o);
        if v != 0 && !(CPU_BASE <= v && v < CPU_BASE + cpu.len() as u64) {
            return Err(format!("pointer {v:#x} at {o:#x} outside the CPU part"));
        }
        Ok(if v != 0 { Some((v - CPU_BASE) as usize) } else { None })
    };
    let n = u16_at(cpu, at + 0x6C) as usize;
    let n2 = u16_at(cpu, at + 0x6E) as usize;
    if n != n2 || !(1..=4096).contains(&n) {
        return Err("skeleton bone counts disagree / out of range".into());
    }
    let cap = u32_at(cpu, at + 0x18) as usize;
    let cnt = u32_at(cpu, at + 0x1C) as usize;
    if cnt != 2 * n || cap < cnt {
        return Err("tag map counts do not hold 2 entries per bone".into());
    }
    let ptrs: Vec<Option<usize>> =
        [0x28, 0x30, 0x38, 0x40, 0x48, 0x20].iter().map(|&o| p(at + o)).collect::<Result<_, _>>()?;
    if ptrs.iter().any(|x| x.is_none()) {
        return Err("skeleton array pointer is null".into());
    }
    let [bo, ib, lt, pa, nt, tm] = [0, 1, 2, 3, 4, 5].map(|i| ptrs[i].unwrap());
    let mut bones = Vec::with_capacity(n);
    for i in 0..n {
        let r = bo + 0x50 * i;
        let q = [0, 1, 2, 3].map(|k| f32_at(cpu, r + 4 * k));
        let t = [0, 1, 2].map(|k| f32_at(cpu, r + 0x10 + 4 * k));
        let h = u32_at(cpu, r + 0x1C) as i64;
        let s = [0, 1, 2].map(|k| f32_at(cpu, r + 0x20 + 4 * k));
        let ah = u32_at(cpu, r + 0x2C) as i64;
        let name = cstr(cpu, p(r + 0x30)?.ok_or("bone name pointer is null")?);
        let fl = u32_at(cpu, r + 0x40) as i64;
        let ns = i16_at(cpu, r + 0x44) as i64;
        let par = i16_at(cpu, r + 0x46) as i64;
        let idx = u16_at(cpu, r + 0x48) as usize;
        let tag = u16_at(cpu, r + 0x4A) as i64;
        let mir = u16_at(cpu, r + 0x4C) as i64;
        let end = u16_at(cpu, r + 0x4E) as i64;
        if idx != i {
            return Err(format!("bone {i} index field {idx}"));
        }
        if par >= i as i64 {
            return Err(format!("bone {i} parent {par} does not come before it"));
        }
        let lraw = cpu[lt + 64 * i..lt + 64 * i + 64].to_vec();
        let iraw = cpu[ib + 64 * i..ib + 64 * i + 64].to_vec();
        bones.push(ViBone {
            name,
            name_hash: h,
            tag,
            parent: par,
            rotation: q,
            translation: t,
            scale: s,
            flags: fl,
            attach_hash: ah,
            next_sibling: ns,
            subtree_end: end,
            mirror: mir,
            inverse_bind: Some(decode_matrix(&iraw)),
            local_raw: Some(lraw),
            inverse_raw: Some(iraw),
        });
    }
    let parents: Vec<i64> = (0..n).map(|i| i16_at(cpu, pa + 2 * i) as i64).collect();
    if parents != bones.iter().map(|b| b.parent).collect::<Vec<_>>() {
        return Err("parent array disagrees with the bones".into());
    }
    let table = (0..cap).map(|k| (u32_at(cpu, tm + 8 * k), u32_at(cpu, tm + 8 * k + 4))).collect();
    let size = u16_at(cpu, nt + 2) as usize;
    let trie = cpu[nt..nt + size + 2 * n].to_vec();
    let sig = (u32_at(cpu, at + 0x60) as i64, Some(u32_at(cpu, at + 0x64) as i64), u32_at(cpu, at + 0x68) as i64);
    Ok(ViSkeleton {
        bones,
        tag_capacity: cap as i64,
        signatures: sig,
        tag_map: table,
        name_trie: trie,
        header_raw: cpu[at..at + 0x80].to_vec(),
        unk_50_present: p(at + 0x50)?.is_some(),
    })
}

pub fn fragment_skeleton_offset(cpu: &[u8]) -> Option<usize> {
    let d = (u64_at(cpu, 0x18) - CPU_BASE) as usize;
    let s = u64_at(cpu, d + 0x18);
    if s != 0 {
        Some((s - CPU_BASE) as usize)
    } else {
        None
    }
}

// --------------------------------------------------------------------------------------------- validation
pub struct Derived {
    pub tags: Vec<i64>,
    pub hashes: Vec<i64>,
    pub next_sibling: Vec<i64>,
    pub subtree_end: Vec<i64>,
    pub tag_map: Vec<(u32, u32)>,
    pub name_trie: Vec<u8>,
    pub locals: Vec<Vec<u8>>,
    pub inverse: Vec<M4>,
    pub signatures: (i64, Option<i64>, i64),
    pub has_children: Vec<bool>,
}

/// Recompute every derived structure from the primary data.
pub fn derive(sk: &ViSkeleton) -> Result<Derived, String> {
    let parents: Vec<i64> = sk.bones.iter().map(|b| b.parent).collect();
    let (nxt, end) = sibling_links(&parents);
    let worlds = bind_worlds(&sk.bones)?;
    Ok(Derived {
        tags: sk
            .bones
            .iter()
            .enumerate()
            .map(|(i, b)| if i == 0 && b.parent < 0 { 0 } else { bone_tag(&b.name) as i64 })
            .collect(),
        hashes: sk.bones.iter().map(|b| joaat(&b.name) as i64).collect(),
        next_sibling: nxt,
        subtree_end: end,
        tag_map: build_tag_map(&sk.bones, sk.tag_capacity)?,
        name_trie: build_name_trie(&sk.names())?,
        locals: sk.bones.iter().map(encode_local).collect(),
        inverse: worlds.iter().map(la::try_inv4).collect::<Result<_, _>>()?,
        signatures: signatures(&sk.bones),
        has_children: (0..parents.len()).map(|i| parents.contains(&(i as i64))).collect(),
    })
}

/// Structural + semantic checks; returns a list of problems (empty = consistent).
pub fn check(sk: &ViSkeleton, inverse_tol: f64) -> Vec<String> {
    let mut probs = Vec::new();
    for (i, b) in sk.bones.iter().enumerate() {
        if (i == 0) != (b.parent < 0) || b.parent >= i as i64 {
            probs.push(format!(
                "bone {i} {}: parent {} breaks pre-order (root first, parent before child)",
                b.name, b.parent
            ));
        }
    }
    if !probs.is_empty() {
        return probs;
    }
    let mut tags: Vec<i64> = sk.bones.iter().map(|b| b.tag).collect();
    tags.sort();
    tags.dedup();
    if tags.len() != sk.bones.len() {
        probs.push("bone tags are not unique".into());
    }
    let mut lower: Vec<String> = sk.bones.iter().map(|b| b.name.to_lowercase()).collect();
    lower.sort();
    lower.dedup();
    if lower.len() != sk.bones.len() {
        probs.push("bone names are not unique (case-insensitive)".into());
        return probs;
    }
    let d = match derive(sk) {
        Ok(d) => d,
        Err(e) => {
            probs.push(format!("derived data cannot be rebuilt: {e}"));
            return probs;
        }
    };
    for (i, b) in sk.bones.iter().enumerate() {
        if b.tag != d.tags[i] {
            probs.push(format!("bone {i} {}: tag {} != {}", b.name, b.tag, d.tags[i]));
        }
        if b.name_hash != d.hashes[i] {
            probs.push(format!("bone {i} {}: name hash mismatch", b.name));
        }
        if b.next_sibling != d.next_sibling[i] {
            probs.push(format!("bone {i}: next sibling {} != {}", b.next_sibling, d.next_sibling[i]));
        }
        if b.subtree_end != d.subtree_end[i] {
            probs.push(format!("bone {i}: subtree end {} != {}", b.subtree_end, d.subtree_end[i]));
        }
        if (b.flags & FLAG_HAS_CHILDREN != 0) != d.has_children[i] {
            probs.push(format!("bone {i}: has-children flag wrong"));
        }
        if let Some(raw) = &b.local_raw {
            let exp = &d.locals[i];
            let mut worst = 0.0f32;
            for k in 0..15 {
                worst = worst.max((f32_at(raw, 4 * k) - f32_at(exp, 4 * k)).abs());
            }
            if raw[60..64] != exp[60..64] || worst as f64 > 5e-7 {
                probs.push(format!("bone {i}: local transform differs"));
            }
        }
        if let Some(ib) = &b.inverse_bind {
            let mut err = 0.0f64;
            for r in 0..4 {
                for c in 0..4 {
                    err = err.max((ib[r][c] - d.inverse[i][r][c]).abs());
                }
            }
            if err > inverse_tol {
                probs.push(format!("bone {i}: inverse bind error {}", la::py_fmt_e(err, 2)));
            }
        }
    }
    if !sk.tag_map.is_empty() && sk.tag_map != d.tag_map {
        probs.push("tag map differs from the rebuilt one".into());
    }
    if !sk.name_trie.is_empty() && sk.name_trie != d.name_trie {
        probs.push("name trie differs from the rebuilt one".into());
    }
    if sk.signatures.0 != d.signatures.0 || sk.signatures.2 != d.signatures.2 {
        probs.push("signatures differ".into());
    }
    probs
}

