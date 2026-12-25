//! Resolve overlapping optional finishes and script-controlled bike attachments.
//!
//! Private copies of other areas' helpers: `worlds` (skeleton.derive._worlds with
//! skeleton.vi_skeleton.quat_to_matrix) and `permute_vertexdata` (geometry.encode).
#[cfg(test)]
mod attachment_tests;
mod badges;
pub use badges::restore_fairing_badges;
mod mirrored;
pub use mirrored::{repair_mirrored_attachments, restore_paired_lights};
mod engine;
pub use engine::align_engine_frame;

use crate::ir::{Bone, Fragment, Geometry, VertexData};
use crate::preview_style::{model_entry, py_strip};
use crate::value::NdArray;
use std::collections::BTreeSet;
use std::path::Path;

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

/// float64 M4 @ M4 as numpy/Accelerate computes it: fma(a2,b2,a0*b0) + fma(a3,b3,a1*b1).
fn matmul4(a: &[[f64; 4]; 4], b: &[[f64; 4]; 4]) -> [[f64; 4]; 4] {
    let mut o = [[0.0; 4]; 4];
    for i in 0..4 {
        for j in 0..4 {
            let p0 = a[i][0] * b[0][j];
            let p1 = a[i][1] * b[1][j];
            o[i][j] = a[i][2].mul_add(b[2][j], p0) + a[i][3].mul_add(b[3][j], p1);
        }
    }
    o
}

/// Private copy of skeleton.derive._worlds: bind worlds for an arbitrarily ordered bone list.
fn worlds(bones: &[Bone]) -> Result<Vec<[[f64; 4]; 4]>, String> {
    let n = bones.len();
    let mut out: Vec<Option<[[f64; 4]; 4]>> = vec![None; n];
    fn get(
        i: usize,
        depth: usize,
        bones: &[Bone],
        out: &mut Vec<Option<[[f64; 4]; 4]>>,
    ) -> Result<[[f64; 4]; 4], String> {
        if let Some(m) = out[i] {
            return Ok(m);
        }
        if depth > bones.len() {
            return Err("bone hierarchy has a cycle".into());
        }
        let b = &bones[i];
        let r = b.rotation.as_f64_vec();
        let s = b.scale.as_f64_vec();
        let t = b.translation.as_f64_vec();
        let q = quat_to_matrix([r[0], r[1], r[2], r[3]]);
        let mut m = [[0.0; 4]; 4];
        for (rr, row) in q.iter().enumerate() {
            for c in 0..3 {
                m[rr][c] = row[c] * s[c];
            }
            m[rr][3] = t[rr];
        }
        m[3][3] = 1.0;
        let w = if b.parent < 0 {
            m
        } else {
            matmul4(&get(b.parent as usize, depth + 1, bones, out)?, &m)
        };
        out[i] = Some(w);
        Ok(w)
    }
    for i in 0..n {
        get(i, 0, bones, &mut out)?;
    }
    Ok(out.into_iter().map(|m| m.unwrap()).collect())
}

/// `a[order]` along the first axis.
fn take_rows(a: &NdArray, order: &[usize]) -> NdArray {
    let k: usize = a.shape[1..].iter().product();
    let s = a.dtype.size() * k;
    let mut data = Vec::with_capacity(order.len() * s);
    for &i in order {
        data.extend_from_slice(&a.data[i * s..(i + 1) * s]);
    }
    let mut shape = a.shape.clone();
    shape[0] = order.len();
    NdArray {
        dtype: a.dtype,
        shape,
        data,
        descr: a.descr.clone(),
    }
}

/// Private copy of geometry.encode.permute_vertexdata.
fn permute_vertexdata(vd: &VertexData, order: &[usize]) -> VertexData {
    let p = |a: &Option<NdArray>| a.as_ref().map(|a| take_rows(a, order));
    VertexData {
        positions: take_rows(&vd.positions, order),
        normals: p(&vd.normals),
        tangents: p(&vd.tangents),
        extra_tangents: crate::pyobj::StrMap(
            vd.extra_tangents
                .0
                .iter()
                .map(|(k, v)| (k.clone(), take_rows(v, order)))
                .collect(),
        ),
        uvs: vd.uvs.iter().map(p).collect(),
        colors: vd.colors.iter().map(p).collect(),
        blend_indices: p(&vd.blend_indices),
        blend_weights: p(&vd.blend_weights),
        extra_streams: crate::pyobj::StrMap(
            vd.extra_streams
                .0
                .iter()
                .map(|(k, v)| (k.clone(), take_rows(v, order)))
                .collect(),
        ),
    }
}

/// Owning bone of each vertex (-1 unless fully weighted to one bone).
pub(super) fn owners(g: &Geometry) -> Option<Vec<i64>> {
    let v = &g.vertices;
    let (bi, bw) = (v.blend_indices.as_ref()?, v.blend_weights.as_ref()?);
    let n = v.count();
    let k = bw.shape[1];
    let ki = bi.shape[1];
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let w: Vec<i128> = (0..k).map(|j| bw.get_int(i * k + j)).collect();
        let mx = *w.iter().max().unwrap();
        let am = w.iter().position(|&x| x == mx).unwrap();
        let mut id = bi.get_int(i * ki + am) as i64;
        if let Some(pal) = g.bone_palette.as_ref().filter(|p| !p.is_empty()) {
            id = *pal.get(id as usize)?;
        }
        out.push(if mx == 255 { id } else { -1 });
    }
    Some(out)
}

fn min_rows_f32(p: &NdArray) -> NdArray {
    let v = p.to_f32();
    let mut m = [f32::INFINITY; 3];
    for r in v.chunks_exact(3) {
        for j in 0..3 {
            // numpy minimum propagates NaN
            if r[j] < m[j] || r[j].is_nan() {
                m[j] = r[j];
            }
        }
    }
    NdArray::from_f32(vec![3], &m)
}

fn max_rows_f32(p: &NdArray) -> NdArray {
    let v = p.to_f32();
    let mut m = [f32::NEG_INFINITY; 3];
    for r in v.chunks_exact(3) {
        for j in 0..3 {
            if r[j] > m[j] || r[j].is_nan() {
                m[j] = r[j];
            }
        }
    }
    NdArray::from_f32(vec![3], &m)
}

/// `_filter`: drop triangles wholly owned by a hidden bone (None when nothing remains).
pub(super) fn filter(g: Geometry, hidden: &BTreeSet<i64>) -> Option<Geometry> {
    let Some(own) = owners(&g) else {
        return Some(g);
    };
    let idx: Vec<u64> = (0..g.indices.size())
        .map(|i| g.indices.get_int(i) as u64)
        .collect();
    let nt = idx.len() / 3;
    let remove: Vec<bool> = (0..nt)
        .map(|t| {
            let f = [
                own[idx[3 * t] as usize],
                own[idx[3 * t + 1] as usize],
                own[idx[3 * t + 2] as usize],
            ];
            hidden.contains(&f[0]) && f[1] == f[0] && f[2] == f[0]
        })
        .collect();
    retain_faces(g, &idx, &remove)
}

fn retain_faces(g: Geometry, idx: &[u64], remove: &[bool]) -> Option<Geometry> {
    let nt = remove.len();
    if !remove.iter().any(|&r| r) {
        return Some(g);
    }
    if remove.iter().all(|&r| r) {
        return None;
    }
    let kept: Vec<u64> = (0..nt)
        .filter(|&t| !remove[t])
        .flat_map(|t| idx[3 * t..3 * t + 3].to_vec())
        .collect();
    let used: Vec<u64> = kept
        .iter()
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let inv: Vec<u32> = kept
        .iter()
        .map(|x| used.binary_search(x).unwrap() as u32)
        .collect();
    let order: Vec<usize> = used.iter().map(|&x| x as usize).collect();
    let v = permute_vertexdata(&g.vertices, &order);
    let (mn, mx) = (min_rows_f32(&v.positions), max_rows_f32(&v.positions));
    Some(Geometry {
        indices: NdArray::from_u32(vec![inv.len() / 3, 3], &inv),
        aabb_min: Some(mn),
        aabb_max: Some(mx),
        vertices: v,
        ..g
    })
}

// Some skinned body meshes contain both an entire painted shell and
// a second finish on bodyshell. Prefer the painted body only on exact
// same-winding matches. Keep unique faces, decals and movable parts.
pub fn resolve_paint_overlap(d: &mut crate::ir::Drawable, layers: &std::collections::HashMap<usize, String>) -> usize {
    if layers.is_empty() { return 0; }
    let Some(rig) = &d.skeleton else { return 0 };
    let bone = |name| rig.bones.iter().position(|b| b.name.eq_ignore_ascii_case(name));
    let (Some(body), Some(shell_bone)) = (bone("body"), bone("bodyshell")) else { return 0 };
    let mut removed = 0;
    for model in d.lods.iter_mut().flatten().flat_map(|l| &mut l.models) {
        if !model.skinned { continue; }
        let painted = |g: &Geometry| layers.contains_key(&(g.shader_index as usize));
        let face = |g: &Geometry, own: &[i64], ids: &[u64], bone: usize| {
            if !ids.iter().all(|&i| own.get(i as usize) == Some(&(bone as i64))) { return None; }
            let [a, b, c] = [0, 1, 2].map(|k| [0, 1, 2].map(|j| {
                (g.vertices.positions.get_f64(ids[k] as usize * 3 + j) as f32).to_bits()
            }));
            Some([a, b, c].min([b, c, a]).min([c, a, b]))
        };
        let mut shell = std::collections::HashSet::new();
        for g in model.geometries.iter().filter(|g| painted(g)) {
            let Some(own) = owners(g) else { continue };
            for t in 0..g.indices.size() / 3 {
                let ids = [0, 1, 2].map(|k| g.indices.get_int(3 * t + k) as u64);
                if let Some(key) = face(g, &own, &ids, body) { shell.insert(key); }
            }
        }
        if shell.is_empty() { continue; }
        model.geometries = std::mem::take(&mut model.geometries).into_iter().filter_map(|g| {
            let kind = d.shaders.get(g.shader_index as usize).and_then(|s| s.name.as_deref());
            if !matches!(kind, Some("vehicle_mesh" | "vehicle_lightsemissive")) { return Some(g); }
            let Some(own) = owners(&g) else { return Some(g) };
            let idx: Vec<_> = (0..g.indices.size()).map(|i| g.indices.get_int(i) as u64).collect();
            let remove: Vec<_> = idx.chunks_exact(3).map(|ids|
                face(&g, &own, ids, shell_bone).is_some_and(|key| shell.contains(&key))
            ).collect();
            removed += remove.iter().filter(|&&r| r).count();
            retain_faces(g, &idx, &remove)
        }).collect();
    }
    removed
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// `re.fullmatch(r"extra_\d+", name)`
fn is_extra(name: &str) -> bool {
    name.strip_prefix("extra_")
        .map(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()))
        .unwrap_or(false)
}

// Some mods ship the same optional part twice with different finishes.
// Compare the actual triangles, ignoring UV seams, winding and sub-mm noise.
type Face = [[i32; 3]; 3];

fn same_surface(a: &BTreeSet<Face>, b: &BTreeSet<Face>) -> bool {
    a.len().min(b.len()) >= 24 && a.intersection(b).count() * 100 >= 95 * a.len().max(b.len())
}

#[test]
fn finish_variants_need_matching_triangles_not_just_extents() {
    let faces = |step| {
        (0..=60)
            .step_by(step)
            .map(|i| [[0, 0, 0], [i, 1, 0], [0, 1, 1]])
            .collect::<BTreeSet<Face>>()
    };
    let a = faces(1);
    assert!(same_surface(&a, &a));
    assert!(!same_surface(&a, &faces(2)));
    assert!(!same_surface(&faces(4), &faces(4)));
}

fn vehicle_meta(path: &Path) -> Option<crate::preview_style::Element> {
    let stem = stem(path);
    let model = stem.strip_suffix("_hi").or_else(|| stem.strip_suffix("_mid")).unwrap_or(&stem);
    model_entry(path.parent().unwrap_or(Path::new("")), "vehicles.meta", model)
}

pub fn resolve_painted_extras(frag: &mut Fragment, source: impl AsRef<Path>) -> Vec<String> {
    let d = &mut frag.drawable;
    let Some(rig) = &d.skeleton else {
        return vec![];
    };
    let candidates: Vec<_> = rig
        .bones
        .iter()
        .enumerate()
        .filter(|(_, b)| is_extra(&b.name.to_ascii_lowercase()))
        .map(|(i, b)| (i as i64, b.parent))
        .collect();
    if candidates.len() < 2 {
        return vec![];
    }
    let required = vehicle_meta(source.as_ref())
        .map(|row| row.findtext("requiredExtras", "").to_ascii_lowercase())
        .unwrap_or_default();
    let required: BTreeSet<_> = required.split_whitespace().collect();
    let mandatory = |id: i64| required.contains(rig.bones[id as usize].name.to_ascii_lowercase().as_str());
    let mut removed = BTreeSet::new();
    // Decide separately at each LOD so a sole lower-detail variant survives.
    for lod in d.lods.iter_mut().flatten() {
        let mut parts = std::collections::BTreeMap::<i64, (BTreeSet<Face>, usize)>::new();
        for g in lod.models.iter().flat_map(|m| &m.geometries) {
            if g.bone_palette.as_ref().is_some_and(|pal| {
                !pal.is_empty() && !candidates.iter().any(|(b, _)| pal.contains(b))
            }) {
                continue;
            }
            let Some(own) = owners(g) else { continue };
            let paint = d
                .shaders
                .get(g.shader_index as usize)
                .and_then(|s| s.name.as_deref())
                .is_some_and(|s| s.starts_with("vehicle_paint"));
            for t in 0..g.indices.size() / 3 {
                let ids = [0, 1, 2].map(|k| g.indices.get_int(3 * t + k) as usize);
                let Some(&b) = own.get(ids[0]) else { continue };
                if !candidates.iter().any(|(id, _)| *id == b)
                    || !ids.iter().all(|&i| own.get(i) == Some(&b))
                {
                    continue;
                }
                let mut face = ids.map(|i| {
                    [0, 1, 2]
                        .map(|k| (g.vertices.positions.get_f64(i * 3 + k) * 1000.).round() as i32)
                });
                face.sort_unstable();
                let (faces, painted) = parts.entry(b).or_default();
                if faces.insert(face) && paint {
                    *painted += 1;
                }
            }
        }
        let mut hidden = BTreeSet::new();
        for &(b, parent) in &candidates {
            let Some((faces, painted)) = parts.get(&b) else { continue };
            // A required finish takes precedence over the painted fallback.
            if !mandatory(b) && candidates.iter().any(|&(peer, p)| {
                peer != b && p == parent
                    && parts.get(&peer).is_some_and(|(other, n)| {
                        (mandatory(peer) || (*painted == 0 && *n * 2 > other.len()))
                            && same_surface(faces, other)
                    })
            }) {
                hidden.insert(b);
            }
        }
        if hidden.is_empty() {
            continue;
        }
        for m in &mut lod.models {
            m.geometries = std::mem::take(&mut m.geometries)
                .into_iter()
                .filter_map(|g| filter(g, &hidden))
                .collect();
        }
        removed.extend(hidden);
    }
    removed
        .into_iter()
        .map(|i| rig.bones[i as usize].name.clone())
        .collect()
}

/// Require two actual wheel meshes and an explicitly optional script extra. Mutates `frag` (removes the
/// grounded extra triangles) and returns the omitted bone names.
pub fn omit_grounded_extras(
    frag: &mut Fragment,
    source: impl AsRef<Path>,
) -> Result<Vec<String>, String> {
    let Some(row) = vehicle_meta(source.as_ref()) else {
        return Ok(vec![]);
    };
    if py_strip(&row.findtext("type", "")) != "VEHICLE_TYPE_BIKE"
        || !row
            .findtext("flags", "")
            .split_whitespace()
            .any(|f| f == "FLAG_EXTRAS_SCRIPT")
        || row.children.iter().any(|e| {
            (e.tag == "requiredExtras" || e.tag == "extraIncludes")
                && (e
                    .text
                    .as_deref()
                    .map(|t| !py_strip(t).is_empty())
                    .unwrap_or(false)
                    || !e.children.is_empty()
                    || !e.attrib.is_empty())
        })
    {
        return Ok(vec![]);
    }
    let d = &frag.drawable;
    let bones = &d
        .skeleton
        .as_ref()
        .ok_or("'NoneType' object has no attribute 'bones'")?
        .bones;
    let extras: BTreeSet<i64> = bones
        .iter()
        .enumerate()
        .filter(|(_, b)| is_extra(&b.name.to_lowercase()))
        .map(|(i, _)| i as i64)
        .collect();
    let ws = worlds(bones)?;
    let mut hubs: Vec<(i64, f64)> = vec![];
    for (b, w) in bones.iter().zip(&ws) {
        let n = b.name.to_lowercase();
        if n == "wheel_lf" || n == "wheel_lr" {
            match hubs.iter_mut().find(|(t, _)| *t == b.tag) {
                Some(h) => h.1 = w[2][3],
                None => hubs.push((b.tag, w[2][3])),
            }
        }
    }
    let mut bottoms: Vec<(i64, f64)> = vec![];
    for c in &frag.children {
        let Some(hub) = hubs.iter().find(|(t, _)| *t == c.bone_tag).map(|h| h.1) else {
            continue;
        };
        let Some(cd) = &c.drawable else { continue };
        let lod = cd.lods.iter().flatten().find(|l| !l.models.is_empty());
        if let Some(lod) = lod {
            for m in &lod.models {
                for g in &m.geometries {
                    let sname = d
                        .shaders
                        .get(g.shader_index as usize)
                        .ok_or("list index out of range")?
                        .name
                        .clone();
                    if sname.unwrap_or_default().contains("tire") {
                        let p = g.vertices.positions.to_f32();
                        let zmin = p.chunks_exact(3).map(|r| r[2]).fold(f32::INFINITY, |a, b| {
                            if b < a || b.is_nan() {
                                b
                            } else {
                                a
                            }
                        });
                        let z = hub + zmin as f64;
                        match bottoms.iter_mut().find(|(t, _)| *t == c.bone_tag) {
                            Some(e) => e.1 = if e.1 < z { e.1 } else { z },
                            None => bottoms.push((c.bone_tag, z)),
                        }
                    }
                }
            }
        }
    }
    if bottoms.len() != 2 || extras.is_empty() {
        return Ok(vec![]);
    }
    let lim = bottoms
        .iter()
        .map(|b| b.1)
        .fold(f64::INFINITY, |a, b| if b < a { b } else { a })
        - 0.02;
    let mut hidden: BTreeSet<i64> = BTreeSet::new();
    for lod in frag.drawable.lods.iter().flatten() {
        for m in &lod.models {
            for g in &m.geometries {
                if let Some(own) = owners(g) {
                    let p = g.vertices.positions.to_f32();
                    for (i, r) in p.chunks_exact(3).enumerate() {
                        if (r[2] as f64) < lim && extras.contains(&own[i]) {
                            hidden.insert(own[i]);
                        }
                    }
                }
            }
        }
    }
    if !hidden.is_empty() {
        for lod in frag.drawable.lods.iter_mut().flatten() {
            for m in lod.models.iter_mut() {
                let gs = std::mem::take(&mut m.geometries);
                m.geometries = gs.into_iter().filter_map(|g| filter(g, &hidden)).collect();
            }
        }
    }
    let bones = &frag.drawable.skeleton.as_ref().unwrap().bones;
    Ok(hidden
        .iter()
        .map(|&i| bones[i as usize].name.clone())
        .collect())
}
