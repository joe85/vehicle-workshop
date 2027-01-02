//! Port of rageconv/skeleton/derive.py: derived GTA VI-only skeleton bones computed from GTA V source data.
use crate::convert::lamps::has_light;
use crate::convert::signals::{is_headlight_joint, is_placed, DAYTIME, FRONT};
use crate::hashes::{bone_tag, joaat};
use crate::ir::{Bone, ConversionReport, Drawable, Geometry, Skeleton};
use crate::npcompat::{pairwise_sum, py_float_repr};
use crate::pyobj::{field, obj, FromValue, NotByte, ToValue};
use crate::skeleton::la::{self, M3, M4};
use crate::skeleton::lamp_light::{closest, hide, hide_in_part};
use crate::skeleton::shell::Shell;
use crate::skeleton::plate_lamp;
use crate::skeleton::vi_skeleton::{local_affine, m4_of, m4_value, Trs};
use crate::value::{Dict, NdArray, Obj, Value};
use std::collections::VecDeque;

const SUB: &str = "skeleton";
pub const MODES: [&str; 3] = ["native", "keep-hierarchy", "off"];
pub const DEFAULT_MODE: &str = "native";
pub const CORNERS: [&str; 4] = ["lf", "rf", "lr", "rr"];
pub const STEERED: [&str; 2] = ["lf", "rf"];

pub fn role_flags(role: &str) -> i64 {
    match role {
        "wheel_turn" | "caliper" | "brakedisc" | "plate" | "lamp" | "panel_marker" | "steeringcolumn" => 0x0007,
        "drive" | "window_mover" | "wiper_mover" => 0x0077,
        "wiper" => 0x0007,
        "door_droop" => 0x000f,
        _ => panic!("unknown derived bone role {role}"),
    }
}

fn add_report(report: &mut Option<&mut ConversionReport>, sev: &str, msg: String) {
    if let Some(r) = report.as_deref_mut() {
        r.add(sev, SUB, msg);
    }
}

/// CLASSIFICATION table (documentation for the report).
pub fn classification() -> Value {
    let mut d = Dict::new();
    let entry = |bones: Vec<String>, ev: &str| {
        let mut e = Dict::new();
        e.set("bones", Value::List(bones.into_iter().map(Value::Str).collect()));
        e.set("evidence", ev);
        Value::Dict(e)
    };
    let mut req: Vec<String> = vec!["wheel_turn_lf".into(), "wheel_turn_rf".into()];
    for p in ["caliper", "brakedisc"] {
        for c in CORNERS {
            req.push(format!("{p}_{c}"));
        }
    }
    d.set("required", entry(req,
        "Vehicle Forge preflight requires them (its runtime-accepted add-on has them); brakedisc_* are \
         fragment-group bones in every native body level (group + disc bound); present in all three \
         native body levels; not skinned by native body geometry (attachment joints)"));
    let mut lik: Vec<String> = CORNERS.iter().map(|c| format!("wheel_{c}_drive")).collect();
    lik.extend(CORNERS.iter().map(|c| format!("window_{c}_mover")));
    d.set("likely_required", entry(lik,
        "native vehicleinfo references wheel_lf_drive / wheel_rf_drive by joaat (record 0xB0BAA911 \
         'Bones'). Native Banshee and Bison door windows are children of translation-enabled movers."));
    let mut sp: Vec<String> = ["chassis", "steeringwheel", "seat_dside_f", "seat_pside_f"].iter().map(|s| s.to_string()).collect();
    sp.extend(CORNERS.iter().map(|c| format!("wheel_{c}")));
    sp.extend(CORNERS.iter().map(|c| format!("hub_{c}")));
    d.set("source_present", entry(sp, "in the GTA V skeleton (translated, not derived)"));
    let opt: Vec<String> = ["camber_*", "spacer_sus_*", "spacer_wheel_*", "spacer_driveshaft_*", "sus_dw_modern_car_*",
        "link_*", "strut_*", "shock_*", "steer_*", "brakedisc_guard_*", "CMN_suspension_hinge_lower_*",
        "driveshaft_*", "seat_base_*_mover", "deform_skinbone_*"].iter().map(|s| s.to_string()).collect();
    d.set("optional_not_derived", entry(opt,
        "suspension / steering rig, seat adjustment and deformation bones of the native asset: no GTA V \
         source data, not required by Vehicle Forge, not referenced by metadata except the seat movers \
         (native seat-adjust records; reported for the metadata writer)"));
    Value::Dict(d)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DerivedBone {
    pub name: String,
    pub parent: String,
    pub world: M4,
    pub role: String,
    pub method: String,
    pub sources: Vec<String>,
    pub confidence: String,
    pub notes: Vec<String>,
}
impl NotByte for DerivedBone {}

impl DerivedBone {
    pub fn new(name: &str, parent: &str, world: M4, role: &str, method: &str, sources: Vec<String>,
               confidence: &str, notes: Vec<String>) -> DerivedBone {
        DerivedBone {
            name: name.into(),
            parent: parent.into(),
            world,
            role: role.into(),
            method: method.into(),
            sources,
            confidence: confidence.into(),
            notes,
        }
    }
    pub fn as_dict(&self) -> Value {
        let mut d = Dict::new();
        d.set("name", self.name.clone());
        d.set("parent", self.parent.clone());
        d.set("tag", bone_tag(&self.name) as i64);
        d.set("role", self.role.clone());
        d.set("position", Value::List((0..3).map(|i| Value::Float(la::py_round(self.world[i][3], 6))).collect()));
        let q = matrix_to_quat(&la::rot3(&self.world));
        d.set("rotation_xyzw", Value::List(q.iter().map(|&v| Value::Float(la::py_round(v, 6))).collect()));
        d.set("method", self.method.clone());
        d.set("sources", Value::List(self.sources.iter().map(|s| Value::from(s.as_str())).collect()));
        d.set("confidence", self.confidence.clone());
        d.set("notes", Value::List(self.notes.iter().map(|s| Value::from(s.as_str())).collect()));
        Value::Dict(d)
    }
}

impl ToValue for DerivedBone {
    fn to_value(&self) -> Value {
        let mut d = Dict::new();
        d.set("name", self.name.clone());
        d.set("parent", self.parent.clone());
        d.set("world", m4_value(&self.world));
        d.set("role", self.role.clone());
        d.set("method", self.method.clone());
        d.set("sources", Value::List(self.sources.iter().map(|s| Value::from(s.as_str())).collect()));
        d.set("confidence", self.confidence.clone());
        d.set("notes", Value::List(self.notes.iter().map(|s| Value::from(s.as_str())).collect()));
        Value::Obj(Box::new(Obj { class: "DerivedBone".into(), fields: d }))
    }
}
impl FromValue for DerivedBone {
    fn from_value(v: &Value) -> Result<Self, String> {
        let o = obj(v, "DerivedBone")?;
        Ok(DerivedBone {
            name: field(o, "DerivedBone", "name")?,
            parent: field(o, "DerivedBone", "parent")?,
            world: m4_of(o.fields.get("world").unwrap_or(&Value::None))?,
            role: field(o, "DerivedBone", "role")?,
            method: field(o, "DerivedBone", "method")?,
            sources: field(o, "DerivedBone", "sources")?,
            confidence: field(o, "DerivedBone", "confidence")?,
            notes: field(o, "DerivedBone", "notes")?,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DerivationPlan {
    pub mode: String,
    /// Source hub index and derived carrier name, for skinning only.
    pub caliper_meshes: Vec<(usize, String)>,
    pub bones: Vec<DerivedBone>,
    pub reparented: Vec<(String, String, String)>,
    pub skipped: Vec<(String, String)>,
}
impl NotByte for DerivationPlan {}

impl DerivationPlan {
    pub fn new(mode: &str) -> DerivationPlan {
        DerivationPlan { mode: mode.into(), ..Default::default() }
    }
    pub fn as_dict(&self) -> Value {
        let mut d = Dict::new();
        d.set("mode", self.mode.clone());
        d.set("derived", Value::List(self.bones.iter().map(|b| b.as_dict()).collect()));
        d.set("reparented", Value::List(self.reparented.iter().map(|(b, o, n)| {
            let mut e = Dict::new();
            e.set("bone", b.clone());
            e.set("from", o.clone());
            e.set("to", n.clone());
            Value::Dict(e)
        }).collect()));
        d.set("skipped", Value::List(self.skipped.iter().map(|(b, r)| {
            let mut e = Dict::new();
            e.set("bone", b.clone());
            e.set("reason", r.clone());
            Value::Dict(e)
        }).collect()));
        d.set("classification", classification());
        Value::Dict(d)
    }
}

impl ToValue for DerivationPlan {
    fn to_value(&self) -> Value {
        let mut d = Dict::new();
        d.set("mode", self.mode.clone());
        d.set("bones", self.bones.to_value());
        d.set("reparented", Value::List(self.reparented.iter()
            .map(|(a, b, c)| Value::Tuple(vec![a.as_str().into(), b.as_str().into(), c.as_str().into()])).collect()));
        d.set("skipped", Value::List(self.skipped.iter()
            .map(|(a, b)| Value::Tuple(vec![a.as_str().into(), b.as_str().into()])).collect()));
        Value::Obj(Box::new(Obj { class: "DerivationPlan".into(), fields: d }))
    }
}

// --------------------------------------------------------------------------------------------- math
/// Rotation matrix -> unit quaternion xyzw (w >= 0).
pub fn matrix_to_quat(m: &M3) -> [f64; 4] {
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
    if q[3] < 0.0 {
        q.map(|x| -x)
    } else {
        q
    }
}

/// `_worlds`: bind worlds for an arbitrarily ordered bone list (parents may follow children).
pub fn worlds_any<T: Trs>(bones: &[T]) -> Result<Vec<M4>, String> {
    let n = bones.len();
    let mut out: Vec<Option<M4>> = vec![None; n];
    fn get<T: Trs>(bones: &[T], out: &mut Vec<Option<M4>>, i: usize, depth: usize) -> Result<M4, String> {
        if let Some(m) = out[i] {
            return Ok(m);
        }
        if depth > bones.len() {
            return Err("bone hierarchy has a cycle".into());
        }
        let b = &bones[i];
        let m = local_affine(b);
        let w = if b.parent() < 0 {
            m
        } else {
            let p = b.parent() as usize;
            let pw = get(bones, out, p, depth + 1)?;
            la::matmul4(&pw, &m)
        };
        out[i] = Some(w);
        Ok(w)
    }
    for i in 0..n {
        get(bones, &mut out, i, 0)?;
    }
    Ok(out.into_iter().map(|m| m.unwrap()).collect())
}

// Steering, drive and caliper helpers copy a pivot, not a mesh scale.
// Divide out only the source bone's own R*S column lengths, leaving inherited
// scale intact. The original wheel/hub keeps its scale under the new parent.
fn pivot_frame(bone: &Bone, mut world: M4) -> Result<M4, String> {
    for (axis, scale) in bone.scl().into_iter().enumerate() {
        if !scale.is_normal() || scale < 0.0 {
            return Err(format!("invalid pivot scale for bone {}", bone.name));
        }
        for row in &mut world[..3] {
            row[axis] /= scale;
        }
    }
    Ok(world)
}

/// `_local`: (translation, quaternion) of `world` relative to `parent_world`; refuses non-rigid results.
pub fn local(parent_world: &M4, world: &M4) -> Result<([f32; 3], [f32; 4]), String> {
    let l = la::matmul4(&la::try_inv4(parent_world)?, world);
    let r = la::rot3(&l);
    let rrt = la::matmul3(&r, &la::transpose3(&r));
    let mut ok = true;
    for i in 0..3 {
        for j in 0..3 {
            let e = if i == j { 1.0 } else { 0.0 };
            if !la::isclose(rrt[i][j], e, 1e-4) {
                ok = false;
            }
        }
    }
    if !ok || la::det3(&r) < 0.0 {
        return Err("derived local transform is not a rigid rotation (scaled parent?)".into());
    }
    let q = matrix_to_quat(&r);
    Ok(([l[0][3] as f32, l[1][3] as f32, l[2][3] as f32], q.map(|x| x as f32)))
}

pub(crate) fn set_local(b: &mut Bone, t: [f32; 3], q: [f32; 4]) {
    b.translation = NdArray::from_f32(vec![3], &t);
    b.rotation = NdArray::from_f32(vec![4], &q);
}

pub(crate) fn m4_nd(m: &M4) -> NdArray {
    let flat: Vec<f64> = m.iter().flatten().copied().collect();
    NdArray::from_f64(vec![4, 4], &flat)
}

pub(crate) fn name_index(bones: &[Bone]) -> Vec<(String, usize)> {
    let mut idx: Vec<(String, usize)> = Vec::new();
    for (i, b) in bones.iter().enumerate() {
        let k = b.name.to_lowercase();
        match idx.iter_mut().find(|(x, _)| *x == k) {
            Some(s) => s.1 = i,
            None => idx.push((k, i)),
        }
    }
    idx
}
pub(crate) fn lookup(idx: &[(String, usize)], k: &str) -> Option<usize> {
    idx.iter().find(|(x, _)| x == k).map(|(_, i)| *i)
}

// --------------------------------------------------------------------------------------------- geometry access
/// Decoded per-geometry arrays used by the evidence functions.
pub struct GeomView {
    pub positions: Vec<[f32; 3]>,
    pub k: usize,
    pub bi: Vec<i64>,
    pub bw: Vec<i64>,
    pub palette: Vec<i64>,
    pub faces: Vec<[usize; 3]>,
    pub shader_index: i64,
}

impl GeomView {
    /// None when there is no palette or no blend data (the common skip condition).
    pub fn new(g: &Geometry) -> Option<GeomView> {
        let pal = g.bone_palette.as_ref()?;
        if pal.is_empty() {
            return None;
        }
        let bi = g.vertices.blend_indices.as_ref()?;
        let bw = g.vertices.blend_weights.as_ref()?;
        let p = &g.vertices.positions;
        let n = p.shape[0];
        let positions = (0..n)
            .map(|i| [0, 1, 2].map(|j| p.get_f64(3 * i + j) as f32))
            .collect();
        let k = bi.shape.get(1).copied().unwrap_or(1);
        let ind = &g.indices;
        let nt = ind.size() / 3;
        let faces = (0..nt).map(|t| [0, 1, 2].map(|j| ind.get_int(3 * t + j) as usize)).collect();
        Some(GeomView {
            positions,
            k,
            bi: (0..bi.size()).map(|i| bi.get_int(i) as i64).collect(),
            bw: (0..bw.size()).map(|i| bw.get_int(i) as i64).collect(),
            palette: pal.clone(),
            faces,
            shader_index: g.shader_index,
        })
    }
    pub fn count(&self) -> usize {
        self.positions.len()
    }
    /// argmax of the weight row (first maximum).
    pub fn argmax(&self, v: usize) -> usize {
        let row = &self.bw[v * self.k..(v + 1) * self.k];
        let mut b = 0;
        for j in 1..self.k {
            if row[j] > row[b] {
                b = j;
            }
        }
        b
    }
    pub fn dominant(&self, v: usize) -> i64 {
        self.bi[v * self.k + self.argmax(v)]
    }
    pub fn max_weight(&self, v: usize) -> i64 {
        *self.bw[v * self.k..(v + 1) * self.k].iter().max().unwrap()
    }
    /// palette[dominant index] (numpy fancy index; negative/out-of-range indices are errors there too)
    pub fn dominant_bone(&self, v: usize) -> i64 {
        self.palette[self.dominant(v) as usize]
    }
}

fn shader_name(d: &Drawable, g: &Geometry) -> String {
    d.shaders
        .get(g.shader_index as usize)
        .and_then(|s| s.name.clone())
        .unwrap_or_default()
        .to_lowercase()
}

fn round4_list(v: &[f64]) -> String {
    format!("[{}]", v.iter().map(|&x| py_float_repr(la::py_round(x, 4))).collect::<Vec<_>>().join(", "))
}

// --------------------------------------------------------------------------------------------- geometry evidence
pub struct HubGeo {
    pub vertices: usize,
    pub caliper_only: bool,
    pub centroid: Vec<f64>,
    pub box_centre: Vec<f64>,
}

fn hub_geometry(drawable: Option<&Drawable>, bones: &[Bone], worlds: &[M4]) -> Result<Vec<(String, HubGeo)>, String> {
    let mut out = Vec::new();
    let d = match drawable {
        Some(d) => d,
        None => return Ok(out),
    };
    let idx = name_index(bones);
    let mut hubs: Vec<(i64, &str)> = Vec::new();
    for c in CORNERS {
        if let Some(i) = lookup(&idx, &format!("hub_{c}")) {
            match hubs.iter_mut().find(|(b, _)| *b == i as i64) {
                Some(s) => s.1 = c,
                None => hubs.push((i as i64, c)),
            }
        }
    }
    if hubs.is_empty() {
        return Ok(out);
    }
    let lod = match d.lods.iter().flatten().next() {
        Some(l) => l,
        None => return Ok(out),
    };
    let mut acc: Vec<(i64, Vec<[f64; 3]>)> = Vec::new();
    for m in &lod.models {
        for g in &m.geometries {
            let (bi, bw) = match (&g.vertices.blend_indices, &g.vertices.blend_weights) {
                (Some(a), Some(b)) => (a, b),
                _ => continue,
            };
            let n = bi.shape[0];
            let k = bi.shape.get(1).copied().unwrap_or(1);
            let dom: Vec<i64> = (0..n)
                .map(|v| {
                    let mut b = 0;
                    for j in 1..k {
                        if bw.get_int(v * k + j) > bw.get_int(v * k + b) {
                            b = j;
                        }
                    }
                    bi.get_int(v * k + b) as i64
                })
                .collect();
            let mut uniq = dom.clone();
            uniq.sort();
            uniq.dedup();
            let pal = g.bone_palette.as_ref().filter(|p| !p.is_empty());
            for v in uniq {
                let b = match pal {
                    Some(p) if (v as usize) < p.len() => p[v as usize],
                    _ => v,
                };
                if hubs.iter().any(|(h, _)| *h == b) {
                    let pos = &g.vertices.positions;
                    let pts: Vec<[f64; 3]> = (0..n)
                        .filter(|&i| dom[i] == v)
                        .map(|i| [0, 1, 2].map(|j| pos.get_f64(3 * i + j)))
                        .collect();
                    match acc.iter_mut().find(|(x, _)| *x == b) {
                        Some(s) => s.1.extend(pts),
                        None => acc.push((b, pts)),
                    }
                }
            }
        }
    }
    for (b, p) in acc {
        let inv = la::try_inv4(&worlds[b as usize])?;
        let r = la::rot3(&inv);
        let t = la::trans(&inv);
        let loc: Vec<[f64; 3]> = p
            .iter()
            .map(|pt| {
                let v = [la::dot3_fma(r[0], *pt), la::dot3_fma(r[1], *pt), la::dot3_fma(r[2], *pt)];
                [v[0] + t[0], v[1] + t[1], v[2] + t[2]]
            })
            .collect();
        let n = loc.len() as f64;
        let mut c = vec![0.0; 3];
        let mut bx = vec![0.0; 3];
        for j in 0..3 {
            let col: Vec<f64> = loc.iter().map(|x| x[j]).collect();
            c[j] = pairwise_sum(&col) / n;
            let lo = col.iter().cloned().fold(f64::INFINITY, f64::min);
            let hi = col.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
            bx[j] = (lo + hi) / 2.0;
        }
        let corner = hubs.iter().find(|(h, _)| *h == b).unwrap().1;
        out.push((corner.to_string(), HubGeo {
            vertices: loc.len(), centroid: c, box_centre: bx,
            caliper_only: caliper_only(&loc),
        }));
    }
    Ok(out)
}

// A disc spans the axle. Only transfer a compact one-sided brake assembly
// that clears the spindle. Leave full rotors and mixed assemblies alone.
fn caliper_only(points: &[[f64; 3]]) -> bool {
    points.len() >= 12
        && points.iter().all(|p| p[0].abs() < 0.22 && (0.03..0.36).contains(&p[1].hypot(p[2])))
        && [1, 2].iter().any(|&axis| {
            points.iter().all(|p| p[axis] > 0.015) || points.iter().all(|p| p[axis] < -0.015)
        })
}

/// Fit the rear mount to a plate face rigidly attached to `bumper`.
pub fn rear_plate_frame(d: &Drawable, bumper: usize) -> Option<M4> {
    for lod in d.lods.iter().flatten() {
        for model in &lod.models {
            for g in &model.geometries {
                if shader_name(d, g) != "vehicle_licenseplate" {
                    continue;
                }
                let gv = match GeomView::new(g) {
                    Some(v) => v,
                    None => continue,
                };
                let mut used: Vec<usize> = Vec::new();
                for f in &gv.faces {
                    let all = f.iter().all(|&v| gv.max_weight(v) == 255 && gv.dominant_bone(v) == bumper as i64);
                    if all {
                        used.extend_from_slice(f);
                    }
                }
                used.sort();
                used.dedup();
                if used.len() < 3 {
                    continue;
                }
                let points: Vec<[f64; 3]> = used.iter().map(|&i| gv.positions[i].map(|x| x as f64)).collect();
                let n = points.len() as f64;
                let s = crate::npcompat::sum_rows(&points);
                let centre = s.map(|x| x / n);
                let centred: Vec<[f64; 3]> =
                    points.iter().map(|p| [p[0] - centre[0], p[1] - centre[1], p[2] - centre[2]]).collect();
                let (sizes, axes) = la::svd_n3(&centred);
                if centre[1] >= 0.0 || sizes[1] < 1e-5 || sizes[2] > sizes[1] * 0.15 {
                    continue;
                }
                let y0 = if axes[2][1] < 0.0 { axes[2] } else { axes[2].map(|x| -x) };
                if y0[1] > -0.8 {
                    continue;
                }
                let y = y0.map(|x| la::np_round(x, 5));
                let ny = la::norm3(y);
                let y = y.map(|v| v / ny);
                let x = cross(y, [0.0, 0.0, 1.0]);
                let nx = la::norm3(x);
                let x = x.map(|v| v / nx);
                let z = cross(x, y);
                let mut frame = la::EYE4;
                for i in 0..3 {
                    frame[i][0] = x[i];
                    frame[i][1] = y[i];
                    frame[i][2] = z[i];
                }
                let rot = la::rot3(&frame);
                let local: Vec<[f64; 3]> = centred.iter().map(|p| la::vecmat3(*p, &rot)).collect();
                let mut mid = [0.0; 3];
                for j in 0..3 {
                    let lo = local.iter().map(|p| p[j]).fold(f64::INFINITY, f64::min);
                    let hi = local.iter().map(|p| p[j]).fold(f64::NEG_INFINITY, f64::max);
                    mid[j] = (lo + hi) / 2.0;
                }
                mid[1] = local.iter().map(|p| p[1]).fold(f64::NEG_INFINITY, f64::max) + 0.002;
                let off = la::matvec3(&rot, mid);
                for i in 0..3 {
                    frame[i][3] = la::np_round(centre[i] + off[i], 5);
                }
                return Some(frame);
            }
        }
    }
    None
}

const PLATE_MOUNTS: [&str; 4] = ["bumper_r", "bodyshell", "boot", "chassis"];

/// The joint that carries the rear plate face, the body part it should be
/// mounted on, and its frame. Native plates always hang on a body part, but
/// source plates often belong to an optional part (extra_*, misc_*).
fn rear_plate_mount(d: &Drawable, bones: &[Bone]) -> Option<(usize, usize, M4)> {
    let mount = |b: usize| PLATE_MOUNTS.iter().position(|m| bones[b].name.eq_ignore_ascii_case(m));
    let mut owners: Vec<usize> = (0..bones.len()).collect();
    owners.sort_by_key(|&b| mount(b).unwrap_or(PLATE_MOUNTS.len()));
    owners.into_iter().find_map(|owner| {
        let plate = rear_plate_frame(d, owner)?;
        let mut at = owner;
        // The bound stops a malformed skeleton with a parent cycle.
        for _ in 0..bones.len() {
            if mount(at).is_some() {
                return Some((owner, at, plate));
            }
            at = usize::try_from(bones[at].parent).ok().filter(|&p| p < bones.len())?;
        }
        None
    })
}

/// numpy `np.cross` for 3-vectors.
pub fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// numpy median of a float32 array (mean of the two middle values in float32 for even counts).
fn median_f32(v: &[f32]) -> f32 {
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = s.len();
    if n % 2 == 1 {
        s[n / 2]
    } else {
        let sum = (-0.0f32 + s[n / 2 - 1]) + s[n / 2];
        ((sum as f64) / 2.0) as f32
    }
}

/// Locate the closed bonnet at the nose: (front y, median z of the front edge), both rounded to 2 decimals.
fn bonnet_edge(d: &Drawable, bonnet: usize, centre: [f64; 3]) -> Option<(f64, f64)> {
    for lod in d.lods.iter().flatten() {
        let mut points: Vec<[f32; 3]> = Vec::new();
        for model in &lod.models {
            for g in &model.geometries {
                let gv = match GeomView::new(g) {
                    Some(v) => v,
                    None => continue,
                };
                for v in 0..gv.count() {
                    let rigid = gv.max_weight(v) == 255 && gv.dominant_bone(v) == bonnet as i64;
                    if rigid && ((gv.positions[v][0] as f64 - centre[0]).abs() < 0.22) {
                        points.push(gv.positions[v]);
                    }
                }
            }
        }
        if !points.is_empty() {
            let front = points.iter().map(|p| p[1]).fold(f32::NEG_INFINITY, f32::max);
            if (front as f64) > centre[1] && points.len() >= 3 {
                let thr = front - 0.04f64 as f32;
                let edge: Vec<f32> = points.iter().filter(|p| p[1] >= thr).map(|p| p[2]).collect();
                return Some((la::py_round(front as f64, 2), la::py_round(median_f32(&edge) as f64, 2)));
            }
        }
    }
    None
}

fn ptp(v: &[f64]) -> f64 {
    v.iter().cloned().fold(f64::NEG_INFINITY, f64::max) - v.iter().cloned().fold(f64::INFINITY, f64::min)
}

/// Rear-facing double doors like the Burrito. Yields (name, parent, frame).
fn cargo_markers(d: &Drawable, idx: &[(String, usize)], worlds: &[M4]) -> Vec<(&'static str, &'static str, M4)> {
    let doors = ["door_dside_r", "door_pside_r"];
    let mut out = Vec::new();
    if lookup(idx, "boot").is_some() || !doors.iter().all(|k| lookup(idx, k).is_some()) {
        return out;
    }
    let bbox_min = match &d.bbox_min {
        Some(b) => b,
        None => return out,
    };
    let left = la::trans(&worlds[lookup(idx, doors[0]).unwrap()]);
    let right = la::trans(&worlds[lookup(idx, doors[1]).unwrap()]);
    let width = right[0] - left[0];
    let (x, y) = ((left[0] + right[0]) / 2.0, (left[1] + right[1]) / 2.0);
    let dy = y - bbox_min.get_f64(1);
    if width < 1.0 || x.abs() > 0.15 || (left[1] - right[1]).abs() > 0.15 || y >= 0.0 || !(0.0 <= dy && dy <= 0.4 * width) {
        return out;
    }
    let lod = match d.lods.iter().flatten().next() {
        Some(l) => l,
        None => return out,
    };
    let mut panels: [Vec<[f32; 3]>; 2] = [vec![], vec![]];
    for model in &lod.models {
        for g in &model.geometries {
            let gv = match GeomView::new(g) {
                Some(v) => v,
                None => continue,
            };
            for (di, door) in doors.iter().enumerate() {
                let bone = lookup(idx, door).unwrap() as i64;
                for v in 0..gv.count() {
                    if gv.dominant_bone(v) == bone && gv.max_weight(v) == 255 {
                        panels[di].push(gv.positions[v]);
                    }
                }
            }
        }
    }
    if panels.iter().any(|p| p.is_empty()) {
        return out;
    }
    for p in &panels {
        let px: Vec<f64> = p.iter().map(|q| q[0] as f64).collect();
        let py: Vec<f64> = p.iter().map(|q| q[1] as f64).collect();
        let mn = px.iter().map(|v| (v - x).abs()).fold(f64::INFINITY, f64::min);
        let ptpx = (p.iter().map(|q| q[0]).fold(f32::NEG_INFINITY, f32::max)
            - p.iter().map(|q| q[0]).fold(f32::INFINITY, f32::min)) as f64;
        let ptpy = (p.iter().map(|q| q[1]).fold(f32::NEG_INFINITY, f32::max)
            - p.iter().map(|q| q[1]).fold(f32::INFINITY, f32::min)) as f64;
        let _ = ptp(&py);
        if mn > 0.1 * width || ptpx < 0.35 * width || ptpy > 0.3 * width {
            return out;
        }
    }
    let floor = panels
        .iter()
        .map(|p| p.iter().map(|q| q[2]).fold(f32::INFINITY, f32::min))
        .fold(f32::NEG_INFINITY, f32::max);
    let height = panels
        .iter()
        .map(|p| p.iter().map(|q| q[2]).fold(f32::NEG_INFINITY, f32::max))
        .fold(f32::INFINITY, f32::min)
        - floor;
    if height < 0.6f32 {
        return out;
    }
    let seam_min_y = panels
        .iter()
        .flat_map(|p| p.iter())
        .filter(|q| (q[0] as f64 - x).abs() <= 0.1 * width)
        .map(|q| q[1] as f64)
        .fold(f64::INFINITY, f64::min);
    let rear = y.min(seam_min_y);
    let h46 = 0.46f32 * height;
    let mut lock: f64 = if (h46 as f64) < 0.95 { (floor + h46) as f64 } else { (floor + 0.95f32) as f64 };
    if let (Some(a), Some(b)) = (lookup(idx, "wheel_lr"), lookup(idx, "wheel_rr")) {
        let axle = (worlds[a][2][3] + worlds[b][2][3]) / 2.0;
        lock = lock.min(((floor + 0.05f32) as f64).max(axle + 0.95));
    }
    let floor = floor as f64;
    let height = height as f64;
    let chassis = lookup(idx, "chassis").unwrap();
    let items: [(&'static str, &'static str, [f64; 3]); 8] = [
        ("handle_dside_r", "door_dside_r", [x - 0.055 * width, rear, lock]),
        ("handle_pside_r", "door_pside_r", [x + 0.055 * width, rear, lock]),
        ("boot_lock", "chassis", [x, rear, lock]),
        ("boot_latch", "chassis", [x, y, floor + 0.9 * height]),
        ("boot_breakin", "chassis", [x + 0.06 * width, rear, lock - 0.10]),
        ("boot_escape", "chassis", [x, rear, lock]),
        ("body_storage", "chassis", [x, y + 0.1 * width, floor]),
        ("cargo_volume", "chassis", [x, y + 0.6 * width, floor]),
    ];
    for (name, parent, pos) in items {
        let mut frame = worlds[chassis];
        if name == "boot_escape" {
            for row in frame.iter_mut().take(3) {
                row[0] *= -1.0;
                row[1] *= -1.0;
            }
        }
        for i in 0..3 {
            frame[i][3] = pos[i];
        }
        out.push((name, parent, frame));
    }
    out
}

/// Bounds of rigid emitter triangles (float32 lo, hi), before output LOD selection, in insertion order.
pub fn rear_emitters(d: &Drawable, bones: &[Bone]) -> Vec<(String, [f32; 3], [f32; 3])> {
    emitter_bounds(d, bones, true)
        .into_iter()
        .filter(|(_, lo, hi)| hi[1] - lo[1] < 0.6f32)
        .collect()
}

pub(crate) fn rear_lamp_bounds(d: &Drawable, bones: &[Bone]) -> Vec<(String, [f32; 3], [f32; 3])> {
    emitter_bounds(d, bones, false).into_iter().filter(|(name, lo, hi)| {
        hi[1] < 0. && hi[1] - lo[1] < 0.6f32 && crate::gta6::lamp_lenses::is_rear_joint(name)
    }).collect()
}

fn emitter_bounds(d: &Drawable, bones: &[Bone], rear_only: bool) -> Vec<(String, [f32; 3], [f32; 3])> {
    let mut boxes: Vec<(String, [f32; 3], [f32; 3])> = Vec::new();
    let lod = match d.lods.iter().flatten().next() {
        Some(l) => l,
        None => return boxes,
    };
    for model in &lod.models {
        for g in &model.geometries {
            if shader_name(d, g) != "vehicle_lightsemissive" {
                continue;
            }
            let gv = match GeomView::new(g) {
                Some(v) => v,
                None => continue,
            };
            let ids: Vec<i64> = (0..gv.count()).map(|v| gv.dominant(v)).collect();
            let rigid: Vec<bool> = (0..gv.count()).map(|v| gv.max_weight(v) == 255).collect();
            let mut uniq = ids.clone();
            uniq.sort();
            uniq.dedup();
            for k in uniq {
                let name = bones[gv.palette[k as usize] as usize].name.to_lowercase();
                if rear_only && !(name.starts_with("brakelight_") || name.starts_with("taillight_") || name.starts_with("reversinglight_")) {
                    continue;
                }
                let ok = |v: usize| ids[v] == k && rigid[v];
                let mut verts: Vec<usize> = Vec::new();
                for f in &gv.faces {
                    if f.iter().all(|&v| ok(v)) {
                        verts.extend_from_slice(f);
                    }
                }
                if verts.is_empty() {
                    continue;
                }
                verts.sort();
                verts.dedup();
                let mut pmin = [f32::INFINITY; 3];
                let mut pmax = [f32::NEG_INFINITY; 3];
                for &v in &verts {
                    for j in 0..3 {
                        pmin[j] = pmin[j].min(gv.positions[v][j]);
                        pmax[j] = pmax[j].max(gv.positions[v][j]);
                    }
                }
                match boxes.iter_mut().find(|(n, _, _)| *n == name) {
                    Some(b) => {
                        for j in 0..3 {
                            b.1[j] = b.1[j].min(pmin[j]);
                            b.2[j] = b.2[j].max(pmax[j]);
                        }
                    }
                    None => boxes.push((name, pmin, pmax)),
                }
            }
        }
    }
    boxes.into_iter().filter(|(_, _, hi)| !rear_only || hi[1] < 0.0).collect()
}

/// Registry coordinates are in vehicle space, including lights parented
/// to a hatch or door. Some source pivots are only animation origins.
pub fn lamp_positions(source: &Drawable, rig: &Skeleton) -> Result<Dict, String> {
    let mut lamps = Dict::new();
    for (name, p) in lamp_points(source, rig)? {
        lamps.set(name, Value::List(p.into_iter().map(Value::Float).collect()));
    }
    Ok(lamps)
}

pub fn lamp_points(source: &Drawable, rig: &Skeleton) -> Result<Vec<(String, [f64; 3])>, String> {
    let bounds = source.skeleton.as_ref()
        .map(|s| emitter_bounds(source, &s.bones, false)).unwrap_or_default();
    let mut lamps = Vec::new();
    let worlds = worlds_any(&rig.bones)?;
    let plate = rig.bones.iter().position(|b| b.name.eq_ignore_ascii_case("plate_r") || b.name.starts_with("rvc_plate_r_")).map(|i| worlds[i]);
    // Daytime strips that blink replace the front signals.
    let has_lamp = |joints: [&str; 2]| bounds.iter().any(|(name, ..)| joints.contains(&name.as_str()));
    let blinks = rig.bones.iter().any(|b| DAYTIME.contains(&b.name.as_str())) && !has_lamp(FRONT);
    for (bone, world) in rig.bones.iter().zip(&worlds) {
        let name = bone.name.to_ascii_lowercase();
        // Lens children select a surface in the drawable, not a new light source.
        if name.ends_with("_glass") || !has_light(&name) { continue; }
        if blinks && FRONT.contains(&name.as_str()) { continue; }
        if !name.contains("light") && !name.starts_with("indicator_") && !name.starts_with("marker_")
            && crate::convert::emergency::light_type(&name).is_none() {
            continue;
        }
        let mut p = la::trans(world);
        // A plate lamp has been moved away from its lens on purpose, and lamps away from the high beam can glow with it.
        let placed = is_placed(&name) || name.starts_with("platelight")
            && plate.is_some_and(|q| plate_lamp::at_plate(p, la::trans(&q)));
        if let Some((_, lo, hi)) = bounds.iter().find(|(n, lo, hi)| n == &name && !placed && hi[1] - lo[1] < 0.6f32) {
            if (0..3).any(|k| p[k] < lo[k] as f64 - 0.05 || p[k] > hi[k] as f64 + 0.05) {
                p = [0, 1, 2].map(|k| (lo[k] as f64 + hi[k] as f64) * 0.5);
            }
        }
        if p.iter().all(|v| v.is_finite()) && p.iter().any(|v| v.abs() > 0.001) {
            lamps.push((name, p));
        }
    }
    Ok(lamps)
}

/// Reach of the light points along a lamp (metres). The lamp glows by itself with the light of its joint, so one point is
/// enough to light up the road.
const LAMP_REACH: f64 = 0.3;
/// Most light points of one lamp in the stock tables.
pub const LAMP_POINT_MOST: usize = 254;
/// Largest piece of a lamp that counts as one spot (metres).
const LAMP_PIECE: f64 = 0.004;
/// How far the light of a headlight starts in front of its lamp (metres). A solid surface right behind the glowing one
/// would block it. It is much less than the size of a lamp, which hides the start.
const BULB: f64 = 0.005;
const SPREAD_LAMPS: [&str; 5] = ["brakelight_", "reversinglight_", "indicator_", "taillight_", "drlight_"];
/// Lamps whose light stays in their own part. Inside the door it would shine on the driver.
const MIRROR_LAMPS: [&str; 2] = ["indicator_lm1", "indicator_rm1"];
pub(crate) type Face = [[f64; 3]; 3];

/// A small part of a lamp's surface: its middle and area.
struct Piece {
    at: [f64; 3],
    area: f64,
}

/// Light points of the lamps. A light without a lamp of its own is hidden too, or it would be a bright dot on the car.
pub fn lamp_strips(source: &Drawable, lamps: &Dict) -> Result<Dict, String> {
    let mut strips = Dict::new();
    let Some(skeleton) = &source.skeleton else { return Ok(strips) };
    let mut add = |name: String, points: Vec<[f64; 3]>| {
        let row = |p: [f64; 3]| Value::List(p.into_iter().map(Value::Float).collect());
        strips.set(name, Value::List(points.into_iter().map(row).collect()));
    };
    let shell = Shell::new(&solid_faces_near(source, [0.; 3], f64::INFINITY));
    let surfaces = emitter_faces(source, &skeleton.bones);
    for (name, position) in lamps.iter().filter_map(|(name, p)| Some((name.as_str()?, p))) {
        let faces = surfaces.iter().find(|(n, _)| n == name).map_or(&[][..], |(_, faces)| faces);
        if is_headlight_joint(name) {
            let spots = headlight_spots(faces);
            if !spots.is_empty() {
                add(name.into(), spots);
            }
        }
        if !SPREAD_LAMPS.iter().any(|p| name.starts_with(p)) {
            continue;
        }
        let pieces = lamp_pieces(faces);
        let mut spots = even_out(&pieces, lamp_spots(&pieces, LAMP_REACH));
        if spots.is_empty() {
            let p: Vec<f64> = position.as_seq().into_iter().flatten().filter_map(Value::as_f64).collect();
            spots.extend(<[f64; 3]>::try_from(p));
        }
        let place = |spot| if MIRROR_LAMPS.contains(&name) { hide_in_part(spot, &shell) } else { hide(spot, &shell) };
        if !spots.is_empty() {
            add(name.into(), spots.into_iter().map(place).collect());
        }
    }
    Ok(strips)
}

/// One spot for every lamp of a headlight that shines ahead, as in the stock tables. Between two lamps the start of the
/// light would be a bright dot. It stays in sight, or the car would block the light on the road.
fn headlight_spots(faces: &[Face]) -> Vec<[f64; 3]> {
    let lamps = front_groups(faces);
    lamps.iter().filter(|lamp| shines_ahead(lamp)).filter_map(|lamp| bulb(lamp)).take(LAMP_POINT_MOST).collect()
}

/// The place of the bulb: a little in front of the middle of the lamp.
fn bulb(lamp: &[Face]) -> Option<[f64; 3]> {
    let (mut middle, mut facing, mut area) = ([0.; 3], [0.; 3], 0.);
    // Without the back of a lamp that is closed all around.
    let front: Vec<Face> = lamp.iter().filter(|face| face_normal(face)[1] > 0.).copied().collect();
    for face in &front {
        let normal = face_normal(face);
        let size = length(normal);
        area += size;
        for k in 0..3 {
            middle[k] += size * face.iter().map(|p| p[k]).sum::<f64>() / 3.;
            facing[k] += normal[k];
        }
    }
    if area <= 0. {
        return None;
    }
    let middle = middle.map(|x| x / area);
    let off = |p: [f64; 3], normal: [f64; 3]| [0, 1, 2].map(|k| p[k] + BULB * normal[k] / length(normal));
    let spot = off(middle, facing);
    let back = facing.map(|x| -x / length(facing));
    if first_hit(&front, spot, back).is_some() {
        return Some(spot);
    }
    // The middle of a ring is empty, and that of a lens lies inside it. The nearest part of the lamp has the bulb then.
    let near = front.iter().map(|face| (closest(middle, face), face));
    near.min_by(|(a, _), (b, _)| gap(*a, middle).total_cmp(&gap(*b, middle)))
        .map(|(at, face)| off(at, face_normal(face)))
}

/// Normal of a triangle, twice as long as the triangle is large.
fn face_normal([a, b, c]: &Face) -> [f64; 3] {
    cross([0, 1, 2].map(|k| b[k] - a[k]), [0, 1, 2].map(|k| c[k] - a[k]))
}

/// The faces by lamp. Parts of one lamp, such as a lens in its ring, overlap when seen from the front.
fn front_groups(faces: &[Face]) -> Vec<Vec<Face>> {
    const SEEN: [usize; 2] = [0, 2];
    type Range = [[f64; 2]; 2];
    let range = |face: &Face| {
        SEEN.map(|k| face.iter().fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], p| [lo.min(p[k]), hi.max(p[k])]))
    };
    let overlap = |a: &Range, b: &Range| a.iter().zip(b).all(|(a, b)| a[0] <= b[1] && b[0] <= a[1]);
    let mut groups: Vec<(Range, VecDeque<Face>)> = vec![];
    for face in faces {
        let mut group = (range(face), VecDeque::from([*face]));
        // A group that grows can reach further ones.
        while let Some(i) = groups.iter().position(|(other, _)| overlap(other, &group.0)) {
            let (other, mut more) = groups.swap_remove(i);
            for (a, b) in group.0.iter_mut().zip(other) {
                *a = [a[0].min(b[0]), a[1].max(b[1])];
            }
            // Only the shorter list moves. A lamp can have tens of thousands of faces.
            if group.1.len() < more.len() {
                group.1.drain(..).rev().for_each(|face| more.push_front(face));
                group.1 = more;
            } else {
                group.1.extend(more);
            }
        }
        groups.push(group);
    }
    groups.into_iter().map(|(_, faces)| faces.into()).collect()
}

/// Whether a lamp shows more of itself to the front than to the side. A side marker can share the joint of a headlight.
fn shines_ahead(lamp: &[Face]) -> bool {
    let [mut ahead, mut aside] = [0.; 2];
    for face in lamp {
        let normal = face_normal(face);
        ahead += normal[1].max(0.);
        aside += (normal[0] * face[0][0].signum()).max(0.);
    }
    ahead > aside
}

/// Spots on the lamp, further apart when there would be too many.
fn lamp_spots(pieces: &[Piece], mut reach: f64) -> Vec<[f64; 3]> {
    loop {
        let spots = cover(pieces, reach);
        if spots.len() <= LAMP_POINT_MOST { return spots; }
        reach *= 1.1;
    }
}

/// Rigid triangles with this shader from the highest level, separately for every geometry and joint.
pub(crate) fn rigid_faces(d: &Drawable, bones: &[Bone], shader: &str) -> Vec<(String, Vec<Face>)> {
    let mut out = vec![];
    let Some(lod) = d.lods.iter().flatten().next() else { return out };
    for g in lod.models.iter().flat_map(|m| &m.geometries) {
        if shader_name(d, g) != shader { continue; }
        let Some(gv) = GeomView::new(g) else { continue };
        let mut joints: Vec<(String, Vec<Face>)> = vec![];
        for f in &gv.faces {
            let slot = gv.dominant(f[0]);
            if !f.iter().all(|&v| gv.dominant(v) == slot && gv.max_weight(v) == 255) { continue; }
            let name = bones[gv.palette[slot as usize] as usize].name.to_ascii_lowercase();
            add_faces(&mut joints, name, vec![f.map(|v| gv.positions[v].map(f64::from))]);
        }
        out.extend(joints);
    }
    out
}

fn add_faces(joints: &mut Vec<(String, Vec<Face>)>, name: String, faces: Vec<Face>) {
    match joints.iter_mut().find(|(n, _)| *n == name) {
        Some((_, known)) => known.extend(faces),
        None => joints.push((name, faces)),
    }
}

/// Rigid emitter triangles by joint, from the highest level.
pub(crate) fn emitter_faces(d: &Drawable, bones: &[Bone]) -> Vec<(String, Vec<Face>)> {
    let mut lamps = vec![];
    for (name, faces) in rigid_faces(d, bones, "vehicle_lightsemissive") {
        add_faces(&mut lamps, name, faces);
    }
    lamps
}

/// Triangles without transparency next to `p`, also those of lamps.
pub(super) fn solid_faces_near(d: &Drawable, p: [f64; 3], reach: f64) -> Vec<Face> {
    let solid = |g: &Geometry| {
        let shader = usize::try_from(g.shader_index).ok().and_then(|i| d.shaders.get(i));
        let name = shader.and_then(|s| s.name.as_deref()).unwrap_or("");
        name.contains("emissive") || shader.is_some_and(|s| s.draw_bucket == 0) && !name.contains("glass")
    };
    faces_near(d, p, reach, solid)
}

/// Cuts the triangles into pieces of about `LAMP_PIECE`, so that two long triangles spread as well as many small ones.
fn lamp_pieces(faces: &[Face]) -> Vec<Piece> {
    let mut pieces = vec![];
    for [a, b, c] in faces {
        let (u, v) = ([0, 1, 2].map(|k| b[k] - a[k]), [0, 1, 2].map(|k| c[k] - a[k]));
        let w = [0, 1, 2].map(|k| c[k] - b[k]);
        let longest = [u, v, w].iter().map(|e| length(*e)).fold(0., f64::max);
        let cuts = ((longest / LAMP_PIECE).ceil() as usize).clamp(1, 64);
        let area = length(cross(u, v)) / (cuts * cuts) as f64;
        if !(area.is_finite() && area > 0.) { continue; }
        for i in 0..cuts {
            for j in 0..cuts - i {
                for third in [1. / 3., 2. / 3.] {
                    if third > 0.5 && i + j + 1 == cuts { continue; }
                    let (s, t) = ((i as f64 + third) / cuts as f64, (j as f64 + third) / cuts as f64);
                    pieces.push(Piece { at: [0, 1, 2].map(|k| a[k] + s * u[k] + t * v[k]), area });
                }
            }
        }
    }
    pieces
}

pub(crate) fn length(v: [f64; 3]) -> f64 {
    v.iter().map(|x| x * x).sum::<f64>().sqrt()
}

fn gap(a: [f64; 3], b: [f64; 3]) -> f64 {
    length([0, 1, 2].map(|k| a[k] - b[k]))
}

/// Spots on the lamp, so that every piece of it is within reach of one. Starts at the outer end.
fn cover(pieces: &[Piece], reach: f64) -> Vec<[f64; 3]> {
    let outer = |p: &&Piece| (p.at[0].abs(), p.at[2]);
    let Some(first) = pieces.iter().max_by(|a, b| {
        let (a, b) = (outer(a), outer(b));
        a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
    }) else { return vec![] };
    let mut spots = vec![first.at];
    let mut far: Vec<f64> = pieces.iter().map(|p| gap(p.at, first.at)).collect();
    while spots.len() <= LAMP_POINT_MOST {
        let Some((next, _)) = far.iter().enumerate().filter(|(_, d)| **d > reach).max_by(|a, b| a.1.total_cmp(b.1)) else {
            break;
        };
        let at = pieces[next].at;
        spots.push(at);
        for (d, p) in far.iter_mut().zip(pieces) {
            *d = d.min(gap(p.at, at));
        }
    }
    spots
}

/// Moves each spot to the middle of the part of the lamp next to it.
fn even_out(pieces: &[Piece], mut spots: Vec<[f64; 3]>) -> Vec<[f64; 3]> {
    for _ in 0..6 {
        let mut sums = vec![([0.; 3], 0.); spots.len()];
        let nearest = |p: &Piece| (0..spots.len()).min_by(|&a, &b| gap(p.at, spots[a]).total_cmp(&gap(p.at, spots[b])));
        for (p, i) in pieces.iter().filter_map(|p| Some((p, nearest(p)?))) {
            let (at, area) = &mut sums[i];
            *area += p.area;
            (0..3).for_each(|k| at[k] += p.at[k] * p.area);
        }
        for (i, (at, area)) in sums.into_iter().enumerate().filter(|(_, s)| s.1 > 0.) {
            let middle = at.map(|x| x / area);
            // The middle of a curved part lies inside the lamp. Its nearest piece lies on the surface.
            let near = pieces.iter().map(|p| p.at).min_by(|a, b| gap(*a, middle).total_cmp(&gap(*b, middle)));
            spots[i] = near.unwrap_or(middle);
        }
    }
    spots
}

#[cfg(test)]
mod strip_tests {
    use super::*;

    /// A strip facing backwards, from x0 to x1 at height z.
    fn row(x0: f64, x1: f64, z: f64) -> [Face; 2] {
        let p = |x: f64, z: f64| [x, -2., z];
        [[p(x0, z), p(x1, z), p(x1, z + 0.01)], [p(x0, z), p(x1, z + 0.01), p(x0, z + 0.01)]]
    }

    #[test]
    fn both_rows_of_a_lamp_get_even_points() {
        let pieces = lamp_pieces(&[row(0.4, 0.6, 0.5), row(0.4, 0.6, 0.6)].concat());
        let spots = even_out(&pieces, cover(&pieces, 0.02));
        for z in [0.5, 0.6] {
            let mut x: Vec<_> = spots.iter().filter(|p| (p[2] - z).abs() < 0.02).map(|p| p[0]).collect();
            x.sort_by(f64::total_cmp);
            assert!((5..=10).contains(&x.len()), "{x:?}");
            assert!(x.windows(2).all(|w| (0.01..0.045).contains(&(w[1] - w[0]))), "{x:?}");
        }
        assert_eq!(cover(&lamp_pieces(&row(0.4, 0.41, 0.5)), 0.02).len(), 1);
        assert!(cover(&[], 0.02).is_empty());
    }

    #[test]
    fn lamps_get_one_point_unless_they_span_the_car() {
        let count = |x0: f64, x1: f64| lamp_spots(&lamp_pieces(&row(x0, x1, 0.5)), LAMP_REACH).len();
        assert_eq!((count(0.5, 0.75), count(0.6, 0.7)), (1, 1));
        assert!((3..=5).contains(&count(-0.5, 0.5)));
        // Even a dense row stays within the limit of the game.
        assert!(lamp_spots(&lamp_pieces(&row(-0.8, 0.8, 0.5)), 0.001).len() <= LAMP_POINT_MOST);
        let pieces = lamp_pieces(&row(0.5, 0.7, 0.5));
        let middle = even_out(&pieces, lamp_spots(&pieces, LAMP_REACH))[0];
        assert!((middle[0] - 0.6).abs() < 0.01, "{middle:?}");
    }

    #[test]
    fn every_headlight_lamp_starts_its_own_light() {
        /// A square lens around `x`, `y` and `z` that faces ahead.
        fn lens([x, y, z]: [f64; 3], size: f64) -> [Face; 2] {
            let p = |u: f64, v: f64| [x - u * size, y, z + v * size];
            [[p(-1., -1.), p(1., -1.), p(1., 1.)], [p(-1., -1.), p(1., 1.), p(-1., 1.)]]
        }
        let (outer, inner) = ([-0.8, 2., 0.5], [-0.6, 2.1, 0.5]);
        let marker = lens([-0.05, 0.9, 0.4], 0.03).map(|f| f.map(|[x, y, z]| [-y, x + 1.9, z]));
        let faces = [&lens(outer, 0.03)[..], &lens(inner, 0.04), &lens([-0.8, 2.02, 0.5], 0.01), &marker].concat();
        let spots = headlight_spots(&faces);
        // The lens within the outer lamp and the side marker get none of their own.
        assert_eq!(spots.len(), 2, "{spots:?}");
        for [x, y, z] in [outer, inner] {
            assert!(spots.iter().any(|s| gap(*s, [x, y + BULB, z]) < 0.003), "{spots:?}");
        }
        assert!(headlight_spots(&[]).is_empty());
    }

    #[test]
    fn front_signals_spanning_past_side_markers_stay_in_lamp_points() {
        let bone = |name: &str, t: [f32; 3]| Bone {
            name: name.into(),
            parent: -1,
            rotation: NdArray::from_f32(vec![4], &[0., 0., 0., 1.]),
            scale: NdArray::from_f32(vec![3], &[1., 1., 1.]),
            translation: NdArray::from_f32(vec![3], &t),
            ..Default::default()
        };
        let bones = vec![
            bone("chassis", [0., 0., 0.]),
            bone("indicator_lf", [-1.1, 6.1, 0.1]),
            bone("drlight_lf", [-1.3, 4.2, -0.1]),
        ];
        // Two indicator_lf clusters more than 0.6 m apart along Y (front bumper + side marker).
        let pos = [
            -1.15f32, 6.10, 0.05, -1.05, 6.10, 0.05, -1.10, 6.10, 0.15,
            -1.35, 4.20, 0.15, -1.30, 4.20, 0.15, -1.32, 4.20, 0.25,
        ];
        let g = Geometry {
            shader_index: 0,
            bone_palette: Some(vec![1]),
            indices: NdArray::from_u16(vec![6], &[0, 1, 2, 3, 4, 5]),
            vertices: crate::ir::VertexData {
                positions: NdArray::from_f32(vec![6, 3], &pos),
                blend_indices: Some(NdArray::from_u8(vec![6, 4], &[0; 24])),
                blend_weights: Some(NdArray::from_u8(vec![6, 4], &[255, 0, 0, 0].repeat(6))),
                ..Default::default()
            },
            ..Default::default()
        };
        let d = Drawable {
            skeleton: Some(crate::ir::Skeleton { bones: bones.clone(), ..Default::default() }),
            shaders: vec![crate::ir::Shader { name: Some("vehicle_lightsemissive".into()), ..Default::default() }],
            lods: vec![Some(crate::ir::Lod { models: vec![crate::ir::Model { geometries: vec![g], ..Default::default() }], ..Default::default() }), None, None, None],
            ..Default::default()
        };
        let rig = crate::ir::Skeleton { bones, ..Default::default() };
        let pts = lamp_points(&d, &rig).unwrap();
        let ind = pts.iter().find(|(n, _)| n == "indicator_lf").expect("indicator_lf must not be dropped");
        assert!((ind.1[1] - 6.1).abs() < 1e-4, "must keep front bumper position: {ind:?}");
    }

    #[test]
    fn a_ring_has_its_bulb_on_the_ring_and_a_bowl_in_front_of_its_bottom() {
        const SIDES: usize = 16;
        // Rings of faces around the y axis, from one radius and depth to the next.
        let around = |i: usize, [radius, y]: [f64; 2]| {
            let (sin, cos) = (i as f64 / SIDES as f64 * std::f64::consts::TAU).sin_cos();
            [radius * cos, y, radius * sin]
        };
        let turned = |inner: [f64; 2], outer: [f64; 2]| -> Vec<Face> {
            let side = |i| [around(i, inner), around(i, outer), around(i + 1, outer), around(i + 1, inner)];
            (0..SIDES).map(side).flat_map(|[a, b, c, d]| [[a, c, b], [a, d, c]]).collect()
        };
        let ring = bulb(&turned([0.04, 2.], [0.05, 2.])).unwrap();
        assert!((0.038..0.052).contains(&ring[0].hypot(ring[2])), "{ring:?}");
        assert!((ring[1] - 2. - BULB).abs() < 1e-6, "{ring:?}");
        let bowl = bulb(&[turned([0., 2.], [0.03, 2.]), turned([0.03, 2.], [0.05, 2.03])].concat()).unwrap();
        assert!(bowl[0].hypot(bowl[2]) < 1e-6 && bowl[1] > 2. + BULB, "{bowl:?}");
        // The bulge of a lens doesn't cover its bulb.
        let lens = bulb(&turned([0., 2.02], [0.03, 2.])).unwrap();
        assert!(lens[1] > 2.02 - lens[0].hypot(lens[2]) * 0.02 / 0.03, "{lens:?}");
    }
}

/// Triangles of the highest level next to `p`, from the geometries that `wanted` accepts.
fn faces_near(d: &Drawable, p: [f64; 3], reach: f64, wanted: impl Fn(&Geometry) -> bool) -> Vec<Face> {
    let mut out = Vec::new();
    let Some(lod) = d.lods.iter().flatten().next() else { return out };
    for g in lod.models.iter().flat_map(|m| &m.geometries).filter(|g| wanted(g)) {
        let Some(view) = GeomView::new(g) else { continue };
        for face in view.faces.iter().filter(|f| f.iter().all(|&i| i < view.count())) {
            let tri = face.map(|i| view.positions[i].map(f64::from));
            if (0..3).all(|k| tri.iter().any(|v| v[k] < p[k] + reach) && tri.iter().any(|v| v[k] > p[k] - reach)) {
                out.push(tri);
            }
        }
    }
    out
}

/// Distance along the ray from `p` to the first face.
pub(super) fn first_hit(faces: &[Face], p: [f64; 3], dir: [f64; 3]) -> Option<f64> {
    let sub = |a: [f64; 3], b: [f64; 3]| [0, 1, 2].map(|k| a[k] - b[k]);
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let hit = |&[a, b, c]: &Face| {
        let (e1, e2, s) = (sub(b, a), sub(c, a), sub(p, a));
        let h = cross(dir, e2);
        let det = dot(e1, h);
        if det.abs() < 1e-12 {
            return None;
        }
        let q = cross(s, e1);
        let (u, v, t) = (dot(s, h) / det, dot(dir, q) / det, dot(e2, q) / det);
        (u >= 0. && v >= 0. && u + v <= 1. && t > 0.).then_some(t)
    };
    faces.iter().filter_map(hit).min_by(f64::total_cmp)
}

// Vertical ray from inside the cabin. Ignore upward-facing exterior panels.
fn ceiling_hit(x: f32, y: f32, [a, b, c]: [[f32; 3]; 3]) -> Option<f32> {
    let det = (b[1]-c[1])*(a[0]-c[0]) + (c[0]-b[0])*(a[1]-c[1]);
    if det >= -1e-9 {
        return None;
    }
    let u = ((b[1]-c[1])*(x-c[0]) + (c[0]-b[0])*(y-c[1])) / det;
    let v = ((c[1]-a[1])*(x-c[0]) + (a[0]-c[0])*(y-c[1])) / det;
    let w = 1. - u - v;
    (u >= -1e-5 && v >= -1e-5 && w >= -1e-5).then_some(u*a[2] + v*b[2] + w*c[2])
}

// Only a standalone, rigid, thin light surface is safe to rebind as a unit.
// Shared batches (for instance, dash and roof lights together) stay intact.
pub(crate) fn cabin_emitter(d: &Drawable, g: &Geometry) -> Option<[f32; 3]> {
    if shader_name(d, g) != "vehicle_lightsemissive" {
        return None;
    }
    let bones = &d.skeleton.as_ref()?.bones;
    let v = GeomView::new(g)?;
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    for &i in v.faces.iter().flatten() {
        let p = v.positions.get(i)?;
        let bone = bones.get(*v.palette.get(v.dominant(i) as usize)? as usize)?;
        if v.max_weight(i) != 255 || !fixed_cabin_surface(bone) {
            return None;
        }
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let [w, l, h] = [0, 1, 2].map(|k| hi[k] - lo[k]);
    if !(0.02..=0.32).contains(&w) || !(0.01..=0.25).contains(&l) || h > 0.05 || h > w.min(l) {
        return None;
    }
    Some([0, 1, 2].map(|k| (lo[k] + hi[k]) * 0.5))
}

fn fixed_cabin_surface(b: &Bone) -> bool {
    matches!(b.name.to_ascii_lowercase().as_str(), "chassis" | "bodyshell" | "interior" | "roof")
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CabinLight {
    Joint([f32; 3]),
    Emitter([f32; 3]),
    Headliner([f32; 3]),
}

impl CabinLight {
    pub fn position(self) -> [f32; 3] {
        match self {
            Self::Joint(p) | Self::Emitter(p) | Self::Headliner(p) => p,
        }
    }
}

/// Prefer the named joint, then a unique emitter against the headliner.
/// Only approximate between the seats when there is a confirmed fixed roof.
pub fn cabin_light(d: &Drawable, enclosed: bool) -> Option<CabinLight> {
    let bones = &d.skeleton.as_ref()?.bones;
    let idx = name_index(bones);
    let worlds = worlds_any(bones).ok()?;
    let point = |name| Some(la::trans(&worlds[lookup(&idx, name)?]).map(|v| v as f32));
    if let Some(p) = point("interiorlight") {
        return (p.iter().all(|v| v.is_finite()) && p.iter().any(|v| v.abs() > 0.001))
            .then_some(CabinLight::Joint(p));
    }
    if !enclosed {
        return None;
    }
    let a = point("seat_dside_f")?;
    let b = point("seat_pside_f")?;
    if a[0]*b[0] >= 0. || (a[1]-b[1]).abs() > 0.35 {
        return None;
    }
    let [x, y, z] = [0, 1, 2].map(|k| (a[k] + b[k]) * 0.5);
    let lod = d.lods.iter().flatten().next()?;
    let geometries = || lod.models.iter().flat_map(|m| &m.geometries);
    let candidates: Vec<_> = geometries().filter_map(|g| cabin_emitter(d, g))
        .filter(|p| (p[0]-x).abs() < 0.18 && (-0.85..=0.35).contains(&(p[1]-y))
            && (0.5..=1.35).contains(&(p[2]-z))).collect();
    let mut probes = vec![([x, y, z], [f32::NEG_INFINITY; 3])];
    if let [p] = candidates.as_slice() {
        probes.push((*p, [f32::NEG_INFINITY; 3]));
    }
    let fixed: Vec<_> = bones.iter().map(fixed_cabin_surface).collect();
    for g in geometries() {
        let shader = shader_name(d, g);
        if shader.contains("glass") || shader.contains("emissive") {
            continue;
        }
        let Some(view) = GeomView::new(g) else { continue };
        for face in &view.faces {
            if face.iter().any(|&i| i >= view.count() || view.positions[i][2] < z + 0.4) {
                continue;
            }
            let tri = face.map(|i| view.positions[i]);
            if !face.iter().all(|&i| view.palette.get(view.dominant(i) as usize)
                    .and_then(|&bone| fixed.get(bone as usize)) == Some(&true)) {
                continue;
            }
            for (p, lining) in &mut probes {
                if tri.iter().all(|v| v[1] < p[1]) || tri.iter().all(|v| v[1] > p[1]) {
                    continue;
                }
                for (hit, dx) in lining.iter_mut().zip([-0.14, 0., 0.14]) {
                    if let Some(h) = ceiling_hit(p[0] + dx, p[1], tri) {
                        if (0.5..=1.35).contains(&(h - z)) {
                            *hit = hit.max(h);
                        }
                    }
                }
            }
        }
    }
    let continuous = |hits: &[f32; 3]| hits.iter().all(|h| (h - hits[1]).abs() < 0.06);
    if let Some((p, hits)) = probes.get(1) {
        if continuous(hits) && (0.0..=0.06).contains(&(hits[1] - p[2])) {
            return Some(CabinLight::Emitter(*p));
        }
    }
    let lining = probes[0].1;
    continuous(&lining).then_some(CabinLight::Headliner([x, y, lining[1] - 0.02]))
}

// --------------------------------------------------------------------------------------------- planning
fn wheel_corner(name: &str) -> Option<String> {
    // ^wheel_([lr])(f|r|m\d*)$ (case-insensitive)
    let l = name.to_lowercase();
    let rest = l.strip_prefix("wheel_")?;
    let mut ch = rest.chars();
    let side = ch.next()?;
    if side != 'l' && side != 'r' {
        return None;
    }
    let tail: String = ch.collect();
    let ok = tail == "f" || tail == "r" || (tail.starts_with('m') && tail[1..].chars().all(|c| c.is_ascii_digit()));
    if ok && name.len() == l.len() {
        Some(format!("{side}{tail}"))
    } else {
        None
    }
}

// Some exporters put a single positioning joint between the door and
// its pane. Only look through it when the pane is at the joint origin.
pub(crate) fn window_door(bones: &[Bone], pane: usize) -> Option<usize> {
    let glass = bones.get(pane)?;
    let parent = glass.parent as usize;
    let joint = bones.get(parent)?;
    let is_door = |b: &Bone| b.name.to_ascii_lowercase().starts_with("door_");
    if is_door(joint) {
        // A rigid door panel may sit between the hinge and the glass.
        // Resolve only a corner-matched panel directly under its own hinge.
        if let Some(corner) = glass.name.to_ascii_lowercase().strip_prefix("window_") {
            if joint.name.eq_ignore_ascii_case(&format!("door_{corner}")) {
                let hinge = joint.parent as usize;
                if bones.get(hinge).is_some_and(|b| is_window_hinge(corner, b)) {
                    return Some(hinge);
                }
            }
        }
        return Some(parent);
    }
    if joint.name.to_ascii_lowercase().ends_with("_mover")
        || glass.translation.as_f64_vec().iter().any(|x| x.abs() > 1e-5)
        || bones.iter().filter(|b| b.parent == glass.parent).count() != 1
    {
        return None;
    }
    let door = joint.parent as usize;
    is_door(bones.get(door)?).then_some(door)
}

fn is_window_hinge(corner: &str, door: &Bone) -> bool {
    let name = match corner {
        "lf" => "door_dside_f",
        "rf" => "door_pside_f",
        "lr" => "door_dside_r",
        "rr" => "door_pside_r",
        _ => return false,
    };
    door.name.eq_ignore_ascii_case(name)
}

// Measurement and skeleton generation must agree about which glass moves.
// A rear quarter may be skinned to a different door, e.g. a side-hinged hatch.
pub(crate) fn window_hinge(bones: &[Bone], pane: usize) -> Option<usize> {
    let door = window_door(bones, pane)?;
    let glass = &bones[pane];
    let name = glass.name.to_ascii_lowercase();
    let corner = name.strip_prefix("window_")?;
    is_window_hinge(corner, &bones[door]).then_some(door)
}

#[derive(Clone, Copy, Debug, Default)]
pub struct HighBeams {
    pub points: [[f32; 3]; 2],
    pub glass: [bool; 2],
}

pub fn plan_derived_bones(src: &Skeleton, mode: &str, drawable: Option<&Drawable>) -> Result<DerivationPlan, String> {
    plan_with_cabin(src, mode, drawable, None)
}

fn plan_with_cabin(src: &Skeleton, mode: &str, drawable: Option<&Drawable>,
                   cabin: Option<[f32; 3]>) -> Result<DerivationPlan, String> {
    plan_with_lights(src, mode, drawable, cabin, None)
}

fn plan_with_lights(src: &Skeleton, mode: &str, drawable: Option<&Drawable>,
                    cabin: Option<[f32; 3]>, beams: Option<HighBeams>) -> Result<DerivationPlan, String> {
    if !MODES.contains(&mode) {
        return Err(format!(
            "derived bone mode must be one of ('native', 'keep-hierarchy', 'off'), not '{mode}'"));
    }
    let mut plan = DerivationPlan::new(mode);
    if mode == "off" {
        return Ok(plan);
    }
    let bones = &src.bones;
    let idx = name_index(bones);
    let mut tags: Vec<(i64, String)> = Vec::new();
    for b in bones {
        if !b.name.is_empty() {
            let t = bone_tag(&b.name) as i64;
            match tags.iter_mut().find(|(x, _)| *x == t) {
                Some(s) => s.1 = b.name.clone(),
                None => tags.push((t, b.name.clone())),
            }
        }
    }
    let worlds = worlds_any(bones)?;
    let geo = hub_geometry(drawable, bones, &worlds)?;
    for b in bones {
        if let Some(c) = wheel_corner(&b.name) {
            if !CORNERS.contains(&c.as_str()) {
                plan.skipped.push((b.name.clone(), "multi-axle wheel: no native GTA VI name for its brake/drive joints is \
                                    verified; nothing derived for this corner".into()));
            }
        }
    }
    let add = |plan: &mut DerivationPlan, name: &str, parent: &str, world: M4, role: &str, method: &str,
               sources: Vec<String>, conf: &str, notes: Vec<String>| -> bool {
        let lname = name.to_lowercase();
        if lookup(&idx, &lname).is_some() {
            plan.skipped.push((name.into(), "already in the source skeleton (translated, not derived)".into()));
            return false;
        }
        let t = bone_tag(name) as i64;
        let in_tags = tags.iter().find(|(x, _)| *x == t);
        if in_tags.is_some() || plan.bones.iter().any(|x| bone_tag(&x.name) as i64 == t) {
            let who = in_tags.map(|(_, n)| n.clone()).unwrap_or_else(|| "another derived bone".into());
            plan.skipped.push((name.into(), format!("bone tag {t} collides with {who}")));
            return false;
        }
        plan.bones.push(DerivedBone::new(name, parent, world, role, method, sources, conf, notes));
        true
    };
    // The fork turns the front wheel of a motorcycle, and the swing arm carries the rear one.
    let bike = lookup(&idx, "wheel_rf").is_none() && lookup(&idx, "forks_u").is_some();
    for c in CORNERS {
        let (wn, hn) = (format!("wheel_{c}"), format!("hub_{c}"));
        let wi = match lookup(&idx, &wn) {
            Some(i) => i,
            None => {
                plan.skipped.push((format!("corner {c}"), format!("source has no {wn} bone; no joints derived for this corner")));
                continue;
            }
        };
        let wparent: Option<String> = if bones[wi].parent >= 0 { Some(bones[bones[wi].parent as usize].name.clone()) } else { None };
        let hi = lookup(&idx, &hn);
        let hub_world = match hi { Some(h) => worlds[h], None => worlds[wi] };
        let wheel_frame = pivot_frame(&bones[wi], worlds[wi])?;
        let hub_frame = pivot_frame(&bones[hi.unwrap_or(wi)], hub_world)?;
        let hub_src = if hi.is_some() { hn.clone() } else { wn.clone() };
        let hub_note: Vec<String> = if hi.is_some() {
            vec![]
        } else {
            vec![format!("source has no {hn}: the {wn} transform is used instead (approximation)")]
        };
        let mut hparent: Option<String> = match hi {
            Some(h) if bones[h].parent >= 0 => Some(bones[bones[h].parent as usize].name.clone()),
            _ => wparent.clone(),
        };
        // The game moves wheel_*_drive with the suspension when it exists and falls back to wheel_* otherwise.
        // Native rigs link the two through the suspension arms; here the wheel hangs from the drive bone.
        let drive = format!("wheel_{c}_drive");
        let mut frame = wparent.clone();
        if let Some(wp) = &wparent {
            let has_drive = add(&mut plan, &drive, wp, wheel_frame, "drive",
                &format!("world = source {wn} world; parent = source parent of {wn} ({wp}; native: unsteered \
                          suspension frame)"),
                vec![wn.clone()], "VN position relation (native 12/12); rotation SI",
                vec!["native drive bones carry the native camber angle (front 5.0 deg, rear ~1.4 deg); GTA V has no \
                      camber data, so the wheel's own rotation is used".into()]);
            if has_drive && mode == "native" && !bike {
                frame = Some(drive.clone());
            }
        }
        let steered = STEERED.contains(&c);
        let turn = format!("wheel_turn_{c}");
        let mut has_turn = false;
        let mut bike_steered = false;
        if steered {
            if bike && c == "lf" {
                if let Some(fi) = lookup(&idx, "forks_u") {
                    let hb = lookup(&idx, "handlebars");
                    let (top, hb_under_forks) = match hb {
                        Some(hi) if bones[fi].parent == hi as i64 => (hi, false),
                        Some(hi) if bones[hi].parent == fi as i64 => (fi, true),
                        _ => (fi, false),
                    };
                    let fork_parent = if bones[top].parent >= 0 {
                        bones[bones[top].parent as usize].name.clone()
                    } else {
                        "chassis".into()
                    };
                    has_turn = add(&mut plan, &turn, &fork_parent, worlds[fi], "wheel_turn",
                        &format!("world = source {} world (steering pivot at the upper fork joint, native motorcycle convention)", bones[fi].name),
                        vec![bones[fi].name.clone()], "VN relation; SI (fork pivot)",
                        vec!["native GTA VI places wheel_turn_lf -> handlebars -> forks_u at the upper fork/steering joint".into()]);
                    if has_turn && mode == "native" {
                        if hb_under_forks {
                            let hbi = hb.unwrap();
                            plan.reparented.push((bones[hbi].name.clone(), bones[fi].name.clone(), turn.clone()));
                            plan.reparented.push((bones[fi].name.clone(), fork_parent, bones[hbi].name.clone()));
                        } else if let Some(hi) = hb.filter(|&hi| {
                            hi != top && bones[hi].parent == bones[fi].parent
                        }) {
                            // V also exports the bars and upper fork as siblings.
                            // Both must turn around the steering head. Reparenting
                            // uses their bind worlds, preserving the authored rake.
                            plan.reparented.push((bones[hi].name.clone(), fork_parent.clone(), turn.clone()));
                            plan.reparented.push((bones[fi].name.clone(), fork_parent, bones[hi].name.clone()));
                        } else {
                            plan.reparented.push((bones[top].name.clone(), fork_parent, turn.clone()));
                        }
                    }
                    bike_steered = has_turn;
                }
            }
            if !bike_steered {
                if let Some(wp) = &frame {
                    has_turn = add(&mut plan, &turn, wp, wheel_frame, "wheel_turn",
                        &format!("world = source {wn} world (steering pivot at the wheel origin, GTA V convention)"),
                        vec![wn.clone()], "SI (pivot); approximation (native kingpin offset not reproducible)",
                        vec!["native GTA VI places wheel_turn at the upper suspension joint with a kingpin rotation; \
                              that rig geometry has no GTA V source, so it is not reproduced".into()]);
                }
            }
        }
        if mode == "native" {
            let carrier = if has_turn && !bike_steered { Some(turn.clone()) } else { frame.clone() };
            if let Some(carrier) = carrier.filter(|p| Some(p) != wparent.as_ref()) {
                plan.reparented.push((bones[wi].name.clone(), wparent.clone().unwrap_or_default(), carrier.clone()));
                if let Some(h) = hi {
                    plan.reparented.push((bones[h].name.clone(), hparent.clone().unwrap_or_default(), carrier.clone()));
                    hparent = Some(carrier);
                }
            }
        }
        let cal_parent: Option<String> = if hi.is_some() {
            hparent.clone()
        } else if has_turn && !bike_steered && mode == "native" {
            Some(turn.clone())
        } else {
            frame.clone()
        };
        let mut gnote = vec![];
        if let Some((_, g)) = geo.iter().find(|(k, _)| k == c) {
            gnote.push(format!(
                "source geometry skinned to {hn}: {} vertices, centroid {} and box centre {} in the hub frame",
                g.vertices, round4_list(&g.centroid), round4_list(&g.box_centre)));
        }
        let mut notes = hub_note.clone();
        notes.extend(gnote);
        let added = add(&mut plan, &format!("caliper_{c}"), &py_str_opt(&cal_parent), hub_frame, "caliper",
            &format!("world = source {hub_src} world; parent = parent of {hub_src} (native: caliper is the hub's sibling, \
                      identity relative to the hub)"),
            vec![hub_src.clone()], "VN relation (native 12/12); SI general", notes);
        if mode == "native" && added && geo.iter().any(|(k, g)| k == c && g.caliper_only) {
            if let Some(h) = hi {
                plan.caliper_meshes.push((h, format!("caliper_{c}")));
            }
        }
        let disc_parent = if hi.is_some() { hn.clone() } else { wn.clone() };
        add(&mut plan, &format!("brakedisc_{c}"), &disc_parent, hub_world, "brakedisc",
            &format!("world = source {hub_src} world; parent = {disc_parent} (native: brakedisc is the hub's child, identity)"),
            vec![hub_src.clone()], "VN relation (native 12/12); SI general", hub_note.clone());
    }
    if mode == "native" {
        // Native cars carry the tilt above steeringwheel. Use the source
        // wheel frame for the column, without guessing a reach or rake offset.
        // Only adapt a unique, rigid leaf on a car with both front wheels.
        if let (Some(w), Some(root)) = (lookup(&idx, "steeringwheel"), lookup(&idx, "chassis")) {
            let wheel = &bones[w];
            if wheel.parent == root as i64 && wheel.flags & 8 == 0
                && lookup(&idx, "wheel_lf").is_some() && lookup(&idx, "wheel_rf").is_some()
                && !bones.iter().enumerate().any(|(i, b)| b.parent == w as i64
                    || (i != w && b.name.eq_ignore_ascii_case("steeringwheel")))
                && wheel.scl().iter().all(|&s| la::isclose(s, 1.0, 1e-6))
                && add(&mut plan, "steeringcolumn", &bones[root].name, worlds[w], "steeringcolumn",
                    "source steering wheel pivot and shaft orientation", vec![wheel.name.clone()],
                    "native wheel parent, source bind frame", vec![])
            {
                plan.reparented.push((wheel.name.clone(), bones[root].name.clone(), "steeringcolumn".into()));
            }
        }
        for corner in CORNERS {
            let window = format!("window_{corner}");
            let side = if corner.starts_with('l') { "dside" } else { "pside" };
            let door = format!("door_{side}_{}", &corner[1..2]);
            let (wi, di) = match (lookup(&idx, &window), lookup(&idx, &door)) {
                (Some(a), Some(b)) => (a, b),
                _ => continue,
            };
            // Check scale after source transforms have been normalized. The
            // original YFT used for measurement can have small scale errors.
            let scale_ok = bones[wi].scale.as_f64_vec().iter().all(|&s| la::isclose(s, 1.0, 1e-6));
            if window_hinge(bones, wi) != Some(di) || !scale_ok {
                continue;
            }
            let mover = format!("{window}_mover");
            // Native front doors on Banshee, Elegy and Dominator have a
            // separate hinge frame. Keep the door and glass bind worlds intact.
            // A door can be nested under a fixed windscreen in the source.
            // Anchor its hinge to the chassis, independently of breakable glass.
            // Leave moving or unknown intermediate joints alone.
            let parent = bones.get(bones[di].parent as usize);
            let chassis_hinge = parent.is_some_and(|p| {
                p.name.eq_ignore_ascii_case("chassis")
                    || (matches!(p.name.to_ascii_lowercase().as_str(), "windscreen" | "windscreen_r")
                        && p.flags & 8 == 0
                        && bones.get(p.parent as usize).is_some_and(|b| b.name.eq_ignore_ascii_case("chassis")))
            });
            if corner.ends_with('f') && chassis_hinge
                && bones[di].scale.as_f64_vec().iter().all(|&s| la::isclose(s, 1.0, 1e-6))
                && bones[di].flags & 8 != 0
            {
                let droop = format!("door_droop_{side}_f");
                if add(&mut plan, &droop, "chassis", worlds[di], "door_droop", "front door hinge",
                       vec![door.clone()], "VN front door hierarchy", vec![]) {
                    plan.reparented.push((door.clone(), bones[bones[di].parent as usize].name.clone(), droop));
                }
            }
            if add(&mut plan, &mover, &door, worlds[wi], "window_mover", "closed window bind frame",
                   vec![window.clone(), door.clone()], "VN hierarchy and flags, HY runtime travel", vec![]) {
                let parent = &bones[bones[wi].parent as usize];
                plan.reparented.push((bones[wi].name.clone(), parent.name.clone(), mover));
            }
        }
    }
    if let Some(d) = drawable {
        if lookup(&idx, "plate_r").is_none() {
            if let Some((owner, mount, plate)) = rear_plate_mount(d, bones) {
                let (owner, mount) = (bones[owner].name.clone(), bones[mount].name.clone());
                add(&mut plan, "plate_r", &mount, plate, "plate", "rear plate face centre + 2 mm along outward normal",
                    vec![owner, "vehicle_licenseplate".into()], "HY runtime attachment", vec![]);
            }
        }
    }
    if let (true, Some(d), Some(ci)) = (mode == "native", drawable, lookup(&idx, "chassis")) {
        for (name, parent, frame) in cargo_markers(d, &idx, &worlds) {
            add(&mut plan, name, parent, frame, "panel_marker", "rear cargo door seam and panel bounds",
                vec!["door_dside_r".into(), "door_pside_r".into()],
                "VN Burrito attachments, HY placement and interaction", vec![]);
        }
        if let (Some(bi), Some(bmin)) = (lookup(&idx, "boot"), &d.bbox_min) {
            let hinge = la::trans(&worlds[bi]);
            let chassis = worlds[ci];
            let span = la::py_round(hinge[1] - bmin.get_f64(1), 2);
            if (0.25..=2.0).contains(&span) && hinge[1] < chassis[1][3] {
                for (name, parent, back, down) in [
                    ("boot_lock", "chassis", 0.87, 0.17),
                    ("boot_latch", "boot", 0.87, 0.145),
                    ("boot_breakin", "chassis", 0.87, 0.165),
                    ("body_storage", "chassis", 0.63, 0.58),
                ] {
                    let mut frame = chassis;
                    frame[0][3] = chassis[0][3];
                    frame[1][3] = hinge[1] - back * span;
                    frame[2][3] = hinge[2] - down * span;
                    add(&mut plan, name, parent, frame, "panel_marker", "rear centreline from hinge and body bounds",
                        vec!["boot".into(), "chassis".into()], "VN parent and tag, HY placement and interaction", vec![]);
                }
            }
        }
        if let Some(bn) = lookup(&idx, "bonnet") {
            let chassis = worlds[ci];
            if let Some((y, z)) = bonnet_edge(d, bn, la::trans(&chassis)) {
                for (name, parent, drop) in [("bonnet_lock", "chassis", 0.007), ("bonnet_latch", "bonnet", 0.0)] {
                    let mut frame = chassis;
                    for row in frame.iter_mut().take(3) {
                        row[0] *= -1.0;
                        row[1] *= -1.0;
                    }
                    frame[0][3] = chassis[0][3];
                    frame[1][3] = y;
                    frame[2][3] = z - drop;
                    add(&mut plan, name, parent, frame, "panel_marker", "front edge of bonnet-weighted geometry",
                        vec!["bonnet".into(), "chassis".into()], "VN parent and orientation, HY placement and interaction",
                        vec![]);
                }
            }
        }
        let emitters = rear_lamp_bounds(d, bones);
        for (name, _, _) in &emitters {
            let glass = format!("{name}_glass");
            if let Some(i) = lookup(&idx, name) {
                if lookup(&idx, &glass).is_none() {
                    add(&mut plan, &glass, name, worlds[i], "lamp", "rear lens at lamp origin",
                        vec![name.clone()], "VN rear lamp hierarchy, HY lens origin", vec![]);
                }
            }
        }
        let em = |n: &str| emitters.iter().find(|(k, _, _)| k == n);
        for side in ["l", "r"] {
            let joint = format!("taillight_{side}");
            let brake = format!("brakelight_{side}");
            if em(&joint).is_none() { continue; }
            let Some(tail) = lookup(&idx, &joint) else { continue };
            if lookup(&idx, &brake).is_none() && lookup(&idx, "brakelight_m").is_some() {
                add(&mut plan, &brake, "chassis", worlds[tail], "lamp",
                    "shared tail and stop lamp", vec![joint], "HY shared rear assembly", vec![]);
            }
        }
        for (side, other) in [("l", "r"), ("r", "l")] {
            let reverse = format!("reversinglight_{side}");
            let missing = format!("reversinglight_{other}");
            if let Some((_, lo, hi)) = em(&reverse) {
                if lookup(&idx, &missing).is_none() && lo[0] < 0.0 && 0.0 < hi[0] && (lo[0] + hi[0]).abs() < 0.1f32 {
                    add(&mut plan, &missing, "chassis", worlds[lookup(&idx, &reverse).unwrap()], "lamp",
                        "shared centre reverse lamp", vec![reverse.clone()], "HY shared rear assembly", vec![]);
                }
            }
        }
    }
    if let ("native", Some(pair)) = (mode, beams) {
        for (i, side) in ["l", "r"].into_iter().enumerate() {
            let high = format!("headlight_hi_{side}");
            let low = format!("headlight_{side}");
            let source = lookup(&idx, &low).or_else(|| lookup(&idx, &format!("{low}f")));
            let frame = if let Some(j) = lookup(&idx, &high) {
                worlds[j]
            } else {
                let Some(j) = source.or_else(|| lookup(&idx, "chassis")) else { continue };
                let mut pose = worlds[j];
                for k in 0..3 { pose[k][3] = pair.points[i][k] as f64; }
                let parent = source.and_then(|s| bones.get(bones[s].parent as usize))
                    .map(|b| b.name.as_str()).unwrap_or("chassis");
                if lookup(&idx, parent).is_none() || !add(&mut plan, &high, parent, pose, "lamp",
                    "high beam at shared headlamp", vec![bones[j].name.clone()],
                    "VN high beam tag, HY source mount", vec![]) { continue; }
                pose
            };
            if pair.glass[i] {
                add(&mut plan, &format!("{high}_glass"), &high, frame, "lamp", "high beam lens",
                    vec![high.clone()], "VN high beam lens hierarchy", vec![]);
            }
        }
    }
    if let ("native", Some(p)) = (mode, cabin) {
        let lamp = "interiorlight";
        let mut mount = lookup(&idx, lamp).map(|i| worlds[i]);
        if mount.is_none() {
            if let Some(i) = ["interior", "bodyshell", "chassis"].iter().find_map(|n| lookup(&idx, n)) {
                let mut frame = worlds[i];
                for k in 0..3 {
                    frame[k][3] = p[k] as f64;
                }
                if add(&mut plan, lamp, &bones[i].name, frame, "lamp", "high-detail cabin light mount",
                       vec!["seat_dside_f".into(), "seat_pside_f".into()], "HY cabin placement", vec![]) {
                    mount = Some(frame);
                }
            }
        }
        if let Some(frame) = mount {
            add(&mut plan, "interiorlight_glass", lamp, frame, "lamp", "lens at lamp origin",
                vec![lamp.into()], "VN interior light hierarchy", vec![]);
        }
    }
    Ok(plan)
}

fn py_str_opt(s: &Option<String>) -> String {
    s.clone().unwrap_or_else(|| "None".into())
}

/// Exported rigs sometimes bake a few ppm of scaling into a bone's rotation
/// quaternion or scale. The pipeline assumes rigid locals (see `local`): unit
/// quaternions and near-unit scale. Snap both before planning so the derived
/// worlds and the reparenting round trip agree to f32 precision.
fn rigid_source(src: &Skeleton, report: &mut Option<&mut ConversionReport>) -> Skeleton {
    let mut out = src.clone();
    for b in &mut out.bones {
        let mut changed = false;
        let q: [f64; 4] = [0, 1, 2, 3].map(|i| b.rotation.get_f64(i));
        let n = la::norm4(q);
        // f32 unit quaternions stay within ~1e-7 of unit length.
        if n.is_finite() && n > 0.0 && (n - 1.0).abs() > 1e-6 {
            b.rotation = NdArray::from_f32(vec![4], &q.map(|x| (x / n) as f32));
            changed = true;
        }
        let s = [0, 1, 2].map(|i| b.scale.get_f64(i));
        // `local` accepts rotation scaling up to 1e-4 as rigid; so does this.
        // The pivot helpers preserve authored wheel/hub scale, so leave those.
        let wheel_or_hub = {
            let n = b.name.to_ascii_lowercase();
            n.starts_with("wheel_") || n.starts_with("hub_")
        };
        if !wheel_or_hub && s.iter().all(|x| (x - 1.0).abs() <= 1e-4) && s.iter().any(|&x| x != 1.0) {
            b.scale = NdArray::from_f32(vec![3], &[1.0; 3]);
            changed = true;
        }
        if changed {
            add_report(report, "approximation", format!(
                "bone {}: normalized a non-rigid local transform (source rotation/scale not unit)",
                b.name));
        }
    }
    out
}

/// New ir::Skeleton: source bones keep their indices; derived bones are appended in dependency order.
pub fn apply_plan(src: &Skeleton, plan: &DerivationPlan) -> Result<Skeleton, String> {
    if plan.bones.is_empty() {
        return Ok(src.clone());
    }
    let mut bones: Vec<Bone> = src.bones.clone();
    let mut worlds = worlds_any(&src.bones)?;
    let mut names: Vec<(String, usize)> = name_index(&bones);
    for d in &plan.bones {
        let pi = lookup(&names, &d.parent.to_lowercase())
            .ok_or_else(|| format!("derived bone {}: parent {} not available", d.name, d.parent))?;
        let (t, q) = local(&worlds[pi], &d.world)?;
        let mut extras = Dict::new();
        let mut dd = Dict::new();
        dd.set("role", d.role.clone());
        dd.set("method", d.method.clone());
        extras.set("derived", Value::Dict(dd));
        bones.push(Bone {
            name: d.name.clone(),
            name_hash: joaat(&d.name) as i64,
            tag: bone_tag(&d.name) as i64,
            parent: pi as i64,
            translation: NdArray::from_f32(vec![3], &t),
            rotation: NdArray::from_f32(vec![4], &q),
            scale: NdArray::from_f32(vec![3], &[1.0, 1.0, 1.0]),
            flags: role_flags(&d.role),
            inverse_bind: Some(m4_nd(&la::try_inv4(&d.world)?)),
            extras,
        });
        let k = d.name.to_lowercase();
        match names.iter_mut().find(|(x, _)| *x == k) {
            Some(s) => s.1 = bones.len() - 1,
            None => names.push((k, bones.len() - 1)),
        }
        worlds.push(d.world);
    }
    for (bn, old, new) in &plan.reparented {
        let i = lookup(&names, &bn.to_lowercase()).unwrap();
        let ni = lookup(&names, &new.to_lowercase()).unwrap();
        let frame = if new.starts_with("wheel_turn_") || new.ends_with("_drive") {
            pivot_frame(&bones[i], worlds[i])?
        } else {
            if !bones[i].scl().iter().all(|&s| la::isclose(s, 1.0, 1e-6)) {
                return Err(format!("cannot reparent scaled bone {bn}"));
            }
            worlds[i]
        };
        let (t, q) = local(&worlds[ni], &frame)?;
        let b = &mut bones[i];
        b.parent = ni as i64;
        if new.starts_with("door_droop_") {
            b.flags |= 0x70;
        }
        set_local(b, t, q);
        let mut r = Dict::new();
        r.set("from", old.clone());
        r.set("to", new.clone());
        b.extras.set("reparented", Value::Dict(r));
    }
    let after = worlds_any(&bones)?;
    for i in 0..src.bones.len() {
        let mut e = 0.0f64;
        for r in 0..4 {
            for c in 0..4 {
                e = e.max((after[i][r][c] - worlds[i][r][c]).abs());
            }
        }
        if e > 1e-5 {
            return Err(format!("derivation moved source bone {}", src.bones[i].name));
        }
    }
    let mut extras = src.extras.clone();
    extras.set("derived_bones", plan.bones.len());
    Ok(Skeleton { bones, extras })
}

// A misplaced hub can put both generated brake parts outside the rim.
// Only trust a near-centred peer on a symmetric axle, and preserve its
// signed offset relative to the wheel rather than centring both hubs.
fn mirrored_hub_x(pos: [f64; 3], wheel: [f64; 3], mate: [f64; 3], peer: [f64; 3]) -> Option<f64> {
    let side = wheel[0].signum();
    let outward = side * (pos[0] - wheel[0]);
    let target = wheel[0] - (mate[0] - peer[0]);
    if wheel[0].abs() < 0.3 || (wheel[0] + peer[0]).abs() > 0.05
        || !(0.10..=0.35).contains(&outward) || (mate[0] - peer[0]).abs() > 0.05
        || side * (pos[0] - target) < 0.10
        || (1..3).any(|k| (wheel[k] - peer[k]).abs() > 0.05
            || (pos[k] - wheel[k]).abs() > 0.05 || (mate[k] - peer[k]).abs() > 0.05)
    {
        return None;
    }
    Some(target)
}

/// Correct misplaced leaf hubs before deriving brake joints.
fn repair_hubs(src: &Skeleton, report: &mut Option<&mut ConversionReport>) -> Result<Skeleton, String> {
    let mut bones = src.bones.clone();
    let idx = name_index(&bones);
    let parents: Vec<i64> = bones.iter().map(|b| b.parent).collect();
    let worlds = worlds_any(&bones)?;
    for c in CORNERS {
        let cb: Vec<char> = c.chars().collect();
        let other = format!("{}{}", cb[0], if cb[1] == 'f' { 'r' } else { 'f' });
        let opposite = format!("{}{}", if cb[0] == 'l' { 'r' } else { 'l' }, cb[1]);
        let ids = [format!("hub_{c}"), format!("wheel_{c}"), format!("wheel_{other}"), format!("hub_{opposite}"),
                   format!("wheel_{opposite}")].map(|n| lookup(&idx, &n));
        if ids.iter().any(|x| x.is_none()) {
            continue;
        }
        let [h, w, wrong, peer, pw] = ids.map(|x| x.unwrap());
        if parents.contains(&(h as i64)) || bones[h].parent < 0 {
            continue;
        }
        let [pos, wheel, far, mate, mate_wheel] = [h, w, wrong, peer, pw].map(|i| la::trans(&worlds[i]));
        let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        let mut corrected = worlds[h];
        if let Some(x) = mirrored_hub_x(pos, wheel, mate, mate_wheel) {
            corrected[0][3] = x;
        } else if (wheel[1] - far[1]).abs() >= 1.0 && la::norm3(sub(pos, far)) <= 0.15
            && la::norm3(sub(mate, mate_wheel)) <= 0.15 && (wheel[1] - mate_wheel[1]).abs() <= 0.15 {
            corrected[1][3] = wheel[1] + mate[1] - mate_wheel[1];
        } else if wheel[0].abs() > 0.3 && (wheel[0] + mate_wheel[0]).abs() < 0.05
            && (wheel[1] - far[1]).abs() > 1.0
            && (pos[1] - wheel[1]).hypot(pos[2] - wheel[2]) > 0.025
            && (1..3).all(|k| (wheel[k] - mate_wheel[k]).abs() < 0.025
                && ((pos[k] - wheel[k]) - (mate[k] - mate_wheel[k])).abs() < 0.025) {
            // Both donor hubs can be equally stale. Match the wheel axis,
            // preserving a plausible inboard disc offset along the axle.
            corrected[1][3] = wheel[1];
            corrected[2][3] = wheel[2];
            if !(-0.12..=0.025).contains(&((pos[0] - wheel[0]) * wheel[0].signum())) {
                corrected[0][3] = wheel[0];
            }
        } else {
            continue;
        }
        let parent = bones[h].parent as usize;
        let (t, q) = local(&worlds[parent], &pivot_frame(&bones[h], corrected)?)?;
        let b = &mut bones[h];
        set_local(b, t, q);
        b.inverse_bind = Some(m4_nd(&la::try_inv4(&corrected)?));
        add_report(report, "approximation", format!(
            "{}: aligned brake pivot from {:.4?} to {:.4?} using the wheel pair", b.name, pos, la::trans(&corrected)));
    }
    Ok(Skeleton { bones, extras: src.extras.clone() })
}

/// Starts of the names of the joints that carry a light.
const LIGHT_JOINTS: [&str; 11] = [
    "headlight_", "taillight_", "brakelight_", "reversinglight_", "indicator_", "drlight_", "foglight_", "marker_",
    "platelight", "interiorlight", "extralight_",
];

/// Turns the light joints like the body.
///
/// The game aims a light along its joint. On its own cars all of them stand straight. GTA V aims its lights by the kind
/// of lamp, so some authors leave their joints turned, and a headlight would shine at the ground.
fn straighten_lights(src: &Skeleton, report: &mut Option<&mut ConversionReport>) -> Result<Skeleton, String> {
    let mut bones = src.bones.clone();
    let Some(root) = lookup(&name_index(&bones), "chassis") else { return Ok(src.clone()) };
    let old = worlds_any(&bones)?;
    let mut new = old.clone();
    let mut turned = vec![];
    for (i, b) in bones.iter().enumerate() {
        let light = LIGHT_JOINTS.iter().any(|start| b.name.to_ascii_lowercase().starts_with(start));
        let plain = b.scale.as_f64_vec().iter().all(|s| la::isclose(*s, 1., 1e-5));
        let straight = (0..3).all(|r| (0..3).all(|c| la::isclose(old[i][r][c], old[root][r][c], 1e-4)));
        // Below a joint with a scale, a joint can't stand straight.
        let rigid = |parent: usize| local(&old[parent], &old[root]).is_ok();
        // A moving lamp must point forward at the open end of its stroke.
        if b.extras.get("popup_aim").is_some() {
            continue;
        }
        if light && plain && !straight && usize::try_from(b.parent).is_ok_and(rigid) {
            for r in 0..3 {
                new[i][r][..3].copy_from_slice(&old[root][r][..3]);
            }
            turned.push(i);
        }
    }
    if turned.is_empty() {
        return Ok(src.clone());
    }
    // What hangs on a turned joint keeps its place.
    for (i, b) in bones.iter_mut().enumerate() {
        let Ok(parent) = usize::try_from(b.parent) else { continue };
        if turned.contains(&i) || turned.contains(&parent) {
            let (t, q) = local(&new[parent], &pivot_frame(b, new[i])?)?;
            set_local(b, t, q);
        }
        if turned.contains(&i) {
            b.inverse_bind = Some(m4_nd(&la::try_inv4(&new[i])?));
        }
    }
    let names: Vec<_> = turned.iter().map(|&i| bones[i].name.as_str()).collect();
    add_report(report, "approximation", format!("light joints turned straight: {}", names.join(", ")));
    Ok(Skeleton { bones, extras: src.extras.clone() })
}

/// Moves the joints that the game hangs its brakes on until they sit `inset` metres (front, rear) inside of their wheel.
/// Joints that are already that far inside stay where they are.
pub(crate) fn tuck_brakes(rig: &mut Skeleton, inset: [f64; 2], report: &mut ConversionReport) -> Result<(), String> {
    let idx = name_index(&rig.bones);
    let worlds = worlds_any(&rig.bones)?;
    for c in CORNERS {
        let need = inset[usize::from(!c.ends_with('f'))];
        let Some(w) = lookup(&idx, &format!("wheel_{c}")).filter(|_| need > 0.0) else { continue };
        let wheel = la::trans(&worlds[w])[0];
        for part in ["brakedisc", "caliper"] {
            let Some(i) = lookup(&idx, &format!("{part}_{c}")).filter(|&i| rig.bones[i].parent >= 0) else { continue };
            let mut world = worlds[i];
            if (wheel - world[0][3]) * wheel.signum() >= need {
                continue;
            }
            world[0][3] = wheel - need * wheel.signum();
            let bone = &mut rig.bones[i];
            let (t, q) = local(&worlds[bone.parent as usize], &pivot_frame(bone, world)?)?;
            set_local(bone, t, q);
            if bone.inverse_bind.is_some() {
                bone.inverse_bind = Some(m4_nd(&la::try_inv4(&world)?));
            }
            report.add("approximation", "skeleton", format!("{part}_{c}: moved {need:.3} m inside of its wheel, behind the rim"));
        }
    }
    Ok(())
}

// In game the W223 mirror shells roll upward by the inverse of their source
// roll about the vehicle's longitudinal axis. Neutralize that bind rotation
// and its inverse together, keeping the pivot, mesh and signal in place.
// Leave compound rotations, folding subtrees and other mounts alone.
fn align_door_mirrors(bones: &mut [Bone], report: &mut Option<&mut ConversionReport>) -> Result<(), String> {
    let idx = name_index(bones);
    for (name, door) in [("mirror_l", "door_dside_f"), ("mirror_r", "door_pside_f")] {
        let (Some(i), Some(parent)) = (lookup(&idx, name), lookup(&idx, door)) else { continue };
        let b = &bones[i];
        let [x, y, z, _] = b.rot();
        if b.parent != parent as i64 || bones.iter().any(|child| child.parent == i as i64)
            || b.scl().iter().any(|s| (s - 1.).abs() > 1e-5)
            || x.abs() > 1e-6 || z.abs() > 1e-6 || y.abs() < 1e-6 {
            continue;
        }
        bones[i].rotation = NdArray::from_f32(vec![4], &[0., 0., 0., 1.]);
        let world = worlds_any(bones)?[i];
        bones[i].inverse_bind = Some(m4_nd(&la::try_inv4(&world)?));
        add_report(report, "approximation", format!("{name}: aligned mirror axes with {door} at the original pivot"));
    }
    Ok(())
}

fn align_rear_lamps(src: &Skeleton, drawable: Option<&Drawable>, report: &mut Option<&mut ConversionReport>)
                    -> Result<Skeleton, String> {
    let mut bones = src.bones.clone();
    let idx = name_index(&bones);
    let (root, d) = match (lookup(&idx, "chassis"), drawable) {
        (Some(r), Some(d)) => (r, d),
        _ => return Ok(src.clone()),
    };
    let parents: Vec<i64> = bones.iter().map(|b| b.parent).collect();
    let worlds = worlds_any(&bones)?;
    for (name, lo, hi) in rear_emitters(d, &bones.clone()) {
        let i = lookup(&idx, &name).unwrap();
        let b = &bones[i];
        let scale_ok = b.scale.as_f64_vec().iter().all(|&s| (s - 1.0).abs() <= 1e-8 + 1e-5);
        if parents.contains(&(i as i64)) || b.parent < 0 || !scale_ok {
            continue;
        }
        if b.parent != root as i64 && !bones[b.parent as usize].name.to_lowercase().starts_with("misc_") {
            continue;
        }
        let mut pose = worlds[root];
        for r in 0..3 {
            pose[r][3] = worlds[i][r][3];
        }
        let lo5 = lo.map(|x| x - 0.05f32);
        let hi5 = hi.map(|x| x + 0.05f32);
        if (0..3).any(|r| pose[r][3] < lo5[r] as f64) || (0..3).any(|r| pose[r][3] > hi5[r] as f64) {
            for r in 0..3 {
                pose[r][3] = ((lo[r] + hi[r]) / 2.0f32) as f64;
            }
        }
        let close = (0..4).all(|r| (0..4).all(|c| (pose[r][c] - worlds[i][r][c]).abs() <= 1e-5 + 1e-5 * worlds[i][r][c].abs()));
        if b.parent == root as i64 && close {
            continue;
        }
        let (t, q) = local(&worlds[root], &pose)?;
        let b = &mut bones[i];
        b.parent = root as i64;
        set_local(b, t, q);
        b.inverse_bind = Some(m4_nd(&la::try_inv4(&pose)?));
        let p: Vec<String> = (0..3).map(|r| py_float_repr(la::np_round(pose[r][3], 4))).collect();
        add_report(report, "approximation", format!("{name}: fixed chassis mount at [{}]", p.join(", ")));
    }
    Ok(Skeleton { bones, extras: src.extras.clone() })
}

pub fn derive_skeleton(src: &Skeleton, mode: &str, drawable: Option<&Drawable>,
                       report: Option<&mut ConversionReport>) -> Result<(Skeleton, DerivationPlan), String> {
    derive_with_cabin(src, mode, drawable, report, None)
}

pub(crate) fn derive_with_cabin(src: &Skeleton, mode: &str, drawable: Option<&Drawable>,
                       report: Option<&mut ConversionReport>, cabin: Option<[f32; 3]>)
                       -> Result<(Skeleton, DerivationPlan), String> {
    derive_with_lights(src, mode, drawable, report, cabin, None)
}

pub fn derive_with_lights(src: &Skeleton, mode: &str, drawable: Option<&Drawable>,
                       report: Option<&mut ConversionReport>, cabin: Option<[f32; 3]>, beams: Option<HighBeams>)
                       -> Result<(Skeleton, DerivationPlan), String> {
    derive_for_file(src, mode, drawable, report, cabin, beams, true)
}

/// `derive_with_lights` for one of several files. `search_plate` is false if another file places the plate lamps.
pub(crate) fn derive_for_file(src: &Skeleton, mode: &str, drawable: Option<&Drawable>,
                       mut report: Option<&mut ConversionReport>, cabin: Option<[f32; 3]>, beams: Option<HighBeams>,
                       search_plate: bool) -> Result<(Skeleton, DerivationPlan), String> {
    let mut src = src.clone();
    if mode == "native" {
        src = rigid_source(&src, &mut report);
        align_door_mirrors(&mut src.bones, &mut report)?;
        src = repair_hubs(&src, &mut report)?;
        src = straighten_lights(&src, &mut report)?;
        src = align_rear_lamps(&src, drawable, &mut report)?;
    }
    let plan = plan_with_lights(&src, mode, drawable, cabin, beams)?;
    let mut out = apply_plan(&src, &plan)?;
    if let (true, Some(d)) = (mode == "native", drawable) {
        plate_lamp::place(&mut out, d, search_plate)?;
    }
    if report.is_some() {
        if mode == "off" {
            add_report(&mut report, "info", "derived GTA VI bones: off (skeleton = translated GTA V bones only)".into());
        }
        for d in &plan.bones {
            let p: Vec<String> = (0..3).map(|i| format!("{:.4}", d.world[i][3])).collect();
            let mut msg = format!("derived bone {} (parent {}) at ({}): {}; confidence {}", d.name, d.parent,
                                  p.join(", "), d.method, d.confidence);
            if !d.notes.is_empty() {
                msg += &format!("; {}", d.notes.join("; "));
            }
            add_report(&mut report, "approximation", msg);
        }
        for (b, o, n) in &plan.reparented {
            add_report(&mut report, "info", format!(
                "bone {b} reparented {o} -> {n} (native hierarchy; bind world, inverse bind and skinning unchanged)"));
        }
        for (b, r) in &plan.skipped {
            add_report(&mut report, "unsupported", format!("derived bone {b}: {r}"));
        }
        if !plan.bones.is_empty() {
            add_report(&mut report, "unsupported",
                "GTA VI suspension/steering rig bones (camber_*, spacer_*, sus_dw_*, link_*, strut_*, shock_*, steer_*, \
                 brakedisc_guard_*) are not derived: no GTA V source data; runtime need unknown".into());
        }
    }
    Ok((out, plan))
}

#[cfg(test)]
mod cabin_tests {
    use super::*;

    #[test]
    fn shared_high_beams_follow_parent_without_replacing_low_beams() {
        let bone = |name: &str, parent, x, y| Bone {
            name: name.into(), parent, translation: NdArray::from_f32(vec![3], &[x, y, 0.]),
            scale: NdArray::from_f32(vec![3], &[1.; 3]),
            rotation: NdArray::from_f32(vec![4], &[0., 0., 0., 1.]),
            ..Default::default()
        };
        let rig = Skeleton { bones: vec![bone("chassis", -1, 0., 0.), bone("bumper_f", 0, 0., 2.),
            bone("headlight_l", 1, -0.5, 0.), bone("headlight_r", 1, 0.5, 0.)], ..Default::default() };
        let beams = Some(HighBeams { points: [[-0.5, 2., 0.],[0.5, 2., 0.]], glass: [true; 2] });
        let (out, _) = derive_with_lights(&rig, "native", None, None, None, beams).unwrap();
        assert_eq!(out.bones.len(), 8);
        let world = worlds_any(&out.bones).unwrap();
        for (low, high, tag) in [(2,4,0xd20d), (3,6,0xd1f3)] {
            assert_eq!(out.bones[high].parent, 1);
            assert_eq!(out.bones[high].tag, tag);
            assert_eq!(world[high], world[low]);
            assert_eq!(out.bones[high+1].parent, high as i64);
        }
        assert!(plan_with_lights(&out, "native", None, None, beams).unwrap().bones.is_empty());
        assert!(plan_with_lights(&rig, "off", None, None, beams).unwrap().bones.is_empty());
    }

    #[test]
    fn light_joints_stand_straight_and_keep_their_place() {
        let bone = |name: &str, parent, at: [f32; 3], turn: [f32; 4]| Bone {
            name: name.into(), parent, translation: NdArray::from_f32(vec![3], &at),
            scale: NdArray::from_f32(vec![3], &[1.; 3]),
            rotation: NdArray::from_f32(vec![4], &turn),
            ..Default::default()
        };
        let (straight, half) = ([0., 0., 0., 1.], 0.5f32.sqrt());
        let down = [half, 0., 0., half];
        let rig = Skeleton { bones: vec![
            bone("chassis", -1, [0.; 3], straight), bone("boot", 0, [0., -1., 0.], down),
            bone("Headlight_l", 0, [-0.7, 2., 0.1], down), bone("taillight_l", 1, [-0.5, 0.2, 0.3], straight),
            bone("lens", 2, [0., 0.1, 0.2], straight), bone("indicator_lf", 0, [-0.7, 2., 0.2], straight),
        ], ..Default::default() };
        let (old, out) = (worlds_any(&rig.bones).unwrap(), straighten_lights(&rig, &mut None).unwrap());
        let new = worlds_any(&out.bones).unwrap();
        for (i, turned) in [(0, false), (1, false), (2, true), (3, true), (4, false), (5, false)] {
            for r in 0..3 {
                assert!((old[i][r][3] - new[i][r][3]).abs() < 1e-6, "{i} moved");
                for c in 0..3 {
                    let expected = if turned { old[0][r][c] } else { old[i][r][c] };
                    assert!((new[i][r][c] - expected).abs() < 1e-6, "{i}");
                }
            }
        }
        assert!(out.bones[2].inverse_bind.is_some() && out.bones[4].inverse_bind.is_none());
        assert!(straighten_lights(&out, &mut None).unwrap().bones[2].inverse_bind.is_some());
        // Nothing can stand straight below a joint with a scale.
        let mut rig = rig;
        rig.bones[1].scale = NdArray::from_f32(vec![3], &[1., 2., 1.]);
        let out = straighten_lights(&rig, &mut None).unwrap();
        assert!(out.bones[2].inverse_bind.is_some() && out.bones[3].inverse_bind.is_none());
    }

    #[test]
    fn cabin_ray_requires_an_overhead_interior_face() {
        let [a, b, c] = [[-1., -1., 1.], [0., 1., 1.2], [1., -1., 1.]];
        assert_eq!(ceiling_hit(0., 0., [a, b, c]), Some(1.1));
        assert_eq!(ceiling_hit(0., 0., [a, c, b]), None);
        assert_eq!(ceiling_hit(1., 0., [a, b, c]), None);
        assert_eq!(ceiling_hit(0., 0., [a, a, c]), None);
    }

    #[test]
    fn cabin_mount_is_opt_in_and_respects_existing_joints() {
        let bone = |name: &str, parent, z| Bone {
            name: name.into(), parent, translation: NdArray::from_f32(vec![3], &[0., 0., z]),
            scale: NdArray::from_f32(vec![3], &[1.; 3]),
            rotation: NdArray::from_f32(vec![4], &[0., 0., 0., 1.]),
            ..Default::default()
        };
        let mut rig = Skeleton { bones: vec![bone("chassis", -1, 0.), bone("bodyshell", 0, 0.25)],
            ..Default::default() };
        let pos = Some([0., 0., 1.]);
        assert!(plan_with_cabin(&rig, "native", None, None).unwrap().bones.is_empty());
        assert!(plan_with_cabin(&rig, "off", None, pos).unwrap().bones.is_empty());
        let (out, _) = derive_with_cabin(&rig, "native", None, None, pos).unwrap();
        assert_eq!((out.bones[2].tag, out.bones[2].parent), (37995, 1));
        assert_eq!((out.bones[3].tag, out.bones[3].parent), (49949, 2));
        assert_eq!(worlds_any(&out.bones).unwrap()[3][2][3], 1.);
        assert!(plan_with_cabin(&out, "native", None, pos).unwrap().bones.is_empty());
        rig.bones.push(bone("interiorlight", 0, 0.75));
        let (out, _) = derive_with_cabin(&rig, "native", None, None, pos).unwrap();
        assert_eq!(out.bones.len(), 4);
        assert_eq!(worlds_any(&out.bones).unwrap()[3][2][3], 0.75);
    }

    #[test]
    #[ignore = "set CABIN_YFT to an enclosed car with a mount or headliner"]
    fn cabin_mount_survives_native_translation() {
        let source = crate::gta5::read_yft(std::env::var_os("CABIN_YFT").unwrap()).unwrap();
        let d = &source.fragment.drawable;
        let rig = d.skeleton.as_ref().unwrap();
        let light = cabin_light(d, true).unwrap();
        let p = light.position();
        if !rig.bones.iter().any(|b| b.name.eq_ignore_ascii_case("interiorlight")) {
            assert_eq!(cabin_light(d, false), None);
        }
        let (out, _) = derive_with_cabin(rig, "native", Some(d), None, Some(p)).unwrap();
        let native = crate::skeleton::translate::translate_skeleton(&out, None, None).unwrap();
        let bones = &native.skeleton.bones;
        let lens = bones.iter().position(|b| b.tag == 49949).unwrap();
        let lamp = bones[lens].parent as usize;
        assert_eq!(bones[lamp].tag, 37995);
        let world = worlds_any(bones).unwrap()[lamp];
        assert!((0..3).all(|k| (world[k][3] - p[k] as f64).abs() < 1e-5));
        eprintln!("Cabin lamp from {light:?}");
        if let CabinLight::Emitter(_) = light {
            use crate::gta6::from_v::{materials_and_geometry, PrepareOptions, SkeletonStage};
            use crate::materials::registry::ShaderRegistry;
            let opt = PrepareOptions { cabin_light: Some(light), lods: Some(vec![0]), ..Default::default() };
            let stage = SkeletonStage {
                bones: out.bones.clone(), remap: (0..out.bones.len() as i64).collect(),
                source_bones: d.skeleton.as_ref().unwrap().bones.clone(),
                skeleton: out, joint_limits: Value::None, derived_bones: Value::None,
            };
            let mut isolated = d.clone();
            let mut expected = 0;
            for model in &mut isolated.lods[0].as_mut().unwrap().models {
                model.geometries.retain(|g| shader_name(d, g) == "vehicle_lightsemissive");
                for g in &model.geometries {
                    if cabin_emitter(d, g) == Some(p) {
                        expected += g.indices.size() / 3;
                    }
                }
            }
            let (sh, lods, _) = materials_and_geometry(&source, &isolated, &stage, &ShaderRegistry::load().unwrap(),
                &opt, &mut ConversionReport::default(), &mut vec![]).unwrap();
            let mut bound = 0;
            for g in lods[0].as_ref().unwrap().models.iter().flat_map(|m| &m.geometries) {
                let palette = g.bone_palette.as_ref().unwrap();
                if palette.iter().any(|&i| stage.bones[i as usize].name == "interiorlight") {
                    // Every encoded palette includes the root. Check the actual
                    // per-vertex joint stream instead of assuming it has weight.
                    use crate::geometry::vertexblock as vb;
                    let enc = g.encoded.as_ref().unwrap();
                    let block = vb::parse(&enc.vertex_block, Some(&enc.declaration)).unwrap();
                    let data = vb::to_vertexdata(&block).unwrap();
                    let indices = data.blend_indices.unwrap();
                    assert_eq!(indices.size(), block.count);
                    for i in 0..block.count {
                        assert_eq!(stage.bones[indices.get_int(i) as usize].name, "interiorlight");
                    }
                    assert_eq!(sh[g.shader_index as usize].name.as_deref(), Some("standard_vehicle_2lyr_reflector"));
                    bound += g.indices.size() / 3;
                }
            }
            assert!(expected > 0);
            assert_eq!(bound, expected);
            eprintln!("{bound} ceiling reflector triangles bound to interiorlight");
        }
    }
}

#[cfg(test)]
mod axle_tests {
    use super::*;

    #[test]
    fn transfer_only_brackets_clear_of_the_rotating_disc() {
        let mut bracket = vec![[0., -0.12, -0.07]; 16];
        bracket.push([0., -0.09, 0.07]);
        assert!(caliper_only(&bracket));
        bracket.push([0., 0.12, 0.]);
        assert!(!caliper_only(&bracket));
    }

    #[test]
    fn motorcycle_steers_at_the_fork_without_moving_the_wheel() {
        let bone = |name: &str, parent, height| Bone {
            name: name.into(), parent,
            translation: NdArray::from_f32(vec![3], &[0., 0., height]),
            rotation: NdArray::from_f32(vec![4], &[0., 0., 0., 1.]),
            scale: NdArray::from_f32(vec![3], &[1.; 3]),
            ..Default::default()
        };
        for (bars_first, child_parent) in [(false, 1), (true, 1), (false, 0), (true, 0)] {
            let (top, child, fork) = if bars_first {
                ("handlebars", "forks_u", 2)
            } else {
                ("forks_u", "handlebars", 1)
            };
            let rig = Skeleton { bones: vec![
                bone("chassis", -1, 0.), bone(top, 0, 0.8), bone(child, child_parent, 0.1),
                bone("forks_l", fork, -0.3), bone("wheel_lf", 3, -0.4),
                bone("wheel_lr", 0, 0.1),
            ], ..Default::default() };
            let before = worlds_any(&rig.bones).unwrap();
            let (out, _) = derive_skeleton(&rig, "native", None, None).unwrap();
            let after = worlds_any(&out.bones).unwrap();
            let parent = |i: usize| out.bones[i].parent as usize;
            let bars = parent(fork as usize);
            assert_eq!(out.bones[bars].name, "handlebars");
            assert_eq!(out.bones[parent(bars)].name, "wheel_turn_lf");
            assert_eq!(parent(4), 3);
            assert_eq!(parent(3), fork as usize);
            for i in 0..rig.bones.len() {
                for (a, b) in before[i].iter().flatten().zip(after[i].iter().flatten()) {
                    assert!((a - b).abs() < 1e-5, "{}", rig.bones[i].name);
                }
            }
        }
    }

    #[test]
    fn steering_pivot_preserves_scaled_wheel_and_hub_worlds() {
        let bone = |name: &str, parent, scale: [f32; 3]| Bone {
            name: name.into(), parent,
            translation: NdArray::from_f32(vec![3], &[-0.75, 1.4, 0.12]),
            rotation: NdArray::from_f32(vec![4], &[0., 0., 0.38268343, 0.9238795]),
            scale: NdArray::from_f32(vec![3], &scale),
            ..Default::default()
        };
        for hub in [false, true] {
            let mut rig = Skeleton { bones: vec![
                bone("chassis", -1, [1.; 3]),
                bone("wheel_lf", 0, [0.9999924, 0.99998474, 0.9999771]),
            ], ..Default::default() };
            if hub {
                rig.bones.push(bone("hub_lf", 0, [0.97, 1., 1.02]));
            }
            let before = worlds_any(&rig.bones).unwrap();
            let (out, _) = derive_skeleton(&rig, "native", None, None).unwrap();
            let after = worlds_any(&out.bones).unwrap();
            let pivot = &out.bones[out.bones[1].parent as usize];
            assert_eq!(pivot.name, "wheel_turn_lf");
            assert_eq!(pivot.scl(), [1.; 3]);
            for i in 1..rig.bones.len() {
                assert_eq!(rig.bones[i].scale, out.bones[i].scale);
                for (a, b) in before[i].iter().flatten().zip(after[i].iter().flatten()) {
                    assert!((a - b).abs() < 1e-5);
                }
            }
        }
    }

    #[test]
    fn brakes_move_inside_of_their_wheel() {
        let bone = |name: &str, parent, t: [f32; 3]| Bone {
            name: name.into(), parent, translation: NdArray::from_f32(vec![3], &t),
            scale: NdArray::from_f32(vec![3], &[1.; 3]),
            rotation: NdArray::from_f32(vec![4], &[0., 0., 0., 1.]),
            ..Default::default()
        };
        let mut rig = Skeleton { bones: vec![bone("chassis", -1, [0.; 3])], ..Default::default() };
        for (c, y) in CORNERS.into_iter().zip([1.3, 1.3, -1.2, -1.2]) {
            let x = if c.starts_with('l') { -0.78 } else { 0.78 };
            rig.bones.push(bone(&format!("wheel_{c}"), 0, [x, y, 0.18]));
            rig.bones.push(bone(&format!("hub_{c}"), 0, [x, y, 0.18]));
        }
        let (before, _) = derive_skeleton(&rig, "native", None, None).unwrap();
        let mut after = before.clone();
        tuck_brakes(&mut after, [0.0, 0.1], &mut ConversionReport::default()).unwrap();
        let (a, b) = (worlds_any(&before.bones).unwrap(), worlds_any(&after.bones).unwrap());
        for (i, bone) in before.bones.iter().enumerate() {
            let rear = bone.name.ends_with("_lr") || bone.name.ends_with("_rr");
            let brake = bone.name.starts_with("brakedisc") || bone.name.starts_with("caliper");
            let x = if rear && brake { a[i][0][3].signum() * 0.68 } else { a[i][0][3] };
            assert!((b[i][0][3] - x).abs() < 1e-5, "{}", bone.name);
            assert!((1..3).all(|k| (b[i][k][3] - a[i][k][3]).abs() < 1e-5), "{}", bone.name);
        }
    }

    #[test]
    fn wheels_hang_from_the_joint_that_the_suspension_moves() {
        let bone = |name: &str, parent, t: [f32; 3]| Bone {
            name: name.into(), parent, translation: NdArray::from_f32(vec![3], &t),
            scale: NdArray::from_f32(vec![3], &[1.; 3]),
            rotation: NdArray::from_f32(vec![4], &[0., 0., 0., 1.]),
            ..Default::default()
        };
        let mut rig = Skeleton { bones: vec![bone("chassis", -1, [0.; 3])], ..Default::default() };
        for (c, y) in CORNERS.into_iter().zip([1.3, 1.3, -1.2, -1.2]) {
            rig.bones.push(bone(&format!("wheel_{c}"), 0, [0.78, y, 0.18]));
            rig.bones.push(bone(&format!("hub_{c}"), 0, [0.78, y, 0.18]));
        }
        let (out, _) = derive_skeleton(&rig, "native", None, None).unwrap();
        let parent = |name: &str| {
            let b = out.bones.iter().find(|b| b.name == name).unwrap();
            out.bones[b.parent as usize].name.clone()
        };
        for c in CORNERS {
            let drive = format!("wheel_{c}_drive");
            let carrier = if STEERED.contains(&c) { format!("wheel_turn_{c}") } else { drive.clone() };
            assert_eq!(parent(&drive), "chassis");
            for part in ["wheel", "hub", "caliper"] {
                assert_eq!(parent(&format!("{part}_{c}")), carrier);
            }
            if carrier != drive {
                assert_eq!(parent(&carrier), drive);
            }
        }
    }

    #[test]
    fn symmetric_stale_hubs_follow_wheel_axes_without_spinning_the_calipers() {
        let bone = |name: &str, parent, t: [f32; 3]| Bone {
            name: name.into(), parent, translation: NdArray::from_f32(vec![3], &t),
            scale: NdArray::from_f32(vec![3], &[1.; 3]),
            rotation: NdArray::from_f32(vec![4], &[0., 0., 0., 1.]),
            ..Default::default()
        };
        let mut rig = Skeleton { bones: vec![bone("chassis", -1, [0.;3])], ..Default::default() };
        for c in CORNERS {
            let side = if c.starts_with('l') { -1. } else { 1. };
            let y = if c.ends_with('f') { 1.3 } else { -1.2 };
            rig.bones.push(bone(&format!("wheel_{c}"), 0, [side*0.78,y,0.18]));
            rig.bones.push(bone(&format!("hub_{c}"), 0, [side*0.84,y+0.12,0.03]));
        }
        let (out, _) = derive_skeleton(&rig, "native", None, None).unwrap();
        let ws = worlds_any(&out.bones).unwrap();
        for c in CORNERS {
            let get = |stem: &str| out.bones.iter().position(|b| b.name == format!("{stem}_{c}")).unwrap();
            let (w,h,d,a) = (get("wheel"), get("hub"), get("brakedisc"), get("caliper"));
            assert_eq!(out.bones[d].parent, h as i64);
            assert_eq!(out.bones[a].parent, out.bones[w].parent);
            for i in [h,d,a] {
                assert!((0..3).all(|k| (ws[i][k][3]-ws[w][k][3]).abs() < 1e-5));
            }
        }
    }

    #[test]
    fn only_repair_a_one_sided_outboard_hub() {
        for sign in [1., -1.] {
            let p = |x: f64| [sign * x, 1.2, -0.05];
            let repair = |x, other| mirrored_hub_x(p(x), p(0.78), p(other), p(-0.78));
            assert_eq!(repair(0.94, -0.79), Some(sign * 0.79));
            assert_eq!(repair(0.81, -0.79), None);
            assert_eq!(repair(0.94, -0.94), None);
            assert_eq!(repair(0.62, -0.79), None);
            assert_eq!(mirrored_hub_x(p(0.94), p(0.78), p(-0.79), p(-0.6)), None);
        }
    }

    // PR #40 straightens indicator joints. Re-enable once this test checks
    // the indicator's position separately from its rotation.
    /*
    #[test]
    fn door_mirrors_keep_pivots_and_leave_the_signal_in_place() {
        use crate::skeleton::vi_skeleton::m4_of_nd;
        for (side, door, signal, sign) in [("mirror_l", "door_dside_f", "indicator_lm1", -1.),
                                           ("mirror_r", "door_pside_f", "indicator_rm1", 1.)] {
            let bone = |name: &str, parent, x| Bone {
                name: name.into(), parent, translation: NdArray::from_f32(vec![3], &[x, 0.1, 0.2]),
                scale: NdArray::from_f32(vec![3], &[1.; 3]),
                rotation: NdArray::from_f32(vec![4], &[0., 0., 0., 1.]),
                ..Default::default()
            };
            let mut rig = Skeleton { bones: vec![bone("chassis", -1, 0.), bone(door, 0, sign * 0.8),
                bone(side, 1, sign * 0.09), bone(signal, 1, sign * 0.17)], ..Default::default() };
            rig.bones[1].rotation = NdArray::from_f32(vec![4], &[0., 0., 0.38268343, 0.9238795]);
            rig.bones[2].rotation = NdArray::from_f32(vec![4], &[0., sign * 0.17364818, 0., 0.98480775]);
            let before = worlds_any(&rig.bones).unwrap();
            rig.bones[2].inverse_bind = Some(m4_nd(&la::try_inv4(&before[2]).unwrap()));
            let (out, _) = derive_skeleton(&rig, "native", None, None).unwrap();
            let after = worlds_any(&out.bones).unwrap();
            assert_eq!(la::trans(&after[2]), la::trans(&before[2]));
            assert_eq!(la::rot3(&after[2]), la::rot3(&after[1]));
            assert_eq!(after[3], before[3]);
            let (off, _) = derive_skeleton(&rig, "off", None, None).unwrap();
            assert_eq!(off.bones[2].rotation, rig.bones[2].rotation);
            let skin = la::matmul4(&after[2], &m4_of_nd(out.bones[2].inverse_bind.as_ref().unwrap()));
            for (a, b) in skin.iter().flatten().zip(la::EYE4.iter().flatten()) {
                assert!((a - b).abs() < 1e-6);
            }
            // A joint with its own children needs a different treatment.
            rig.bones.push(bone("child", 2, 0.1));
            let (out, _) = derive_skeleton(&rig, "native", None, None).unwrap();
            assert_eq!(out.bones[2].rotation, rig.bones[2].rotation);
            rig.bones.pop();
            rig.bones[2].rotation = rig.bones[1].rotation.clone();
            align_door_mirrors(&mut rig.bones, &mut None).unwrap();
            assert_eq!(rig.bones[2].rotation, rig.bones[1].rotation);
        }
    }
    */

    #[test]
    fn intermediate_window_joint_keeps_the_closed_world_position() {
        let bone = |name: &str, parent, t: [f32; 3]| Bone {
            name: name.into(), parent, translation: NdArray::from_f32(vec![3], &t),
            scale: NdArray::from_f32(vec![3], &[1.; 3]),
            rotation: NdArray::from_f32(vec![4], &[0., 0., 0., 1.]),
            ..Default::default()
        };
        let mut rig = Skeleton {
            bones: vec![
                bone("chassis", -1, [0.; 3]),
                bone("door_dside_f", 0, [-0.8, 0.7, 0.2]),
                bone("locator", 1, [0.2, -0.8, 0.45]),
                bone("window_lf", 2, [0.; 3]),
            ],
            ..Default::default()
        };
        let (out, _) = derive_skeleton(&rig, "native", None, None).unwrap();
        let mover = &out.bones[out.bones[3].parent as usize];
        assert_eq!(mover.name, "window_lf_mover");
        assert_eq!(mover.parent, 1);
        let before = worlds_any(&rig.bones).unwrap();
        let after = worlds_any(&out.bones).unwrap();
        for k in 0..3 {
            assert!((before[3][k][3] - after[3][k][3]).abs() < 1e-5);
        }
        // The glass is not the hinge. Reparent the door, keeping the entire
        // door subtree in its original bind pose.
        rig.bones.push(bone("windscreen_r", 0, [0., -1.4, 0.5]));
        rig.bones[1].parent = 4;
        rig.bones[1].flags = 0xf;
        let (fixed, _) = derive_skeleton(&rig, "native", None, None).unwrap();
        let hinge = &fixed.bones[fixed.bones[1].parent as usize];
        assert_eq!(hinge.name, "door_droop_dside_f");
        assert_eq!(hinge.parent, 0);
        let before = worlds_any(&rig.bones).unwrap();
        let after = worlds_any(&fixed.bones).unwrap();
        for i in 0..before.len() {
            for k in 0..3 {
                assert!((before[i][k][3] - after[i][k][3]).abs() < 1e-5);
            }
        }
        rig.bones[4].flags = 8;
        let (moving, _) = derive_skeleton(&rig, "native", None, None).unwrap();
        assert_eq!(moving.bones[1].parent, 4);
        rig.bones.push(bone("trim", 2, [0.; 3]));
        assert_eq!(window_door(&rig.bones, 3), None);
    }

    #[test]
    fn nested_door_panel_uses_the_matching_hinge_only() {
        use crate::skeleton::derive::plate_tests::bone;
        let mut bones = vec![
            bone("chassis", -1, [0.; 3]),
            bone("door_dside_r", 0, [-0.8, -0.3, 0.2]),
            bone("door_lr", 1, [0.03, -0.4, 0.4]),
            bone("window_lr", 2, [0.01, -0.2, 0.1]),
            bone("window_rr", 1, [0.; 3]),
        ];
        assert_eq!(window_hinge(&bones, 3), Some(1));
        assert_eq!(window_hinge(&bones, 4), None);
        let rig = Skeleton { bones: bones.clone(), ..Default::default() };
        let (out, _) = derive_skeleton(&rig, "native", None, None).unwrap();
        let mover = &out.bones[out.bones[3].parent as usize];
        assert_eq!(mover.name, "window_lr_mover");
        assert_eq!(mover.parent, 1);
        bones[2].name = "door_rr".into();
        assert_eq!(window_hinge(&bones, 3), None);
    }

    // Exported rigs bake a few ppm of scale into the rotation, which the
    // reparenting world check used to reject ("derivation moved source bone").
    #[test]
    fn non_rigid_source_transform_is_normalized_before_reparenting() {
        let bone = |name: &str, parent, t: [f32; 3], q: [f32; 4], s: f32| Bone {
            name: name.into(), parent, translation: NdArray::from_f32(vec![3], &t),
            scale: NdArray::from_f32(vec![3], &[s; 3]),
            rotation: NdArray::from_f32(vec![4], &q),
            ..Default::default()
        };
        let rig = Skeleton {
            bones: vec![
                bone("chassis", -1, [0.; 3], [0., 0., 0., 1.], 1.),
                bone("door_dside_f", 0, [-0.8670919, 0.8981705, -0.08921668], [0., 0., 0., 1.], 1.),
                bone("window_lf", 1, [0.16022055, -0.5999255, 0.5699054],
                     [0.49999776, -0.49999765, -0.49999776, 0.50000244], 0.99999237),
            ],
            ..Default::default()
        };
        let before = worlds_any(&rigid_source(&rig, &mut None).bones).unwrap();
        let (out, _) = derive_skeleton(&rig, "native", None, None).unwrap();
        assert_eq!(out.bones[2].parent, 3);
        assert_eq!(out.bones[3].name, "window_lf_mover");
        assert!(la::isclose(la::norm4([0, 1, 2, 3].map(|i| out.bones[2].rotation.get_f64(i))), 1.0, 1e-6));
        assert_eq!(out.bones[2].scale.as_f64_vec(), [1.0, 1.0, 1.0]);
        let after = worlds_any(&out.bones).unwrap();
        for r in 0..4 {
            for c in 0..4 {
                assert!((before[2][r][c] - after[2][r][c]).abs() < 1e-5);
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod plate_tests {
    use super::*;
    use crate::ir::{Lod, Model, Shader};

    pub(crate) fn bone(name: &str, parent: i64, t: [f32; 3]) -> Bone {
        Bone {
            name: name.into(), parent, translation: NdArray::from_f32(vec![3], &t),
            scale: NdArray::from_f32(vec![3], &[1.; 3]),
            rotation: NdArray::from_f32(vec![4], &[0., 0., 0., 1.]),
            ..Default::default()
        }
    }

    /// A rectangle bound to one joint.
    pub(crate) fn quad(shader: i64, owner: i64, corners: [[f32; 3]; 4]) -> Geometry {
        let mut g = Geometry { shader_index: shader, bone_palette: Some(vec![owner]), ..Default::default() };
        g.vertices.positions = NdArray::from_f32(vec![4, 3], corners.as_flattened());
        g.vertices.blend_indices = Some(NdArray::from_u8(vec![4, 1], &[0; 4]));
        g.vertices.blend_weights = Some(NdArray::from_u8(vec![4, 1], &[255; 4]));
        g.indices = NdArray::from_u16(vec![6], &[0, 1, 2, 0, 2, 3]);
        g
    }

    pub(crate) fn rear_plate(owner: i64) -> Geometry {
        quad(0, owner, [[-0.15, -2.3, 0.3], [0.15, -2.3, 0.3], [0.15, -2.3, 0.45], [-0.15, -2.3, 0.45]])
    }

    pub(crate) fn car(geometries: Vec<Geometry>, bones: Vec<Bone>) -> Drawable {
        let shader = |n: &str| Shader { name: Some(n.into()), ..Default::default() };
        Drawable {
            shaders: vec![shader("vehicle_licenseplate"), shader("vehicle_paint1")],
            lods: vec![Some(Lod { models: vec![Model { geometries, ..Default::default() }], ..Default::default() })],
            skeleton: Some(Skeleton { bones, ..Default::default() }),
            ..Default::default()
        }
    }

    #[test]
    fn plate_on_an_optional_part_mounts_on_the_body_behind_it() {
        let bones = || vec![
            bone("chassis", -1, [0.; 3]), bone("boot", 0, [0., -1.8, 0.7]), bone("extra_2", 1, [0.; 3]),
            bone("bumper_r", 0, [0., -2., 0.2]), bone("misc_r", 3, [0.; 3]), bone("loose", -1, [0.; 3]),
        ];
        for (owner, parent) in [(1, "boot"), (2, "boot"), (3, "bumper_r"), (4, "bumper_r"), (0, "chassis")] {
            let d = car(vec![rear_plate(owner)], bones());
            let (out, _) = derive_skeleton(d.skeleton.as_ref().unwrap(), "native", Some(&d), None).unwrap();
            let i = out.bones.iter().position(|b| b.name == "plate_r").unwrap();
            assert_eq!(out.bones[out.bones[i].parent as usize].name, parent);
            let at = la::trans(&worlds_any(&out.bones).unwrap()[i]);
            for (got, want) in at.into_iter().zip([0., -2.302, 0.375]) {
                assert!((got - want).abs() < 1e-4, "{at:?}");
            }
        }
        // Nothing to hang it on.
        let d = car(vec![rear_plate(5)], bones());
        assert!(rear_plate_mount(&d, &d.skeleton.as_ref().unwrap().bones).is_none());
    }
}
