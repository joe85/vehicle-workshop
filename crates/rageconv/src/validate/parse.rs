//! Port of rageconv/validate/parse.py: independent typed walker for GTA VI (Xbox Series) drawable and fragment
//! resources. Shares no code with the converter (gta6 / geometry modules).
//!
//! Only what `validate_bytes` needs is kept from the Python walker's plain-dict summary (kind, coverage and the
//! fields later checks read); every issue, its order and its text follow Python.
use super::collision::check_bounds;
use super::embedded::{self, Dictionary};
use super::mem::{frombuffer_check, hex, opts, rd_f32, rd_u32, Issue, Mem, PyErr, PyResult};
use super::registry::Registry;
use crate::value::Dict;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

pub const META: u32 = 0x6D65_7461;
pub const BUILTIN_TEXTURE_KEYS: [u64; 1] = [0x5D7A_3A87_CC19_967D];

// ----------------------------------------------------------------- hashes (independent implementations)

fn latin1_lower(c: u8) -> u8 {
    if c.is_ascii_uppercase() || ((0xC0..=0xDE).contains(&c) && c != 0xD7) {
        c + 0x20
    } else {
        c
    }
}

/// `joaat(s)` of the validator: lower-case (str.lower) then Latin-1 bytes.
pub fn joaat(s: &[u8]) -> u32 {
    let mut h: u32 = 0;
    for &b in s {
        h = h.wrapping_add(latin1_lower(b) as u32);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

pub fn elf(s: &[u8]) -> u32 {
    let mut h: u32 = 0;
    for &b in s {
        h = (h << 4).wrapping_add(b as u32);
        let g = h & 0xF000_0000;
        if g != 0 {
            h ^= g >> 24;
        }
        h &= !g;
    }
    h
}

/// `name.upper().encode("latin-1")` with Python's errors for characters that leave Latin-1.
fn upper_latin1(s: &[u8]) -> PyResult<Vec<u8>> {
    let mut out = vec![];
    let mut pos = 0usize; // position in the upper-cased string
    for &c in s {
        match c {
            b'a'..=b'z' => out.push(c - 0x20),
            0xE0..=0xFE if c != 0xF7 => out.push(c - 0x20),
            0xDF => {
                out.extend_from_slice(b"SS");
                pos += 1;
            }
            0xB5 | 0xFF => {
                let cp = if c == 0xB5 { "\\u039c" } else { "\\u0178" };
                return Err(PyErr::new(
                    "UnicodeEncodeError",
                    format!("'latin-1' codec can't encode character '{cp}' in position {pos}: ordinal not in range(256)"),
                ));
            }
            _ => out.push(c),
        }
        pos += 1;
    }
    Ok(out)
}

pub fn bone_tag_formula(name: &[u8]) -> PyResult<u32> {
    Ok(elf(&upper_latin1(name)?) % 0xFE8F + 0x170)
}

/// Python `repr(str)` for a Latin-1 decoded string.
pub fn py_repr_str(s: &[u8]) -> String {
    let q = if s.contains(&b'\'') && !s.contains(&b'"') {
        '"'
    } else {
        '\''
    };
    let mut o = String::new();
    o.push(q);
    for &c in s {
        match c {
            b'\\' => o.push_str("\\\\"),
            b'\t' => o.push_str("\\t"),
            b'\n' => o.push_str("\\n"),
            b'\r' => o.push_str("\\r"),
            _ if c as char == q => {
                o.push('\\');
                o.push(q);
            }
            0..=0x1F | 0x7F..=0xA0 | 0xAD => o.push_str(&format!("\\x{:02x}", c)),
            _ => o.push(c as char),
        }
    }
    o.push(q);
    o
}

/// Python `repr(list_of_floats)`.
fn float_list(v: &[f64]) -> String {
    let s: Vec<String> = v
        .iter()
        .map(|&x| crate::npcompat::py_float_repr(x))
        .collect();
    format!("[{}]", s.join(", "))
}

fn int_list<T: std::fmt::Display>(v: &[T]) -> String {
    let s: Vec<String> = v.iter().map(|x| x.to_string()).collect();
    format!("[{}]", s.join(", "))
}

/// `np.round(x, 4)` (multiply, rint, divide).
fn np_round4(x: f64) -> f64 {
    let y = x * 10000.0;
    let r = y.round_ties_even();
    r / 10000.0
}

/// Element size in bytes. Published rule (fmt>>5)*4; format 0x00 is one byte.
pub fn fmt_size(fmt: u32) -> i64 {
    if fmt == 0 {
        1
    } else {
        ((fmt >> 5) * 4) as i64
    }
}

pub fn slot_name(i: u32) -> String {
    match i {
        0 => "position".into(),
        1 => "colour0".into(),
        2 => "normal".into(),
        3 => "uv0".into(),
        4 => "uv1".into(),
        6 => "weights0".into(),
        7 => "weights1".into(),
        8 => "indices0".into(),
        9 => "indices1".into(),
        11 => "tangent_s11".into(),
        12 => "colour1".into(),
        13 => "colour2".into(),
        14 => "uv2".into(),
        15 => "uv3".into(),
        17 => "slot17".into(),
        18 => "tangent_s18".into(),
        19 => "tangent_s19".into(),
        _ => format!("slot{i}"),
    }
}

/// `decode_positions(P, base, nv)` -> (positions or None, axis code).
pub fn decode_positions(p: &[u8], base: i64, nv: usize) -> PyResult<(Option<Vec<[f64; 3]>>, u32)> {
    let off: Vec<f64> = (0..3)
        .map(|i| rd_f32(p, base + 0x60 + 4 * i).map(|x| x as f64))
        .collect::<PyResult<_>>()?;
    let k = rd_u32(p, base + 0x6C)?;
    let sc: Vec<f64> = (0..3)
        .map(|i| rd_f32(p, base + 0x70 + 4 * i).map(|x| x as f64))
        .collect::<PyResult<_>>()?;
    let o = frombuffer_check(p, base + 0x80, 2 * nv, 4)?;
    let order = match k {
        0 => [2, 1, 0],
        1 => [1, 2, 0],
        2 => [0, 1, 2],
        _ => return Ok((None, k)),
    };
    let out = (0..nv)
        .map(|i| {
            let w0 = u32::from_le_bytes(p[o + 8 * i..o + 8 * i + 4].try_into().unwrap()) as u64;
            let w1 = u32::from_le_bytes(p[o + 8 * i + 4..o + 8 * i + 8].try_into().unwrap()) as u64;
            let q = [
                (w0 >> 8) as f64,
                ((w0 & 0xFF) | ((w1 & 0xFFFF) << 8)) as f64,
                (w1 >> 16) as f64,
            ];
            let raw = [
                q[0] * sc[0] + off[0],
                q[1] * sc[1] + off[1],
                q[2] * sc[2] + off[2],
            ];
            [raw[order[0]], raw[order[1]], raw[order[2]]]
        })
        .collect();
    Ok((Some(out), k))
}

fn lane(w: u64, at: u32, bits: u32) -> f64 {
    let mx = (1u64 << bits) - 1;
    ((w >> at) & mx) as f64 / (mx as f64 / 2.0) - 1.0
}

fn oct(u: f64, v: f64) -> [f64; 3] {
    let z = 1.0 - u.abs() - v.abs();
    let (mut x, mut y) = (u, v);
    if z < 0.0 {
        x = (1.0 - v.abs()) * if u >= 0.0 { 1.0 } else { -1.0 };
        y = (1.0 - u.abs()) * if v >= 0.0 { 1.0 } else { -1.0 };
    }
    let nrm = (x * x + y * y + z * z).sqrt().max(1e-12);
    [x / nrm, y / nrm, z / nrm]
}

/// Normals of `oct_normal_tangent` (the tangents are not used by validation).
pub fn oct_normals(words: &[u32]) -> Vec<[f64; 3]> {
    words
        .iter()
        .map(|&w| {
            let w = w as u64;
            if (w >> 31) & 1 == 1 {
                oct(lane(w, 0, 10), lane(w, 10, 10))
            } else {
                oct(lane(w, 0, 8), lane(w, 8, 8))
            }
        })
        .collect()
}

// ----------------------------------------------------------------- summary pieces used by later checks

#[derive(Clone, Debug, Default)]
pub struct TexSlot {
    pub param: Option<u32>,
    pub key: Option<u64>,
    pub joaat: Option<u32>,
}

#[derive(Clone, Debug, Default)]
pub struct ShaderS {
    pub offset: i64,
    pub hash: u32,
    pub textures: Vec<(i64, TexSlot)>,
}

impl ShaderS {
    fn slot(&mut self, idx: i64, param: Option<u32>) -> &mut TexSlot {
        let pos = match self.textures.iter().position(|(k, _)| *k == idx) {
            Some(p) => p,
            None => {
                self.textures.push((
                    idx,
                    TexSlot {
                        param,
                        ..Default::default()
                    },
                ));
                self.textures.len() - 1
            }
        };
        &mut self.textures[pos].1
    }
}

#[derive(Clone, Debug)]
pub struct Bone {
    pub name: Option<Vec<u8>>,
    pub hash: u32,
    pub tag: u16,
}

#[derive(Clone, Debug, Default)]
pub struct Skel {
    pub count: u16,
    pub bones: Vec<Bone>,
}

#[derive(Clone, Debug, Default)]
pub struct Geom {
    pub null: bool,
    pub vertex_count: Option<usize>,
    pub bbox: Option<([f64; 3], [f64; 3])>,
    pub slot_set: Option<Vec<u32>>,
    pub shader: u16,
    pub triangle_count: Option<u32>,
    positions: Option<Vec<[f64; 3]>>,
    normals: Option<Vec<[f64; 3]>>,
    indices: Option<Vec<[usize; 3]>>,
}

#[derive(Clone, Debug, Default)]
pub struct Model {
    pub geometries: Vec<Geom>,
    pub palette: Vec<u32>,
    pub shader_index: Vec<u16>,
}

#[derive(Clone, Debug, Default)]
pub struct Drawable {
    pub offset: i64,
    pub shaders: Rc<Vec<Option<ShaderS>>>,
    pub skeleton: Option<Rc<Skel>>,
    pub lods: Vec<Option<Rc<Vec<Rc<Model>>>>>,
}

struct Decl {
    channels: Vec<(usize, (u32, u8, u8))>,
    count: u64,
}

/// `_once` cache: key present with None while the value is being computed.
type Cache<T> = HashMap<i64, Option<T>>;

/// The walker (`parse.Walker`).
pub struct Walker<'a> {
    pub m: Mem,
    pub keyset: Option<&'a HashSet<u64>>,
    pub registry: Option<&'a Registry>,
    /// summary["kind"] (None until detected)
    pub kind: Option<String>,
    /// summary["coverage"] (None unless the walk finished)
    pub coverage: Option<Dict>,
    pub texture_keys: BTreeSet<u64>,
    pub embedded: Dictionary,
    binding_object: usize,
    binding_reference: usize,
    c_arch: Cache<()>,
    c_drawable: Cache<()>,
    c_sg: Cache<Rc<Vec<Option<ShaderS>>>>,
    c_skel: Cache<Rc<Skel>>,
    c_joints: Cache<()>,
    c_lod: Cache<Rc<Vec<Rc<Model>>>>,
    c_model: Cache<Rc<Model>>,
    c_tref: Cache<(Option<u64>, Option<u32>)>,
}

macro_rules! once {
    ($self:ident, $cache:ident, $key:expr, $body:expr) => {{
        let key = $key;
        if let Some(v) = $self.$cache.get(&key) {
            v.clone()
        } else {
            $self.$cache.insert(key, None);
            let r = $body;
            $self.$cache.insert(key, Some(r.clone()));
            Some(r)
        }
    }};
}

impl<'a> Walker<'a> {
    pub fn new(
        m: Mem,
        keyset: Option<&'a HashSet<u64>>,
        registry: Option<&'a Registry>,
    ) -> Walker<'a> {
        Walker {
            m,
            keyset,
            registry,
            kind: None,
            coverage: None,
            texture_keys: BTreeSet::new(),
            embedded: Dictionary::default(),
            binding_object: 0,
            binding_reference: 0,
            c_arch: HashMap::new(),
            c_drawable: HashMap::new(),
            c_sg: HashMap::new(),
            c_skel: HashMap::new(),
            c_joints: HashMap::new(),
            c_lod: HashMap::new(),
            c_model: HashMap::new(),
            c_tref: HashMap::new(),
        }
    }

    fn ptr_array(
        &mut self,
        arr: i64,
        n: i64,
        where_: &str,
        kind: &str,
        required: bool,
    ) -> PyResult<Vec<Option<i64>>> {
        if !self.m.claim('V', arr, 8 * n, &format!("{kind}*[]"), where_) {
            return Ok(vec![]);
        }
        (0..n)
            .map(|i| {
                self.m.ptr(
                    arr + 8 * i,
                    &format!("{where_}[{i}]"),
                    kind,
                    opts().req(required),
                )
            })
            .collect()
    }

    // ------------------------------------------------------------- root
    /// `Walker.walk()`. An `Err` is the exception Python's walker would raise.
    pub fn walk(&mut self) -> PyResult<()> {
        if self.m.v.len() < 0xC0 {
            let n = self.m.v.len();
            self.m
                .err("root.size", "root", format!("CPU part too small ({n})"));
            return Ok(());
        }
        if let Some(pm) = self
            .m
            .ptr(0x08, "root", "page_map", opts().req(true).size(16))?
        {
            self.m.claim('V', pm, 16, "page_map", "root.page_map");
        }
        let kind = self.detect()?;
        self.kind = Some(kind.into());
        if kind == "fragment" {
            self.m.claim('V', 0, 0xF8, "fragment", "root");
            self.fragment()?;
        } else if kind == "drawable" {
            self.drawable(0, "drawable")?;
        } else {
            self.m.info(
                "root.unknown_kind",
                "root",
                "not a drawable or fragment: only container/page-map checks run",
            );
        }
        self.m.overlap_check();
        self.coverage = Some(self.m.coverage());
        if kind == "fragment" || kind == "drawable" {
            let nz = self.m.unclaimed_nonzero('P');
            if nz != 0 {
                self.m.warn(
                    "gpu.unreferenced_data",
                    "gpu",
                    format!("{nz} non-zero GPU bytes are referenced by no structure"),
                );
            }
        }
        Ok(())
    }

    fn name_at(&self, off: i64) -> PyResult<Option<Vec<u8>>> {
        let m = &self.m;
        if !m.ok('V', off, 8) {
            return Ok(None);
        }
        let Some((sp, o)) = Mem::classify(m.u64(off)?) else {
            return Ok(None);
        };
        let n = m.v.len() as i64;
        if sp != 'V' || o >= n {
            return Ok(None);
        }
        let hi = (o + 256).min(n);
        match m.v[o as usize..hi as usize].iter().position(|&c| c == 0) {
            Some(e) if o + e as i64 > 0 => Ok(Some(m.v[o as usize..o as usize + e].to_vec())),
            _ => Ok(None),
        }
    }

    fn detect(&self) -> PyResult<&'static str> {
        let m = &self.m;
        if let Some((sp, d)) = Mem::classify(m.u64(0x18)?) {
            if sp == 'V' && d + 0xC0 <= m.v.len() as i64 {
                if let Some(n) = self.name_at(d + 0xA8)? {
                    if !n.is_empty() && n.ends_with(b".#ft") {
                        return Ok("fragment");
                    }
                }
            }
        }
        if let Some(n) = self.name_at(0xA8)? {
            if !n.is_empty()
                && (n.ends_with(b".#dr") || n.ends_with(b".#ft"))
                && matches!(Mem::classify(m.u64(0x10)?), Some(('V', _)))
            {
                return Ok("drawable");
            }
        }
        Ok("unknown")
    }

    fn fragment(&mut self) -> PyResult<()> {
        let w = "fragment";
        let nm = self.m.ptr(0xA8, w, "name", opts().align(1))?;
        if let Some(nm) = nm {
            self.m.cstring(nm, "fragment.name", "name");
        }
        let arch = self
            .m
            .ptr(0x10, w, "archetype", opts().size(0xD0).align(16))?;
        if let Some(a) = arch {
            once!(self, c_arch, a, self.archetype(a)?);
        }
        if let (Some(a), Some(_)) = (arch, nm) {
            if self.m.ok('V', a + 0x18, 8) && self.m.u64(a + 0x18)? != self.m.u64(0xA8)? {
                self.m.err(
                    "archetype.name_ptr",
                    w,
                    "archetype +0x18 name pointer differs from fragment +0xA8",
                );
            }
        }
        let d = self
            .m
            .ptr(0x18, w, "drawable", opts().req(true).size(0xC0).align(16))?;
        if let Some(d) = d {
            once!(self, c_drawable, d, {
                self.drawable(d, "fragment.drawable")?;
            });
        }
        for o in [0x20i64, 0x28, 0x38, 0x90, 0xA0, 0xE8, 0xF0] {
            self.m
                .ptr(o, w, &format!("fragment+0x{o:X}"), opts().align(8))?;
        }
        let nch = self.m.u16(0x36)?;
        let cp = self.m.u64(0x28)?;
        if nch != 0 && cp != 0 {
            let cls = Mem::classify(cp);
            let bad = match cls {
                Some(('V', co)) => co < 0x10 || !self.m.ok('V', co - 0x10, 0x10),
                _ => true,
            };
            if bad {
                self.m.err(
                    "fragment.child_array_header",
                    w,
                    "no room for the child array's allocation header",
                );
            } else {
                let co = cls.unwrap().1;
                self.m.claim(
                    'V',
                    co - 0x10,
                    0x10,
                    "child_array_header",
                    "fragment.children",
                );
                let (h0, h1) = (self.m.u64(co - 0x10)?, self.m.u64(co - 8)?);
                if (h0, h1) != (nch as u64, 0) {
                    self.m.err(
                        "fragment.child_array_header",
                        w,
                        format!(
                            "child array header is {h0:#x}, {h1:#x}; expected {{count={nch}, 0}}"
                        ),
                    );
                }
            }
        }
        // summary-only reads (fragment counts, flags, bbox) are within the root claimed above
        Ok(())
    }

    fn joint_limits(&mut self, h: i64) -> PyResult<()> {
        let w = format!("joint_limits@0x{h:X}");
        self.m.claim('V', h, 0x70, "joint_limits", &w);
        let n = self.m.v.len() as i64;
        let (lo, hi) = (
            (h + 0x40).clamp(0, n) as usize,
            (h + 0x70).clamp(0, n) as usize,
        );
        if lo < hi && self.m.v[lo..hi].iter().any(|&b| b != 0) {
            self.m.err(
                "joints.head_tail",
                &w,
                "joint-limit header bytes +0x40..+0x6F are not zero (the game reads pointers at +0x50/+0x58)",
            );
        }
        let (cnt, cap) = (self.m.u32(h + 0x28)?, self.m.u32(h + 0x2C)?);
        if cnt != cap {
            self.m.err(
                "joints.count",
                &w,
                format!("entry count {cnt} != capacity {cap}"),
            );
        }
        if cnt == 0 {
            return Ok(());
        }
        let cnt = cnt as i64;
        let Some(e) = self.m.ptr(
            h + 0x30,
            &w,
            "entries",
            opts().req(true).size(0x30 * cnt).align(16),
        )?
        else {
            return Ok(());
        };
        self.m.claim('V', e, 0x30 * cnt, "joint_limit[]", &w);
        let pi = std::f32::consts::PI.to_le_bytes();
        let npi = (-std::f32::consts::PI).to_le_bytes();
        for k in 0..cnt {
            let o = (e + 0x30 * k) as usize;
            if self.m.v[o + 0xC..o + 0x10] != npi || self.m.v[o + 0x1C..o + 0x20] != pi {
                self.m.err(
                    "joints.entry",
                    &w,
                    format!("entry {k}: w lanes are not -pi/pi"),
                );
            }
        }
        Ok(())
    }

    fn archetype(&mut self, a: i64) -> PyResult<()> {
        let w = format!("archetype@0x{a:X}");
        self.m.claim('V', a, 0xD0, "archetype", &w);
        if let Some(nm) = self.m.ptr(a + 0x18, &w, "name", opts().align(1))? {
            self.m.cstring(nm, &format!("{w}.name"), "name");
        }
        if let Some(bound) = self
            .m
            .ptr(a + 0x20, &w, "bound", opts().align(16).size(0x11))?
        {
            check_bounds(&mut self.m, bound, &w)?;
        }
        let mass = self.m.f32(a + 0x4C)?;
        let imass = self.m.f32(a + 0x5C)?;
        if mass > 0.0 && imass > 0.0 && (mass * imass - 1.0).abs() > 1e-3 {
            use crate::npcompat::py_float_repr as r;
            self.m.err(
                "archetype.mass",
                &w,
                format!("mass {} * inverse mass {} != 1", r(mass), r(imass)),
            );
        }
        Ok(())
    }

    // ------------------------------------------------------------- drawable
    fn drawable(&mut self, d: i64, w: &str) -> PyResult<Drawable> {
        let w = format!("{w}@0x{d:X}");
        self.m.claim('V', d, 0xC0, "drawable", &w);
        let mut dr = Drawable {
            offset: d,
            ..Default::default()
        };
        if let Some(nm) = self.m.ptr(d + 0xA8, &w, "name", opts().align(1))? {
            self.m.cstring(nm, &format!("{w}.name"), "name");
        }
        let bbox = [self.m.f32n(d + 0x30, 3)?, self.m.f32n(d + 0x40, 3)?];
        if let Some(sg) = self.m.ptr(
            d + 0x10,
            &w,
            "shader_group",
            opts().req(true).size(0x38).align(16),
        )? {
            dr.shaders = once!(self, c_sg, sg, Rc::new(self.shader_group(sg)?)).unwrap_or_default();
        }
        if let Some(sk) = self
            .m
            .ptr(d + 0x18, &w, "skeleton", opts().size(0x80).align(16))?
        {
            dr.skeleton = once!(self, c_skel, sk, Rc::new(self.skeleton(sk)?));
        }
        let nextra = self.m.u16(d + 0x9C)? as i64;
        if nextra != 0 {
            if let Some(arr) = self.m.ptr(
                d + 0xA0,
                &w,
                "extra_skeletons",
                opts().req(true).size(8 * nextra),
            )? {
                for p in self
                    .ptr_array(arr, nextra, &format!("{w}.extra_skel"), "skeleton", true)?
                    .into_iter()
                    .flatten()
                {
                    once!(self, c_skel, p, Rc::new(self.skeleton(p)?));
                }
            }
        }
        if let Some(jh) = self
            .m
            .ptr(d + 0x90, &w, "joint_limits", opts().size(0x70).align(16))?
        {
            once!(self, c_joints, jh, self.joint_limits(jh)?);
        }
        self.m
            .ptr(d + 0xB0, &w, "geometry_remap", opts().align(8))?;
        let nsh = dr.shaders.len();
        for li in 0..4 {
            let lp = self
                .m
                .ptr(d + 0x50 + 8 * li, &w, "lod", opts().size(0x10).align(16))?;
            let Some(lp) = lp else {
                dr.lods.push(None);
                continue;
            };
            let lw = format!("{w}.lod{li}");
            let r = once!(self, c_lod, lp, Rc::new(self.lod(lp, &lw, nsh, &dr)?));
            dr.lods.push(r);
        }
        // drawable bbox should enclose decoded vertices
        let allv: Vec<([f64; 3], [f64; 3])> = dr
            .lods
            .iter()
            .flatten()
            .flat_map(|l| l.iter())
            .flat_map(|mo| mo.geometries.iter())
            .filter_map(|g| g.bbox)
            .collect();
        if !allv.is_empty() {
            let mut lo = allv[0].0;
            let mut hi = allv[0].1;
            for (a, b) in &allv[1..] {
                for k in 0..3 {
                    lo[k] = np_min(lo[k], a[k]);
                    hi[k] = np_max(hi[k], b[k]);
                }
            }
            let ext = (0..3)
                .map(|k| (hi[k] - lo[k]).abs())
                .fold(f64::NEG_INFINITY, np_max);
            let tol = 1e-3 + 1e-4 * ext;
            let (blo, bhi) = (&bbox[0], &bbox[1]);
            let outside =
                (0..3).any(|k| lo[k] < blo[k] - tol) || (0..3).any(|k| hi[k] > bhi[k] + tol);
            let fits = (0..3).all(|k| hi[k] - lo[k] <= bhi[k] - blo[k] + 2.0 * tol);
            let r4 = |v: &[f64]| float_list(&v.iter().map(|&x| np_round4(x)).collect::<Vec<_>>());
            if outside && fits {
                let sh: Vec<f64> = (0..3)
                    .map(|k| (lo[k] + hi[k]) / 2.0 - (blo[k] + bhi[k]) / 2.0)
                    .collect();
                self.m.info(
                    "drawable.bbox_translated",
                    &w,
                    format!(
                        "vertex bbox fits stated extents but is translated by {}",
                        r4(&sh)
                    ),
                );
            } else if outside {
                self.m.err(
                    "drawable.bbox",
                    &w,
                    format!(
                        "vertex bbox {}..{} exceeds stated bbox {}..{}",
                        r4(&lo),
                        r4(&hi),
                        r4(blo),
                        r4(bhi)
                    ),
                );
            }
        }
        Ok(dr)
    }

    // ------------------------------------------------------------- shaders
    fn shader_group(&mut self, sg: i64) -> PyResult<Vec<Option<ShaderS>>> {
        let w = format!("shader_group@0x{sg:X}");
        self.m.claim('V', sg, 0x38, "shader_group", &w);
        let td = self.m.ptr(
            sg + 0x08,
            &w,
            "embedded_texture_dictionary",
            opts().align(16).size(0x40),
        )?;
        if let Some(td) = td {
            self.embedded = embedded::parse(&mut self.m, td, &w)?;
            let n = self.embedded.entries.len();
            self.m.info(
                "textures.embedded",
                &w,
                format!("embedded texture dictionary at V 0x{td:X}: {n} texture(s)"),
            );
        }
        let n = self.m.u16(sg + 0x18)? as i64;
        if n == 0 {
            self.m.err("shader_group.empty", &w, "shader count is 0");
            return Ok(vec![]);
        }
        let mut out = vec![];
        let Some(arr) = self
            .m
            .ptr(sg + 0x10, &w, "shader_array", opts().req(true).size(8 * n))?
        else {
            return Ok(out);
        };
        let ptrs = self.ptr_array(arr, n, &format!("{w}.shaders"), "shader", true)?;
        for (i, p) in ptrs.into_iter().enumerate() {
            out.push(match p {
                Some(p) => Some(self.shader(p, &format!("{w}.shader{i}"))?),
                None => None,
            });
        }
        if self.binding_object != 0 {
            let (o, r) = (self.binding_object, self.binding_reference);
            self.m.info(
                "textures.binding",
                &w,
                format!("texture slot binding: {o} object slot(s), {r} reference slot(s)"),
            );
        }
        if td.is_some() {
            let used: HashSet<Option<u32>> = out
                .iter()
                .flatten()
                .flat_map(|s| s.textures.iter().map(|(_, sl)| sl.joaat))
                .collect();
            let unref: Vec<u32> = self
                .embedded
                .entries
                .iter()
                .map(|e| e.joaat)
                .filter(|j| !used.contains(&Some(*j)))
                .collect();
            for j in unref {
                self.m.warn(
                    "embedded.unreferenced",
                    &w,
                    format!("embedded texture {j:08X} is referenced by no shader"),
                );
            }
        }
        Ok(out)
    }

    fn shader(&mut self, s: i64, w: &str) -> PyResult<ShaderS> {
        let m = &mut self.m;
        m.claim('V', s, 0x40, "shader", w);
        let (h, magic) = (m.u32(s)?, m.u32(s + 4)?);
        let bucket = m.u8(s + 0x39)? & 0x7F;
        let mut sh = ShaderS {
            offset: s,
            hash: h,
            textures: vec![],
        };
        if magic != META {
            m.err(
                "shader.meta",
                w,
                format!("shader +4 is 0x{magic:08X}, expected 'meta'"),
            );
        }
        let Some(desc) = m.ptr(s + 0x20, w, "descriptor", opts().req(true).size(8).align(8))?
        else {
            return Ok(sh);
        };
        let (ncb, ntex, zero, nent) = (
            m.u8(desc)? as i64,
            m.u8(desc + 1)? as i64,
            m.u16(desc + 2)?,
            m.u16(desc + 4)? as i64,
        );
        m.u16(desc + 6)?;
        m.claim(
            'V',
            desc,
            8 + 8 * nent,
            "descriptor",
            &format!("{w}.descriptor"),
        );
        if !m.ok('V', desc, 8 + 8 * nent) {
            return Ok(sh);
        }
        let raw_desc = m.v[desc as usize..(desc + 8 + 8 * nent) as usize].to_vec();
        let entries: Vec<(u32, u32)> = (0..nent)
            .map(|i| Ok((m.u32(desc + 8 + 8 * i)?, m.u32(desc + 12 + 8 * i)?)))
            .collect::<PyResult<_>>()?;
        let ends: Vec<i64> = entries
            .iter()
            .filter(|(_, ww)| ww & 3 == 3)
            .map(|(_, ww)| ((ww >> 8) & 0xFFF) as i64 + (ww >> 20) as i64)
            .collect();
        let cbsize = ends.iter().max().map(|&e| (e + 15) & !15).unwrap_or(0);
        let block_size = m.u16(s + 0x3A)? as i64;
        if ncb <= 1 && block_size != 8 * ncb + cbsize + 8 * ntex + 32 {
            m.err(
                "shader.block_size",
                w,
                format!("+0x3A = {block_size} != 8*{ncb} + {cbsize} + 8*{ntex} + 32"),
            );
        }
        let mask = m.u32(s + 0x3C)? as u128;
        if mask != (0xFF00u128 | (1u128 << bucket)) && !(mask == 0 && bucket == 0) {
            m.warn(
                "shader.bucket_mask",
                w,
                format!("render mask 0x{mask:X} vs bucket {bucket}"),
            );
        }
        if zero != 0 {
            m.err(
                "descriptor.reserved",
                w,
                format!("descriptor +2 = {zero}, expected 0"),
            );
        }
        if let Some(reg) = self.registry {
            let hexdesc: String = raw_desc.iter().map(|b| format!("{b:02x}")).collect();
            match reg.get(&format!("{h:08x}")) {
                None => m.warn(
                    "shader.unknown",
                    w,
                    format!("shader 0x{h:08X} not in native registry"),
                ),
                Some(r) if r.descriptor != hexdesc => m.err(
                    "shader.descriptor_mismatch",
                    w,
                    format!("descriptor of 0x{h:08X} differs from native registry"),
                ),
                Some(r) => {
                    if let Some(cb) = r.cbuffer_size {
                        if cb != cbsize {
                            m.err(
                                "shader.cbuffer_size",
                                w,
                                format!("cbuffer size {cbsize} != native {cb}"),
                            );
                        }
                    }
                }
            }
        }
        let mut seen = HashSet::new();
        let (mut ntexent, mut prev_kind) = (0i64, 0u32);
        let mut cbufs: Vec<Option<i64>> = vec![];
        if ncb != 0 {
            if let Some(cbarr) =
                self.m
                    .ptr(s + 0x08, w, "cbuffer_array", opts().req(true).size(8 * ncb))?
            {
                let ptrs = self.ptr_array(cbarr, ncb, &format!("{w}.cbuffers"), "cbuffer", true)?;
                for (i, p) in ptrs.into_iter().enumerate() {
                    if let Some(p) = p {
                        self.m
                            .claim('V', p, cbsize, "cbuffer", &format!("{w}.cbuffer{i}"));
                    }
                    cbufs.push(p);
                }
            }
        } else if self.m.u64(s + 0x08)? != 0 {
            self.m.info(
                "shader.cbuffer_ptr",
                w,
                "cbuffer pointer set but descriptor cbuffer count is 0",
            );
        }
        let m = &mut self.m;
        for (i, &(hh, ww)) in entries.iter().enumerate() {
            let (kind, idx, off, size) = (
                ww & 3,
                ((ww >> 2) & 0x3F) as i64,
                ((ww >> 8) & 0xFFF) as i64,
                (ww >> 20) as i64,
            );
            if !seen.insert(hh) {
                m.err(
                    "descriptor.duplicate",
                    w,
                    format!("parameter 0x{hh:08X} listed twice"),
                );
            }
            if kind == 0 {
                ntexent += 1;
                if prev_kind == 3 {
                    m.err("descriptor.order", w, "texture entry after cbuffer entries");
                }
                if idx >= ntex.max(1) || ntex == 0 {
                    m.err(
                        "descriptor.texture_slot",
                        w,
                        format!("texture entry {i} slot {idx} >= texture count {ntex}"),
                    );
                }
                sh.slot(idx, Some(hh));
            } else if kind == 3 {
                if idx >= ncb {
                    m.err(
                        "descriptor.cbuffer_index",
                        w,
                        format!("entry {i} cbuffer {idx} >= {ncb}"),
                    );
                } else if off + size > cbsize {
                    m.err(
                        "descriptor.cbuffer_range",
                        w,
                        format!("entry {i} 0x{hh:08X} bytes {off}+{size} > cbuffer {cbsize}"),
                    );
                } else if ![4, 8, 12, 16].contains(&size) {
                    m.err("descriptor.size", w, format!("entry {i} size {size}"));
                }
            } else {
                m.err(
                    "descriptor.kind",
                    w,
                    format!("entry {i} has kind {kind} (loader skips 1/2; never native)"),
                );
            }
            prev_kind = kind;
        }
        if ntexent != ntex {
            m.err(
                "descriptor.texture_count",
                w,
                format!("{ntexent} texture entries but texture count byte {ntex}"),
            );
        }
        if ntex != 0 {
            if let Some(tarr) = self.m.ptr(
                s + 0x10,
                w,
                "texture_ref_array",
                opts().req(true).size(8 * ntex),
            )? {
                let ptrs =
                    self.ptr_array(tarr, ntex, &format!("{w}.texrefs"), "texture_ref", false)?;
                for (i, p) in ptrs.into_iter().enumerate() {
                    sh.slot(i as i64, None);
                    let Some(p) = p else {
                        sh.slot(i as i64, None).key = None;
                        continue;
                    };
                    let tw = format!("{w}.tex{i}");
                    if let Some((key, jh)) = self.embedded_object(p, &tw)? {
                        let sl = sh.slot(i as i64, None);
                        sl.key = key;
                        sl.joaat = jh;
                        self.binding_object += 1;
                        if let Some(k) = key {
                            self.texture_keys.insert(k);
                        }
                        continue;
                    }
                    let (key, jh) =
                        once!(self, c_tref, p, self.texture_ref(p, &tw)?).unwrap_or((None, None));
                    let sl = sh.slot(i as i64, None);
                    sl.key = key;
                    sl.joaat = jh;
                    self.binding_reference += 1;
                }
            }
        } else if self.m.u64(s + 0x10)? != 0 {
            self.m.err(
                "shader.texture_ptr",
                w,
                "texture array pointer set but descriptor texture count is 0",
            );
        }
        if ncb != 0 && !cbufs.is_empty() && cbufs.iter().all(|c| c.is_some()) {
            let m = &mut self.m;
            let cb: Vec<i64> = cbufs.iter().map(|c| c.unwrap()).collect();
            let (mn, mx) = (*cb.iter().min().unwrap(), *cb.iter().max().unwrap());
            let cbarr = m.u64(s + 0x08)? as i128 - 0x5000_0000;
            if mn as i128 != cbarr + 8 * ncb as i128 {
                m.err(
                    "shader.cbuffer_layout",
                    w,
                    format!(
                        "first cbuffer 0x{mn:X} != pointer array end {}",
                        hex128(cbarr + 8 * ncb as i128)
                    ),
                );
            }
            if ntex != 0 && m.u64(s + 0x10)? != 0 {
                let tarr = m.u64(s + 0x10)? as i128 - 0x5000_0000;
                if tarr != (mx + cbsize) as i128 {
                    m.err(
                        "shader.texture_table_layout",
                        w,
                        format!(
                            "texture table {} != end of cbuffers {}",
                            hex128(tarr),
                            hex(mx + cbsize)
                        ),
                    );
                }
            }
        }
        Ok(sh)
    }

    /// `_embedded_object`: Some((key, joaat)) when `p` is (or looks like) a texture object.
    fn embedded_object(&mut self, p: i64, w: &str) -> PyResult<Option<(Option<u64>, Option<u32>)>> {
        if let Some(e) = self.embedded.entries.iter().find(|e| e.object == p) {
            return Ok(Some((e.key, Some(e.joaat))));
        }
        let m = &mut self.m;
        if m.ok('V', p, 0x20) && m.u32(p + 0x10)? == 0x980 && m.u32(p + 8)? != 0 {
            m.err(
                "texture.object_not_in_dictionary",
                w,
                format!(
                    "texture slot points at a texture object at V 0x{p:X} that the drawable's embedded dictionary \
                     does not list"
                ),
            );
            return Ok(Some((None, None)));
        }
        Ok(None)
    }

    fn check_key(&mut self, key: u64, w: &str) {
        self.texture_keys.insert(key);
        if let Some(ks) = self.keyset {
            if !ks.contains(&key) && !BUILTIN_TEXTURE_KEYS.contains(&key) {
                self.m.err(
                    "texture.unresolved",
                    w,
                    format!("texture key {key:016X} not in supplied key set"),
                );
            }
        }
    }

    fn texture_ref(&mut self, t: i64, w: &str) -> PyResult<(Option<u64>, Option<u32>)> {
        let m = &mut self.m;
        m.claim('V', t, 0x40, "texture_ref", w);
        let marker = m.u16(t + 0x10)?;
        if (marker & 0x1F80) != 0x980 || m.u32(t + 8)? != 0 {
            let p8 = m.u32(t + 8)?;
            m.warn(
                "texture.embedded_or_unknown",
                w,
                format!("texture record marker 0x{marker:X} (+8=0x{p8:X}): not a reference; not validated"),
            );
            return Ok((None, None));
        }
        let mut node = m.ptr(
            t + 0x30,
            w,
            "property_node",
            opts().req(true).tag(3).size(0x10).align(8),
        )?;
        let (mut key, mut jh) = (None, None);
        let mut guard = 0;
        let pw = format!("{w}.prop");
        while let Some(nd) = node {
            if guard >= 16 {
                break;
            }
            guard += 1;
            m.claim('V', nd, 0x10, "property_node", &pw);
            let nxt = m.u64(nd)?;
            let tag = nxt & 7;
            if tag == 5 {
                key = Some(m.u64(nd + 8)?);
            } else if tag == 6 {
                jh = Some(m.u32(nd + 8)?);
            } else if tag == 0 && (nxt & !7) != 0 {
                m.warn(
                    "texture.inline_name",
                    w,
                    "inline-name property node (never native)",
                );
            } else {
                m.err(
                    "texture.property_tag",
                    w,
                    format!("unknown property tag {tag}"),
                );
            }
            node = if nxt & !7 != 0 {
                m.ptr(nd, w, "property_node", opts().tag(3).size(0x10).align(8))?
            } else {
                None
            };
        }
        match key {
            None => self
                .m
                .err("texture.no_key", w, "texture reference has no key node"),
            Some(k) => {
                if let Some(e) = self.embedded.get_key(k) {
                    let ej = e.joaat;
                    self.texture_keys.insert(k);
                    if jh != Some(ej) {
                        let js = match jh {
                            None => "None".to_string(),
                            Some(j) => format!("{j:08X}"),
                        };
                        self.m.err(
                            "texture.embedded_mismatch",
                            w,
                            format!("key {k:016X} is embedded under joaat {ej:08X}, reference names {js}"),
                        );
                    }
                } else if let Some(e) = jh
                    .filter(|&j| j != 0)
                    .and_then(|j| self.embedded.get_joaat(j))
                {
                    let ek = e.key.unwrap_or(0);
                    self.texture_keys.insert(k);
                    let j = jh.unwrap();
                    self.m.err(
                        "texture.embedded_mismatch",
                        w,
                        format!(
                            "joaat {j:08X} is embedded with key {ek:016X}, reference key {k:016X}"
                        ),
                    );
                } else {
                    self.check_key(k, w);
                }
            }
        }
        if jh.is_none() {
            self.m
                .warn("texture.no_joaat", w, "texture reference has no joaat node");
        }
        Ok((key, jh))
    }

    // ------------------------------------------------------------- skeleton
    fn skeleton(&mut self, k: i64) -> PyResult<Skel> {
        let w = format!("skeleton@0x{k:X}");
        let m = &mut self.m;
        m.claim('V', k, 0x80, "skeleton", &w);
        let (n, n2) = (m.u16(k + 0x6C)?, m.u16(k + 0x6E)?);
        let (cap, cnt) = (m.u32(k + 0x18)? as i64, m.u32(k + 0x1C)? as i64);
        let mut sk = Skel {
            count: n,
            bones: vec![],
        };
        if n == 0 {
            m.err("skeleton.empty", &w, "bone count 0");
            return Ok(sk);
        }
        if n != n2 {
            m.warn(
                "skeleton.count2",
                &w,
                format!("bone counts differ ({n} vs {n2})"),
            );
        }
        let nn = n as i64;
        let bones = m.ptr(
            k + 0x28,
            &w,
            "bones",
            opts().req(true).size(0x50 * nn).align(16),
        )?;
        let inv = m.ptr(
            k + 0x30,
            &w,
            "inverse_binds",
            opts().req(true).size(0x40 * nn).align(16),
        )?;
        let loc = m.ptr(
            k + 0x38,
            &w,
            "local_transforms",
            opts().req(true).size(0x40 * nn).align(16),
        )?;
        let par = m.ptr(
            k + 0x40,
            &w,
            "parents",
            opts().req(true).size(2 * nn).align(2),
        )?;
        let tm = m.ptr(
            k + 0x20,
            &w,
            "tag_map",
            opts().req(cap > 0).size(8 * cap).align(4),
        )?;
        m.ptr(k + 0x48, &w, "skeleton+0x48", opts().align(2))?;
        m.ptr(k + 0x50, &w, "skeleton+0x50", opts().align(8))?;
        m.ptr(k + 0x58, &w, "skeleton+0x58", opts().align(8))?;
        for (p, sz, kind) in [
            (bones, 0x50, "bones"),
            (inv, 0x40, "inverse_binds"),
            (loc, 0x40, "locals"),
            (par, 2, "parents"),
        ] {
            if let Some(p) = p {
                m.claim('V', p, sz * nn, kind, &format!("{w}.{kind}"));
            }
        }
        if let Some(b) = bones {
            if b < 0x10 || !m.ok('V', b - 0x10, 0x10) {
                m.err(
                    "skeleton.bone_array_header",
                    &w,
                    "no room for the bone array's allocation header",
                );
            } else {
                m.claim(
                    'V',
                    b - 0x10,
                    0x10,
                    "bone_array_header",
                    &format!("{w}.bones"),
                );
                let (h0, h1) = (m.u64(b - 0x10)?, m.u64(b - 8)?);
                if (h0, h1) != (n as u64, 0) {
                    m.err(
                        "skeleton.bone_array_header",
                        &w,
                        format!("bone array header is {h0:#x}, {h1:#x}; expected {{count={n}, 0}}"),
                    );
                }
            }
        }
        let (Some(bones), Some(par)) = (bones, par) else {
            return Ok(sk);
        };
        let flags: Vec<u32> = (0..nn)
            .map(|i| m.u32(bones + 0x50 * i + 0x40))
            .collect::<PyResult<_>>()?;
        for mode in 0..5u32 {
            let offset = 0x6E + 2 * mode as i64;
            let stored = m.u16(k + offset)?;
            let expected = flags
                .iter()
                .filter(|&&f| f & (0x4000u32 << mode) != 0)
                .count();
            if stored as usize != expected {
                m.err(
                    "skeleton.pose_count",
                    &w,
                    format!(
                        "+{offset:#x} mode {mode} declares {stored} bones, flags select {expected}"
                    ),
                );
            }
        }
        let parents: Vec<i16> = (0..nn)
            .map(|i| m.i16(par + 2 * i))
            .collect::<PyResult<_>>()?;
        for i in 0..nn {
            let b = bones + 0x50 * i;
            let bw = format!("{w}.bone{i}");
            let nmp = m.ptr(b + 0x30, &bw, "name", opts().align(1))?;
            let name = match nmp {
                Some(p) => m
                    .cstring(p, &format!("{bw}.name"), "name")
                    .map(|s| s.chars().map(|c| c as u8).collect::<Vec<u8>>()),
                None => None,
            };
            let hash = m.u32(b + 0x1C)?;
            let tag = m.u16(b + 0x4A)?;
            let rot = m.f32n(b, 4)?;
            m.f32n(b + 0x10, 3)?;
            m.f32n(b + 0x20, 3)?;
            m.u32(b + 0x40)?;
            let pi = parents[i as usize] as i64;
            if pi >= i || pi < -1 {
                m.err(
                    "skeleton.parent_order",
                    &bw,
                    format!("parent {pi} not < own index {i}"),
                );
            }
            let mirror = m.i16(b + 0x46)?;
            if mirror as i64 != pi {
                m.err(
                    "skeleton.parent_mirror",
                    &bw,
                    format!("bone +0x46 parent {mirror} != parent array {pi}"),
                );
            }
            let idx = m.u16(b + 0x48)?;
            if idx as i64 != i {
                m.err(
                    "skeleton.index",
                    &bw,
                    format!("bone +0x48 index {idx} != {i}"),
                );
            }
            if let Some(nm) = &name {
                let jh = joaat(nm);
                if jh != hash {
                    m.err(
                        "skeleton.name_hash",
                        &bw,
                        format!(
                            "joaat({})=0x{jh:08X} != stored 0x{hash:08X}",
                            py_repr_str(nm)
                        ),
                    );
                }
            }
            let p: Vec<f64> = rot.iter().map(|x| x * x).collect();
            let norm = ((p[0] + p[2]) + (p[1] + p[3])).sqrt();
            if !rot.iter().all(|x| x.is_finite()) || (norm - 1.0).abs() > 1e-3 {
                let r: Vec<f64> = rot.iter().map(|&x| np_round4(x)).collect();
                m.err(
                    "skeleton.quaternion",
                    &bw,
                    format!("rotation {} not a unit quaternion", float_list(&r)),
                );
            }
            sk.bones.push(Bone { name, hash, tag });
        }
        let roots: Vec<i64> = (0..nn).filter(|&i| parents[i as usize] == -1).collect();
        if roots.first() != Some(&0) {
            m.err(
                "skeleton.root",
                &w,
                format!(
                    "bone 0 is not a root (roots {})",
                    int_list(&roots[..roots.len().min(4)])
                ),
            );
        }
        if let (Some(tm), true) = (tm, cap != 0) {
            m.claim('V', tm, 8 * cap, "tag_map", &format!("{w}.tag_map"));
            if cnt != 2 * nn {
                m.err(
                    "skeleton.tag_count",
                    &w,
                    format!("tag map count {cnt} != 2 x bones {}", 2 * nn),
                );
            }
            let table: Vec<(u32, u32)> = (0..cap)
                .map(|j| Ok((m.u32(tm + 8 * j)?, m.u32(tm + 8 * j + 4)?)))
                .collect::<PyResult<_>>()?;
            let used = table
                .iter()
                .filter(|&&(kk, v)| !(kk == 0xFFFF_FFFF && v == 0))
                .count() as i64;
            if used != cnt {
                m.err(
                    "skeleton.tag_used",
                    &w,
                    format!("{used} occupied buckets != count {cnt}"),
                );
            }
            // The game looks for a missing bone until it meets a free bucket.
            if used == cap {
                m.err("skeleton.tag_full", &w, "no free bucket: looking up a missing bone never ends");
            }
            let lookup = |key: u32| -> Option<u32> {
                let mut j = key as i64 % cap;
                for _ in 0..cap {
                    let (kk, v) = table[j as usize];
                    if kk == 0xFFFF_FFFF && v == 0 {
                        return None;
                    }
                    if kk == key {
                        return Some(v);
                    }
                    j = (j + 1) % cap;
                }
                None
            };
            for i in 0..sk.bones.len() {
                let bn = &sk.bones[i];
                for (key, what) in [(bn.tag as u32, "tag"), (bn.hash, "hash")] {
                    let got = lookup(key);
                    if got == Some(i as u32) {
                        continue;
                    }
                    if what == "tag" {
                        if let Some(g) = got {
                            let other = sk.bones.get(g as usize).ok_or_else(|| {
                                PyErr::new("IndexError", "list index out of range")
                            })?;
                            if other.tag as u32 == key {
                                continue;
                            }
                        }
                    }
                    let gs = got.map(|g| g.to_string()).unwrap_or_else(|| "None".into());
                    m.err(
                        "skeleton.tag_map",
                        &format!("{w}.bone{i}"),
                        format!("{what} 0x{key:X} maps to {gs}, expected {i}"),
                    );
                }
            }
        }
        for (i, bn) in sk.bones.iter().enumerate() {
            let Some(name) = &bn.name else { continue };
            if name.is_empty() {
                continue;
            }
            let want = if i == 0 { 0 } else { bone_tag_formula(name)? };
            if bn.tag as u32 != want {
                m.err(
                    "skeleton.tag_formula",
                    &format!("{w}.bone{i}"),
                    format!(
                        "tag 0x{:X} != formula 0x{want:X} for {}",
                        bn.tag,
                        py_repr_str(name)
                    ),
                );
            }
        }
        Ok(sk)
    }

    // ------------------------------------------------------------- LOD / model / geometry
    fn lod(&mut self, lp: i64, w: &str, nsh: usize, dr: &Drawable) -> PyResult<Vec<Rc<Model>>> {
        self.m.claim('V', lp, 0x10, "lod", w);
        let n = self.m.u16(lp + 8)? as i64;
        if n == 0 {
            self.m.err("lod.empty", w, "model count 0");
            return Ok(vec![]);
        }
        let Some(arr) = self
            .m
            .ptr(lp, w, "model_array", opts().req(true).size(8 * n))?
        else {
            return Ok(vec![]);
        };
        let mut out = vec![];
        let ptrs = self.ptr_array(arr, n, &format!("{w}.models"), "model", true)?;
        for (i, p) in ptrs.into_iter().enumerate() {
            if let Some(p) = p {
                let mw = format!("{w}.model{i}");
                if let Some(mo) = once!(self, c_model, p, Rc::new(self.model(p, &mw, nsh, dr)?)) {
                    out.push(mo);
                }
            }
        }
        Ok(out)
    }

    fn model(&mut self, mo: i64, w: &str, nsh: usize, dr: &Drawable) -> PyResult<Model> {
        let m = &mut self.m;
        m.claim('V', mo, 0x30, "model", w);
        let (n, npal) = (m.u16(mo + 0x10)? as i64, m.u16(mo + 0x14)? as i64);
        let mut md = Model::default();
        if n == 0 {
            m.err("model.empty", w, "geometry count 0");
            return Ok(md);
        }
        let garr = m.ptr(mo + 0x08, w, "geometry_array", opts().req(true).size(8 * n))?;
        let si = m.ptr(
            mo + 0x20,
            w,
            "shader_index_array",
            opts().size(2 * n).align(2),
        )?;
        if let Some(si) = si {
            m.claim('V', si, 2 * n, "shader_index[]", w);
            md.shader_index = (0..n).map(|i| m.u16(si + 2 * i)).collect::<PyResult<_>>()?;
        } else {
            md.shader_index = vec![0; n as usize];
        }
        for (i, &x) in md.shader_index.iter().enumerate() {
            if x as usize >= nsh {
                m.err(
                    "model.shader_index",
                    w,
                    format!("geometry {i} uses shader {x} >= shader count {nsh}"),
                );
            }
        }
        let materials: HashSet<u16> = md.shader_index.iter().copied().collect();
        if materials.len() < md.shader_index.len() {
            m.warn(
                "model.shared_material",
                w,
                format!("{n} geometries use {} materials (native models use each once)", materials.len()),
            );
        }
        if npal != 0 {
            let skel = dr.skeleton.clone();
            let hs: HashSet<u32> = skel
                .as_ref()
                .map(|s| s.bones.iter().map(|b| b.hash).collect())
                .unwrap_or_default();
            let pal = m.ptr(
                mo + 0x28,
                w,
                "bone_palette",
                opts().req(true).size((4 * npal).min(0x90 * n)).align(4),
            )?;
            if let Some(pal) = pal {
                let mut probe = vec![];
                for i in 0..npal.min(8) {
                    if m.ok('V', pal + 4 * i, 4) {
                        probe.push(m.u32(pal + 4 * i)?);
                    }
                }
                let mask_form = !hs.is_empty()
                    && Some(npal) == skel.as_ref().map(|s| s.count as i64)
                    && !probe.iter().any(|&h| h != 0 && hs.contains(&h));
                if mask_form {
                    m.claim('V', pal, 0x90 * n, "bone_mask[]", w);
                    for gi in 0..n {
                        let mut bits = vec![];
                        for k in 0..36 {
                            let x = m.u32(pal + 0x90 * gi + 4 * k)?;
                            for b in 0..32 {
                                if x >> b & 1 != 0 {
                                    bits.push(32 * k + b);
                                }
                            }
                        }
                        if let Some(&last) = bits.last() {
                            if last >= npal {
                                m.err(
                                    "model.bone_mask",
                                    w,
                                    format!("geometry {gi} mask bit {last} >= bone count {npal}"),
                                );
                            }
                        }
                        if bits.first() != Some(&0) {
                            m.warn(
                                "model.bone_mask",
                                w,
                                format!("geometry {gi} mask lacks bone 0 (every native has it)"),
                            );
                        }
                    }
                } else {
                    m.claim('V', pal, 4 * npal, "bone_palette", w);
                    md.palette = (0..npal)
                        .map(|i| m.u32(pal + 4 * i))
                        .collect::<PyResult<_>>()?;
                    let miss = md.palette.iter().filter(|h| !hs.contains(h)).count();
                    if !hs.is_empty() && miss != 0 {
                        m.info(
                            "model.palette_unresolved",
                            w,
                            format!("{miss} palette hashes not in skeleton"),
                        );
                    }
                }
            }
        }
        let Some(garr) = garr else { return Ok(md) };
        let ptrs = self.ptr_array(garr, n, &format!("{w}.geoms"), "geometry", true)?;
        for (i, p) in ptrs.into_iter().enumerate() {
            let Some(p) = p else {
                md.geometries.push(Geom {
                    null: true,
                    ..Default::default()
                });
                continue;
            };
            let gw = format!("{w}.geom{i}");
            let mut g = self.geometry(p, &gw, &md, dr)?;
            g.shader = md.shader_index.get(i).copied().unwrap_or(0);
            self.check_slots(&g, dr, &gw);
            g.positions = None;
            g.normals = None;
            g.indices = None;
            md.geometries.push(g);
        }
        Ok(md)
    }

    fn check_slots(&mut self, g: &Geom, dr: &Drawable, w: &str) {
        let (Some(reg), Some(slots)) = (self.registry, &g.slot_set) else {
            return;
        };
        let Some(Some(sh)) = dr.shaders.get(g.shader as usize) else {
            return;
        };
        let Some(r) = reg.get(&format!("{:08x}", sh.hash)) else {
            return;
        };
        let have: BTreeSet<i64> = slots.iter().map(|&x| x as i64).collect();
        let req: BTreeSet<i64> = r.required_slots.iter().copied().collect();
        let miss: Vec<i64> = req.difference(&have).copied().collect();
        if !miss.is_empty() {
            self.m.err(
                "vertex.missing_required_slot",
                w,
                format!(
                    "shader 0x{:08X} geometry lacks slots {} present on every native geometry",
                    sh.hash,
                    int_list(&miss)
                ),
            );
        }
        let seen: BTreeSet<i64> = r.seen_slots.iter().copied().collect();
        let extra: Vec<i64> = have.difference(&seen).copied().collect();
        if !extra.is_empty() {
            self.m.warn(
                "vertex.unseen_slot",
                w,
                format!(
                    "slots {} never seen with shader 0x{:08X}",
                    int_list(&extra),
                    sh.hash
                ),
            );
        }
    }

    fn buffer_object(&mut self, b: i64, w: &str, want: u32) -> PyResult<(Option<i64>, i64)> {
        let m = &mut self.m;
        let (words, esz, _flags, typ) = (
            m.u32(b + 8)? as i64,
            m.u16(b + 0xC)? as i64,
            m.u16(b + 0xE)?,
            m.u32(b + 0x10)?,
        );
        if typ != want {
            m.err(
                "buffer.type",
                w,
                format!("buffer type 0x{typ:X}, expected 0x{want:X}"),
            );
        }
        if esz != 4 {
            m.err(
                "buffer.element_size",
                w,
                format!("element size {esz}, expected 4"),
            );
        }
        let size = words * esz;
        let g = m.ptr(
            b + 0x18,
            w,
            "gpu_data",
            opts()
                .req(true)
                .space(Some('P'))
                .size(size.max(1))
                .align(16),
        )?;
        Ok((g, size))
    }

    fn geometry(&mut self, g: i64, w: &str, md: &Model, dr: &Drawable) -> PyResult<Geom> {
        let mut gm = Geom::default();
        self.m.claim('V', g, 0x50, "geometry", w);
        let vbo = self.m.ptr(
            g + 0x08,
            w,
            "vertex_buffer",
            opts().req(true).size(0x50).align(16),
        )?;
        let hold = self.m.ptr(
            g + 0x40,
            w,
            "meshlet_holder",
            opts().req(true).size(0x10).align(16),
        )?;
        let (Some(vbo), Some(hold)) = (vbo, hold) else {
            return Ok(gm);
        };
        let (wv, wh) = (format!("{w}.vbo"), format!("{w}.holder"));
        self.m.claim('V', vbo, 0x50, "vertex_buffer_object", &wv);
        self.m.claim('V', hold, 0x10, "meshlet_holder", &wh);
        let (vb, vsize) = self.buffer_object(vbo, &wv, 0x1601)?;
        let decl_off = self.m.ptr(
            vbo + 0x40,
            &wv,
            "vertex_declaration",
            opts().req(true).size(0x140).align(16),
        )?;
        let decl = match decl_off {
            Some(d) => self.declaration(d, &format!("{w}.decl"))?,
            None => None,
        };
        let mbo = self.m.ptr(
            hold,
            &wh,
            "meshlet_buffer",
            opts().req(true).size(0x20).align(16),
        )?;
        if let Some(mb) = mbo {
            if mb != vbo {
                self.m
                    .claim('V', mb, 0x20, "meshlet_buffer_object", &format!("{w}.mbo"));
            }
        }
        let Some(vb) = vb else { return Ok(gm) };
        self.m
            .claim('P', vb, vsize, "vertex_block", &format!("{w}.vertices"));
        self.vertex_block(vb, vsize, w, md, dr, decl.as_ref(), &mut gm)?;
        let Some(mbo) = mbo else { return Ok(gm) };
        let (mb, msize) = self.buffer_object(mbo, &format!("{w}.mbo"), 0x1380)?;
        let Some(mb) = mb else { return Ok(gm) };
        self.m
            .claim('P', mb, msize, "meshlet_block", &format!("{w}.meshlets"));
        self.meshlets(mb, msize, gm.vertex_count.unwrap_or(0), w, &mut gm)?;
        if let (Some(ix), Some(n), Some(p)) = (&gm.indices, &gm.normals, &gm.positions) {
            if ix.len() >= 8 {
                self.winding(ix, n, p, w);
            }
        }
        let ntri = self.m.u16(hold + 0x0A)?;
        if let Some(tc) = gm.triangle_count {
            if ntri as u32 != (tc & 0xFFFF) {
                self.m.err(
                    "geometry.holder_tris",
                    w,
                    format!("holder triangle count {ntri} != meshlet block {tc}"),
                );
            }
        }
        Ok(gm)
    }

    fn winding(&mut self, ix: &[[usize; 3]], n: &[[f64; 3]], p: &[[f64; 3]], w: &str) {
        let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        let fns: Vec<[f64; 3]> = ix
            .iter()
            .map(|t| {
                let a = sub(p[t[1]], p[t[0]]);
                let b = sub(p[t[2]], p[t[0]]);
                [
                    a[1] * b[2] - a[2] * b[1],
                    a[2] * b[0] - a[0] * b[2],
                    a[0] * b[1] - a[1] * b[0],
                ]
            })
            .collect();
        let mut agree = 0usize;
        for (t, f) in ix.iter().zip(&fns) {
            let mut mean = [0.0; 3];
            for (k, mk) in mean.iter_mut().enumerate() {
                *mk = (n[t[0]][k] + n[t[1]][k] + n[t[2]][k]) / 3.0;
            }
            let d = f[0] * mean[0] + f[1] * mean[1] + f[2] * mean[2];
            if d > 0.0 {
                agree += 1;
            }
        }
        let wa = agree as f64 / ix.len() as f64;
        if wa < 0.75 {
            self.m.err(
                "geometry.winding",
                w,
                format!("only {wa:.2} of triangles wind consistently with their normals"),
            );
        }
        let mut vf = vec![[0.0f64; 3]; p.len()];
        for k in 0..3 {
            for (t, f) in ix.iter().zip(&fns) {
                let v = &mut vf[t[k]];
                v[0] += f[0];
                v[1] += f[1];
                v[2] += f[2];
            }
        }
        let mut cos = vec![];
        for (v, nn) in vf.iter().zip(n) {
            let ln = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            if ln > 1e-12 {
                cos.push(v[0] / ln * nn[0] + v[1] / ln * nn[1] + v[2] / ln * nn[2]);
            }
        }
        if !cos.is_empty() {
            let med = median(&mut cos);
            if med < 0.6 {
                self.m.err(
                    "geometry.normal_agreement",
                    w,
                    format!("stored normals disagree with geometry (median cosine {med:.2}; native minimum 0.74, threshold 0.6)"),
                );
            }
        }
    }

    fn declaration(&mut self, d: i64, w: &str) -> PyResult<Option<Decl>> {
        let m = &mut self.m;
        m.claim('V', d, 0x140, "vertex_declaration", w);
        if !m.ok('V', d, 0x140) {
            return Ok(None);
        }
        let du = d as usize;
        let mut channels = vec![];
        for k in 0..52 {
            let off = u32::from_le_bytes(m.v[du + 4 * k..du + 4 * k + 4].try_into().unwrap());
            let size = m.v[du + 0xD0 + k];
            let typ = m.v[du + 0x104 + k];
            if typ != 0 {
                channels.push((k, (off, size, typ)));
            }
        }
        let pk = m.u64(d + 0x138)?;
        if pk & 1 == 0 {
            m.err("decl.soa", w, "structure-of-arrays bit clear");
        }
        let total: i64 = channels.iter().map(|c| c.1 .1 as i64).sum();
        if total != ((pk >> 2) & 0xFF) as i64 {
            m.err(
                "decl.vertex_size",
                w,
                format!("channel sizes sum {total} != stated {}", (pk >> 2) & 0xFF),
            );
        }
        Ok(Some(Decl {
            channels,
            count: pk >> 10,
        }))
    }

    #[allow(clippy::too_many_arguments)]
    fn vertex_block(
        &mut self,
        vb: i64,
        vsize: i64,
        w: &str,
        md: &Model,
        dr: &Drawable,
        decl: Option<&Decl>,
        out: &mut Geom,
    ) -> PyResult<()> {
        let m = &mut self.m;
        if vsize < 0x80 {
            m.err(
                "vertex.size",
                w,
                format!("vertex block of {vsize} bytes is smaller than its header"),
            );
            return Ok(());
        }
        let words: Vec<u32> = (0..23)
            .map(|i| rd_u32(&m.p, vb + 4 * i))
            .collect::<PyResult<_>>()?;
        if words[0] != 0x4042 && words[0] != 0x3063 {
            m.err(
                "vertex.position_word",
                w,
                format!("position word 0x{:X} not 0x4042/0x3063", words[0]),
            );
            return Ok(());
        }
        if rd_u32(&m.p, vb + 0x5C)? != 0x200 {
            m.err("vertex.header_0x5c", w, "vertex header +0x5C != 0x200");
        }
        let mut slots: Vec<(u32, (i64, u32))> = vec![];
        for i in 1..23u32 {
            let x = words[i as usize];
            if x != 0 {
                slots.push((i, ((x >> 8) as i64 * 2, x & 0xFF)));
            }
        }
        let slot = |i: u32| slots.iter().find(|s| s.0 == i).map(|s| s.1);
        let pos_off: i64 = if words[0] == 0x4042 { 0x80 } else { 0x60 };
        let pos_sz: i64 = if words[0] == 0x4042 { 8 } else { 12 };
        if slots.is_empty() {
            m.err("vertex.no_slots", w, "no attribute slots");
            return Ok(());
        }
        let lowest = slots.iter().map(|s| s.1 .0).min().unwrap();
        if (lowest - pos_off).rem_euclid(pos_sz) != 0 || lowest <= pos_off {
            m.err(
                "vertex.count",
                w,
                format!(
                    "lowest slot offset {} gives no whole vertex count",
                    hex(lowest)
                ),
            );
            return Ok(());
        }
        let nv = ((lowest - pos_off) / pos_sz) as usize;
        out.vertex_count = Some(nv);
        let mut dsize: HashMap<u32, i64> = HashMap::new();
        if let Some(decl) = decl {
            let ch = &decl.channels;
            if decl.count != nv as u64 {
                m.err(
                    "decl.count",
                    w,
                    format!(
                        "declaration vertex count {} != slot-table count {nv}",
                        decl.count
                    ),
                );
            }
            let mut stated: Vec<(u32, (i64, Option<u32>))> = vec![(0, (pos_off, None))];
            stated.extend(slots.iter().map(|&(i, (o, f))| (i, (o, Some(f)))));
            let mut hit = BTreeSet::new();
            for (i, (o, f)) in stated {
                let c = ch.iter().find(|c| c.1 .0 as i64 == o);
                let Some(&(k, (_, sz, _))) = c else {
                    m.err(
                        "decl.slot_unmatched",
                        w,
                        format!(
                            "slot {i} offset {} is not a declared channel offset",
                            hex(o)
                        ),
                    );
                    continue;
                };
                hit.insert(k);
                dsize.insert(i, sz as i64);
                if let Some(f) = f {
                    if f != 0 && fmt_size(f) != sz as i64 {
                        m.err(
                            "decl.slot_size",
                            w,
                            format!(
                                "slot {i} format 0x{f:02X} size {} != declared {sz}",
                                fmt_size(f)
                            ),
                        );
                    }
                }
            }
            let all: BTreeSet<usize> = ch.iter().map(|c| c.0).collect();
            if hit != all {
                let miss: Vec<usize> = all.difference(&hit).copied().collect();
                m.err(
                    "decl.channel_unmatched",
                    w,
                    format!("declared channels {} have no slot", int_list(&miss)),
                );
            }
        }
        let mut order = slots.clone();
        order.sort_by_key(|s| s.1 .0);
        let mut prev_end = pos_off + nv as i64 * pos_sz;
        for &(i, (o, f)) in &order {
            let sz = match dsize.get(&i) {
                Some(&s) if s != 0 => s,
                _ => fmt_size(f),
            };
            if sz == 0 {
                m.err(
                    "vertex.format",
                    w,
                    format!("slot {i} format 0x{f:02X} has size 0"),
                );
                continue;
            }
            if o < prev_end {
                m.err(
                    "vertex.stream_overlap",
                    w,
                    format!(
                        "slot {i} stream at {} overlaps previous (ends {})",
                        hex(o),
                        hex(prev_end)
                    ),
                );
            } else if o != (prev_end + 3) & !3 {
                m.err(
                    "vertex.stream_gap",
                    w,
                    format!(
                        "slot {i} stream at {} does not follow previous end {} (rounded to 4)",
                        hex(o),
                        hex(prev_end)
                    ),
                );
            }
            let end = o + nv as i64 * sz;
            if end > vsize {
                m.err(
                    "vertex.stream_oob",
                    w,
                    format!(
                        "slot {i} stream ends {} > block size {}",
                        hex(end),
                        hex(vsize)
                    ),
                );
            }
            prev_end = prev_end.max(end);
        }
        if vsize - prev_end >= 16 {
            m.warn(
                "vertex.slack",
                w,
                format!("{} unused bytes after last stream", vsize - prev_end),
            );
        }
        let mut ss: Vec<u32> = slots.iter().map(|s| s.0).collect();
        ss.sort();
        out.slot_set = Some(ss);
        if m.errors_in(w, "vertex.") {
            return Ok(());
        }
        let p = &m.p;
        let pos: Vec<[f64; 3]> = if words[0] == 0x4042 {
            let (pos, k) = decode_positions(p, vb, nv)?;
            match pos {
                Some(x) => x,
                None => {
                    m.err("vertex.axis_code", w, format!("axis code {k} not in 0..2"));
                    return Ok(());
                }
            }
        } else {
            let o = frombuffer_check(p, vb + 0x60, 3 * nv, 4)?;
            (0..nv)
                .map(|i| {
                    let f = |k: usize| {
                        f32::from_le_bytes(
                            p[o + 12 * i + 4 * k..o + 12 * i + 4 * k + 4]
                                .try_into()
                                .unwrap(),
                        ) as f64
                    };
                    [f(0), f(1), f(2)]
                })
                .collect()
        };
        if !pos.iter().all(|v| v.iter().all(|x| x.is_finite())) {
            m.err("vertex.position_nan", w, "non-finite positions");
            return Ok(());
        }
        let mut lo = pos[0];
        let mut hi = pos[0];
        for v in &pos[1..] {
            for k in 0..3 {
                lo[k] = np_min(lo[k], v[k]);
                hi[k] = np_max(hi[k], v[k]);
            }
        }
        out.bbox = Some((lo, hi));
        out.positions = Some(pos);
        if let Some((o, 0x21)) = slot(2) {
            let at = frombuffer_check(p, vb + o, nv, 4)?;
            let words: Vec<u32> = (0..nv)
                .map(|i| u32::from_le_bytes(p[at + 4 * i..at + 4 * i + 4].try_into().unwrap()))
                .collect();
            out.normals = Some(oct_normals(&words));
        }
        for (name, sl) in [("uv0", 3u32), ("uv1", 4), ("uv2", 14), ("uv3", 15)] {
            if let Some((o, f)) = slot(sl) {
                if f == 0x28 {
                    frombuffer_check(p, vb + o, 2 * nv, 2)?;
                } else if f == 0x42 {
                    frombuffer_check(p, vb + o, 2 * nv, 4)?;
                } else {
                    m.issues.push(Issue::new(
                        "warn",
                        "vertex.uv_format",
                        w,
                        format!("{name} format 0x{f:02X} not decoded"),
                    ));
                }
            }
        }
        let nb = if !md.palette.is_empty() {
            md.palette.len() as i64
        } else {
            dr.skeleton.as_ref().map(|s| s.count as i64).unwrap_or(0)
        };
        for sl in [8u32, 9] {
            let Some((o, f)) = slot(sl) else { continue };
            let rd = |count: usize, item: usize| -> PyResult<Vec<i64>> {
                let at = frombuffer_check(p, vb + o, count, item)?;
                Ok((0..count)
                    .map(|i| {
                        let b = &p[at + item * i..at + item * (i + 1)];
                        match item {
                            1 => b[0] as i64,
                            2 => u16::from_le_bytes([b[0], b[1]]) as i64,
                            _ => (u32::from_le_bytes(b.try_into().unwrap()) & 0xFF) as i64,
                        }
                    })
                    .collect())
            };
            let idx = match f {
                0x00 if dsize.get(&sl).copied().unwrap_or(1) == 2 => rd(nv, 2)?,
                0x00 => rd(nv, 1)?,
                0x4A => rd(4 * nv, 2)?,
                0x25 => rd(4 * nv, 1)?,
                0x8C => rd(4 * nv, 4)?,
                _ => {
                    m.issues.push(Issue::new(
                        "info",
                        "vertex.index_format",
                        w,
                        format!("blend index slot {sl} format 0x{f:02X} not decoded"),
                    ));
                    continue;
                }
            };
            if let Some(&mx) = idx.iter().max() {
                if nb != 0 && mx >= nb {
                    m.issues.push(Issue::new(
                        "error",
                        "vertex.blend_index",
                        w,
                        format!("blend index {mx} >= bones/palette {nb}"),
                    ));
                }
            }
        }
        Ok(())
    }

    fn meshlets(
        &mut self,
        mb: i64,
        msize: i64,
        nv: usize,
        w: &str,
        out: &mut Geom,
    ) -> PyResult<()> {
        let m = &mut self.m;
        if msize < 12 {
            m.err("meshlet.size", w, "meshlet block too small");
            return Ok(());
        }
        let (h0, ntri, nlist) = (
            rd_u32(&m.p, mb)?,
            rd_u32(&m.p, mb + 4)?,
            rd_u32(&m.p, mb + 8)?,
        );
        let nm = (h0 & 0xFFFF) as usize;
        out.triangle_count = Some(ntri);
        if h0 & 0x8000_0000 == 0 {
            m.err(
                "meshlet.header",
                w,
                format!("header 0x{h0:08X} lacks bit 31"),
            );
        }
        let limit = crate::geometry::meshlets::MAX_START as u32;
        if ntri > limit || nlist > limit {
            m.err(
                "meshlet.start_range",
                w,
                format!("{ntri} triangles / {nlist} list entries: meshlet starts only reach {limit}"),
            );
        }
        let need = 12 + 16 * nm as i64 + 4 * ntri as i64 + 2 * nlist as i64;
        if need > msize {
            m.err(
                "meshlet.extent",
                w,
                format!("meshlet block needs {need} bytes, buffer is {msize}"),
            );
            return Ok(());
        }
        if nm == 0 || ntri == 0 {
            m.err(
                "meshlet.empty",
                w,
                format!("{nm} meshlets / {ntri} triangles"),
            );
            return Ok(());
        }
        let (ntri, nlist) = (ntri as usize, nlist as usize);
        let p = &m.p;
        let mlo = frombuffer_check(p, mb + 12, 4 * nm, 4)?;
        let tro = frombuffer_check(p, mb + 12 + 16 * nm as i64, ntri, 4)?;
        let lso = frombuffer_check(p, mb + 12 + 16 * nm as i64 + 4 * ntri as i64, nlist, 2)?;
        let u32at = |o: usize| u32::from_le_bytes(p[o..o + 4].try_into().unwrap()) as i64;
        let ml0: Vec<i64> = (0..nm).map(|i| u32at(mlo + 16 * i)).collect();
        let ml1: Vec<i64> = (0..nm).map(|i| u32at(mlo + 16 * i + 4)).collect();
        let tris: Vec<i64> = (0..ntri).map(|i| u32at(tro + 4 * i)).collect();
        let lst: Vec<i64> = (0..nlist)
            .map(|i| u16::from_le_bytes([p[lso + 2 * i], p[lso + 2 * i + 1]]) as i64)
            .collect();
        let mv: Vec<i64> = ml0.iter().map(|x| (x & 0x7F) + 1).collect();
        let mt: Vec<i64> = ml0.iter().map(|x| ((x >> 7) & 0x7F) + 1).collect();
        let mut vo: Vec<i64> = ml1.iter().map(|x| x & 0xFFFF).collect();
        let mut to: Vec<i64> = ml1.iter().map(|x| x >> 16).collect();
        for arr in [&mut vo, &mut to] {
            let mut add = 0;
            for i in 1..nm {
                if arr[i] + add < arr[i - 1] {
                    add += 0x10000;
                }
                arr[i] += add;
            }
        }
        let tsum: i64 = mt.iter().sum();
        if tsum != ntri as i64 {
            m.err(
                "meshlet.triangle_sum",
                w,
                format!("meshlet triangle counts sum {tsum} != {ntri}"),
            );
        }
        let mut acc = 0;
        let mut contiguous = true;
        for i in 0..nm {
            if to[i] != acc {
                contiguous = false;
            }
            acc += mt[i];
        }
        if !contiguous {
            m.err(
                "meshlet.triangle_offsets",
                w,
                "meshlet triangle offsets not contiguous",
            );
        }
        if (0..nm).any(|i| vo[i] + mv[i] > nlist as i64) {
            m.err(
                "meshlet.list_range",
                w,
                "meshlet vertex range exceeds vertex list",
            );
        }
        let lmax = lst.iter().copied().max();
        if lst.iter().any(|&x| x >= nv.max(1) as i64) || nv == 0 {
            m.err(
                "meshlet.list_index",
                w,
                format!(
                    "vertex list index {} >= vertex count {nv}",
                    lmax.unwrap_or(-1)
                ),
            );
        }
        if m.errors_in(w, "meshlet.") {
            return Ok(());
        }
        // owner = np.repeat(arange(nm), mt): its length equals ntri here (triangle_sum passed)
        let owner: Vec<usize> = (0..nm)
            .flat_map(|i| std::iter::repeat_n(i, mt[i] as usize))
            .collect();
        let lim = |t: usize| mv[owner[t]];
        let bad: Vec<usize> = (0..ntri)
            .filter(|&t| {
                let x = tris[t];
                (x & 0x7F) >= lim(t) || ((x >> 7) & 0x7F) >= lim(t) || ((x >> 14) & 0x7F) >= lim(t)
            })
            .collect();
        if let Some(&j) = bad.first() {
            m.err(
                "meshlet.local_index",
                w,
                format!(
                    "{} triangles use a local index >= meshlet vertex count (first: triangle {j}, meshlet {})",
                    bad.len(),
                    owner[j]
                ),
            );
            return Ok(());
        }
        if !(0..ntri).all(|t| (tris[t] >> 21) == (owner[t] as i64 & 0x7FF)) {
            m.err(
                "meshlet.triangle_owner",
                w,
                "triangle high bits do not equal the owning meshlet index",
            );
        }
        let idx: Vec<[usize; 3]> = (0..ntri)
            .map(|t| {
                let base = vo[owner[t]];
                let x = tris[t];
                [
                    lst[(base + (x & 0x7F)) as usize] as usize,
                    lst[(base + ((x >> 7) & 0x7F)) as usize] as usize,
                    lst[(base + ((x >> 14) & 0x7F)) as usize] as usize,
                ]
            })
            .collect();
        let deg = idx
            .iter()
            .filter(|t| t[0] == t[1] || t[1] == t[2] || t[0] == t[2])
            .count();
        if deg != 0 {
            m.warn(
                "meshlet.degenerate",
                w,
                format!("{deg} degenerate triangles"),
            );
        }
        let mut used = vec![false; nv.max(1)];
        for t in &idx {
            for &v in t {
                used[v] = true;
            }
        }
        if nv != 0 && !used.iter().all(|&u| u) {
            let un = used.iter().filter(|&&u| !u).count();
            m.warn(
                "meshlet.unused_vertices",
                w,
                format!("{un} of {nv} vertices not referenced"),
            );
        }
        out.indices = Some(idx);
        Ok(())
    }
}

/// numpy minimum/maximum (NaN propagates; positions are finite here).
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

fn hex128(v: i128) -> String {
    if v < 0 {
        format!("0x-{:X}", -v)
    } else {
        format!("0x{v:X}")
    }
}

/// `np.median` of finite values (mean of the two middle values for an even count).
fn median(v: &mut [f64]) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    }
}
