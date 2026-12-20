//! Port of rageconv/physics/vi_fragment.py: GTA VI fragment physics independent semantic reader.
use crate::pyobj::{field, obj, FromValue, NotByte, ToValue};
use crate::skeleton::vi_skeleton::{arr_f32, f64s, nd_f32};
use crate::value::{Dict, Obj, Value};

pub const CPU_BASE: u64 = 0x5000_0000;
pub const NONE16: u16 = 0xFFFF;

pub const GROUP_HALF_NAMES: [(usize, &str); 6] = [
    (0x28, "strength"),
    (0x2A, "force_transmission_scale_up"),
    (0x2C, "force_transmission_scale_down"),
    (0x2E, "joint_stiffness"),
    (0x30, "min_damage_force"),
    (0x32, "damage_health"),
];

pub fn group_half_offsets() -> Vec<usize> {
    (0x28..0x70).step_by(2).filter(|o| ![0x60, 0x62, 0x68].contains(o)).collect()
}

/// Modal value of each +0x28..+0x70 slot over the 300 native groups.
pub fn native_group_tail() -> Vec<u8> {
    let hex = format!(
        "{}{}{}{}",
        "40560034003400004056d0630000000000 3c003800000000 00bc00bc000000bc00bc".replace(' ', ""),
        "003c".repeat(11),
        "ffff0000000040560000",
        "003c".repeat(3)
    );
    let b: Vec<u8> = (0..hex.len() / 2).map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap()).collect();
    assert_eq!(b.len(), 0x48);
    b
}
pub const NATIVE_CHILD_FLAGS: (u64, u64) = (0x3E, 0x20_07F3_3E40);

fn u16_at(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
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

/// IEEE half -> f64.
pub fn f16_to_f64(h: u16) -> f64 {
    crate::value::f16_to_f64(h)
}

/// `np.float16(v)` from a float64 (round to nearest even, single rounding).
pub fn f64_to_f16(v: f64) -> u16 {
    let bits = v.to_bits();
    let sign = ((bits >> 48) & 0x8000) as u16;
    let a = v.abs();
    if a.is_nan() {
        return sign | 0x7E00;
    }
    if a.is_infinite() {
        return sign | 0x7C00;
    }
    // largest finite half 65504; values >= 65520 round to inf
    if a >= 65520.0 {
        return sign | 0x7C00;
    }
    let min_normal = 2f64.powi(-14);
    if a < min_normal {
        // subnormal: units of 2^-24
        let q = a / 2f64.powi(-24);
        let r = crate::npcompat::round_half_even(q);
        return sign | (r as u16);
    }
    let e = a.log2().floor() as i32;
    let mut e = e;
    // guard against log2 rounding
    if 2f64.powi(e) > a {
        e -= 1;
    }
    if 2f64.powi(e + 1) <= a {
        e += 1;
    }
    let m = a / 2f64.powi(e) - 1.0; // [0,1)
    let mut mi = crate::npcompat::round_half_even(m * 1024.0) as u32;
    let mut ee = e + 15;
    if mi == 1024 {
        mi = 0;
        ee += 1;
    }
    if ee >= 31 {
        return sign | 0x7C00;
    }
    sign | ((ee as u16) << 10) | (mi as u16)
}

pub fn half_at(raw: &[u8], o: usize) -> f64 {
    f16_to_f64(u16_at(raw, o))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViGroup {
    pub bone: i64,
    pub bone_hash: i64,
    pub parent: i64,
    pub first_child_group: i64,
    pub child_group_count: i64,
    pub child_ends: [i64; 4],
    pub halfs: Vec<(usize, f64)>,
    pub flags0: u64,
    pub raw: Vec<u8>,
}
impl NotByte for ViGroup {}

impl ViGroup {
    pub fn children(&self) -> std::ops::Range<i64> {
        self.child_ends[0]..self.child_ends[1]
    }
    pub fn second_set(&self) -> std::ops::Range<i64> {
        self.child_ends[1]..self.child_ends[2]
    }
    pub fn param(&self, name: &str) -> Result<f64, String> {
        for (o, n) in GROUP_HALF_NAMES {
            if n == name {
                return Ok(self.halfs.iter().find(|(k, _)| *k == o).unwrap().1);
            }
        }
        Err(name.to_string())
    }
}

impl ToValue for ViGroup {
    fn to_value(&self) -> Value {
        let mut d = Dict::new();
        d.set("bone", self.bone);
        d.set("bone_hash", self.bone_hash);
        d.set("parent", self.parent);
        d.set("first_child_group", self.first_child_group);
        d.set("child_group_count", self.child_group_count);
        d.set("child_ends", Value::Tuple(self.child_ends.iter().map(|&x| Value::from(x)).collect()));
        let mut h = Dict::new();
        for &(o, v) in &self.halfs {
            h.set(Value::from(o), Value::Float(v));
        }
        d.set("halfs", Value::Dict(h));
        d.set("flags0", self.flags0);
        d.set("raw", Value::Bytes(self.raw.clone()));
        Value::Obj(Box::new(Obj { class: "ViGroup".into(), fields: d }))
    }
}
impl FromValue for ViGroup {
    fn from_value(v: &Value) -> Result<Self, String> {
        let o = obj(v, "ViGroup")?;
        let raw: Vec<u8> = field(o, "ViGroup", "raw")?;
        read_group(&raw)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViChild {
    pub rotation: [f32; 4],
    pub translation: [f32; 3],
    pub angular_inertia: [f32; 3],
    pub mass: f64,
    pub bound_offset: Option<i64>,
    pub type_flags: u64,
    pub include_flags: u64,
    pub group: i64,
    pub composite_index: i64,
    pub unk_1c: i64,
    pub raw: Vec<u8>,
}
impl NotByte for ViChild {}

impl ToValue for ViChild {
    fn to_value(&self) -> Value {
        let mut d = Dict::new();
        d.set("rotation", nd_f32(vec![4], &self.rotation));
        d.set("translation", nd_f32(vec![3], &self.translation));
        d.set("angular_inertia", nd_f32(vec![3], &self.angular_inertia));
        d.set("mass", self.mass);
        d.set("bound_offset", self.bound_offset);
        d.set("type_flags", self.type_flags);
        d.set("include_flags", self.include_flags);
        d.set("group", self.group);
        d.set("composite_index", self.composite_index);
        d.set("unk_1c", self.unk_1c);
        d.set("raw", Value::Bytes(self.raw.clone()));
        Value::Obj(Box::new(Obj { class: "ViChild".into(), fields: d }))
    }
}
impl FromValue for ViChild {
    fn from_value(v: &Value) -> Result<Self, String> {
        let o = obj(v, "ViChild")?;
        let raw: Vec<u8> = field(o, "ViChild", "raw")?;
        read_child(&raw)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViArchetype {
    pub name_offset: Option<i64>,
    pub bound_offset: Option<i64>,
    pub words_28: [u32; 6],
    pub angular_inertia: [f32; 3],
    pub mass: f64,
    pub inv_angular_inertia: [f32; 3],
    pub inv_mass: f64,
    pub gravity_factor: f64,
    pub max_speed: f64,
    pub max_ang_speed: f64,
    pub buoyancy_factor: f64,
    pub damping: [[f32; 4]; 6],
}
impl NotByte for ViArchetype {}

impl ToValue for ViArchetype {
    fn to_value(&self) -> Value {
        let mut d = Dict::new();
        d.set("name_offset", self.name_offset);
        d.set("bound_offset", self.bound_offset);
        d.set("words_28", Value::Tuple(self.words_28.iter().map(|&x| Value::from(x)).collect()));
        d.set("angular_inertia", nd_f32(vec![3], &self.angular_inertia));
        d.set("mass", self.mass);
        d.set("inv_angular_inertia", nd_f32(vec![3], &self.inv_angular_inertia));
        d.set("inv_mass", self.inv_mass);
        d.set("gravity_factor", self.gravity_factor);
        d.set("max_speed", self.max_speed);
        d.set("max_ang_speed", self.max_ang_speed);
        d.set("buoyancy_factor", self.buoyancy_factor);
        let flat: Vec<f32> = self.damping.iter().flatten().copied().collect();
        d.set("damping", nd_f32(vec![6, 4], &flat));
        Value::Obj(Box::new(Obj { class: "ViArchetype".into(), fields: d }))
    }
}
impl FromValue for ViArchetype {
    fn from_value(v: &Value) -> Result<Self, String> {
        let o = obj(v, "ViArchetype")?;
        let g = |k: &str| o.fields.get(k).cloned().unwrap_or(Value::None);
        let w = f64s(&g("words_28"))?;
        let dm = f64s(&g("damping"))?;
        let mut damping = [[0f32; 4]; 6];
        for i in 0..6 {
            for j in 0..4 {
                damping[i][j] = dm[4 * i + j] as f32;
            }
        }
        Ok(ViArchetype {
            name_offset: field(o, "ViArchetype", "name_offset")?,
            bound_offset: field(o, "ViArchetype", "bound_offset")?,
            words_28: [0, 1, 2, 3, 4, 5].map(|i| w[i] as u32),
            angular_inertia: arr_f32::<3>(&g("angular_inertia"))?,
            mass: field(o, "ViArchetype", "mass")?,
            inv_angular_inertia: arr_f32::<3>(&g("inv_angular_inertia"))?,
            inv_mass: field(o, "ViArchetype", "inv_mass")?,
            gravity_factor: field(o, "ViArchetype", "gravity_factor")?,
            max_speed: field(o, "ViArchetype", "max_speed")?,
            max_ang_speed: field(o, "ViArchetype", "max_ang_speed")?,
            buoyancy_factor: field(o, "ViArchetype", "buoyancy_factor")?,
            damping,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViPhysics {
    pub counts: [i64; 4],
    pub archetype: Option<ViArchetype>,
    pub groups: Vec<ViGroup>,
    pub children: Vec<ViChild>,
    pub cg: Option<[f32; 3]>,
    pub bsphere: Option<[f32; 4]>,
    pub root_flags_b8: i64,
    pub records: Vec<(usize, usize)>,
}
impl NotByte for ViPhysics {}

impl ToValue for ViPhysics {
    fn to_value(&self) -> Value {
        let mut d = Dict::new();
        d.set("counts", Value::Tuple(self.counts.iter().map(|&x| Value::from(x)).collect()));
        d.set("archetype", self.archetype.to_value());
        d.set("groups", self.groups.to_value());
        d.set("children", self.children.to_value());
        d.set("cg", self.cg.map(|c| nd_f32(vec![3], &c)).unwrap_or(Value::None));
        d.set("bsphere", self.bsphere.map(|c| nd_f32(vec![4], &c)).unwrap_or(Value::None));
        d.set("root_flags_b8", self.root_flags_b8);
        let mut r = Dict::new();
        for &(k, v) in &self.records {
            r.set(Value::from(k), Value::from(v));
        }
        d.set("records", Value::Dict(r));
        Value::Obj(Box::new(Obj { class: "ViPhysics".into(), fields: d }))
    }
}
impl FromValue for ViPhysics {
    fn from_value(v: &Value) -> Result<Self, String> {
        let o = obj(v, "ViPhysics")?;
        let g = |k: &str| o.fields.get(k).cloned().unwrap_or(Value::None);
        let c = f64s(&g("counts"))?;
        let cg = g("cg");
        let bs = g("bsphere");
        let recs = g("records");
        Ok(ViPhysics {
            counts: [c[0] as i64, c[1] as i64, c[2] as i64, c[3] as i64],
            archetype: field(o, "ViPhysics", "archetype")?,
            groups: field(o, "ViPhysics", "groups")?,
            children: field(o, "ViPhysics", "children")?,
            cg: if cg.is_none() { None } else { Some(arr_f32::<3>(&cg)?) },
            bsphere: if bs.is_none() { None } else { Some(arr_f32::<4>(&bs)?) },
            root_flags_b8: g("root_flags_b8").as_int().unwrap_or(0) as i64,
            records: recs
                .as_dict()
                .map(|d| d.iter().map(|(k, v)| (k.as_int().unwrap() as usize, v.as_int().unwrap() as usize)).collect())
                .unwrap_or_default(),
        })
    }
}

fn ptr(cpu: &[u8], o: usize) -> Result<Option<usize>, String> {
    let v = u64_at(cpu, o);
    if v == 0 {
        return Ok(None);
    }
    if !(CPU_BASE <= v && v < CPU_BASE + cpu.len() as u64) {
        return Err(format!("pointer {v:#x} at {o:#x} outside the CPU part"));
    }
    Ok(Some((v - CPU_BASE) as usize))
}

pub fn read_group(raw: &[u8]) -> Result<ViGroup, String> {
    let h = u32_at(raw, 0x08) as i64;
    let [bone, z12, first, parent, ncg] = [0, 1, 2, 3, 4].map(|i| u16_at(raw, 0x10 + 2 * i));
    let ends = [0, 1, 2, 3].map(|i| u16_at(raw, 0x1A + 2 * i) as i64);
    let u22 = u16_at(raw, 0x22);
    let u24 = u32_at(raw, 0x24);
    if u32_at(raw, 0x0C) != 0 || z12 != 0 {
        return Err("group zero words are set".into());
    }
    if u22 != NONE16 || u24 != 0xFFFF_FFFF {
        return Err("group +0x22/+0x24 are not all ones".into());
    }
    if (first == NONE16) != (ncg == 0) {
        return Err("group first child group and count disagree".into());
    }
    let halfs = group_half_offsets().into_iter().map(|o| (o, half_at(raw, o))).collect();
    Ok(ViGroup {
        bone: bone as i64,
        bone_hash: h,
        parent: if parent == NONE16 { -1 } else { parent as i64 },
        first_child_group: if first == NONE16 { -1 } else { first as i64 },
        child_group_count: ncg as i64,
        child_ends: ends,
        halfs,
        flags0: u64_at(raw, 0),
        raw: raw.to_vec(),
    })
}

pub fn read_child(raw: &[u8]) -> Result<ViChild, String> {
    let q = [0, 1, 2, 3].map(|i| f32_at(raw, 4 * i));
    let t = [0, 1, 2].map(|i| f32_at(raw, 0x10 + 4 * i));
    let ai = [0, 1, 2].map(|i| f32_at(raw, 0x20 + 4 * i));
    let m = f32_at(raw, 0x2C);
    let b = u64_at(raw, 0x30);
    let tf = u64_at(raw, 0x38);
    let inc = u64_at(raw, 0x40);
    let g = u16_at(raw, 0x48);
    let ci = u16_at(raw, 0x4A);
    let z = u32_at(raw, 0x4C);
    if z != 0 {
        return Err("child zero words are set".into());
    }
    // np.linalg.norm of a float32 4-vector: sqrt of the float32 dot ((p0+p2)+(p1+p3))
    let n = ((q[0] * q[0] + q[2] * q[2]) + (q[1] * q[1] + q[3] * q[3])).sqrt();
    if (n as f64 - 1.0).abs() > 1e-3 {
        return Err("child rotation is not a unit quaternion".into());
    }
    Ok(ViChild {
        rotation: q,
        translation: t,
        angular_inertia: ai,
        mass: m as f64,
        bound_offset: if b != 0 { Some(b as i64 - CPU_BASE as i64) } else { None },
        type_flags: tf,
        include_flags: inc,
        group: g as i64,
        composite_index: if ci == NONE16 { -1 } else { ci as i64 },
        unk_1c: u32_at(raw, 0x1C) as i64,
        raw: raw.to_vec(),
    })
}

pub fn read_archetype(cpu: &[u8], at: usize) -> Result<ViArchetype, String> {
    let a = &cpu[at..at + 0xD0];
    if a[..0x10].iter().any(|&x| x != 0) || u32_at(a, 0x10) != 2 || u32_at(a, 0x14) != 0 {
        return Err("archetype head is not the damped type 2".into());
    }
    let f = |o: usize, n: usize| -> Vec<f32> { (0..n).map(|i| f32_at(a, o + 4 * i)).collect() };
    let (i4, inv4, g4) = (f(0x40, 4), f(0x50, 4), f(0x60, 4));
    for k in 0..4 {
        if i4[k] != 0.0 && ((i4[k] * inv4[k]) as f64 - 1.0).abs() > 1e-3 {
            return Err("archetype inverse inertia/mass does not undo inertia/mass".into());
        }
    }
    let dm = f(0x70, 24);
    let mut damping = [[0f32; 4]; 6];
    for i in 0..6 {
        for j in 0..4 {
            damping[i][j] = dm[4 * i + j];
        }
    }
    Ok(ViArchetype {
        name_offset: ptr(cpu, at + 0x18)?.map(|x| x as i64),
        bound_offset: ptr(cpu, at + 0x20)?.map(|x| x as i64),
        words_28: [0, 1, 2, 3, 4, 5].map(|i| u32_at(a, 0x28 + 4 * i)),
        angular_inertia: [i4[0], i4[1], i4[2]],
        mass: i4[3] as f64,
        inv_angular_inertia: [inv4[0], inv4[1], inv4[2]],
        inv_mass: inv4[3] as f64,
        gravity_factor: g4[0] as f64,
        max_speed: g4[1] as f64,
        max_ang_speed: g4[2] as f64,
        buoyancy_factor: g4[3] as f64,
        damping,
    })
}

pub fn read_physics(cpu: &[u8]) -> Result<ViPhysics, String> {
    let counts = [0, 1, 2, 3].map(|i| u16_at(cpu, 0x30 + 2 * i) as i64);
    let (arch, groups, children) = (ptr(cpu, 0x10)?, ptr(cpu, 0x20)?, ptr(cpu, 0x28)?);
    if arch.is_none() != groups.is_none() || arch.is_none() != children.is_none() {
        return Err("archetype, groups and children are not all null or all set".into());
    }
    let mut out = ViPhysics { counts, ..Default::default() };
    out.cg = Some([0, 1, 2].map(|i| f32_at(cpu, 0x60 + 4 * i)));
    out.bsphere = Some([0, 1, 2, 3].map(|i| f32_at(cpu, 0x80 + 4 * i)));
    out.root_flags_b8 = u32_at(cpu, 0xB8) as i64;
    for slot in [0x38, 0x50, 0x58, 0x90, 0x98, 0xA0, 0xE8, 0xF0] {
        if let Some(p) = ptr(cpu, slot)? {
            out.records.push((slot, p));
        }
    }
    let arch = match arch {
        Some(a) => a,
        None => return Ok(out),
    };
    out.archetype = Some(read_archetype(cpu, arch)?);
    let (ng, nc) = (counts[2] as usize, counts[3] as usize);
    let (g, c) = (groups.unwrap(), children.unwrap());
    out.groups = (0..ng).map(|i| read_group(&cpu[g + 0x70 * i..g + 0x70 * i + 0x70])).collect::<Result<_, _>>()?;
    out.children = (0..nc).map(|i| read_child(&cpu[c + 0x50 * i..c + 0x50 * i + 0x50])).collect::<Result<_, _>>()?;
    Ok(out)
}

/// Semantic invariants measured on every native fragment.
pub fn check_physics(ph: &ViPhysics, bone_hashes: Option<&[i64]>) -> Vec<String> {
    let mut p = Vec::new();
    let arch = match &ph.archetype {
        Some(a) => a,
        None => return p,
    };
    let (ng, nc) = (ph.groups.len(), ph.children.len());
    if ph.counts[2] as usize != ng || ph.counts[3] as usize != nc {
        p.push("counts disagree with arrays".into());
    }
    let mut prev = 0i64;
    let mut kids = vec![0i64; ng];
    for (i, g) in ph.groups.iter().enumerate() {
        let e = g.child_ends;
        if e[0] != prev || !(e[0] <= e[1] && e[1] <= e[2] && e[2] == e[3]) {
            p.push(format!("group {i} child ranges do not ascend from the previous group"));
        }
        prev = e[2];
        if g.parent >= i as i64 {
            p.push(format!("group {i} parent does not come before it"));
        }
        if g.parent >= 0 {
            kids[g.parent as usize] += 1;
        }
        if let Some(h) = bone_hashes {
            if g.bone as usize >= h.len() || h[g.bone as usize] != g.bone_hash {
                p.push(format!("group {i} bone hash is not the hash of its bone"));
            }
        }
        if !g.raw.is_empty() {
            let v = u16_at(&g.raw, 0x68) as i64;
            if v != i as i64 && v != g.parent {
                p.push(format!("group {i} +0x68 is neither its index nor its parent"));
            }
        }
    }
    if prev != nc as i64 {
        p.push("group child ranges do not cover the children".into());
    }
    for (i, g) in ph.groups.iter().enumerate() {
        if g.child_group_count != kids[i] {
            p.push(format!("group {i} child group count {} != {}", g.child_group_count, kids[i]));
        }
        if g.child_group_count != 0 {
            for c in g.first_child_group..g.first_child_group + g.child_group_count {
                if c >= ng as i64 || ph.groups[c as usize].parent != i as i64 {
                    p.push(format!("group {i} child group {c} does not name it as parent"));
                }
            }
        }
    }
    if ph.groups.iter().filter(|g| g.parent < 0).count() as i64 != ph.counts[1] {
        p.push("root group count wrong".into());
    }
    let mut rank = 0i64;
    let mut mass = 0.0f64;
    for (gi, g) in ph.groups.iter().enumerate() {
        for ci in g.children() {
            let c = &ph.children[ci as usize];
            if c.group != gi as i64 || c.composite_index != rank {
                p.push(format!("child {ci} group/composite index inconsistent"));
            }
            rank += 1;
            mass += c.mass;
        }
        for ci in g.second_set() {
            let c = &ph.children[ci as usize];
            if c.group != gi as i64 || c.composite_index != -1 {
                p.push(format!("second-set child {ci} inconsistent"));
            }
        }
    }
    let m = arch.mass;
    if (mass - m).abs() > 1e-3 * m.max(1.0) {
        p.push(format!("children masses {mass:.3} do not sum to the archetype mass {m:.3}"));
    }
    p
}

