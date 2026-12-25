//! Port of rageconv/convert/wheels.py: wheel and suspension data of a GTA V vehicle fragment, for the
//! `<name>.report.json` wheel section. Input is the fragment of a rageconv.gta5.read_yft result
//! (`g5.fragment`). Includes a private copy of skeleton.vi_skeleton.{quat_to_matrix, local_affine,
//! bind_worlds} (skeleton area); the 4x4 products follow Accelerate's dgemm order (npx::matmul4_f64).
use crate::geometry::npx::{matmul4_f64, np_max, rows_f64};
use crate::ir::{Bone, Bound, Drawable, Fragment, FragmentChild};
use crate::npcompat::pairwise_sum;
use crate::value::{Dict, Value};

const RIM_NOTE: &str =
    "the GTA V wheel child drawable (tyre and default rim mesh) is not converted; GTA VI selects \
a shared native rim/tyre from the vehicle metadata. Use radius/width/positions below to size it.";
const HANDLING_META: [&str; 22] = [
    "fMass",
    "vecCentreOfMassOffset",
    "vecInertiaMultiplier",
    "fSuspensionForce",
    "fSuspensionCompDamp",
    "fSuspensionReboundDamp",
    "fSuspensionUpperLimit",
    "fSuspensionLowerLimit",
    "fSuspensionRaise",
    "fSuspensionBiasFront",
    "fAntiRollBarForce",
    "fAntiRollBarBiasFront",
    "fRollCentreHeightFront",
    "fRollCentreHeightRear",
    "fTractionCurveMax",
    "fTractionCurveMin",
    "fTractionCurveLateral",
    "fTractionSpringDeltaMax",
    "fTractionBiasFront",
    "fSteeringLock",
    "fDriveBiasFront",
    "fBrakeBiasFront",
];
const VEHICLES_META: [&str; 6] = [
    "wheelScale",
    "wheelScaleRear",
    "lodDistances",
    "HDTextureDist",
    "layout",
    "flags",
];

/// Python `round(x, n)` for floats (correctly rounded decimal, half to even on the exact value).
pub fn py_round(x: f64, n: usize) -> f64 {
    if !x.is_finite() {
        return x;
    }
    format!("{x:.n$}").parse().unwrap()
}

/// `np.round(a, 4)` on float64: rint(a * 10^4) / 10^4.
fn np_round4(x: f64) -> f64 {
    (x * 10000.0).round_ties_even() / 10000.0
}

fn np_mean(v: &[f64]) -> f64 {
    pairwise_sum(v) / v.len() as f64
}

fn flist(v: &[f64]) -> Value {
    Value::List(v.iter().map(|&x| Value::Float(x)).collect())
}

fn slist(v: &[&str]) -> Value {
    Value::List(v.iter().map(|s| Value::Str(s.to_string())).collect())
}

// ------------------------------------------------------------------ private copy of skeleton.vi_skeleton math
fn quat_to_matrix(q: [f64; 4]) -> [[f64; 3]; 3] {
    let [x, y, z, w] = q;
    [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y - z * w),
            2.0 * (x * z + y * w),
        ],
        [
            2.0 * (x * y + z * w),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z - x * w),
        ],
        [
            2.0 * (x * z - y * w),
            2.0 * (y * z + x * w),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ]
}

fn vec_f64(a: &crate::value::NdArray) -> Vec<f64> {
    a.as_f64_vec()
}

fn local_affine(b: &Bone) -> [[f64; 4]; 4] {
    let r = vec_f64(&b.rotation);
    let s = vec_f64(&b.scale);
    let t = vec_f64(&b.translation);
    let q = quat_to_matrix([r[0], r[1], r[2], r[3]]);
    let mut m = [[0f64; 4]; 4];
    for i in 0..3 {
        for j in 0..3 {
            m[i][j] = q[i][j] * s[j];
        }
        m[i][3] = t[i];
    }
    m[3][3] = 1.0;
    m
}

fn bind_worlds(bones: &[Bone]) -> Result<Vec<[[f64; 4]; 4]>, String> {
    let mut out: Vec<[[f64; 4]; 4]> = vec![];
    for (i, b) in bones.iter().enumerate() {
        let l = local_affine(b);
        if b.parent < 0 {
            out.push(l);
        } else {
            if b.parent as usize >= i {
                return Err(format!(
                    "bone {i} parent {} does not come before it",
                    b.parent
                ));
            }
            out.push(matmul4_f64(&out[b.parent as usize], &l));
        }
    }
    Ok(out)
}

fn r4(v: &[f64]) -> Vec<f64> {
    v.iter().map(|&x| py_round(x, 4)).collect()
}

fn translation(m: &[[f64; 4]; 4]) -> Vec<f64> {
    r4(&[m[0][3], m[1][3], m[2][3]])
}

// ------------------------------------------------------------------ wheels
struct Dims {
    radius: f64,
    width: f64,
    source: &'static str,
}

pub const DISC_SOURCE: &str =
    "GTA V fragment composite disc bound (radius = disc radius, width = 2 x margin)";
pub const CYLINDER_SOURCE: &str = "GTA V fragment composite cylinder bound";

/// How wide the wheel collision shapes become. The game draws its tyres to the width of these shapes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TyreFit {
    /// Width of the car's own front and rear tyres. Without it every wheel starts from the shape that it already has.
    pub widths: Option<[f64; 2]>,
    /// Collision width per drawn width.
    pub scale: f64,
}

fn bound_dims(b: &Bound) -> Option<Dims> {
    let x = &b.extras;
    let arr = |k: &str| x.get(k).and_then(|v| v.as_nd()).map(|a| a.as_f64_vec());
    let (lo, hi) = (arr("box_min")?, arr("box_max")?);
    let pymax = |a: f64, b: f64| if b > a { b } else { a };
    match b.kind.as_str() {
        "disc" => Some(Dims {
            radius: pymax(hi[1], hi[2]),
            width: 2.0 * x.get("margin").and_then(|v| v.as_f64()).unwrap_or(f64::NAN),
            source: DISC_SOURCE,
        }),
        "cylinder" => Some(Dims {
            radius: pymax(hi[1], hi[2]),
            width: hi[0] - lo[0],
            source: CYLINDER_SOURCE,
        }),
        _ => None,
    }
}

/// Radius and width of a wheel's collision shape.
pub fn shape_size(frag: &Fragment, wheel: &str) -> Option<[f64; 2]> {
    let bones = &frag.drawable.skeleton.as_ref()?.bones;
    let shapes = frag.bound.as_ref().filter(|b| b.kind == "composite")?;
    let on_wheel = |child: &FragmentChild| {
        bones
            .iter()
            .any(|b| b.tag == child.bone_tag && b.name.eq_ignore_ascii_case(wheel))
    };
    let mut pairs = frag.children.iter().zip(&shapes.children);
    let (_, shape) = pairs.find(|(child, _)| on_wheel(child))?;
    let size = bound_dims(shape).map(|d| [d.radius, d.width])?;
    size.iter()
        .all(|&v| v > 0. && v.is_finite())
        .then_some(size)
}

/// Radial statistics of the highest LOD of a GTA V wheel child drawable (wheel axis = local X).
fn tyre_geometry(drawable: Option<&Drawable>) -> Result<Option<Dict>, String> {
    let Some(d) = drawable else { return Ok(None) };
    let Some(l) = d.lods.iter().flatten().next() else {
        return Ok(None);
    };
    let mut p: Vec<[f64; 3]> = vec![];
    for m in &l.models {
        for g in &m.geometries {
            p.extend(rows_f64::<3>(&g.vertices.positions));
        }
    }
    if p.is_empty() {
        return Ok(None);
    }
    let r: Vec<f64> = p
        .iter()
        .map(|q| (q[1] * q[1] + q[2] * q[2]).sqrt())
        .collect();
    let rmax = r.iter().copied().reduce(np_max).unwrap();
    let mut rs: Vec<f64> = r.iter().map(|&x| np_round4(x)).collect();
    rs.sort_by(|a, b| a.total_cmp(b));
    rs.dedup();
    let xmax = p.iter().map(|q| q[0]).reduce(np_max).unwrap();
    let xmin = p
        .iter()
        .map(|q| q[0])
        .reduce(|a, b| {
            if a.is_nan() || b.is_nan() {
                f64::NAN
            } else {
                a.min(b)
            }
        })
        .unwrap();
    let mut out = Dict::new();
    out.set("outer_radius", Value::Float(py_round(rmax, 4)));
    out.set("width", Value::Float(py_round(xmax - xmin, 4)));
    out.set("vertices", Value::Int(p.len() as i128));
    let outer: Vec<f64> = rs.into_iter().filter(|&x| x > 0.5 * rmax).collect();
    if outer.len() > 1 {
        let gaps: Vec<f64> = outer.windows(2).map(|w| w[1] - w[0]).collect();
        let mut k = 0;
        for (i, &g) in gaps.iter().enumerate() {
            if g > gaps[k] {
                k = i;
            }
        }
        if gaps[k] > 0.05 * rmax {
            out.set("rim_radius_candidate", Value::Float(py_round(outer[k], 4)));
            out.set(
                "rim_radius_note",
                "largest radial gap between rim and tread vertices; candidate for vehicleinfo wheelScale (HY: \
                 banshee 0.2979 vs native wheelScale 0.2967)",
            );
        }
    }
    Ok(Some(out))
}

/// `^wheel_([lr])(f|r|m\d*)$` -> (side, axle)
pub(crate) fn wheel_name(name: &str) -> Option<(String, String)> {
    let rest = name.strip_prefix("wheel_")?;
    let mut ch = rest.chars();
    let side = ch.next()?;
    if side != 'l' && side != 'r' {
        return None;
    }
    let axle: String = ch.collect();
    let ok = axle == "f"
        || axle == "r"
        || (axle.starts_with('m') && axle[1..].chars().all(|c| c.is_ascii_digit()));
    ok.then(|| (side.to_string(), axle))
}

fn fget(d: &Dict, k: &str) -> Option<f64> {
    d.get(k).and_then(|v| v.as_f64())
}

fn fvec(d: &Dict, k: &str) -> Option<Vec<f64>> {
    d.get(k)
        .and_then(|v| v.as_seq())
        .map(|s| s.iter().map(|x| x.as_f64().unwrap()).collect())
}

/// Wheel/suspension section for <name>.report.json from the fragment of a read_yft result.
pub fn extract_wheels(frag: &Fragment) -> Result<Value, String> {
    let d = &frag.drawable;
    let bones: &[Bone] = d.skeleton.as_ref().map(|s| &s.bones[..]).unwrap_or(&[]);
    let w_mats = if bones.is_empty() {
        vec![]
    } else {
        bind_worlds(bones)?
    };
    // idx: lower-case name -> index (later duplicates overwrite, first position kept)
    let mut idx: Vec<(String, usize)> = vec![];
    for (i, b) in bones.iter().enumerate() {
        let k = b.name.to_lowercase();
        match idx.iter_mut().find(|e| e.0 == k) {
            Some(e) => e.1 = i,
            None => idx.push((k, i)),
        }
    }
    let idx_get = |k: &str| idx.iter().find(|e| e.0 == k).map(|e| e.1);
    let groups: Vec<String> = frag
        .groups
        .iter()
        .map(|g| g.name.clone().unwrap_or_default().to_lowercase())
        .collect();
    let kids: &[Bound] = match &frag.bound {
        Some(b) if b.kind == "composite" => &b.children,
        _ => &[],
    };
    let mut by_group: Vec<(Option<String>, Vec<usize>)> = vec![];
    for (ci, ch) in frag.children.iter().enumerate() {
        // Exporters often leave the physics group name empty. A wheel
        // child's explicit bone tag then identifies its collision shape.
        let key = bones
            .iter()
            .find(|b| b.tag == ch.bone_tag && b.tag != 0)
            .map(|b| b.name.to_lowercase())
            .filter(|name| wheel_name(name).is_some())
            .or_else(|| {
                usize::try_from(ch.group_index)
                    .ok()
                    .and_then(|g| groups.get(g).cloned())
            });
        match by_group.iter_mut().find(|e| e.0 == key) {
            Some(e) => e.1.push(ci),
            None => by_group.push((key, vec![ci])),
        }
    }
    let mut sorted = idx.clone();
    sorted.sort_by_key(|e| e.1);
    let mut wheels: Vec<Dict> = vec![];
    for (name, bi) in sorted {
        let Some((side, axle)) = wheel_name(&name) else {
            continue;
        };
        let b = &bones[bi];
        let mut w = Dict::new();
        w.set("bone", b.name.as_str());
        w.set("bone_tag", Value::Int(b.tag as i128));
        w.set("position", flist(&translation(&w_mats[bi])));
        w.set("rotation_xyzw", flist(&r4(&vec_f64(&b.rotation))));
        w.set("side", side.as_str());
        w.set("axle", axle.as_str());
        let mut dims: Option<Dims> = None;
        let mut geo: Option<Dict> = None;
        let cis = by_group
            .iter()
            .find(|e| e.0.as_deref() == Some(name.as_str()))
            .map(|e| e.1.clone())
            .unwrap_or_default();
        for ci in cis {
            if ci < kids.len() && dims.is_none() {
                dims = bound_dims(&kids[ci]);
            }
            if geo.is_none() {
                geo = tyre_geometry(frag.children[ci].drawable.as_ref())?;
            }
        }
        if let Some(dm) = &dims {
            w.set("radius", Value::Float(py_round(dm.radius, 4)));
            w.set("width", Value::Float(py_round(dm.width, 4)));
            w.set("source", dm.source);
        } else if let Some(g) = &geo {
            w.set("radius", g.get("outer_radius").unwrap().clone());
            w.set("width", g.get("width").unwrap().clone());
            w.set(
                "source",
                "GTA V wheel child drawable geometry (no disc bound)",
            );
        } else {
            w.set("radius", Value::None);
            w.set("width", Value::None);
            w.set("source", "no GTA V wheel bound or geometry found");
        }
        if let Some(g) = &geo {
            let mut t = g.clone();
            t.set("source", "GTA V wheel child drawable (highest LOD)");
            w.set("tyre_geometry", Value::Dict(t));
        }
        for k in ["hub", "suspension"] {
            if let Some(j) = idx_get(&format!("{k}_{side}{axle}")) {
                w.set(format!("{k}_position"), flist(&translation(&w_mats[j])));
            }
        }
        if let Some(r) = fget(&w, "radius") {
            let z = fvec(&w, "position").unwrap()[2];
            w.set("contact_z", Value::Float(py_round(z - r, 4)));
        }
        wheels.push(w);
    }
    // suspension summary
    let mut susp = Dict::new();
    susp.set(
        "source",
        "GTA V skeleton bind pose (metres, vehicle model space)",
    );
    let mut axles_d = Dict::new();
    let mut axle_names: Vec<String> = wheels
        .iter()
        .map(|w| w.get("axle").unwrap().as_str().unwrap().to_string())
        .collect();
    axle_names.sort();
    axle_names.dedup();
    for a in &axle_names {
        let ws: Vec<&Dict> = wheels
            .iter()
            .filter(|w| w.get("axle").unwrap().as_str() == Some(a))
            .collect();
        let pos: Vec<Vec<f64>> = ws.iter().map(|w| fvec(w, "position").unwrap()).collect();
        let xs: Vec<f64> = pos.iter().map(|p| p[0]).collect();
        let mut ad = Dict::new();
        let wy = py_round(np_mean(&pos.iter().map(|p| p[1]).collect::<Vec<_>>()), 4);
        let wz = py_round(np_mean(&pos.iter().map(|p| p[2]).collect::<Vec<_>>()), 4);
        ad.set("wheel_y", Value::Float(wy));
        ad.set("wheel_z", Value::Float(wz));
        let pmax = |v: &[f64]| {
            v.iter()
                .copied()
                .fold(v[0], |m, x| if x > m { x } else { m })
        };
        let pmin = |v: &[f64]| {
            v.iter()
                .copied()
                .fold(v[0], |m, x| if x < m { x } else { m })
        };
        ad.set(
            "track_width",
            if ws.len() > 1 {
                Value::Float(py_round(pmax(&xs) - pmin(&xs), 4))
            } else {
                Value::None
            },
        );
        let sp: Vec<Vec<f64>> = ws
            .iter()
            .filter_map(|w| fvec(w, "suspension_position"))
            .collect();
        if !sp.is_empty() {
            let sz = py_round(np_mean(&sp.iter().map(|p| p[2]).collect::<Vec<_>>()), 4);
            ad.set("suspension_bone_z", Value::Float(sz));
            ad.set(
                "wheel_to_suspension_bone_dz",
                Value::Float(py_round(wz - sz, 4)),
            );
        }
        axles_d.set(a.as_str(), Value::Dict(ad));
    }
    let wheelbase = match (axles_d.get("f"), axles_d.get("r")) {
        (Some(f), Some(r)) => Some(py_round(
            f.get("wheel_y").unwrap().as_f64().unwrap()
                - r.get("wheel_y").unwrap().as_f64().unwrap(),
            4,
        )),
        _ => None,
    };
    susp.set("axles", Value::Dict(axles_d));
    if let Some(wb) = wheelbase {
        susp.set("wheelbase", Value::Float(wb));
    }
    let cz: Vec<f64> = wheels.iter().filter_map(|w| fget(w, "contact_z")).collect();
    if !cz.is_empty() {
        susp.set(
            "ride_height_contact_z",
            Value::Float(py_round(np_mean(&cz), 4)),
        );
    }
    let radii = |ax: &str| -> Vec<f64> {
        wheels
            .iter()
            .filter(|w| w.get("axle").unwrap().as_str() == Some(ax))
            .filter_map(|w| fget(w, "radius"))
            .filter(|&r| r != 0.0)
            .collect()
    };
    let (fr, rr) = (radii("f"), radii("r"));
    let cands: Vec<f64> = wheels
        .iter()
        .filter_map(|w| {
            w.get("tyre_geometry")
                .and_then(|t| t.as_dict())
                .and_then(|t| fget(t, "rim_radius_candidate"))
        })
        .collect();
    let mut out = Dict::new();
    out.set(
        "wheels",
        Value::List(wheels.into_iter().map(Value::Dict).collect()),
    );
    out.set("suspension", Value::Dict(susp));
    let mut rim = Dict::new();
    rim.set("policy", "reuse native GTA VI rim");
    rim.set(
        "source_rim_conversion",
        "not implemented (optional future feature)",
    );
    rim.set("note", RIM_NOTE);
    out.set("rim", Value::Dict(rim));
    let mut fields = Dict::new();
    fields.set("handling.meta (CHandlingData)", slist(&HANDLING_META));
    fields.set("vehicles.meta (CVehicleModelInfo)", slist(&VEHICLES_META));
    let mut handling = Dict::new();
    handling.set(
        "status",
        "missing: GTA V handling.meta / vehicles.meta not supplied",
    );
    handling.set("fields_needed", Value::Dict(fields));
    handling.set(
        "note",
        "suspension travel, spring/damper rates and wheelScale cannot be read from the .yft; GTA VI handlinginfo \
         field names are mostly unresolved hashes",
    );
    out.set("handling", Value::Dict(handling));
    let mean_or_none = |v: &[f64]| {
        if v.is_empty() {
            Value::None
        } else {
            Value::Float(py_round(np_mean(v), 4))
        }
    };
    let mut wsc = Dict::new();
    wsc.set("front_tyre_radius", mean_or_none(&fr));
    wsc.set("rear_tyre_radius", mean_or_none(&rr));
    wsc.set("rim_radius_from_geometry", mean_or_none(&cands));
    wsc.set(
        "confidence",
        "HY (wheelScale semantics not verified; use GTA V vehicles.meta wheelScale when supplied)",
    );
    out.set("wheel_scale_candidates", Value::Dict(wsc));
    Ok(Value::Dict(out))
}
