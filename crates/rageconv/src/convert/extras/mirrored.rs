//! Bake a reflection that was lost when an exporter converted a mirrored
//! part's local transform to a quaternion (which can only encode rotations).
use super::{max_rows_f32, min_rows_f32, owners};
use crate::ir::{Bone, Fragment, Geometry};
use crate::value::NdArray;
use std::collections::BTreeMap;

fn pivot(b: &Bone) -> Option<f32> {
    let inv = b.inverse_bind.as_ref()?;
    let raw = b.extras.get("transform_raw")?.as_seq()?;
    if inv.shape != [4, 4] || raw.len() != 16 {
        return None;
    }
    // Require the same pure lateral reflection in both source matrices.
    for i in 0..3 {
        for j in 0..3 {
            let expected = if i != j {
                0.
            } else if i == 0 {
                -1.
            } else {
                1.
            };
            if !((raw[4 * i + j].as_f64()? - expected).abs() < 1e-4
                && (inv.get_f64(4 * i + j) - expected).abs() < 1e-4)
            {
                return None;
            }
        }
    }
    let x = inv.get_f64(3);
    (x.abs() > 0.05 && (raw[12].as_f64()? - x).abs() < 1e-4).then_some(x as f32)
}

struct Part {
    x: f32,
    min: f32,
    max: f32,
    reversed: usize,
    faces: usize,
}

impl Part {
    fn displaced(&self) -> bool {
        // Mirroring an originally centred panel around x places it at 2*x.
        let centre = (self.min + self.max) * 0.5;
        (centre - 2. * self.x).abs() < 0.04
            && self.faces >= 12
            && self.reversed * 10 >= self.faces * 9
    }
}

fn inspect(g: &Geometry, ids: &[i64], parts: &mut BTreeMap<i64, Part>) {
    let v = &g.vertices;
    for (i, id) in ids.iter().enumerate() {
        if let Some(part) = parts.get_mut(id) {
            let x = v.positions.get_f64(3 * i) as f32;
            part.min = part.min.min(x);
            part.max = part.max.max(x);
        }
    }
    for t in 0..g.indices.size() / 3 {
        let [a, b, c] = [0, 1, 2].map(|k| g.indices.get_int(t * 3 + k) as usize);
        let (Some(&id), Some(&ib), Some(&ic)) = (ids.get(a), ids.get(b), ids.get(c)) else {
            continue;
        };
        if id != ib || ib != ic {
            // Never separate triangles spanning two attachments.
            for k in [id, ib, ic] {
                parts.remove(&k);
            }
            continue;
        }
        let Some(part) = parts.get_mut(&id) else {
            continue;
        };
        let Some(normals) = &v.normals else { continue };
        let [u, w] = [b, c].map(|p| {
            [0, 1, 2].map(|j| v.positions.get_f64(3 * p + j) - v.positions.get_f64(3 * a + j))
        });
        let dot: f64 = (0..3)
            .map(|j| {
                let (k, l) = ((j + 1) % 3, (j + 2) % 3);
                (u[k] * w[l] - u[l] * w[k]) * normals.get_f64(3 * a + j)
            })
            .sum();
        if dot.abs() > 1e-12 {
            part.faces += 1;
            part.reversed += usize::from(dot < 0.);
        }
    }
}

fn reflect(stream: &mut NdArray, ids: &[i64], parts: &BTreeMap<i64, Part>, position: bool) {
    let mut data = stream.to_f32();
    for (row, id) in data.chunks_exact_mut(stream.shape[1]).zip(ids) {
        if let Some(part) = parts.get(id) {
            row[0] = if position {
                2. * part.x - row[0]
            } else {
                -row[0]
            };
            if !position && row.len() == 4 {
                row[3] = -row[3];
            }
        }
    }
    *stream = NdArray::from_f32(stream.shape.clone(), &data);
}

pub fn repair_mirrored_attachments(fragment: &mut Fragment) -> Vec<String> {
    let d = &mut fragment.drawable;
    let Some(rig) = &mut d.skeleton else {
        return vec![];
    };
    let mut parts = BTreeMap::new();
    for (i, b) in rig.bones.iter().enumerate() {
        if b.parent != 0 {
            continue;
        }
        let Some(x) = pivot(b) else { continue };
        if rig.bones.iter().any(|child| child.parent == i as i64) {
            continue;
        }
        parts.insert(
            i as i64,
            Part {
                x,
                min: f32::INFINITY,
                max: f32::NEG_INFINITY,
                reversed: 0,
                faces: 0,
            },
        );
    }
    if parts.is_empty() {
        return vec![];
    }
    let mut batches = vec![];
    for g in d
        .lods
        .iter_mut()
        .flatten()
        .flat_map(|l| &mut l.models)
        .flat_map(|m| &mut m.geometries)
    {
        if g.bone_palette
            .as_ref()
            .is_some_and(|p| !p.is_empty() && !p.iter().any(|i| parts.contains_key(i)))
        {
            continue;
        }
        let Some(ids) = owners(g) else { continue };
        if !ids.iter().any(|id| parts.contains_key(id)) {
            continue;
        }
        inspect(g, &ids, &mut parts);
        batches.push((g, ids));
    }
    parts.retain(|_, p| p.displaced());
    for (g, ids) in batches {
        if !ids.iter().any(|id| parts.contains_key(id)) {
            continue;
        }
        let v = &mut g.vertices;
        reflect(&mut v.positions, &ids, &parts, true);
        // The source winding was already reversed relative to its normals.
        // Transforming both restores agreement without flipping the indices.
        for stream in v
            .normals
            .iter_mut()
            .chain(v.tangents.iter_mut())
            .chain(v.extra_tangents.0.iter_mut().map(|(_, a)| a))
        {
            reflect(stream, &ids, &parts, false);
        }
        g.aabb_min = Some(min_rows_f32(&v.positions));
        g.aabb_max = Some(max_rows_f32(&v.positions));
    }
    parts
        .keys()
        .map(|&i| {
            let b = &mut rig.bones[i as usize];
            b.rotation = NdArray::from_f32(vec![4], &[0., 0., 0., 1.]);
            b.inverse_bind = None; // Recompute from the corrected pose during translation.
            b.name.clone()
        })
        .collect()
}

// Some exports contain two complete rear lamp assemblies in the same
// position under identically named leaves. Resolve them before duplicate
// bone folding, so the normal rear-emitter conversion sees both sides.
pub fn restore_paired_lights(fragment: &mut Fragment) -> Option<()> {
    use crate::hashes::{bone_tag, joaat};
    let d = &mut fragment.drawable;
    let bones = &mut d.skeleton.as_mut()?.bones;
    let lights: Vec<_> = bones
        .iter()
        .enumerate()
        .filter(|(_, b)| b.name.eq_ignore_ascii_case("lights"))
        .map(|(i, _)| i)
        .collect();
    let &[a, b] = lights.as_slice() else {
        return None;
    };
    let names = ["taillight_l", "taillight_r"];
    if bones.iter().any(|bone| {
        lights.contains(&(bone.parent as usize))
            || names.iter().any(|name| {
                bone.name.eq_ignore_ascii_case(name) || bone.tag == bone_tag(name) as i64
            })
    }) || fragment
        .children
        .iter()
        .any(|c| c.bone_tag == bones[a].tag || c.bone_tag == bones[b].tag)
        || bones[a].parent != 0
        || bones[b].parent != 0
        || bones[a].translation != bones[b].translation
        || bones[a].rotation != bones[b].rotation
        || bones[a].scale != bones[b].scale
    {
        return None;
    }
    let x = bones[a].translation.get_f64(0) as f32;
    if x.abs() < 0.05 || bones[a].translation.get_f64(1) >= 0. {
        return None;
    }
    let mut batches = Vec::new();
    for lod in d.lods.iter_mut().flatten() {
        let mut pair = [Vec::new(), Vec::new()];
        for g in lod.models.iter_mut().flat_map(|m| &mut m.geometries) {
            let Some(pal) = g.bone_palette.as_ref() else {
                continue;
            };
            if !pal.contains(&(a as i64)) && !pal.contains(&(b as i64)) {
                continue;
            }
            let ids = owners(g)?;
            for (i, &id) in ids.iter().enumerate() {
                if id != a as i64 && id != b as i64 {
                    continue;
                }
                if d.shaders.get(g.shader_index as usize)?.name.as_deref()
                    != Some("vehicle_lightsemissive")
                {
                    return None;
                }
                let p = [0, 1, 2].map(|j| g.vertices.positions.get_f64(3 * i + j) as f32);
                if p[0] * x <= 0. || p[1] >= 0. {
                    return None;
                }
                pair[usize::from(id == b as i64)].push((g.shader_index, p));
            }
            if !ids.contains(&(a as i64)) {
                continue;
            }
            let mut indices: Vec<u32> = (0..g.indices.size())
                .map(|j| g.indices.get_int(j) as u32)
                .collect();
            for face in indices.chunks_exact_mut(3) {
                let count = face
                    .iter()
                    .filter(|&&i| ids.get(i as usize) == Some(&(a as i64)))
                    .count();
                match count {
                    0 => (),
                    3 => face.swap(1, 2),
                    _ => return None,
                }
            }
            batches.push((g, ids, indices));
        }
        if pair[0] != pair[1] {
            return None;
        }
    }
    if batches.is_empty() {
        return None;
    }
    let parts = BTreeMap::from([(
        a as i64,
        Part {
            x: 0.,
            min: 0.,
            max: 0.,
            faces: 0,
            reversed: 0,
        },
    )]);
    for (g, ids, indices) in batches {
        g.indices = NdArray::from_u32(g.indices.shape.clone(), &indices);
        let v = &mut g.vertices;
        reflect(&mut v.positions, &ids, &parts, true);
        for stream in v
            .normals
            .iter_mut()
            .chain(v.tangents.iter_mut())
            .chain(v.extra_tangents.0.iter_mut().map(|(_, a)| a))
        {
            reflect(stream, &ids, &parts, false);
        }
        g.aabb_min = Some(min_rows_f32(&v.positions));
        g.aabb_max = Some(max_rows_f32(&v.positions));
    }
    let mut pos = bones[a].translation.to_f32();
    pos[0] = -x;
    bones[a].translation = NdArray::from_f32(vec![3], &pos);
    bones[a].inverse_bind = None;
    let sides = if x > 0. { [a, b] } else { [b, a] };
    for (index, name) in sides.into_iter().zip(names) {
        bones[index].name = name.into();
        bones[index].name_hash = joaat(name) as i64;
        bones[index].tag = bone_tag(name) as i64;
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn require_both_lateral_displacement_and_reversed_faces() {
        let mut panel = Part {
            x: -1.,
            min: -2.9,
            max: -1.1,
            reversed: 96,
            faces: 100,
        };
        assert!(panel.displaced());
        panel.reversed = 2;
        assert!(!panel.displaced());
        panel.reversed = 100;
        panel.min = -0.9;
        panel.max = 0.9;
        assert!(!panel.displaced());
    }

    #[test]
    fn reflected_vertices_preserve_neighbours_and_tangent_handedness() {
        let parts = BTreeMap::from([(
            4,
            Part {
                x: -1.,
                min: -3.,
                max: -1.,
                reversed: 100,
                faces: 100,
            },
        )]);
        let mut p = NdArray::from_f32(vec![2, 3], &[-3., 1., 2., 0., 3., 4.]);
        let mut t = NdArray::from_f32(vec![2, 4], &[1., 0., 0., -1., 1., 0., 0., 1.]);
        reflect(&mut p, &[4, 5], &parts, true);
        reflect(&mut t, &[4, 5], &parts, false);
        assert_eq!(p.to_f32(), [1., 1., 2., 0., 3., 4.]);
        assert_eq!(t.to_f32(), [-1., 0., 0., 1., 1., 0., 0., 1.]);
    }
}
