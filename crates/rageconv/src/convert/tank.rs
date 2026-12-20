//! Port of rageconv/convert/tank.py: native Rhino conventions for the driver-operated tank profile.
//!
//! None of the three parity fixtures is a tank, so apart from `tank_source` these functions have no golden
//! records; they are ported line by line with the numpy orders of skeleton::la and covered by synthetic tests.
use std::collections::HashSet;
use std::path::Path;

use crate::hashes::bone_tag;
use crate::ir::{Fragment, Skeleton};
use crate::preview_style::model_entry;
use crate::skeleton::derive::{apply_plan, local, worlds_any, DerivationPlan, DerivedBone};
use crate::skeleton::la::{self, M4};
use crate::skeleton::translate::TranslatedSkeleton;
use crate::skeleton::vi_skeleton::{bind_worlds, m4_of_nd, signatures};
use crate::value::{Dict, Value};

/// `re.sub(r"_(hi|mid)$", "", stem)`.
pub(crate) fn strip_lod_suffix(stem: &str) -> &str {
    stem.strip_suffix("_hi").or_else(|| stem.strip_suffix("_mid")).unwrap_or(stem)
}

/// `Path(source).stem`
pub(crate) fn py_stem(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

pub fn tank_source(source: &Path) -> bool {
    let parent = source.parent().unwrap_or(Path::new("."));
    match model_entry(parent, "vehicles.meta", strip_lod_suffix(&py_stem(source))) {
        Some(row) => row.findtext("flags", "").to_uppercase().split_whitespace().any(|f| f == "FLAG_IS_TANK"),
        None => false,
    }
}

/// Rhino's hull, hatches and primary turret use 0x3B33. Do not repaint flagged glass, mechanical internals,
/// fuel tanks or unrelated surfaces.
pub fn hull_material(name: &str, source: &Dict, default: i64) -> i64 {
    let int = |k: &str| source.get(k).and_then(Value::as_int);
    if int("type") == Some(116)
        && int("flags") == Some(0)
        && ["chassis", "door_", "turret_", "armorskirt_", "tracksgroup_"].iter().any(|p| name.starts_with(p))
    {
        return 0x3B33;
    }
    default
}

/// Python `{name.lower(): i}` over names (later duplicates keep the first key position, last index).
fn ids_of<'a>(names: impl Iterator<Item = &'a str>) -> Vec<(String, usize)> {
    let mut idx: Vec<(String, usize)> = Vec::new();
    for (i, n) in names.enumerate() {
        let k = n.to_lowercase();
        match idx.iter_mut().find(|(x, _)| *x == k) {
            Some(s) => s.1 = i,
            None => idx.push((k, i)),
        }
    }
    idx
}
fn get(ids: &[(String, usize)], k: &str) -> Option<usize> {
    ids.iter().find(|(x, _)| x == k).map(|(_, i)| *i)
}

/// Provide VI sockets for an existing passenger hatch and independent upper turret.
/// Returns the input skeleton unchanged (cloned) when the layout does not apply.
pub fn gunner_markers(sk: &Skeleton) -> Result<Skeleton, String> {
    let ids = ids_of(sk.bones.iter().map(|b| b.name.as_str()));
    let (base, barrel) = ("turret_2base", "turret_2barrel");
    if [base, barrel, "turret_1base", "seat_pside_f", "door_pside_f"].iter().any(|k| get(&ids, k).is_none()) {
        return Ok(sk.clone());
    }
    let id = |k: &str| get(&ids, k).unwrap();
    let parent = |k: &str| sk.bones[id(k)].parent;
    let door_parent = parent("door_pside_f");
    if parent(base) != id("turret_1base") as i64
        || parent(barrel) != id(base) as i64
        || (door_parent != id(base) as i64 && door_parent != id("turret_1base") as i64)
    {
        return Ok(sk.clone());
    }
    let muzzles: Vec<&str> = ids
        .iter()
        .filter(|(k, _)| k.starts_with("weapon_") && parent(k) == id(barrel) as i64)
        .map(|(k, _)| k.as_str())
        .collect();
    if muzzles.len() != 1 || (get(&ids, "weapon_2a").is_some() && muzzles[0] != "weapon_2a") {
        return Ok(sk.clone());
    }
    let worlds = worlds_any(&sk.bones)?;
    let mut plan = DerivationPlan::new("native");
    let mut tags: HashSet<i64> = sk.bones.iter().map(|b| b.tag).collect();
    for (name, source, anchor) in [
        ("weapon_2a", muzzles[0], barrel),
        ("mount_r", base, "turret_1base"),
        ("hatch_mount_rf", base, "turret_1base"),
        ("hatch_rf", "door_pside_f", "turret_1base"),
    ] {
        if get(&ids, name).is_some() {
            continue;
        }
        let tag = bone_tag(name) as i64;
        if tags.contains(&tag) {
            return Ok(sk.clone());
        }
        tags.insert(tag);
        plan.bones.push(DerivedBone::new(
            name,
            anchor,
            worlds[id(source)],
            "panel_marker",
            "secondary turret socket",
            vec![source.to_string()],
            "HY Rhino gunner",
            vec![],
        ));
    }
    apply_plan(sk, &plan)
}

pub fn align_primary(tsk: &mut TranslatedSkeleton) -> Result<bool, String> {
    align_barrel(tsk, "turret_1base", "turret_1barrel", "weapon_1a")
}

pub fn align_gunner(tsk: &mut TranslatedSkeleton) -> Result<bool, String> {
    align_barrel(tsk, "turret_2base", "turret_2barrel", "weapon_2a")
}

/// `_align_barrel`: change the barrel and muzzle frames without moving their pivots or other attachments.
fn align_barrel(tsk: &mut TranslatedSkeleton, base_name: &str, barrel_name: &str, muzzle_name: &str) -> Result<bool, String> {
    let sk = &mut tsk.skeleton;
    let ids = ids_of(sk.bones.iter().map(|b| b.name.as_str()));
    let (base, barrel, muzzle) = match (get(&ids, base_name), get(&ids, barrel_name), get(&ids, muzzle_name)) {
        (Some(a), Some(b), Some(c)) => (a, b, c),
        _ => return Ok(false),
    };
    if sk.bones[barrel].parent != base as i64 || sk.bones[muzzle].parent != barrel as i64 {
        return Ok(false);
    }
    let old = bind_worlds(&sk.bones)?;
    let offset = sk.bones[muzzle].translation;
    let same_rot = |i: usize| (0..3).all(|r| (0..3).all(|c| la::isclose(old[i][r][c], old[base][r][c], 1e-4)));
    if offset[1] <= offset[0].abs().max(offset[2].abs()) || [barrel, muzzle].iter().any(|&i| !same_rot(i)) {
        return Ok(false);
    }
    // VI points local +X down the barrel. A +90 degree Z basis change
    // converts a positive GTA V X elevation to a negative VI Y elevation.
    let turn: M4 = [[0., -1., 0., 0.], [1., 0., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]];
    let turn_t = la::transpose4(&turn);
    let mut new = old.clone();
    for i in [barrel, muzzle] {
        new[i] = la::matmul4(&old[i], &turn);
        let ib = sk.bones[i]
            .inverse_bind
            .ok_or("TypeError: unsupported operand type(s) for @: 'numpy.ndarray' and 'NoneType'")?;
        sk.bones[i].inverse_bind = Some(la::matmul4(&turn_t, &ib));
    }
    let n = sk.bones.len();
    for i in 0..n {
        let p = sk.bones[i].parent;
        if i == barrel || i == muzzle || p == barrel as i64 || p == muzzle as i64 {
            let pi = if p < 0 { (n as i64 + p) as usize } else { p as usize };
            let (t, q) = local(&new[pi], &new[i])?;
            sk.bones[i].translation = t;
            sk.bones[i].rotation = q;
        }
    }
    let barrel_hash = sk.bones[barrel].name_hash;
    for limit in tsk.joint_limits.iter_mut() {
        if limit.bone_hash == barrel_hash {
            let (lo, hi) = (limit.min, limit.max);
            limit.min = [lo[1], -hi[0], lo[2]];
            limit.max = [hi[1], -lo[0], hi[2]];
        }
    }
    let (first, _, last) = signatures(&sk.bones);
    sk.signatures = (first, sk.signatures.1, last);
    Ok(true)
}

/// Estimate vertical clearance inside a closed hull. Never move a seat into the floor.
pub fn driver_drop(vertices: &[[f64; 3]], faces: &[[usize; 3]], seat: [f64; 3]) -> Result<f64, String> {
    if faces.iter().flatten().any(|&k| k >= vertices.len()) {
        return Err("IndexError: index out of bounds for vertex array".into());
    }
    let mut edges: HashSet<(usize, usize)> = HashSet::new();
    for f in faces {
        for i in 0..3 {
            edges.insert((f[i], f[(i + 1) % 3]));
        }
    }
    if edges.len() != 3 * faces.len() || edges.iter().any(|&(a, b)| !edges.contains(&(b, a))) {
        return Ok(0.0);
    }
    // Intersect the vertical line through the anchor with each triangle in XY.
    let mut heights = Vec::new();
    for f in faces {
        let [a, b, c] = f.map(|k| [0, 1, 2].map(|j| vertices[k][j] - seat[j]));
        let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let det = u[0] * v[1] - u[1] * v[0];
        if det.abs() <= 1e-9 || det.is_nan() {
            continue;
        }
        let x = (a[1] * v[0] - a[0] * v[1]) / det;
        let y = (a[0] * u[1] - a[1] * u[0]) / det;
        let height = a[2] + x * u[2] + y * v[2];
        if x >= -1e-7 && y >= -1e-7 && x + y <= 1.0 + 1e-7 {
            heights.push(la::np_round(height, 5));
        }
    }
    // np.unique: sorted, equal values (including -0.0 == 0.0) collapsed
    heights.sort_by(|p, q| p.total_cmp(q));
    let mut hits: Vec<f64> = Vec::new();
    for h in heights {
        if hits.last().map_or(true, |&l| l != h) {
            hits.push(h);
        }
    }
    if hits.len() != 2 || !(hits[0] < 0.0 && 0.0 < hits[1]) {
        return Ok(0.0);
    }
    // Allow 90 cm to the roof, with 10 cm above the floor and at most 25 cm of adjustment.
    let m = py_min(py_min(0.25, 0.90 - hits[1]), -hits[0] - 0.10);
    Ok(py_max(0.0, m))
}

/// Python `min(a, b)`: `a` unless `b < a`.
fn py_min(a: f64, b: f64) -> f64 {
    if b < a {
        b
    } else {
        a
    }
}
/// Python `max(a, b)`: `a` unless `b > a`.
fn py_max(a: f64, b: f64) -> f64 {
    if b > a {
        b
    } else {
        a
    }
}

fn f64_vec(v: &Value) -> Option<Vec<f64>> {
    match v {
        Value::Nd(a) | Value::Np(a) => Some(a.as_f64_vec()),
        Value::List(s) | Value::Tuple(s) => s.iter().map(Value::as_f64).collect(),
        _ => None,
    }
}

/// Only move a leaf driver socket in a closed, armored chassis. Returns the drop applied (0 when none).
pub fn fit_driver(tsk: &mut TranslatedSkeleton, frag: &Fragment) -> Result<f64, String> {
    let sk = &mut tsk.skeleton;
    let ids = ids_of(sk.bones.iter().map(|b| b.name.as_str()));
    let Some(i) = get(&ids, "seat_dside_f") else { return Ok(0.0) };
    let bound = match &frag.bound {
        Some(b) if b.kind == "composite" => b,
        _ => return Ok(0.0),
    };
    let seat_parent = sk.bones[i].parent;
    if Some(seat_parent) != get(&ids, "chassis").map(|c| c as i64) || sk.bones.iter().any(|b| b.parent == i as i64) {
        return Ok(0.0);
    }
    let sp = seat_parent as usize;
    let worlds = bind_worlds(&sk.bones)?;
    for ((child, bnd), transform) in frag.children.iter().zip(&bound.children).zip(&bound.transforms) {
        if child.bone_tag != sk.bones[sp].tag || bnd.kind != "geometry" {
            continue;
        }
        let data = &bnd.extras;
        let materials = data.get("materials").and_then(Value::as_seq).unwrap_or(&[]);
        if !materials.iter().any(|m| m.as_dict().map_or(false, |m| hull_material("chassis", m, 0) != 0)) {
            continue;
        }
        let raw: Vec<u8> = match data.get("polygons").and_then(|p| p.get("raw")) {
            Some(Value::Nd(a)) => (0..a.size()).map(|k| a.get_int(k) as u8).collect(),
            Some(Value::Bytes(b)) => b.clone(),
            Some(v) => f64_vec(v).ok_or("polygons.raw")?.into_iter().map(|x| x as u8).collect(),
            None => return Err("KeyError: 'polygons'".into()),
        };
        let rows: Vec<&[u8]> = raw.chunks(16).collect();
        if rows.iter().any(|r| r[0] & 7 != 0) {
            continue;
        }
        let u16_at = |r: &[u8], k: usize| (u16::from_le_bytes([r[2 * k], r[2 * k + 1]]) & 0x7fff) as usize;
        let faces: Vec<[usize; 3]> = rows.iter().map(|r| [u16_at(r, 2), u16_at(r, 3), u16_at(r, 4)]).collect();
        let vq = f64_vec(data.get("vertices_quantized").ok_or("KeyError: 'vertices_quantized'")?).ok_or("vertices_quantized")?;
        let q = f64_vec(data.get("quantum").ok_or("KeyError: 'quantum'")?).ok_or("quantum")?;
        let c = f64_vec(data.get("center_geom").ok_or("KeyError: 'center_geom'")?).ok_or("center_geom")?;
        let matrix = m4_of_nd(transform);
        let rt = la::transpose3(&la::rot3(&matrix));
        let t = la::trans(&matrix);
        let vertices: Vec<[f64; 3]> = vq
            .chunks(3)
            .map(|p| {
                let l = [0, 1, 2].map(|j| p[j] * q[j] + c[j]);
                let r = la::vecmat3(l, &rt);
                [r[0] + t[0], r[1] + t[1], r[2] + t[2]]
            })
            .collect();
        let drop = driver_drop(&vertices, &faces, la::trans(&worlds[i]))?;
        if drop > 0.001 {
            let mut moved = worlds[i];
            moved[2][3] -= drop;
            let (tr, rot) = local(&worlds[sp], &moved)?;
            sk.bones[i].translation = tr;
            sk.bones[i].rotation = rot;
            sk.bones[i].inverse_bind = Some(la::try_inv4(&moved)?);
            let (first, _, last) = signatures(&sk.bones);
            sk.signatures = (first, sk.signatures.1, last);
            return Ok(drop);
        }
    }
    Ok(0.0)
}
