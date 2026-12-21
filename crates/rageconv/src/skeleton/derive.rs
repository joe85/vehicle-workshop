//! Port of rageconv/skeleton/derive.py: derived GTA VI-only skeleton bones computed from GTA V source data.
use crate::hashes::{bone_tag, joaat};
use crate::ir::{Bone, ConversionReport, Drawable, Geometry, Skeleton};
use crate::npcompat::{pairwise_sum, py_float_repr};
use crate::pyobj::{field, obj, FromValue, NotByte, ToValue};
use crate::skeleton::la::{self, M3, M4};
use crate::skeleton::vi_skeleton::{local_affine, m4_of, m4_value, Trs};
use crate::value::{Dict, NdArray, Obj, Value};

const SUB: &str = "skeleton";
pub const MODES: [&str; 3] = ["native", "keep-hierarchy", "off"];
pub const DEFAULT_MODE: &str = "native";
pub const CORNERS: [&str; 4] = ["lf", "rf", "lr", "rr"];
pub const STEERED: [&str; 2] = ["lf", "rf"];

pub fn role_flags(role: &str) -> i64 {
    match role {
        "wheel_turn" | "caliper" | "brakedisc" | "plate" | "lamp" | "panel_marker" => 0x0007,
        "drive" | "window_mover" => 0x0077,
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
        out.push((corner.to_string(), HubGeo { vertices: loc.len(), centroid: c, box_centre: bx }));
    }
    Ok(out)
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
                if !(name.starts_with("brakelight_") || name.starts_with("taillight_") || name.starts_with("reversinglight_")) {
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
    boxes.into_iter().filter(|(_, lo, hi)| hi[1] < 0.0 && hi[1] - lo[1] < 0.6f32).collect()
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

pub fn plan_derived_bones(src: &Skeleton, mode: &str, drawable: Option<&Drawable>) -> Result<DerivationPlan, String> {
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
        let steered = STEERED.contains(&c);
        let turn = format!("wheel_turn_{c}");
        let mut has_turn = false;
        if steered {
            if let Some(wp) = &wparent {
                has_turn = add(&mut plan, &turn, wp, worlds[wi], "wheel_turn",
                    &format!("world = source {wn} world (steering pivot at the wheel origin, GTA V convention)"),
                    vec![wn.clone()], "SI (pivot); approximation (native kingpin offset not reproducible)",
                    vec!["native GTA VI places wheel_turn at the upper suspension joint with a kingpin rotation; \
                          that rig geometry has no GTA V source, so it is not reproduced".into()]);
                if has_turn && mode == "native" {
                    plan.reparented.push((bones[wi].name.clone(), wp.clone(), turn.clone()));
                    if let Some(h) = hi {
                        plan.reparented.push((bones[h].name.clone(), hparent.clone().unwrap_or_default(), turn.clone()));
                        hparent = Some(turn.clone());
                    }
                }
            }
        }
        let cal_parent: Option<String> = if hi.is_some() {
            hparent.clone()
        } else if has_turn && mode == "native" {
            Some(turn.clone())
        } else {
            wparent.clone()
        };
        let mut gnote = vec![];
        if let Some((_, g)) = geo.iter().find(|(k, _)| k == c) {
            gnote.push(format!(
                "source geometry skinned to {hn}: {} vertices, centroid {} and box centre {} in the hub frame \
                 (corroborates the hub as the caliper carrier: axial offset ~0, centred on the axle height)",
                g.vertices, round4_list(&g.centroid), round4_list(&g.box_centre)));
        }
        let mut notes = hub_note.clone();
        notes.extend(gnote);
        add(&mut plan, &format!("caliper_{c}"), &py_str_opt(&cal_parent), hub_world, "caliper",
            &format!("world = source {hub_src} world; parent = parent of {hub_src} (native: caliper is the hub's sibling, \
                      identity relative to the hub)"),
            vec![hub_src.clone()], "VN relation (native 12/12); SI general", notes);
        let disc_parent = if hi.is_some() { hn.clone() } else { wn.clone() };
        add(&mut plan, &format!("brakedisc_{c}"), &disc_parent, hub_world, "brakedisc",
            &format!("world = source {hub_src} world; parent = {disc_parent} (native: brakedisc is the hub's child, identity)"),
            vec![hub_src.clone()], "VN relation (native 12/12); SI general", hub_note.clone());
        if let Some(wp) = &wparent {
            add(&mut plan, &format!("wheel_{c}_drive"), wp, worlds[wi], "drive",
                &format!("world = source {wn} world; parent = source parent of {wn} ({wp}; native: unsteered \
                          suspension frame)"),
                vec![wn.clone()], "VN position relation (native 12/12); rotation SI",
                vec!["native drive bones carry the native camber angle (front 5.0 deg, rear ~1.4 deg); GTA V has no \
                      camber data, so the wheel's own rotation is used".into()]);
        }
    }
    if mode == "native" {
        for corner in CORNERS {
            let window = format!("window_{corner}");
            let side = if corner.starts_with('l') { "dside" } else { "pside" };
            let door = format!("door_{side}_{}", &corner[1..2]);
            let (wi, di) = match (lookup(&idx, &window), lookup(&idx, &door)) {
                (Some(a), Some(b)) => (a, b),
                _ => continue,
            };
            let scale_ok = bones[wi].scale.as_f64_vec().iter().all(|&s| la::isclose(s, 1.0, 1e-6));
            if window_door(bones, wi) != Some(di) || !scale_ok {
                continue;
            }
            let mover = format!("{window}_mover");
            // Native front doors on Banshee, Elegy and Dominator have a
            // separate hinge frame. Keep the door and glass bind worlds intact.
            if corner.ends_with('f') && bones[di].parent >= 0
                && bones[bones[di].parent as usize].name.eq_ignore_ascii_case("chassis")
                && bones[di].scale.as_f64_vec().iter().all(|&s| la::isclose(s, 1.0, 1e-6))
                && bones[di].flags & 8 != 0
            {
                let droop = format!("door_droop_{side}_f");
                if add(&mut plan, &droop, "chassis", worlds[di], "door_droop", "front door hinge",
                       vec![door.clone()], "VN front door hierarchy", vec![]) {
                    plan.reparented.push((door.clone(), "chassis".into(), droop));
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
            for parent in ["bumper_r", "bodyshell", "boot", "chassis"] {
                let pi = match lookup(&idx, parent) {
                    Some(p) => p,
                    None => continue,
                };
                if let Some(plate) = rear_plate_frame(d, pi) {
                    add(&mut plan, "plate_r", parent, plate, "plate", "rear plate face centre + 2 mm along outward normal",
                        vec![parent.into(), "vehicle_licenseplate".into()], "HY runtime attachment", vec![]);
                    break;
                }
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
        let emitters = rear_emitters(d, bones);
        let em = |n: &str| emitters.iter().find(|(k, _, _)| k == n);
        for side in ["l", "r"] {
            let tail = format!("taillight_{side}");
            let brake = format!("brakelight_{side}");
            if em(&tail).is_some() && lookup(&idx, &brake).is_none() && lookup(&idx, "brakelight_m").is_some() {
                add(&mut plan, &brake, "chassis", worlds[lookup(&idx, &tail).unwrap()], "lamp",
                    "shared tail and stop lamp", vec![tail.clone()], "HY shared rear assembly", vec![]);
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
    Ok(plan)
}

fn py_str_opt(s: &Option<String>) -> String {
    s.clone().unwrap_or_else(|| "None".into())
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
        let (t, q) = local(&worlds[ni], &worlds[i])?;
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
        if !b.scale.as_f64_vec().iter().all(|&s| la::isclose(s, 1.0, 1e-6)) {
            return Err(format!("cannot reparent scaled bone {bn}"));
        }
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
        let (axis, value) = if let Some(x) = mirrored_hub_x(pos, wheel, mate, mate_wheel) {
            (0, x)
        } else if (wheel[1] - far[1]).abs() >= 1.0 && la::norm3(sub(pos, far)) <= 0.15
            && la::norm3(sub(mate, mate_wheel)) <= 0.15 && (wheel[1] - mate_wheel[1]).abs() <= 0.15 {
            (1, wheel[1] + mate[1] - mate_wheel[1])
        } else {
            continue;
        };
        let mut corrected = worlds[h];
        corrected[axis][3] = value;
        let parent = bones[h].parent as usize;
        let (t, q) = local(&worlds[parent], &corrected)?;
        let b = &mut bones[h];
        set_local(b, t, q);
        b.inverse_bind = Some(m4_nd(&la::try_inv4(&corrected)?));
        add_report(report, "approximation", format!(
            "{}: corrected {} from {:.4} to {:.4} using hub_{opposite}", b.name, ["X", "Y"][axis], pos[axis], value));
    }
    Ok(Skeleton { bones, extras: src.extras.clone() })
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
                       mut report: Option<&mut ConversionReport>) -> Result<(Skeleton, DerivationPlan), String> {
    let mut src = src.clone();
    if mode == "native" {
        src = repair_hubs(&src, &mut report)?;
        src = align_rear_lamps(&src, drawable, &mut report)?;
    }
    let plan = plan_derived_bones(&src, mode, drawable)?;
    let out = apply_plan(&src, &plan)?;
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
mod axle_tests {
    use super::*;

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
        rig.bones.push(bone("trim", 2, [0.; 3]));
        assert_eq!(window_door(&rig.bones, 3), None);
    }
}

