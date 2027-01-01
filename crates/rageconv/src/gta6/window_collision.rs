//! Port of rageconv/gta6/window_collision.py: fit movable side-window collision in the pane's closed bind frame.
//!
//! Numerics: matrix products follow skeleton::la (Accelerate orders); `np.linalg.lstsq` (LAPACK dgelsd) is replaced
//! by a Householder QR solve, which agrees to a few ulps but not bit for bit (see tests/skeleton_window.rs).
use crate::ir::{ConversionReport, Fragment};
use crate::skeleton::derive::worlds_any;
use crate::skeleton::la::{self, M4};
use crate::skeleton::vi_skeleton::m4_of_nd;
use crate::value::{Dict, NdArray, Value};

fn plane(p: &[[f64; 3]]) -> Option<[f64; 3]> {
    let a: Vec<[f64; 3]> = p.iter().map(|r| [r[1], r[2], 1.0]).collect();
    let b: Vec<f64> = p.iter().map(|r| r[0]).collect();
    let (coeff, rank) = la::lstsq_n3(&a, &b);
    let n2 = ((coeff[0] * coeff[0] + 0.0) + coeff[1] * coeff[1]).sqrt();
    if rank < 3 || n2 > 1.0 {
        return None;
    }
    Some(coeff)
}

fn col(p: &[[f64; 3]], j: usize) -> impl Iterator<Item = f64> + '_ {
    p.iter().map(move |r| r[j])
}
fn cmin(p: &[[f64; 3]], j: usize) -> f64 {
    col(p, j).fold(f64::INFINITY, f64::min)
}
fn cmax(p: &[[f64; 3]], j: usize) -> f64 {
    col(p, j).fold(f64::NEG_INFINITY, f64::max)
}
fn vmin(v: &[f64]) -> f64 {
    v.iter().cloned().fold(f64::INFINITY, f64::min)
}
fn vmax(v: &[f64]) -> f64 {
    v.iter().cloned().fold(f64::NEG_INFINITY, f64::max)
}
/// `(n,2) @ v2` (gemv): sequential from +0.
fn dot2(a: f64, b: f64, c: [f64; 3]) -> f64 {
    (a * c[0] + 0.0) + b * c[1]
}

fn rows3(a: &NdArray) -> Vec<[f64; 3]> {
    (0..a.shape[0])
        .map(|i| [0, 1, 2].map(|j| a.get_f64(3 * i + j)))
        .collect()
}
fn nd_rows(r: &[[f64; 3]]) -> NdArray {
    let flat: Vec<f64> = r.iter().flatten().copied().collect();
    NdArray::from_f64(vec![r.len(), 3], &flat)
}
fn nd3(v: [f64; 3]) -> Value {
    Value::Nd(NdArray::from_f64(vec![3], &v))
}
fn quantize_i16(r: &[[f64; 3]], origin: [f64; 3], q: [f64; 3]) -> Value {
    let flat: Vec<i16> = r
        .iter()
        .flat_map(|p| {
            (0..3).map(move |j| {
                crate::npcompat::round_half_even((p[j] - origin[j]) / q[j]) as i64 as i16
            })
        })
        .collect();
    Value::Nd(NdArray::from_i16(vec![r.len(), 3], &flat))
}

/// Keep the source triangle topology and two layers, refitting their slope and extents.
pub fn fit_pane(x: &Dict, points: &[[f64; 3]], transform: &M4) -> Option<Dict> {
    let raw = x.get("polygons")?.get("raw")?.as_nd()?;
    let stride = raw.shape.get(1).copied().unwrap_or(16);
    if (0..raw.shape[0]).any(|i| raw.get_int(i * stride) & 7 != 0) {
        return None;
    }
    let verts = rows3(x.get("vertices")?.as_nd()?);
    let rot = la::rot3(transform);
    let t = la::trans(transform);
    let rt = la::transpose3(&rot);
    let p: Vec<[f64; 3]> = verts
        .iter()
        .map(|v| {
            let r = la::vecmat3(*v, &rt);
            [r[0] + t[0], r[1] + t[1], r[2] + t[2]]
        })
        .collect();
    let size = [
        cmax(points, 1) - cmin(points, 1),
        cmax(points, 2) - cmin(points, 2),
    ];
    let span = [cmax(&p, 1) - cmin(&p, 1), cmax(&p, 2) - cmin(&p, 2)];
    for k in 0..2 {
        if size[k] < 0.12 || span[k] < 0.65 * size[k] || span[k] > 1.6 * size[k] {
            return None;
        }
    }
    let src = plane(&p)?;
    let dst = plane(points)?;
    let residual: Vec<f64> = p
        .iter()
        .map(|r| r[0] - dot2(r[1], r[2], src) - src[2])
        .collect();
    let depth = vmax(&residual) - vmin(&residual);
    let pd: Vec<f64> = points
        .iter()
        .map(|r| r[0] - dot2(r[1], r[2], dst))
        .collect();
    if !(0.002 < depth && depth < 0.09) || vmax(&pd) - vmin(&pd) > 0.065 {
        return None;
    }
    let thickness = depth.clamp(0.006, 0.018);
    let t25 = thickness * 0.25;
    // np.float64 scalars are Python floats (the tracer records both as floats)
    let margin = if t25 < 0.003 { t25 } else { 0.003 };
    let centre = [
        (cmin(points, 1) + cmax(points, 1)) / 2.0,
        (cmin(points, 2) + cmax(points, 2)) / 2.0,
    ];
    let pmin = [cmin(&p, 1), cmin(&p, 2)];
    let yz: Vec<[f64; 2]> = p
        .iter()
        .map(|r| {
            [
                (r[1] - pmin[0]) / span[0] - 0.5,
                (r[2] - pmin[1]) / span[1] - 0.5,
            ]
        })
        .collect();
    let rmin = vmin(&residual);
    let layer: Vec<f64> = residual.iter().map(|r| (r - rmin) / depth - 0.5).collect();
    let hull = |inset: f64| -> Vec<[f64; 3]> {
        yz.iter()
            .zip(&layer)
            .map(|(c, l)| {
                let coords = [
                    centre[0] + c[0] * (size[0] - 2.0 * inset),
                    centre[1] + c[1] * (size[1] - 2.0 * inset),
                ];
                let x0 = dot2(coords[0], coords[1], dst) + dst[2] + l * (thickness - 2.0 * inset);
                [x0, coords[0], coords[1]]
            })
            .collect()
    };
    let outer = hull(0.0);
    let inner = hull(margin);
    quantized_hull(x, outer, inner, margin)
}

pub(super) fn quantized_hull(
    x: &Dict,
    outer: Vec<[f64; 3]>,
    inner: Vec<[f64; 3]>,
    margin: f64,
) -> Option<Dict> {
    let lo = [0, 1, 2].map(|j| cmin(&outer, j) - margin);
    let hi = [0, 1, 2].map(|j| cmax(&outer, j) + margin);
    let origin = [0, 1, 2].map(|j| (lo[j] + hi[j]) / 2.0);
    let quantum = [0, 1, 2].map(|j| (hi[j] - lo[j]) / 64000.0);
    let radius = outer
        .iter()
        .map(|r| {
            let d = [r[0] - origin[0], r[1] - origin[1], r[2] - origin[2]];
            (((-0.0 + d[0] * d[0]) + d[1] * d[1]) + d[2] * d[2]).sqrt()
        })
        .fold(f64::NEG_INFINITY, f64::max)
        + margin;
    let mut out = x.clone();
    out.set("margin", Value::Float(margin));
    out.set("box_min", nd3(lo));
    out.set("box_max", nd3(hi));
    out.set("box_center", nd3(origin));
    out.set("sphere_center", nd3(origin));
    out.set("sphere_radius", Value::Float(radius));
    out.set("vertices", Value::Nd(nd_rows(&outer)));
    out.set("vertices_shrunk", Value::Nd(nd_rows(&inner)));
    out.set("center_geom", nd3(origin));
    out.set("quantum", nd3(quantum));
    out.set("vertices_quantized", quantize_i16(&outer, origin, quantum));
    out.set(
        "vertices_shrunk_quantized",
        quantize_i16(&inner, origin, quantum),
    );
    Some(out)
}

pub fn window_collisions(
    src: &Fragment,
    report: &mut ConversionReport,
) -> Result<Fragment, String> {
    let d = &src.drawable;
    let bound = match &src.bound {
        Some(b) => b,
        None => return Ok(src.clone()),
    };
    let nch = src.children.len();
    if bound.kind != "composite" || bound.transforms.len() != nch || bound.children.len() != nch {
        return Ok(src.clone());
    }
    let lod = match d.lods.iter().flatten().next() {
        Some(l) => l,
        None => return Ok(src.clone()),
    };
    let bones = match &d.skeleton {
        Some(s) => &s.bones,
        None => return Err("drawable has no skeleton".into()),
    };
    let mut panes: Vec<(i64, usize)> = Vec::new();
    for (i, b) in bones.iter().enumerate() {
        let n = b.name.to_lowercase();
        if ["window_lf", "window_rf", "window_lr", "window_rr"].contains(&n.as_str())
            && crate::skeleton::derive::window_door(bones, i).is_some()
        {
            match panes.iter_mut().find(|(t, _)| *t == b.tag) {
                Some(s) => s.1 = i,
                None => panes.push((b.tag, i)),
            }
        }
    }
    if panes.is_empty() {
        return Ok(src.clone());
    }
    let worlds = worlds_any(bones)?;
    let mut out = src.clone();
    for (i, child) in src.children.iter().enumerate() {
        let bone = panes
            .iter()
            .find(|(t, _)| *t == child.bone_tag)
            .map(|(_, b)| *b);
        let b = &bound.children[i];
        let bone = match bone {
            Some(x)
                if b.kind == "geometry"
                    && b.extras.get("fitted_pane").is_none()
                    && src
                        .children
                        .iter()
                        .filter(|c| c.bone_tag == child.bone_tag)
                        .count()
                        == 1 =>
            {
                x
            }
            _ => continue,
        };
        let mats = b
            .extras
            .get("materials")
            .and_then(|m| m.as_seq())
            .unwrap_or(&[]);
        if mats.is_empty()
            || mats
                .iter()
                .any(|m| m.at("type").as_int() != Some(120) || m.at("flags").as_int() != Some(0x84))
        {
            continue;
        }
        let mut samples: Vec<[f64; 3]> = Vec::new();
        for model in &lod.models {
            for g in &model.geometries {
                let pal = match g.bone_palette.as_ref().filter(|p| !p.is_empty()) {
                    Some(p) => p,
                    None => continue,
                };
                let pi = match pal.iter().position(|&x| x == bone as i64) {
                    Some(p) => p as i128,
                    None => continue,
                };
                let (bi, bw) = match (&g.vertices.blend_indices, &g.vertices.blend_weights) {
                    (Some(a), Some(b)) => (a, b),
                    _ => continue,
                };
                let sname = d
                    .shaders
                    .get(g.shader_index as usize)
                    .and_then(|s| s.name.clone())
                    .unwrap_or_default();
                if !sname.starts_with("vehicle_vehglass") {
                    continue;
                }
                let k = bi.shape.get(1).copied().unwrap_or(1);
                let pos = &g.vertices.positions;
                for v in 0..bi.shape[0] {
                    if (0..k).any(|j| bi.get_int(v * k + j) == pi && bw.get_int(v * k + j) == 255) {
                        samples.push([0, 1, 2].map(|j| pos.get_f64(3 * v + j)));
                    }
                }
            }
        }
        if samples.is_empty() {
            continue;
        }
        let world = worlds[bone];
        let inv = la::try_inv4(&world)?;
        let rt = la::transpose3(&la::rot3(&inv));
        let t = la::trans(&inv);
        let points: Vec<[f64; 3]> = samples
            .iter()
            .map(|s| {
                let r = la::vecmat3(*s, &rt);
                [r[0] + t[0], r[1] + t[1], r[2] + t[2]]
            })
            .collect();
        let tr = la::matmul4(&inv, &m4_of_nd(&bound.transforms[i]));
        if let Some(fitted) = fit_pane(&b.extras, &points, &tr) {
            let ob = out.bound.as_mut().unwrap();
            let mut nb = b.clone();
            nb.extras = fitted;
            ob.children[i] = nb;
            let flat: Vec<f64> = world.iter().flatten().copied().collect();
            ob.transforms[i] = NdArray::from_f64(vec![4, 4], &flat);
            report.add(
                "approximation",
                "physics",
                format!("Fitted {} collision to closed pane", bones[bone].name),
            );
        }
    }
    Ok(out)
}

// HWGV contains relative offsets, so only the root pointer needs relocation.
// Both the directory and the individual CWGV records identify a physics child.
// The next ushort selects a geometry in the first model, not a shader index.
pub(super) fn glass_records(raw: &[u8], child_count: usize) -> Option<Vec<(usize, u16, &[u8])>> {
    let word = |i: usize| Some(u16::from_le_bytes(raw.get(i..i + 2)?.try_into().ok()?));
    let dword = |i: usize| Some(u32::from_le_bytes(raw.get(i..i + 4)?.try_into().ok()?) as usize);
    if !raw.starts_with(b"HWGV") || word(4)? != 112 || dword(8)? != raw.len() {
        return None;
    }
    let count = word(6)? as usize;
    if count == 0 || count > child_count {
        return None;
    }
    let mut pos = 16 + 8 * (count + count % 2);
    let mut seen = std::collections::HashSet::new();
    let mut records = Vec::new();
    for i in 0..count {
        let entry = 12 + 8 * i;
        let old = dword(entry)?;
        if old >= child_count
            || !seen.insert(old)
            || dword(entry + 4)? != pos
            || raw.get(pos + 64..pos + 68)? != b"CWGV"
            || word(pos + 68)? as usize != old
        {
            return None;
        }
        let end = (pos + 112 + word(pos + 76)? as usize).next_multiple_of(16);
        records.push((old, word(pos + 70)?, raw.get(pos..end)?));
        pos = end;
    }
    (pos == raw.len()).then_some(records)
}

// Empty 1x1 exporter placeholders have neither a projection nor a shatter map.
pub(super) fn empty_glass_record(record: &[u8]) -> bool {
    record[72..78] == [1, 0, 1, 0, 0, 0] && record[..48].iter().all(|&v| v == 0)
}

#[cfg(test)]
pub(super) fn remap_glass(
    raw: &[u8],
    children: &[usize],
    geometry: impl Fn(usize, u16) -> Option<u16>,
) -> Option<Vec<u8>> {
    remap_glass_with(raw, children, |child, draw| geometry(child, draw).map(Some).ok_or(()))
}

pub(super) fn remap_glass_with(
    raw: &[u8],
    children: &[usize],
    geometry: impl Fn(usize, u16) -> Result<Option<u16>, ()>,
) -> Option<Vec<u8>> {
    let source = glass_records(raw, children.len())?;
    let original_count = source.len();
    let mut records = Vec::with_capacity(source.len());
    for (old, draw, bytes) in source {
        let child = children[old];
        let target = match geometry(child, draw) {
            Ok(Some(target)) => target,
            Ok(None) => continue,
            Err(()) => {
                // Some exporters point dummy entries at body paint. Keep the valid
                // panes, but never silently drop a real damage map.
                if empty_glass_record(bytes) {
                    continue;
                }
                return None;
            }
        };
        records.push((u16::try_from(child).ok()?, target, bytes));
    }
    records.sort_by_key(|r| r.0);
    if records.is_empty() || records.windows(2).any(|w| w[0].0 == w[1].0) {
        return None;
    }
    let header_len = 16 + 8 * records.len().next_multiple_of(2);
    let mut out = raw[..header_len].to_vec();
    if records.len() != original_count {
        out[6..8].copy_from_slice(&(records.len() as u16).to_le_bytes());
        out[12..].fill(0);
    }
    for (i, (child, geom, bytes)) in records.into_iter().enumerate() {
        let entry = 12 + 8 * i;
        let start = out.len();
        out[entry..entry + 4].copy_from_slice(&u32::from(child).to_le_bytes());
        out[entry + 4..entry + 8].copy_from_slice(&(start as u32).to_le_bytes());
        out.extend_from_slice(bytes);
        out[start + 68..start + 70].copy_from_slice(&child.to_le_bytes());
        out[start + 70..start + 72].copy_from_slice(&geom.to_le_bytes());
    }
    let size = u32::try_from(out.len()).ok()?;
    out[8..12].copy_from_slice(&size.to_le_bytes());
    Some(out)
}

#[cfg(test)]
mod glass_tests {
    use super::remap_glass;

    #[test]
    fn pane_reordering_keeps_the_correct_geometry_and_shatter_data() {
        let mut b = vec![0u8; 272];
        b[..12].copy_from_slice(b"HWGV\x70\0\x02\0\x10\x01\0\0");
        for (i, start) in [32usize, 160].into_iter().enumerate() {
            b[12 + 8 * i] = i as u8;
            b[16 + 8 * i] = start as u8;
            b[start + 64..start + 68].copy_from_slice(b"CWGV");
            b[start + 68] = i as u8;
            b[start + 70] = 122;
        }
        b[32 + 76] = 4;
        b[32 + 112..32 + 116].copy_from_slice(b"data");
        let out = remap_glass(&b, &[14, 4], |_, g| Some(g + 6)).unwrap();
        assert_eq!((out[12], out[16], out[20], out[24]), (4, 32, 14, 144));
        assert_eq!(&out[100..104], &[4, 0, 128, 0]);
        assert_eq!(&out[212..216], &[14, 0, 128, 0]);
        assert_eq!(&out[256..260], b"data");
        assert!(remap_glass(&b, &[14, 4], |_, _| None).is_none());
        // An unresolvable empty entry must not erase its neighbour's map.
        b[160 + 72..160 + 78].copy_from_slice(&[1, 0, 1, 0, 0, 0]);
        let partial = remap_glass(&b, &[1, 0], |child, _| (child == 1).then_some(9)).unwrap();
        let rows = super::glass_records(&partial, 2).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].0, rows[0].1), (1, 9));
        assert_eq!(&rows[0].2[112..116], b"data");
        assert!(remap_glass(&b, &[1, 0], |child, _| (child == 0).then_some(9)).is_none());
        b[32 + 68] = 1;
        assert!(remap_glass(&b, &[14, 4], |_, g| Some(g)).is_none());
    }
}

#[derive(Clone, Debug)]
pub struct WindowMover {
    pub name: String,
    pub translation: [f32; 3],
    pub rotation: [f32; 4],
}

// Registration can supply absolute animation coordinates relative to the
// door. Preserve the closed pane position when rebasing the synthetic mover.
pub(super) fn align_movers(
    sk: &mut crate::ir::Skeleton,
    targets: &[WindowMover],
    report: &mut ConversionReport,
) -> Result<(), String> {
    use crate::skeleton::derive::{local, set_local};
    for WindowMover { name, translation: t, rotation: q } in targets {
        let Some(pane) = name.strip_suffix("_mover") else {
            continue;
        };
        let Some(mi) = sk.bones.iter().position(|b| {
            b.name == *name
                && b.extras
                    .get("derived")
                    .and_then(|d| d.get("role"))
                    .and_then(Value::as_str)
                    == Some("window_mover")
        }) else {
            continue;
        };
        let mut kids = sk
            .bones
            .iter()
            .enumerate()
            .filter(|(_, b)| b.parent == mi as i64);
        let Some((wi, child)) = kids.next() else {
            continue;
        };
        if kids.next().is_some()
            || !child.name.eq_ignore_ascii_case(pane)
            || !t.iter().chain(q).all(|x| x.is_finite())
            || (q.iter().map(|x| x * x).sum::<f32>() - 1.).abs() > 1e-4
        {
            continue;
        }
        let before = worlds_any(&sk.bones)?[wi];
        // Native rigs put the translation channels on the mover alone.
        // Some sources carry a rotated, independently sliding window instead.
        const TRANSLATE: i64 = 0x70;
        let sliding_leaf = child.flags & TRANSLATE != 0
            && !sk.bones.iter().any(|b| b.parent == wi as i64);
        set_local(&mut sk.bones[mi], *t, *q);
        let mover = worlds_any(&sk.bones)?[mi];
        // Recompute the inverse for every changed bind frame.
        sk.bones[mi].inverse_bind = Some(NdArray::from_f64(
            vec![4, 4], &la::try_inv4(&mover)?.concat(),
        ));
        let (offset, rotation) = local(&mover, &before)?;
        if sliding_leaf {
            // Use the mover's axes for runtime travel. The vertices and
            // damage projection are in model space. Rebinding the leaf
            // keeps the same closed mesh without rotating any descendants.
            sk.bones[wi].flags &= !TRANSLATE;
            set_local(&mut sk.bones[wi], offset, [0., 0., 0., 1.]);
        } else {
            set_local(&mut sk.bones[wi], offset, rotation);
        }
        let after = worlds_any(&sk.bones)?[wi];
        if sliding_leaf {
            sk.bones[wi].inverse_bind = Some(NdArray::from_f64(
                vec![4, 4], &la::try_inv4(&after)?.concat(),
            ));
            report.add("info", "skeleton", format!("Rebound sliding {pane} to {name} axes"));
        }
        let first_column = if sliding_leaf { 3 } else { 0 };
        if (0..3).any(|i| (first_column..4).any(|j| (before[i][j] - after[i][j]).abs() > 1e-5)) {
            return Err(format!("Changed closed bind frame for {pane}"));
        }
        report.add(
            "approximation",
            "skeleton",
            format!("Aligned {name} to registration, pane offset {offset:?}"),
        );
    }
    Ok(())
}

// Some two-door imports put each fixed quarter pane on its own otherwise
// unused misc bone. Accept only a mirrored pair sharing the front glass draw
// and its simple 1x1, unprojected damage record. Do not copy a crack map
// authored for another shape or replace existing rear window physics.
pub(super) fn quarter_windows(src: &Fragment) -> Option<Fragment> {
    use crate::skeleton::derive::GeomView;
    let d = &src.drawable;
    let bones = &d.skeleton.as_ref()?.bones;
    let bound = src.bound.as_ref()?;
    let count = src.children.len();
    if bound.kind != "composite"
        || bound.children.len() != count
        || bound.transforms.len() != count
        || count > 253
        || src.groups.len() > 253
        || src.groups.first()?.parent_index > 0 && src.groups[0].parent_index != 255
        || bones.iter().any(|b| {
            matches!(
                b.name.to_ascii_lowercase().as_str(),
                "window_lr"
                    | "window_rr"
                    | "window_quarter_lr"
                    | "window_quarter_rr"
                    | "door_dside_r"
                    | "door_pside_r"
            )
        })
    {
        return None;
    }
    let vg = src.extras.get("vehicle_glass_windows")?;
    let raw = vg.get("raw")?.as_bytes()?;
    let ws = vg.get("windows")?.as_seq()?;
    if ws.len() != 4 || raw.len() != 496 || !raw.starts_with(b"HWGV\x70\0\x04\0") {
        return None;
    }
    let mut additions = Vec::new();
    let mut centres = Vec::new();
    let worlds = worlds_any(bones).ok()?;
    let model = d.lods.iter().flatten().next()?.models.first()?;
    let mut out = None;
    for (side, front, rear) in [
        (-1., "window_lf", "window_quarter_lr"),
        (1., "window_rf", "window_quarter_rr"),
    ] {
        let fi = bones
            .iter()
            .position(|b| b.name.eq_ignore_ascii_case(front))?;
        let ci = src
            .children
            .iter()
            .position(|c| c.bone_tag == bones[fi].tag)?;
        let w = ws
            .iter()
            .find(|w| w.get("item_id").and_then(Value::as_int) == Some(ci as i128))?;
        let start = usize::try_from(w.get("offset_in_block")?.as_int()?).ok()?;
        let rec = raw.get(start..start + 112)?;
        if !empty_glass_record(rec) {
            return None;
        }
        let gi = u16::from_le_bytes([rec[70], rec[71]]) as usize;
        let g = model.geometries.get(gi)?;
        if d.shaders.get(g.shader_index as usize)?.name.as_deref() != Some("vehicle_vehglass") {
            return None;
        }
        let view = GeomView::new(g)?;
        let points = |idx: usize| -> Vec<[f64; 3]> {
            (0..view.count())
                .filter(|&v| view.max_weight(v) == 255 && view.dominant_bone(v) == idx as i64)
                .map(|v| view.positions[v].map(f64::from))
                .collect()
        };
        let door = points(fi);
        if door.len() < 8 {
            return None;
        }
        let mut candidates = Vec::new();
        for &idx in &view.palette {
            let k = idx as usize;
            let b = bones.get(k)?;
            if !b.name.to_lowercase().starts_with("misc_")
                || b.parent != 0
                || bones.iter().any(|n| n.parent == idx)
                || src.children.iter().any(|c| c.bone_tag == b.tag)
            {
                continue;
            }
            let p = points(k);
            if p.len() < 8
                || p.iter().any(|v| v[0] * side < 0.35)
                || (cmax(&p, 1) - cmin(&door, 1)).abs() > 0.15
                || (cmin(&p, 2) - cmin(&door, 2)).abs() > 0.12
                || !(0.14..0.85).contains(&(cmax(&p, 1) - cmin(&p, 1)))
                || !(0.1..0.55).contains(&(cmax(&p, 2) - cmin(&p, 2)))
                || (cmax(&p, 2) - cmax(&door, 2)).abs() > 0.15
            {
                continue;
            }
            if model.geometries.iter().enumerate().any(|(i, geo)| {
                i != gi
                    && geo
                        .bone_palette
                        .as_ref()
                        .is_some_and(|pal| pal.contains(&idx))
                    && GeomView::new(geo)
                        .is_some_and(|v| (0..v.count()).any(|a| v.dominant_bone(a) == idx))
            }) {
                continue;
            }
            candidates.push((k, p));
        }
        if candidates.len() != 1 {
            return None;
        }
        let (k, p) = candidates.pop()?;
        let centre = [0, 1, 2].map(|j| (cmax(&p, j) + cmin(&p, j)) * 0.5);
        centres.push(centre);
        let original = &bound.children[ci];
        if original.kind != "geometry"
            || original
                .extras
                .get("materials")?
                .as_seq()?
                .first()?
                .get("type")?
                .as_int()
                != Some(120)
        {
            return None;
        }
        let inv = la::try_inv4(&worlds[k]).ok()?;
        let transform = |v: [f64; 3]| {
            [0, 1, 2].map(|a| inv[a][3] + (0..3).map(|b| inv[a][b] * v[b]).sum::<f64>())
        };
        let mut pane = original.clone();
        pane.extras = quarter_hull(&original.extras, &p, transform)?;
        let f = out.get_or_insert_with(|| src.clone());
        let mut child = src.children[ci].clone();
        let mut group = src.groups.get(child.group_index as usize)?.clone();
        if src.children.iter().filter(|c| c.group_index == child.group_index).count() != 1 {
            return None;
        }
        // The fixed pane already lives in the main drawable. Never inherit
        // secondary geometry from the movable pane.
        child.drawable = None;
        child.damaged_drawable = None;
        group.child_count = 1;
        group.name = Some(rear.into());
        group.parent_index = 0;
        group.child_index = f.children.len() as i64;
        child.group_index = f.groups.len() as i64;
        child.bone_tag = bones[k].tag;
        let scale = ((cmax(&p, 1) - cmin(&p, 1)) * (cmax(&p, 2) - cmin(&p, 2)))
            / ((cmax(&door, 1) - cmin(&door, 1)) * (cmax(&door, 2) - cmin(&door, 2)));
        if !(0.05..0.8).contains(&scale) {
            return None;
        }
        child.mass *= scale;
        child.damaged_mass *= scale;
        if let Some(inertia) = child.extras.get("inertia_tensor").and_then(Value::as_nd) {
            let values: Vec<_> = inertia
                .as_f64_vec()
                .into_iter()
                .map(|v| v * scale * scale)
                .collect();
            child.extras.set(
                "inertia_tensor",
                Value::Nd(NdArray::from_f64(inertia.shape.clone(), &values)),
            );
        }
        f.drawable.skeleton.as_mut()?.bones[k].name = rear.into();
        f.children.push(child);
        f.groups.push(group);
        let ob = f.bound.as_mut()?;
        ob.children.push(pane);
        ob.transforms
            .push(NdArray::from_f64(vec![4, 4], &worlds[k].concat()));
        additions.push(rec);
    }
    if (centres[0][0] + centres[1][0]).abs() > 0.03
        || (1..3).any(|i| (centres[0][i] - centres[1][i]).abs() > 0.03)
    {
        return None;
    }
    let mut f = out?;
    let mut block = raw[..12].to_vec();
    block[6] = 6;
    for i in 0..6 {
        let id = if i < 4 {
            ws[i].get("item_id")?.as_int()? as u32
        } else {
            (count + i - 4) as u32
        };
        block.extend(id.to_le_bytes());
        block.extend((64 + 112 * i as u32).to_le_bytes());
    }
    block.extend([0; 4]);
    block.extend(&raw[48..]);
    for (i, r) in additions.into_iter().enumerate() {
        let pos = block.len();
        block.extend(r);
        block[pos + 68..pos + 70].copy_from_slice(&((count + i) as u16).to_le_bytes());
    }
    let len = block.len() as u32;
    block[8..12].copy_from_slice(&len.to_le_bytes());
    f.extras.set("quarter_glass_raw", Value::Bytes(block));
    Some(f)
}

fn quarter_hull(x: &Dict, p: &[[f64; 3]], local: impl Fn([f64; 3]) -> [f64; 3]) -> Option<Dict> {
    let v = rows3(x.get("vertices")?.as_nd()?);
    if v.len() != 8 {
        return None;
    }
    let raw = x.get("polygons")?.get("raw")?.as_nd()?;
    if raw.shape != [4, 16] || (0..4).any(|i| raw.get_int(i * 16) & 7 != 0) {
        return None;
    }
    let src = plane(&v)?;
    let dst = plane(p)?;
    let residual = |a: &[f64; 3], c: [f64; 3]| a[0] - dot2(a[1], a[2], c) - c[2];
    if p.iter().any(|a| residual(a, dst).abs() > 0.025) {
        return None;
    }
    let mut seen = std::collections::HashSet::new();
    let mut outer = vec![];
    let mut inner = vec![];
    let mid = [0, 1, 2].map(|i| (cmax(p, i) + cmin(p, i)) * 0.5);
    let span = [0, 1, 2].map(|i| cmax(p, i) - cmin(p, i));
    for a in &v {
        let sy = if a[1] > (cmin(&v, 1) + cmax(&v, 1)) * 0.5 {
            1.
        } else {
            -1.
        };
        let sz = if a[2] > (cmin(&v, 2) + cmax(&v, 2)) * 0.5 {
            1.
        } else {
            -1.
        };
        let sx = residual(a, src).signum();
        if !seen.insert((sx as i8, sy as i8, sz as i8)) {
            return None;
        }
        let score = |b: &[f64; 3]| sy * (b[1] - mid[1]) / span[1] + sz * (b[2] - mid[2]) / span[2];
        let corner = p.iter().max_by(|b, c| score(b).total_cmp(&score(c)))?;
        for (hull, margin) in [(&mut outer, 0.), (&mut inner, 0.002)] {
            let y = corner[1] - sy * margin;
            let z = corner[2] - sz * margin;
            hull.push(local([
                dot2(y, z, dst) + dst[2] + sx * (0.008 - margin),
                y,
                z,
            ]));
        }
    }
    if outer.iter().enumerate().any(|(i, a)| {
        outer[..i]
            .iter()
            .any(|b| (0..3).all(|k| (a[k] - b[k]).abs() < 0.001))
    }) {
        return None;
    }
    quantized_hull(x, outer, inner, 0.002)
}

#[cfg(test)]
mod movement_tests {
    use super::*;
    use crate::ir::{Bone, Skeleton};

    fn rotated_window() -> Skeleton {
        let bone = |name: &str, parent: i64, t: [f32; 3]| Bone {
            name: name.into(), parent, translation: NdArray::from_f32(vec![3], &t),
            scale: NdArray::from_f32(vec![3], &[1.;3]),
            rotation: NdArray::from_f32(vec![4], &[0.,0.,0.,1.]),
            ..Default::default()
        };
        let mut rig = Skeleton {
            bones: vec![bone("door_dside_f", -1, [-0.98,0.71,-0.04]),
                bone("window_lf_mover", 0, [0.19,-0.90,0.55]),
                bone("window_lf", 1, [0.;3])],
            ..Default::default()
        };
        let mut derived = Dict::new();
        derived.set("role", "window_mover");
        rig.bones[1].extras.set("derived", Value::Dict(derived));
        let s = std::f32::consts::FRAC_1_SQRT_2;
        rig.bones[1].rotation = NdArray::from_f32(vec![4], &[s, 0., 0., s]);
        rig.bones[2].translation = NdArray::from_f32(vec![3], &[0.1, -0.2, 0.04]);
        rig
    }

    #[test]
    fn mover_keeps_gull_wing_hinge_out_of_window_travel() {
        let mut rig = rotated_window();
        let s = std::f32::consts::FRAC_1_SQRT_2;
        rig.bones[0].rotation = NdArray::from_f32(vec![4], &[s, 0., 0., s]);
        let before = worlds_any(&rig.bones).unwrap();
        let target = WindowMover {
            name: "window_lf_mover".into(),
            translation: [0.11, -0.97, 0.53],
            rotation: [0., 0., 0., 1.],
        };
        align_movers(&mut rig, &[target], &mut ConversionReport::default()).unwrap();
        assert_eq!(rig.bones[1].parent, 0);
        assert_eq!(rig.bones[2].parent, 1);
        let closed = worlds_any(&rig.bones).unwrap();
        rig.bones[1].translation = NdArray::from_f32(vec![3], &[0.11, -1.37, 0.53]);
        let lowered = worlds_any(&rig.bones).unwrap();
        for i in 0..3 {
            for j in 0..4 {
                assert!((closed[2][i][j] - before[2][i][j]).abs() < 1e-6);
                assert!((lowered[0][i][j] - before[0][i][j]).abs() < 1e-6);
            }
            let drop = if i == 2 { 0.40 } else { 0. };
            assert!((lowered[2][i][3] - before[2][i][3] + drop).abs() < 1e-6);
        }
    }

    #[test]
    fn sliding_leaf_uses_mover_axes_and_keeps_closed_mesh() {
        let mut rig = rotated_window();
        rig.bones[1].flags = 0x77;
        rig.bones[2].flags = 0x77;
        let before = worlds_any(&rig.bones).unwrap();
        let target = WindowMover {
            name: "window_lf_mover".into(),
            translation: [0.11, -0.97, 0.53],
            rotation: [0., 0., 0., 1.],
        };
        align_movers(&mut rig, &[target], &mut ConversionReport::default()).unwrap();
        let after = worlds_any(&rig.bones).unwrap();
        assert_eq!(rig.bones[1].flags, 0x77);
        assert_eq!(rig.bones[2].flags, 0x07);
        let inverse = m4_of_nd(rig.bones[2].inverse_bind.as_ref().unwrap());
        let skin = la::matmul4(&after[2], &inverse);
        for i in 0..3 {
            assert!((before[2][i][3] - after[2][i][3]).abs() < 1e-6);
            assert_eq!(&after[1][i][..3], &after[2][i][..3]);
            for j in 0..4 {
                assert!((skin[i][j] - la::EYE4[i][j]).abs() < 1e-6);
            }
        }
    }

    #[test]
    fn rebased_mover_keeps_glass_at_seal() {
        let mut rig = rotated_window();
        let original = worlds_any(&rig.bones).unwrap();
        let target = WindowMover {
            name: "window_lf_mover".into(),
            translation: [0.11, -0.97, 0.53],
            rotation: [0., 0., 0.001, 0.9999995],
        };
        align_movers(&mut rig, std::slice::from_ref(&target), &mut ConversionReport::default()).unwrap();
        assert_eq!(rig.bones[1].translation.to_f32(), target.translation);
        assert_eq!(rig.bones[1].rotation.to_f32(), target.rotation);
        let actual = worlds_any(&rig.bones).unwrap();
        let bind = m4_of_nd(rig.bones[1].inverse_bind.as_ref().unwrap());
        assert_eq!(bind, la::try_inv4(&actual[1]).unwrap());
        for (a, b) in original[2].iter().flatten().zip(actual[2].iter().flatten()) {
            assert!((a - b).abs() < 1e-6);
        }
    }

    #[test]
    #[ignore = "Set FMGT_YFT to a locally imported Mustang"]
    fn fixed_panes_have_independent_collision_and_damage() {
        let input = crate::gta5::read_yft(&std::env::var("FMGT_YFT").unwrap()).unwrap();
        let f = quarter_windows(&input.fragment).unwrap();
        let n=input.fragment.children.len();
        assert_eq!(f.children.len(),n+2);
        let b=f.bound.as_ref().unwrap();
        for (i,side) in [(n,-1.),(n+1,1.)] {
            let world=m4_of_nd(&b.transforms[i]);
            let vertices=rows3(b.children[i].extras.get("vertices").unwrap().as_nd().unwrap());
            for p in vertices {
                let x=world[0][3]+(0..3).map(|j|world[0][j]*p[j]).sum::<f64>();
                assert!((0.69..0.88).contains(&(side*x)));
            }
        }
        let raw=f.extras.get("quarter_glass_raw").unwrap().as_bytes().unwrap();
        assert_eq!(raw[6],6);
        assert!(remap_glass(raw,&(0..n+2).collect::<Vec<_>>(),|_,g|Some(g)).is_some());
        assert!(quarter_windows(&f).is_none());
    }
}
