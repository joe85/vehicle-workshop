//! Partition existing plate draws; never create triangles or infer a face from a mount.
use crate::gta6::lamp_lenses::_subset;
use crate::hashes::bone_tag;
use crate::ir::{Drawable, Geometry, Shader, Skeleton};
use crate::skeleton::{
    derive::{cross, worlds_any},
    la::{dot3_seq as dot, norm3, trans},
};
use crate::value::NdArray;
use std::collections::HashMap;

type Point = [f64; 3];
fn sub(a: Point, b: Point) -> Point {
    std::array::from_fn(|i| a[i] - b[i])
}
fn unit(v: Point) -> Point {
    let len = norm3(v).max(1e-12);
    v.map(|x| x / len)
}

pub fn source(s: &Shader) -> Option<usize> {
    s.extras
        .get("workshop_plate_source")?
        .as_int()
        .map(|x| x as usize)
}

#[derive(Clone, Debug)]
pub struct Face {
    pub center: Point,
    pub normal: Point,
    pub triangles: usize,
    authored_uv: bool,
}

/// Split at disconnected islands and sharp folds. Use geometry, not smoothed
/// vertex normals, so a narrow return sharing vertices cannot receive lettering.
fn parts(g: &Geometry) -> Result<Vec<(Geometry, Option<Face>)>, String> {
    let p: Vec<Point> = g
        .vertices
        .positions
        .as_f64_vec()
        .chunks_exact(3)
        .map(|v| [v[0], v[1], v[2]])
        .collect();
    let tris: Vec<[usize; 3]> = g
        .indices
        .as_f64_vec()
        .chunks_exact(3)
        .map(|v| [v[0] as usize, v[1] as usize, v[2] as usize])
        .collect();
    let mut adjacent = vec![vec![]; p.len()];
    let mut normals = vec![];
    for (i, &t) in tris.iter().enumerate() {
        for v in t {
            adjacent
                .get_mut(v)
                .ok_or("Invalid plate vertex index")?
                .push(i);
        }
        let [a, b, c] = t.map(|v| p[v]);
        normals.push(cross(sub(b, a), sub(c, a)));
    }
    let mut seen = vec![false; tris.len()];
    let mut original = vec![true; tris.len()];
    let mut out = vec![];
    let mut remap = vec![];
    for start in 0..tris.len() {
        if seen[start] || norm3(normals[start]) < 1e-10 {
            continue;
        }
        let mut group = vec![start];
        seen[start] = true;
        let axis = unit(normals[start]);
        let mut cursor = 0;
        while cursor < group.len() {
            for v in tris[group[cursor]] {
                for &i in &adjacent[v] {
                    if !seen[i] && dot(axis, unit(normals[i])) > 0.8 {
                        seen[i] = true;
                        group.push(i);
                    }
                }
            }
            cursor += 1;
        }
        let mut normal = [0.; 3];
        let mut center = [0.; 3];
        let mut area = 0.;
        for &i in &group {
            let weight = norm3(normals[i]) * 0.5;
            area += weight;
            for k in 0..3 {
                normal[k] += normals[i][k];
                for v in tris[i] {
                    center[k] += p[v][k] * weight / 3.;
                }
            }
        }
        // A full-sized, approximately rectangular printable patch. Reject screw
        // heads, thin borders and the folded under-edge even with plate UVs.
        if !(0.009..=0.25).contains(&area) {
            continue;
        }
        let normal = unit(normal);
        let center = center.map(|x| x / area);
        let mut mask = vec![false; tris.len()];
        for &i in &group {
            mask[i] = true;
        }
        let part = _subset(g, &mask);
        let positions = part.vertices.positions.as_f64_vec();
        let right = unit(cross(
            normal,
            if normal[2].abs() > 0.9 {
                [0., 1., 0.]
            } else {
                [0., 0., 1.]
            },
        ))
        .map(|x| -x);
        let down = cross(right, normal);
        let projected: Vec<_> = positions
            .chunks_exact(3)
            .map(|v| {
                let q = sub([v[0], v[1], v[2]], center);
                [dot(q, right), dot(q, down)]
            })
            .collect();
        let span = |k: usize| {
            let min = projected.iter().map(|q| q[k]).fold(f64::INFINITY, f64::min);
            let max = projected
                .iter()
                .map(|q| q[k])
                .fold(f64::NEG_INFINITY, f64::max);
            (min, max - min)
        };
        let (x, w) = span(0);
        let (y, h) = span(1);
        if w.min(h) < 0.055 || area < 0.38 * w * h {
            continue;
        }
        let mut uv = part
            .vertices
            .uvs
            .first()
            .and_then(Option::as_ref)
            .map(|a| a.as_f64_vec())
            .unwrap_or_default();
        let mut signed = 0.;
        for t in part.indices.as_f64_vec().chunks_exact(3) {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| 2 * i as usize);
            if a.max(b).max(c) + 1 >= uv.len() {
                break;
            }
            signed += (uv[b] - uv[a]) * (uv[c + 1] - uv[a + 1])
                - (uv[c] - uv[a]) * (uv[b + 1] - uv[a + 1]);
        }
        // V increases downwards. A positive UV determinant reverses the
        // lettering relative to the original outward winding.
        let valid = signed.is_finite() && signed.abs() >= 0.1 && uv.len() == 2 * projected.len();
        if !valid {
            uv = projected
                .iter()
                .flat_map(|q| [(q[0] - x) / w, (q[1] - y) / h])
                .collect();
        } else if signed > 0. {
            for u in uv.iter_mut().step_by(2) {
                *u = 1. - *u;
            }
        } else {
            uv.clear(); // Keep the authored stream byte for byte.
        }
        remap.push(uv);
        for i in &group {
            original[*i] = false;
        }
        out.push((
            part,
            Some(Face {
                center,
                normal,
                triangles: group.len(),
                authored_uv: valid && signed < 0.,
            }),
        ));
    }
    // A full-size, opposite-facing backing can share the same plate draw.
    // Resolve it before repairing collapsed or mirrored UVs. Never discard
    // the backing triangles, or mistake a distant second plate for a back.
    let fronts: Vec<_> = out
        .iter()
        .filter_map(|(_, f)| f.as_ref())
        .filter(|f| f.authored_uv)
        .map(|f| (f.center, f.normal))
        .collect();
    for ((part, face), uv) in out.iter_mut().zip(remap) {
        if uv.is_empty() {
            continue;
        }
        if face.as_ref().is_some_and(|f| {
            fronts
                .iter()
                .any(|&(p, n)| norm3(sub(p, f.center)) < 0.025 && dot(n, f.normal) < -0.95)
        }) {
            *face = None;
            continue;
        }
        if part.vertices.uvs.is_empty() {
            part.vertices.uvs.push(None);
        }
        part.vertices.uvs[0] = Some(NdArray::from_f32(
            vec![part.vertices.count(), 2],
            &uv.into_iter().map(|v| v as f32).collect::<Vec<_>>(),
        ));
    }
    if original.iter().any(|&v| v) {
        out.push((_subset(g, &original), None));
    }
    Ok(out)
}

pub(super) fn plate_shader(s: &Shader) -> bool {
    s.name.as_deref() == Some("vehicle_licenseplate")
        && s.params.iter().any(|p| {
            matches!(p.name.as_deref(), Some("PlateBgSampler" | "PlateBgTex"))
        })
}

/// Append a material variant only for the selected triangles. All other
/// triangles continue using the original shader, including on mixed draws.
pub fn select(d: &mut Drawable, slots: &[usize]) -> Result<Vec<Vec<Face>>, String> {
    let mut result = vec![vec![]; d.lods.len()];
    let mut variants = HashMap::new();
    for (li, lod) in d.lods.iter_mut().enumerate() {
        if !slots.contains(&li) {
            continue;
        }
        for model in lod.iter_mut().flat_map(|l| &mut l.models) {
            let mut geos = vec![];
            for g in std::mem::take(&mut model.geometries) {
                let si = g.shader_index as usize;
                if !d.shaders.get(si).is_some_and(plate_shader) {
                    geos.push(g);
                    continue;
                }
                for (mut piece, face) in parts(&g)? {
                    if let Some(face) = face {
                        piece.shader_index = *variants.entry(si).or_insert_with(|| {
                            let mut variant = d.shaders[si].clone();
                            variant.extras.set("workshop_plate_source", si as i64);
                            d.shaders.push(variant);
                            (d.shaders.len() - 1) as i64
                        });
                        result[li].push(face);
                    }
                    geos.push(piece);
                }
            }
            model.geometries = geos;
        }
    }
    Ok(result)
}

pub const MOUNTS: [&str; 2] = ["plate_f", "plate_r"];
#[derive(Default, Clone, Debug)]
pub struct Mounts(pub [Option<String>; 2]);
impl Mounts {
    pub fn overlapping(rig: &Skeleton, faces: &[Face]) -> Result<Self, String> {
        let worlds = worlds_any(&rig.bones)?;
        let mut names = Self::default();
        for (side, lookup) in MOUNTS.iter().enumerate() {
            let Some(i) = rig
                .bones
                .iter()
                .position(|b| b.name.eq_ignore_ascii_case(lookup))
            else {
                continue;
            };
            let mount = trans(&worlds[i]);
            let sign = if side == 0 { 1. } else { -1. };
            if !faces.iter().any(|f| {
                let delta = sub(mount, f.center);
                sign * f.normal[1] > 0.5 && norm3(delta) < 0.24 && dot(delta, f.normal).abs() < 0.12
            }) {
                continue;
            }
            names.0[side] = (0..65536)
                .map(|n| format!("rvc_{lookup}_{n}"))
                .find(|name| {
                    let tag = bone_tag(name);
                    !rig.bones.iter().any(|b| bone_tag(&b.name) == tag)
                        && !names.0.iter().flatten().any(|b| bone_tag(b) == tag)
                });
            if names.0[side].is_none() {
                return Err("No free plate joint tag".into());
            }
        }
        Ok(names)
    }
    /// Only change the name. The V tag is still needed to resolve joint limits.
    /// Translation derives all VI tags, hashes and lookup tables from this name.
    pub fn apply(&self, rig: &mut Skeleton) {
        for (lookup, name) in MOUNTS.iter().zip(&self.0) {
            if let Some(name) = name {
                for b in &mut rig.bones {
                    if b.name.eq_ignore_ascii_case(lookup) {
                        b.name.clone_from(name);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::ShaderParam;
    use crate::skeleton::derive::{
        derive_skeleton,
        plate_tests::{bone, car, quad, rear_plate},
    };

    fn model(geos: Vec<Geometry>) -> Drawable {
        let mut d = car(
            geos,
            vec![
                bone("chassis", -1, [0.; 3]),
                bone("boot", 0, [0.; 3]),
                bone("plate_f", 0, [0., 2.3, 0.375]),
                bone("plate_r", 1, [0., -2.3, 0.375]),
            ],
        );
        d.shaders[0].params.push(ShaderParam {
            name: Some("PlateBgSampler".into()),
            ..Default::default()
        });
        d
    }
    fn front() -> Geometry {
        quad(
            0,
            0,
            [
                [0.15, 2.3, 0.3],
                [-0.15, 2.3, 0.3],
                [-0.15, 2.3, 0.45],
                [0.15, 2.3, 0.45],
            ],
        )
    }

    #[test]
    fn front_rear_and_dashboard_use_only_their_own_surfaces() {
        let dash = quad(
            0,
            0,
            [
                [-0.3, 0.5, 0.6],
                [0., 0.5, 0.6],
                [0., 0.65, 0.6],
                [-0.3, 0.65, 0.6],
            ],
        );
        for (geo, expected) in [
            (front(), [true, false]),
            (rear_plate(1), [false, true]),
            (dash, [false, false]),
        ] {
            let mut d = model(vec![geo]);
            let faces = select(&mut d, &[0]).unwrap();
            assert_eq!(faces[0].len(), 1);
            let rig = d.skeleton.as_mut().unwrap();
            let mounts = Mounts::overlapping(rig, &faces[0]).unwrap();
            let old = rig.bones.clone();
            mounts.apply(rig);
            for i in 0..2 {
                let b = &rig.bones[2 + i];
                assert_eq!(b.name != MOUNTS[i], expected[i]);
                assert_eq!(old[2 + i].tag, b.tag);
                assert_eq!(old[2 + i].parent, b.parent);
                assert_eq!(old[2 + i].translation.data, b.translation.data);
            }
        }
    }

    #[test]
    fn derived_lookup_changes_after_lamp_placement() {
        let mut d = model(vec![rear_plate(1)]);
        let own = d.skeleton.as_mut().unwrap();
        own.bones.truncate(2);
        own.bones.push(bone("platelight", 1, [0., -2.31, 0.46]));
        let (mut rig, _) =
            derive_skeleton(d.skeleton.as_ref().unwrap(), "native", Some(&d), None).unwrap();
        let faces = select(&mut d, &[0]).unwrap();
        let mounts = Mounts::overlapping(&rig, &faces[0]).unwrap();
        mounts.apply(&mut rig);
        assert!(!rig
            .bones
            .iter()
            .any(|b| bone_tag(&b.name) == bone_tag("plate_r")));
        for lamp in ["platelight", "platelight1"] {
            assert_eq!(rig.bones.iter().find(|b| b.name == lamp).unwrap().parent, 1);
        }
    }

    #[test]
    fn one_draw_two_ends_and_a_fold_keep_all_triangles() {
        let mut g = Geometry::default();
        let mut p = rear_plate(1).vertices.positions.as_f64_vec();
        p.extend(front().vertices.positions.as_f64_vec());
        p.extend([0.15, 2.28, 0.3, -0.15, 2.28, 0.3]);
        g.vertices.positions = NdArray::from_f32(
            vec![10, 3],
            &p.iter().map(|&v| v as f32).collect::<Vec<_>>(),
        );
        g.indices = NdArray::from_u32(
            vec![6, 3],
            &[0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7, 4, 8, 9, 4, 9, 5],
        );
        let mut d = model(vec![g]);
        let faces = select(&mut d, &[0]).unwrap();
        assert_eq!(faces[0].len(), 2);
        let geos = &d.lods[0].as_ref().unwrap().models[0].geometries;
        assert_eq!(geos.iter().map(|g| g.indices.size()).sum::<usize>(), 18);
        assert_eq!(geos[0].shader_index, geos[1].shader_index);
        assert_ne!(geos[0].shader_index, 0);
        assert_eq!(geos[2].shader_index, 0);
    }

    #[test]
    fn backing_remains_unprinted_and_keeps_its_collapsed_uv() {
        let mut g = Geometry::default();
        let mut p = rear_plate(1).vertices.positions.as_f64_vec();
        p.extend(p.clone());
        g.vertices.positions =
            NdArray::from_f32(vec![8, 3], &p.iter().map(|&v| v as f32).collect::<Vec<_>>());
        g.indices = NdArray::from_u32(vec![4, 3], &[0, 1, 2, 0, 2, 3, 4, 6, 5, 4, 7, 6]);
        g.vertices.uvs = vec![Some(NdArray::from_f32(
            vec![8, 2],
            &[
                0., 1., 1., 1., 1., 0., 0., 0., 0., 0., 0., 0., 0., 0., 0., 0.,
            ],
        ))];
        let mut d = model(vec![g]);
        assert_eq!(select(&mut d, &[0]).unwrap()[0].len(), 1);
        let geos = &d.lods[0].as_ref().unwrap().models[0].geometries;
        assert_eq!(geos.len(), 2);
        assert_eq!(geos[1].shader_index, 0);
        assert_eq!(
            geos[1].vertices.uvs[0].as_ref().unwrap().as_f64_vec(),
            vec![0.; 8]
        );
    }

    #[test]
    fn correct_mirrored_uv_without_changing_winding_or_weights() {
        let mut g = rear_plate(1);
        g.vertices.uvs = vec![Some(NdArray::from_f32(
            vec![4, 2],
            &[1., 1., 0., 1., 0., 0., 1., 0.],
        ))];
        let mut d = model(vec![g.clone()]);
        select(&mut d, &[0]).unwrap();
        let face = &d.lods[0].as_ref().unwrap().models[0].geometries[0];
        assert_eq!(
            face.vertices.uvs[0].as_ref().unwrap().as_f64_vec(),
            vec![0., 1., 1., 1., 1., 0., 0., 0.]
        );
        assert_eq!(g.indices.as_f64_vec(), face.indices.as_f64_vec());
        assert_eq!(
            g.vertices.blend_weights.unwrap().data,
            face.vertices.blend_weights.as_ref().unwrap().data
        );
    }

    #[test]
    fn no_surface_from_mount_bumper_or_unused_shader() {
        let mut g = rear_plate(1);
        g.shader_index = 1;
        let mut d = model(vec![g]);
        assert!(select(&mut d, &[0]).unwrap()[0].is_empty());
        assert_eq!(d.shaders.len(), 2);
        let mut d = model(vec![front()]);
        assert!(select(&mut d, &[]).unwrap()[0].is_empty());
        assert_eq!(d.shaders.len(), 2);
    }
}
