//! Port of rageconv/physics/fragment_translate.py: GTA V fragment physics -> GTA VI fragment physics records.
use crate::ir::{ConversionReport, Fragment};
use crate::npcompat::py_float_repr;
use crate::pyobj::{field, obj, FromValue, NotByte, ToValue};
use crate::skeleton::la::{self, M3, M4};
use crate::skeleton::translate::{Image, TranslatedSkeleton};
use crate::skeleton::vi_skeleton::{bind_worlds, f64s, m4_of_nd, py_repr_str, quat_to_matrix};
use crate::value::{Dict, Obj, Value};

use super::vi_fragment::{
    f16_to_f64, f64_to_f16, native_group_tail, read_archetype, read_child, read_group, ViChild, ViGroup, ViPhysics,
    NATIVE_CHILD_FLAGS, NONE16,
};

const SUB: &str = "fragment";
pub const NATIVE_ARCHETYPE_WORDS: [u32; 6] = [0x3F, 0, 0xFFFF_FFFF, 0xFFFF_FFFF, 0x10000, 0xFFFF];
pub const GROUP_FLOAT_MAP: [(&str, usize); 6] = [
    ("strength", 0x28),
    ("force_transmission_scale_up", 0x2A),
    ("force_transmission_scale_down", 0x2C),
    ("joint_stiffness", 0x2E),
    ("min_damage_force", 0x30),
    ("damage_health", 0x32),
];
pub const GROUP_V_DEFAULTS: [(&str, f64); 9] = [
    ("min_soft_angle1", -1.0),
    ("max_soft_angle1", 1.0),
    ("max_soft_angle2", 1.0),
    ("max_soft_angle3", 1.0),
    ("rotation_speed", 0.0),
    ("rotation_strength", 0.0),
    ("restoring_strength", 0.0),
    ("restoring_max_torque", 0.0),
    ("latch_strength", 0.0),
];
pub const HALF_MAX: f64 = 65504.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViPhysicsOut {
    pub physics: ViPhysics,
    pub group_remap: Vec<usize>,
    pub child_remap: Vec<usize>,
    pub glass_ids: Vec<(i64, usize)>,
    pub name: Option<String>,
}
impl NotByte for ViPhysicsOut {}

impl ToValue for ViPhysicsOut {
    fn to_value(&self) -> Value {
        let mut d = Dict::new();
        d.set("physics", self.physics.to_value());
        d.set("group_remap", self.group_remap.to_value());
        d.set("child_remap", self.child_remap.to_value());
        d.set("glass_ids", Value::List(self.glass_ids.iter()
            .map(|&(a, b)| Value::Tuple(vec![a.into(), b.into()])).collect()));
        d.set("name", self.name.clone());
        Value::Obj(Box::new(Obj { class: "ViPhysicsOut".into(), fields: d }))
    }
}
impl FromValue for ViPhysicsOut {
    fn from_value(v: &Value) -> Result<Self, String> {
        let o = obj(v, "ViPhysicsOut")?;
        let g = o.fields.get("glass_ids").cloned().unwrap_or(Value::List(vec![]));
        Ok(ViPhysicsOut {
            physics: field(o, "ViPhysicsOut", "physics")?,
            group_remap: field(o, "ViPhysicsOut", "group_remap")?,
            child_remap: field(o, "ViPhysicsOut", "child_remap")?,
            glass_ids: g.as_seq().unwrap_or(&[]).iter()
                .map(|t| (t.idx(0).as_int().unwrap() as i64, t.idx(1).as_int().unwrap() as usize)).collect(),
            name: field(o, "ViPhysicsOut", "name")?,
        })
    }
}

/// Group/child offsets of `serialize_physics` (Python dict {'name'?, 'archetype', 'groups', 'children'}).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PhysicsOffsets {
    pub name: Option<usize>,
    pub archetype: usize,
    pub groups: usize,
    pub children: usize,
}
impl ToValue for PhysicsOffsets {
    fn to_value(&self) -> Value {
        let mut d = Dict::new();
        if let Some(n) = self.name {
            d.set("name", n);
        }
        d.set("archetype", self.archetype);
        d.set("groups", self.groups);
        d.set("children", self.children);
        Value::Dict(d)
    }
}

/// numpy `str()` of a small 1-D float64 array (non-scientific layout, precision 8, decimal points aligned).
pub fn np_array_str(v: &[f64]) -> String {
    let parts: Vec<(String, String)> = v
        .iter()
        .map(|&x| {
            let r = la::py_round(x, 8);
            let s = py_float_repr(r);
            let (i, f) = s.split_once('.').unwrap_or((&s, ""));
            let f = if f == "0" { "" } else { f };
            (i.to_string(), f.to_string())
        })
        .collect();
    let wi = parts.iter().map(|p| p.0.len()).max().unwrap_or(0);
    let wf = parts.iter().map(|p| p.1.len()).max().unwrap_or(0);
    let items: Vec<String> = parts
        .iter()
        .map(|(i, f)| format!("{:>wi$}.{:<wf$}", i, f, wi = wi, wf = wf))
        .collect();
    format!("[{}]", items.join(" "))
}

fn half(v: f64, what: &str, report: &mut ConversionReport) -> [u8; 2] {
    let mut v = v;
    if !v.is_finite() || v.abs() > HALF_MAX {
        report.add("approximation", SUB, format!("{what} = {} does not fit float16; clamped", py_float_repr(v)));
        let x = if v.is_nan() { 0.0 } else { v };
        v = x.clamp(-HALF_MAX, HALF_MAX);
    }
    let h = f64_to_f16(v);
    let hf = f16_to_f64(h);
    if v != 0.0 && (hf - v).abs() > 1e-3 * v.abs() + 1e-4 {
        report.add("approximation", SUB,
                   format!("{what} = {} stored as float16 {}", py_float_repr(v), py_float_repr(hf)));
    }
    h.to_le_bytes()
}

fn bfs_order(parents: &[i64]) -> Result<Vec<usize>, String> {
    let n = parents.len();
    let mut keys: Vec<(i64, Vec<usize>)> = Vec::new();
    for (i, &p) in parents.iter().enumerate() {
        match keys.iter_mut().find(|(k, _)| *k == p) {
            Some(s) => s.1.push(i),
            None => keys.push((p, vec![i])),
        }
    }
    let kids = |p: i64| keys.iter().find(|(k, _)| *k == p).map(|(_, v)| v.clone()).unwrap_or_default();
    let mut order = kids(-1);
    let mut k = 0;
    while k < order.len() {
        let more = kids(order[k] as i64);
        order.extend(more);
        k += 1;
        if order.len() > n {
            break;
        }
    }
    if order.len() != n {
        return Err("fragment group hierarchy has a cycle or a dangling parent".into());
    }
    Ok(order)
}

fn valid_layout(parents: &[i64]) -> bool {
    // The game expects the groups without a parent before all others.
    if !parents.is_sorted_by_key(|&p| p >= 0) {
        return false;
    }
    for (i, &p) in parents.iter().enumerate() {
        if p >= i as i64 {
            return false;
        }
    }
    for g in 0..parents.len() {
        let ks: Vec<usize> = (0..parents.len()).filter(|&i| parents[i] == g as i64).collect();
        if !ks.is_empty() && ks != (ks[0]..ks[0] + ks.len()).collect::<Vec<_>>() {
            return false;
        }
    }
    true
}

/// Rotation matrix (column-vector convention) -> quaternion xyzw (w >= 0).
pub fn mat_to_quat(m: &M3) -> [f64; 4] {
    let t = m[0][0] + m[1][1] + m[2][2];
    let q = if t > 0.0 {
        let s = (t + 1.0).sqrt() * 2.0;
        [(m[2][1] - m[1][2]) / s, (m[0][2] - m[2][0]) / s, (m[1][0] - m[0][1]) / s, 0.25 * s]
    } else if m[0][0] > m[1][1] && m[0][0] > m[2][2] {
        let s = (1.0 + m[0][0] - m[1][1] - m[2][2]).sqrt() * 2.0;
        [0.25 * s, (m[0][1] + m[1][0]) / s, (m[0][2] + m[2][0]) / s, (m[2][1] - m[1][2]) / s]
    } else if m[1][1] > m[2][2] {
        let s = (1.0 + m[1][1] - m[0][0] - m[2][2]).sqrt() * 2.0;
        [(m[0][1] + m[1][0]) / s, 0.25 * s, (m[1][2] + m[2][1]) / s, (m[0][2] - m[2][0]) / s]
    } else {
        let s = (1.0 + m[2][2] - m[0][0] - m[1][1]).sqrt() * 2.0;
        [(m[0][2] + m[2][0]) / s, (m[1][2] + m[2][1]) / s, 0.25 * s, (m[1][0] - m[0][1]) / s]
    };
    let n = la::norm4(q);
    let q = q.map(|x| x / n);
    if q[3] >= 0.0 {
        q
    } else {
        q.map(|x| -x)
    }
}

fn raw_f64(raw: &Value, k: &str) -> Option<f64> {
    raw.get(k).and_then(|v| v.as_f64())
}

fn py_value_str(v: &Value) -> String {
    match v {
        Value::Float(f) => py_float_repr(*f),
        Value::Int(i) => i.to_string(),
        Value::Np(a) => py_float_repr(a.get_f64(0)),
        Value::None => "None".into(),
        other => crate::value::short(other),
    }
}

pub fn translate_fragment_physics(frag: &Fragment, tsk: &TranslatedSkeleton, report: Option<&mut ConversionReport>)
                                  -> Result<ViPhysicsOut, String> {
    let mut local_report = ConversionReport::default();
    let report: &mut ConversionReport = match report {
        Some(r) => r,
        None => &mut local_report,
    };
    let src_sk = frag.drawable.skeleton.as_ref()
        .ok_or("source fragment has no skeleton; group bones cannot be resolved")?;
    if frag.groups.is_empty() || frag.children.is_empty() {
        return Err("source fragment has no physics LOD groups/children".into());
    }
    let vbones = &tsk.skeleton.bones;
    let mut tag_to_src: Vec<(i64, usize)> = Vec::new();
    for (i, b) in src_sk.bones.iter().enumerate() {
        match tag_to_src.iter_mut().find(|(t, _)| *t == b.tag) {
            Some(s) => s.1 = i,
            None => tag_to_src.push((b.tag, i)),
        }
    }
    let worlds = bind_worlds(vbones)?;
    let (ng, nc) = (frag.groups.len(), frag.children.len());

    // ---- group order
    let parents: Vec<i64> = frag.groups.iter()
        .map(|g| if g.parent_index == 255 || g.parent_index == -1 { -1 } else { g.parent_index }).collect();
    for (i, &p) in parents.iter().enumerate() {
        if p >= ng as i64 {
            return Err(format!("group {i} parent {p} out of range"));
        }
    }
    let order: Vec<usize> = if valid_layout(&parents) {
        (0..ng).collect()
    } else {
        let o = bfs_order(&parents)?;
        report.add("info", SUB, "fragment groups re-ordered breadth-first (VI needs parents first, contiguous \
                   child groups); group_remap provided");
        o
    };
    let mut gremap = vec![0usize; ng];
    for (new, &old) in order.iter().enumerate() {
        gremap[old] = new;
    }

    // ---- children per group
    let mut by_group: Vec<Vec<usize>> = vec![Vec::new(); ng];
    for (ci, c) in frag.children.iter().enumerate() {
        if !(0..ng as i64).contains(&c.group_index) {
            return Err(format!("child {ci} group {} out of range", c.group_index));
        }
        by_group[c.group_index as usize].push(ci);
    }
    let corder: Vec<usize> = order.iter().flat_map(|&g| by_group[g].clone()).collect();
    let mut cremap = vec![0usize; nc];
    for (new, &old) in corder.iter().enumerate() {
        cremap[old] = new;
    }
    if corder != (0..nc).collect::<Vec<_>>() {
        report.add("info", SUB, "fragment children re-ordered to be contiguous per group; child_remap provided \
                   (composite bound children must follow it)");
    }

    let transforms: Vec<M4> = match &frag.bound {
        Some(b) if b.kind == "composite" => b.transforms.iter().map(m4_of_nd).collect(),
        _ => vec![],
    };
    if transforms.len() != nc {
        report.add("approximation", SUB, format!(
            "composite bound has {} transforms for {nc} children; children without one are placed at their bone",
            transforms.len()));
    }

    let bone_of_child = |ci: usize| -> Result<usize, String> {
        let tag = frag.children[ci].bone_tag;
        let i = tag_to_src.iter().find(|(t, _)| *t == tag).map(|(_, i)| *i)
            .ok_or_else(|| format!("child {ci} bone tag {tag} is not in the skeleton"))?;
        Ok(tsk.bone_remap[i])
    };

    let base_tail = native_group_tail();
    let mut groups: Vec<ViGroup> = Vec::with_capacity(ng);
    let mut pos = 0usize;
    for (new, &old) in order.iter().enumerate() {
        let sg = &frag.groups[old];
        let raw = sg.extras.get("raw").cloned().unwrap_or(Value::Dict(Dict::new()));
        let sgname = sg.name.clone().unwrap_or_else(|| "None".into());
        let kids = &by_group[old];
        let bone = if !kids.is_empty() {
            let bone = bone_of_child(kids[0])?;
            let mut differ = false;
            for &k in kids {
                if bone_of_child(k)? != bone {
                    differ = true;
                }
            }
            if differ {
                report.add("info", SUB, format!(
                    "group {sgname}: children sit on different bones; group bone is the first child's, others placed by \
                     local transform"));
            }
            bone
        } else {
            let mut bone = 0usize;
            let mut p = parents[old];
            while p >= 0 {
                if !by_group[p as usize].is_empty() {
                    bone = bone_of_child(by_group[p as usize][0])?;
                    break;
                }
                p = parents[p as usize];
            }
            report.add("approximation", SUB,
                       format!("group {sgname} has no children; bound to bone {}", vbones[bone].name));
            bone
        };
        if let Some(n) = sg.name.as_ref().filter(|n| !n.is_empty()) {
            if vbones[bone].name.to_lowercase() != n.to_lowercase() {
                report.add("info", SUB, format!("group {} maps to bone {} (VI groups have no names)",
                                                py_repr_str(n), py_repr_str(&vbones[bone].name)));
            }
        }
        let mut cg_new: Vec<usize> = (0..ng).filter(|&i| parents[i] == old as i64).map(|i| gremap[i]).collect();
        cg_new.sort();
        let mut tail = base_tail.clone();
        for (fname, off) in GROUP_FLOAT_MAP {
            if let Some(v) = raw_f64(&raw, fname) {
                let h = half(v, &format!("group {sgname} {fname}"), report);
                tail[off - 0x28..off - 0x26].copy_from_slice(&h);
            }
        }
        let (a, b) = (tail[0], tail[1]);
        tail[0x66 - 0x28] = a;
        tail[0x67 - 0x28] = b;
        tail[0x68 - 0x28..0x6A - 0x28].copy_from_slice(&(new as u16).to_le_bytes());
        for (fname, d) in GROUP_V_DEFAULTS {
            if let Some(v) = raw.get(fname) {
                if (v.as_f64().unwrap() - d).abs() > 1e-6 {
                    report.add("unsupported", SUB, format!(
                        "group {sgname} {fname} = {} (non-default) has no located GTA VI slot; dropped",
                        py_value_str(v)));
                }
            }
        }
        let truthy = |k: &str| raw.get(k).map(|v| v.as_f64().map(|x| x != 0.0).unwrap_or(!v.is_none())).unwrap_or(false);
        if truthy("glass_window_index") || truthy("glass_flags") {
            report.add("unsupported", SUB, format!(
                "group {sgname} glass pane model/flags (fragment glass, not vehicle glass) not translated: VI root +0x98 \
                 layout not decoded"));
        }
        let mut rec = vec![0u8; 0x70];
        rec[0x08..0x0C].copy_from_slice(&(vbones[bone].name_hash as u32).to_le_bytes());
        let n = kids.len();
        let hs: [u16; 10] = [
            bone as u16,
            0,
            cg_new.first().map(|&x| x as u16).unwrap_or(NONE16),
            if parents[old] < 0 { NONE16 } else { gremap[parents[old] as usize] as u16 },
            cg_new.len() as u16,
            pos as u16,
            (pos + n) as u16,
            (pos + n) as u16,
            (pos + n) as u16,
            NONE16,
        ];
        for (k, h) in hs.iter().enumerate() {
            rec[0x10 + 2 * k..0x12 + 2 * k].copy_from_slice(&h.to_le_bytes());
        }
        rec[0x24..0x28].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
        rec[0x28..0x70].copy_from_slice(&tail);
        pos += n;
        groups.push(read_group(&rec)?);
    }

    // ---- children
    let mut children: Vec<ViChild> = Vec::with_capacity(nc);
    let (mut damaged, mut with_drawable) = (0, 0);
    for (new, &old) in corder.iter().enumerate() {
        let c = &frag.children[old];
        let g = &groups[gremap[c.group_index as usize]];
        let w = worlds[g.bone as usize];
        let m = if old < transforms.len() { transforms[old] } else { w };
        let l = la::matmul4(&la::try_inv4(&w)?, &m);
        let mut sc = [0.0; 3];
        for (j, s) in sc.iter_mut().enumerate() {
            *s = (l[0][j] * l[0][j] + l[1][j] * l[1][j] + l[2][j] * l[2][j]).sqrt();
        }
        if sc.iter().map(|s| (s - 1.0).abs()).fold(0.0, f64::max) > 1e-3 {
            report.add("approximation", SUB,
                       format!("child {old}: composite transform has scale {}; scale dropped", np_array_str(&sc)));
        }
        let mut r = la::rot3(&l);
        for row in r.iter_mut() {
            for j in 0..3 {
                row[j] /= sc[j];
            }
        }
        let q = mat_to_quat(&r);
        let it = c.extras.get("inertia_tensor").filter(|v| !v.is_none());
        let ai: [f32; 3] = match it {
            Some(v) => {
                let f = f64s(v)?;
                [f[0] as f32, f[1] as f32, f[2] as f32]
            }
            None => {
                report.add("approximation", SUB, format!("child {old}: no inertia tensor in source; angular inertia 0"));
                [0.0; 3]
            }
        };
        if c.damaged_mass != c.mass {
            damaged += 1;
        }
        if c.drawable.is_some() {
            with_drawable += 1;
        }
        if c.damaged_drawable.is_some() {
            report.add("unsupported", SUB, format!("child {old} damaged drawable has no VI slot; dropped"));
        }
        let mut rec = vec![0u8; 0x50];
        let mut put = |o: usize, b: &[u8]| rec[o..o + b.len()].copy_from_slice(b);
        for k in 0..4 {
            put(4 * k, &(q[k] as f32).to_le_bytes());
        }
        for k in 0..3 {
            put(0x10 + 4 * k, &(l[k][3] as f32).to_le_bytes());
        }
        for k in 0..3 {
            put(0x20 + 4 * k, &ai[k].to_le_bytes());
        }
        put(0x2C, &(c.mass as f32).to_le_bytes());
        put(0x38, &NATIVE_CHILD_FLAGS.0.to_le_bytes());
        put(0x40, &NATIVE_CHILD_FLAGS.1.to_le_bytes());
        put(0x48, &(gremap[c.group_index as usize] as u16).to_le_bytes());
        put(0x4A, &(new as u16).to_le_bytes());
        children.push(read_child(&rec)?);
    }
    if with_drawable > 0 {
        report.add("info", SUB, format!(
            "{with_drawable} children carry their own GTA V drawable; VI children have none (native part geometry lives \
             in the main drawable skinned to the bone): the drawable translator must merge them"));
    }
    if damaged > 0 {
        report.add("approximation", SUB, format!(
            "{damaged} children have a damaged mass different from the pristine mass; VI children store one mass \
             (pristine used)"));
    }
    report.add("approximation", SUB, "child type/include flags set to the native constant (0x3E, 0x2007F33E40) \
               found on all 444 native children; GTA V composite has no per-child flags for this fragment");
    report.add("info", SUB, "child +0x30 bound pointers are left to the bounds translator (composite child order = \
               child_remap)");

    // ---- archetype
    let a = &frag.archetype;
    if a.is_empty() {
        return Err("source fragment has no physics archetype".into());
    }
    let araw = a.get("raw").cloned().unwrap_or(Value::Dict(Dict::new()));
    let mut mass = a.get("mass").and_then(|v| v.as_f64()).ok_or("archetype mass")?;
    let mut msum = 0.0f64;
    for c in &frag.children {
        msum += c.mass;
    }
    if (msum - mass).abs() > 1e-3 * mass.max(1.0) {
        report.add("approximation", SUB, format!(
            "source archetype mass {} != children mass sum {}; using the sum (VI invariant on all native fragments)",
            py_float_repr(mass), py_float_repr(msum)));
        mass = msum;
    }
    let it = f64s(a.get("inertia_tensor").ok_or("archetype inertia_tensor")?)?;
    let inertia = [it[0] as f32, it[1] as f32, it[2] as f32];
    let inv32 = |v: f32| if v != 0.0 { 1.0f32 / v } else { 0.0f32 };
    let inv_mass = if mass != 0.0 { (1.0 / mass) as f32 } else { 0.0f32 };
    let mut damp = [[0f32; 4]; 6];
    for (k, key) in ["damping_linear_c", "damping_linear_v", "damping_linear_v2", "damping_angular_c",
                     "damping_angular_v", "damping_angular_v2"].iter().enumerate() {
        if let Some(v) = a.get(key) {
            let f = f64s(v)?;
            for j in 0..3 {
                damp[k][j] = f[j] as f32;
            }
        }
    }
    let extra = [
        raw_f64(&araw, "unk_48").unwrap_or(1.0),
        raw_f64(&araw, "unk_4C").unwrap_or(150.0),
        raw_f64(&araw, "unk_50").unwrap_or(2.0 * std::f64::consts::PI),
        raw_f64(&araw, "unk_54").unwrap_or(1.0),
    ];
    let u28 = araw.get("unk_28").cloned().unwrap_or(Value::None);
    let u2c = araw.get("unk_2C").cloned().unwrap_or(Value::None);
    if !(u28.is_none() && u2c.is_none()) {
        report.add("approximation", SUB, format!(
            "archetype type/include flags {}/{:#x} replaced by the native constant 0x3F/-1 (147/147 native archetypes)",
            py_value_str(&u28), u2c.as_int().unwrap_or(0)));
    }
    let mut arec = vec![0u8; 0xD0];
    {
        let mut put = |o: usize, b: &[u8]| arec[o..o + b.len()].copy_from_slice(b);
        put(0x10, &2u32.to_le_bytes());
        for (k, w) in NATIVE_ARCHETYPE_WORDS.iter().enumerate() {
            put(0x28 + 4 * k, &w.to_le_bytes());
        }
        for k in 0..3 {
            put(0x40 + 4 * k, &inertia[k].to_le_bytes());
            put(0x50 + 4 * k, &inv32(inertia[k]).to_le_bytes());
        }
        put(0x4C, &(mass as f32).to_le_bytes());
        put(0x5C, &inv_mass.to_le_bytes());
        for k in 0..4 {
            put(0x60 + 4 * k, &(extra[k] as f32).to_le_bytes());
        }
        for (k, row) in damp.iter().enumerate() {
            for (j, x) in row.iter().enumerate() {
                put(0x70 + 16 * k + 4 * j, &x.to_le_bytes());
            }
        }
    }
    let mut archetype = read_archetype(&arec, 0)?;
    archetype.name_offset = None;

    // ---- vehicle glass ids
    let mut glass: Vec<(i64, usize)> = Vec::new();
    if let Some(vg) = frag.extras.get("vehicle_glass_windows").filter(|v| !v.is_none()) {
        if let Some(ws) = vg.get("windows").and_then(|w| w.as_seq()) {
            for w in ws {
                let sid = match w.get("item_id").and_then(|x| x.as_int()) {
                    Some(s) => s as i64,
                    None => continue,
                };
                if 0 <= sid && (sid as usize) < nc {
                    glass.push((sid, cremap[sid as usize]));
                } else {
                    report.add("error", SUB, format!("vehicle glass window id {sid} is not a child index"));
                }
            }
        }
    }
    if !glass.is_empty() {
        let g_eq_c = glass.iter().all(|&(s, _)| frag.children[s as usize].group_index == s);
        let mut msg = "vehicle glass ids remapped as child indices (VI: verified child indices 35/42/45 = windscreen, \
                       window_lf/rf)".to_string();
        if g_eq_c {
            msg += "; in this source group index == child index for every window, so a GTA V group-index meaning \
                    cannot be excluded (HY)";
        }
        report.add(if g_eq_c { "approximation" } else { "info" }, SUB, msg);
        report.add("info", SUB, "vehicle glass block ('HWGV') is format-identical V/VI; copy with ids rewritten");
    }
    let nroots = parents.iter().filter(|&&p| p < 0).count() as i64;
    let mut ph = ViPhysics {
        counts: [1, nroots, ng as i64, nc as i64],
        archetype: Some(archetype),
        groups,
        children,
        ..Default::default()
    };
    let kids_b = match &frag.bound {
        Some(b) if b.kind == "composite" => b.children.as_slice(),
        _ => &[],
    };
    if kids_b.len() == nc && kids_b.iter().all(|b| b.extras.contains("sphere_center")) {
        let cgs: Vec<[f64; 3]> = corder.iter().map(|&old| {
            let f = f64s(kids_b[old].extras.get("sphere_center").unwrap()).unwrap();
            [f[0], f[1], f[2]]
        }).collect();
        ph.cg = Some(root_cg(&ph, &worlds, &cgs));
        report.add("approximation", SUB, "root +0x60 = mass-weighted child bound CG (VN rule on banshee, _mid, _hi); \
                   GTA V child bound +0x50 'sphere_center' used as the child CG (HY: GTA V CG semantics of that \
                   field not verified)");
    } else {
        ph.cg = None;
        report.add("approximation", SUB, "root +0x60 centre of gravity not computed (no per-child bound CG)");
    }
    report.add("info", SUB, "root +0x80 bounding sphere comes from the translated composite bound (bounds \
               translator)");
    report.add("unsupported", SUB, "VI deformation lattice (root +0xA0), vehicle lattice record (+0xE8) and bone \
               bound list (+0x38) are target-only and undecoded; not generated");
    Ok(ViPhysicsOut { physics: ph, group_remap: gremap, child_remap: cremap, glass_ids: glass, name: frag.name.clone() })
}

// ------------------------------------------------------------------------------------------- serialization
/// Independent layout of archetype, group array and child array.
pub fn serialize_physics(out: &ViPhysicsOut, img: Option<Image>) -> (Image, PhysicsOffsets) {
    let mut img = img.unwrap_or_default();
    let ph = &out.physics;
    let mut offs = PhysicsOffsets::default();
    let a = img.alloc(0xD0, 16);
    let arch = ph.archetype.as_ref().expect("physics without archetype");
    img.put(a + 0x10, &2u32.to_le_bytes());
    for (k, w) in arch.words_28.iter().enumerate() {
        img.put(a + 0x28 + 4 * k, &w.to_le_bytes());
    }
    for k in 0..3 {
        img.put(a + 0x40 + 4 * k, &arch.angular_inertia[k].to_le_bytes());
        img.put(a + 0x50 + 4 * k, &arch.inv_angular_inertia[k].to_le_bytes());
    }
    img.put(a + 0x4C, &(arch.mass as f32).to_le_bytes());
    img.put(a + 0x5C, &(arch.inv_mass as f32).to_le_bytes());
    for (k, v) in [arch.gravity_factor, arch.max_speed, arch.max_ang_speed, arch.buoyancy_factor].iter().enumerate() {
        img.put(a + 0x60 + 4 * k, &(*v as f32).to_le_bytes());
    }
    for (k, row) in arch.damping.iter().enumerate() {
        for (j, x) in row.iter().enumerate() {
            img.put(a + 0x70 + 16 * k + 4 * j, &x.to_le_bytes());
        }
    }
    if let Some(name) = out.name.as_ref().filter(|n| !n.is_empty()) {
        let nm = img.alloc(name.chars().count() + 1, 16);
        img.put(nm, name.as_bytes());
        img.put_ptr(a + 0x18, Some(nm));
        offs.name = Some(nm);
    }
    let g = img.alloc(0x70 * ph.groups.len(), 16);
    for (i, grp) in ph.groups.iter().enumerate() {
        img.put(g + 0x70 * i, &grp.raw);
    }
    let c = img.alloc(0x50 * ph.children.len(), 16);
    for (i, ch) in ph.children.iter().enumerate() {
        img.put(c + 0x50 * i, &ch.raw);
    }
    offs.archetype = a;
    offs.groups = g;
    offs.children = c;
    (img, offs)
}

/// Read back serialize_physics output with the independent VI reader functions.
pub fn read_serialized(buf: &[u8], offs: &PhysicsOffsets, counts: [i64; 4]) -> Result<ViPhysics, String> {
    let arch = read_archetype(buf, offs.archetype)?;
    let groups = (0..counts[2] as usize)
        .map(|i| read_group(&buf[offs.groups + 0x70 * i..offs.groups + 0x70 * i + 0x70]))
        .collect::<Result<_, _>>()?;
    let children = (0..counts[3] as usize)
        .map(|i| read_child(&buf[offs.children + 0x50 * i..offs.children + 0x50 * i + 0x50]))
        .collect::<Result<_, _>>()?;
    Ok(ViPhysics { counts, archetype: Some(arch), groups, children, ..Default::default() })
}

/// Composite-space matrix of a VI child = bone world x child local.
pub fn child_world(ph: &ViPhysics, worlds: &[M4], ci: usize) -> M4 {
    let c = &ph.children[ci];
    let r = quat_to_matrix(c.rotation.map(|x| x as f64));
    let mut l = la::EYE4;
    for i in 0..3 {
        for j in 0..3 {
            l[i][j] = r[i][j];
        }
        l[i][3] = c.translation[i] as f64;
    }
    la::matmul4(&worlds[ph.groups[c.group as usize].bone as usize], &l)
}

/// Fragment root +0x60: mass-weighted mean of the children's bound CGs in fragment space.
pub fn root_cg(ph: &ViPhysics, worlds: &[M4], child_cgs: &[[f64; 3]]) -> [f32; 3] {
    let mut tot = [0.0f64; 3];
    let mut m = 0.0f64;
    for (i, c) in ph.children.iter().enumerate() {
        let w = child_world(ph, worlds, i);
        let rv = la::matvec3(&la::rot3(&w), child_cgs[i]);
        for k in 0..3 {
            tot[k] += c.mass * (rv[k] + w[k][3]);
        }
        m += c.mass;
    }
    if m != 0.0 {
        tot.map(|t| (t / m) as f32)
    } else {
        [0.0; 3]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_without_a_parent_come_first() {
        assert!(valid_layout(&[-1, 0, 0, 1]));
        assert!(valid_layout(&[-1, -1, 0]));
        assert!(!valid_layout(&[-1, 0, -1]));
        assert_eq!(bfs_order(&[-1, 0, -1]).unwrap(), [0, 2, 1]);
    }
}
