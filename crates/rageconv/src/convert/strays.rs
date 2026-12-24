//! Remove a single remote triangle embedded in a vehicle mesh. Work in source
//! coordinates, before the gallery and converter derive their own bounds.
use crate::gta6::lamp_lenses::{_subset, rows3_f32, tris};
use crate::ir::{Drawable, Lod};
use crate::value::NdArray;

// Even a small car must have ten metres of empty space before the suspect
// face. Large vehicles require a gap of several whole vehicle lengths.
const MIN_GAP: f32 = 10.;
const GAP_SPANS: f32 = 3.;

#[derive(Clone, Copy)]
struct Bounds {
    lo: [f32; 3],
    hi: [f32; 3],
}

impl Bounds {
    fn empty() -> Self {
        Self {
            lo: [f32::INFINITY; 3],
            hi: [f32::NEG_INFINITY; 3],
        }
    }

    fn add(&mut self, p: [f32; 3]) {
        for (k, x) in p.into_iter().enumerate() {
            self.lo[k] = self.lo[k].min(x);
            self.hi[k] = self.hi[k].max(x);
        }
    }

    fn span(&self) -> f32 {
        (0..3).map(|k| self.hi[k] - self.lo[k]).fold(0., f32::max)
    }
}

fn candidate(lod: &Lod) -> Option<(usize, usize, usize)> {
    // The vehicle origin is only a cheap way to pick a candidate. Prove
    // isolation against every other indexed face across all materials below.
    let mut far = MIN_GAP;
    let mut suspect = None;
    for (mi, model) in lod.models.iter().enumerate() {
        for (gi, g) in model.geometries.iter().enumerate() {
            let positions = rows3_f32(&g.vertices.positions);
            if positions.iter().flatten().any(|x| !x.is_finite()) {
                return None;
            }
            if positions.iter().flatten().all(|x| x.abs() <= far) {
                continue;
            }
            for (fi, face) in tris(&g.indices).iter().enumerate() {
                for &i in face {
                    for x in positions.get(i)? {
                        if x.abs() > far {
                            far = x.abs();
                            suspect = Some((mi, gi, fi));
                        }
                    }
                }
            }
        }
    }

    let (mi, gi, fi) = suspect?;
    // Keep independent one-face draws and geometry IDs (including glass).
    if lod.models[mi].geometries[gi].indices.size() <= 3 {
        return None;
    }
    let mut body = Bounds::empty();
    let mut stray = Bounds::empty();
    let mut count = 0;
    for (m, model) in lod.models.iter().enumerate() {
        for (g, mesh) in model.geometries.iter().enumerate() {
            let positions = rows3_f32(&mesh.vertices.positions);
            for (f, face) in tris(&mesh.indices).iter().enumerate() {
                let bounds = if (m, g, f) == (mi, gi, fi) {
                    &mut stray
                } else {
                    &mut body
                };
                for &i in face {
                    bounds.add(*positions.get(i)?);
                }
                count += 1;
            }
        }
    }
    // A shared vertex, another nearby triangle (even with split vertices),
    // or a long connected spike closes the gap. Leave sparse proxy LODs alone.
    let span = body.span();
    let gap = MIN_GAP.max(GAP_SPANS * span);
    let isolated = (0..3).any(|k| stray.lo[k] - body.hi[k] > gap || body.lo[k] - stray.hi[k] > gap);
    (count >= 100 && stray.span() < span && isolated).then_some((mi, gi, fi))
}

/// Returns the affected detail levels. Never changes the input file on disk.
pub fn remove_stray_triangles(drawable: &mut Drawable) -> Vec<usize> {
    let mut changed = vec![];
    for (li, level) in drawable.lods.iter_mut().enumerate() {
        let Some(lod) = level else { continue };
        let Some((mi, gi, fi)) = candidate(lod) else { continue };
        let model = &mut lod.models[mi];
        let g = &mut model.geometries[gi];
        let mut keep = vec![true; g.indices.size() / 3];
        keep[fi] = false;
        *g = _subset(g, &keep);
        for key in ["aabb_min", "aabb_max", "aabb_w"] {
            g.extras.remove(key);
            model.extras.remove(key);
        }
        changed.push(li);
    }
    if !changed.is_empty() {
        // Synthesis otherwise preserves the source box and sphere, including
        // the deleted outlier. The lens pass also needs the corrected box.
        let mut bounds = Bounds::empty();
        for g in drawable
            .lods
            .iter()
            .flatten()
            .flat_map(|l| &l.models)
            .flat_map(|m| &m.geometries)
        {
            for p in rows3_f32(&g.vertices.positions) {
                bounds.add(p);
            }
        }
        drawable.bbox_min = Some(NdArray::from_f32(vec![3], &bounds.lo));
        drawable.bbox_max = Some(NdArray::from_f32(vec![3], &bounds.hi));
        drawable.bounding_sphere = None;
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{Geometry, Model, VertexData};

    fn fixture(x: f32) -> Drawable {
        let positions = [x, 0., 0., x, 0.2, 0., x, 0., 0.2, -1., -2., 0., 1., 2., 0., 1., -2., 1.];
        let mut faces = vec![0, 1, 2];
        faces.extend([3, 4, 5].repeat(100));
        let mesh = Geometry {
            vertices: VertexData {
                positions: NdArray::from_f32(vec![6, 3], &positions),
                uvs: vec![Some(NdArray::from_f32(
                    vec![6, 2],
                    &[0., 0., 0., 0., 0., 0., 0., 1., 1., 1., 1., 0.],
                ))],
                blend_indices: Some(NdArray::from_u8(vec![6, 1], &[0, 0, 0, 1, 2, 1])),
                ..Default::default()
            },
            indices: NdArray::from_u32(vec![101, 3], &faces),
            ..Default::default()
        };
        let model = Model {
            geometries: vec![mesh],
            ..Default::default()
        };
        let level = Lod {
            models: vec![model],
            ..Default::default()
        };
        Drawable {
            lods: vec![Some(level.clone()), None, Some(level)],
            bbox_max: Some(NdArray::from_f32(vec![3], &[x, 2., 1.])),
            bounding_sphere: Some(NdArray::from_f32(vec![4], &[35., 0., 0., 36.])),
            ..Default::default()
        }
    }

    #[test]
    fn removes_only_the_remote_face_and_reindexes_all_streams_and_bounds() {
        for x in [-70., 70.] {
            let mut d = fixture(x);
            assert_eq!(remove_stray_triangles(&mut d), [0, 2]);
            assert!(remove_stray_triangles(&mut d).is_empty());
            assert_eq!(d.bbox_min.unwrap().to_f32(), [-1., -2., 0.]);
            assert_eq!(d.bbox_max.unwrap().to_f32(), [1., 2., 1.]);
            assert!(d.bounding_sphere.is_none());
            for lod in d.lods.iter().flatten() {
                let g = &lod.models[0].geometries[0];
                assert_eq!(tris(&g.indices), vec![[0, 1, 2]; 100]);
                assert_eq!(g.vertices.count(), 3);
                assert_eq!(g.vertices.uvs[0].as_ref().unwrap().to_f32(), [0., 1., 1., 1., 1., 0.]);
                assert_eq!(g.vertices.blend_indices.as_ref().unwrap().as_f64_vec(), [1., 2., 1.]);
            }
        }
    }

    #[test]
    fn retains_nearby_parts_connected_spikes_sparse_lods_and_other_draws() {
        assert!(remove_stray_triangles(&mut fixture(12.)).is_empty());
        for face in [[0, 1, 3], [0, 1, 2], [3, 4, 5]] {
            let mut d = fixture(70.);
            d.lods.truncate(1);
            let model = &mut d.lods[0].as_mut().unwrap().models[0];
            let mut other = model.geometries[0].clone();
            other.indices = NdArray::from_u32(vec![1, 3], &face);
            if face == [3, 4, 5] {
                model.geometries[0].indices = NdArray::from_u32(vec![2, 3], &[0, 1, 2, 3, 4, 5]);
            }
            model.geometries.push(other);
            assert!(remove_stray_triangles(&mut d).is_empty());
            assert!(d.bounding_sphere.is_some());
        }
    }
}
