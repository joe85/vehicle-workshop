//! Cut large glass triangles in front of rear lamps, so that every lamp can get exactly the glass in front of it.
use super::lamp_lenses::{dominant, permute_vertexdata, rows3_f32, tris};
use crate::ir::{Geometry, VertexData};
use crate::value::{DType, NdArray};
use std::collections::{HashMap, HashSet};

type Point = [f32; 3];
type Edge = ([u32; 3], [u32; 3]);

const FULL_WEIGHT: i128 = 255;
/// Each pass halves the edges. This is enough for a pane of three metres.
const MAX_PASSES: usize = 8;
/// A geometry has 16-bit vertex indices.
const MAX_VERTICES: usize = u16::MAX as usize;

/// Edges are compared by position. The two sides of a texture seam have different vertices and must be cut alike.
fn edge(a: Point, b: Point) -> Edge {
    let (a, b) = (a.map(f32::to_bits), b.map(f32::to_bits));
    (a.min(b), a.max(b))
}

fn length(a: Point, b: Point) -> f32 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt()
}

/// Adds a vertex halfway along each edge. Both ends of an edge follow the same bone with full weight.
fn add_midpoints(v: &VertexData, ends: &[[usize; 2]]) -> VertexData {
    let n = v.count();
    let order: Vec<usize> = (0..n).chain(ends.iter().map(|e| e[0])).collect();
    let mut out = permute_vertexdata(v, &order);
    let average = |a: &mut NdArray, unit: bool| {
        let width: usize = a.shape.iter().skip(1).product();
        for (i, e) in ends.iter().enumerate() {
            let at = |row: usize, k: usize| row * width + k;
            if a.dtype == DType::F32 {
                let mut mid: Vec<f32> =
                    (0..width).map(|k| ((a.get_f64(at(e[0], k)) + a.get_f64(at(e[1], k))) / 2.) as f32).collect();
                let size = mid.iter().take(3).map(|x| x * x).sum::<f32>().sqrt();
                if unit && size > 0. {
                    mid.iter_mut().take(3).for_each(|x| *x /= size);
                }
                for (k, x) in mid.into_iter().enumerate() {
                    let o = at(n + i, k) * 4;
                    a.data[o..o + 4].copy_from_slice(&x.to_le_bytes());
                }
            } else if a.dtype == DType::U8 && !unit {
                for k in 0..width {
                    a.data[at(n + i, k)] = ((a.get_int(at(e[0], k)) + a.get_int(at(e[1], k))) / 2) as u8;
                }
            }
        }
    };
    average(&mut out.positions, false);
    out.normals.iter_mut().chain(&mut out.tangents).for_each(|a| average(a, true));
    out.uvs.iter_mut().chain(&mut out.colors).flatten().for_each(|a| average(a, false));
    out
}

/// The parts of a triangle whose edges 0-1, 1-2 and 2-0 have the given midpoints.
fn split(f: [usize; 3], mid: [Option<usize>; 3]) -> Vec<[usize; 3]> {
    let turned = |k: usize| ([0, 1, 2].map(|i| f[(i + k) % 3]), [0, 1, 2].map(|i| mid[(i + k) % 3]));
    for ([a, b, c], mid) in [0, 1, 2].map(turned) {
        match mid {
            [Some(x), Some(y), Some(z)] => return vec![[a, x, z], [x, b, y], [z, y, c], [x, y, z]],
            [Some(x), Some(y), None] => return vec![[x, b, y], [a, x, y], [a, y, c]],
            [Some(x), None, None] => return vec![[a, x, c], [x, b, c]],
            _ => {}
        }
    }
    vec![f]
}

/// Cuts the triangles marked in `covers` that `wanted` accepts until no edge is longer than `limit`. It gets the palette
/// position of the triangle's bone and its corners. Neighbours are cut along the same edges, so no gaps appear. Returns
/// the marks of the new triangles too.
pub(super) fn cut(
    g: Geometry,
    limit: f32,
    mut covers: Vec<bool>,
    wanted: impl Fn(usize, &[Point; 3]) -> bool,
) -> (Geometry, Vec<bool>) {
    let v = &g.vertices;
    let floats = |a: &NdArray| a.dtype == DType::F32;
    if !covers.contains(&true) || !floats(&v.positions) || !v.uvs.iter().flatten().all(floats) {
        return (g, covers);
    }
    let mut g = g;
    for _ in 0..MAX_PASSES {
        let (slots, weights) = dominant(&g.vertices);
        let pos = rows3_f32(&g.vertices.positions);
        let faces = tris(&g.indices);
        let sides = |f: &[usize; 3]| [[f[0], f[1]], [f[1], f[2]], [f[2], f[0]]];
        let mut marked: HashSet<Edge> = HashSet::new();
        for (f, _) in faces.iter().zip(&covers).filter(|(_, &cover)| cover) {
            let rigid = f.iter().all(|&i| slots[i] == slots[f[0]] && weights[i] == FULL_WEIGHT);
            if rigid && wanted(slots[f[0]], &f.map(|i| pos[i])) {
                marked.extend(
                    sides(f).iter().filter(|[a, b]| length(pos[*a], pos[*b]) > limit).map(|[a, b]| edge(pos[*a], pos[*b])),
                );
            }
        }
        // Another bone may share the edge at a seam. It follows the same positions with its own vertices.
        let mut ends: Vec<[usize; 2]> = vec![];
        let mut middle: HashMap<[usize; 2], usize> = HashMap::new();
        let mut next = Vec::with_capacity(faces.len());
        let mut marks = Vec::with_capacity(faces.len());
        for (f, &cover) in faces.iter().zip(&covers) {
            let rigid = f.iter().all(|&i| slots[i] == slots[f[0]] && weights[i] == FULL_WEIGHT);
            let mid = sides(f).map(|[a, b]| {
                (rigid && marked.contains(&edge(pos[a], pos[b]))).then(|| {
                    *middle.entry([a.min(b), a.max(b)]).or_insert_with(|| {
                        ends.push([a, b]);
                        pos.len() + ends.len() - 1
                    })
                })
            });
            next.extend(split(*f, mid));
            marks.resize(next.len(), cover);
        }
        if ends.is_empty() || pos.len() + ends.len() > MAX_VERTICES {
            break;
        }
        g.vertices = add_midpoints(&g.vertices, &ends);
        let indices: Vec<u32> = next.iter().flatten().map(|&i| i as u32).collect();
        g.indices = NdArray::from_u32(vec![next.len(), 3], &indices);
        covers = marks;
    }
    (g, covers)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane() -> Geometry {
        // Two triangles with a texture seam between them: the shared edge has separate vertices.
        let corners = [[0., 0., 0.], [1., 0., 0.], [1., 0., 1.], [0., 0., 0.], [1., 0., 1.], [0., 0., 1.]];
        let flat: Vec<f32> = corners.iter().flatten().copied().collect();
        let uv: Vec<f32> = corners.iter().flat_map(|p| [p[0], p[2]]).collect();
        Geometry {
            indices: NdArray::from_u32(vec![2, 3], &[0, 1, 2, 3, 4, 5]),
            vertices: VertexData {
                positions: NdArray::from_f32(vec![6, 3], &flat),
                normals: Some(NdArray::from_f32(vec![6, 3], &[0., -1., 0.].repeat(6))),
                uvs: vec![Some(NdArray::from_f32(vec![6, 2], &uv))],
                blend_indices: Some(NdArray::from_u8(vec![6, 1], &[0; 6])),
                blend_weights: Some(NdArray::from_u8(vec![6, 1], &[255; 6])),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn cut_glass_keeps_its_shape_and_has_no_gaps() {
        // Only the first triangle is a cover. The second one has to follow along the shared edge.
        let (g, covers) = cut(pane(), 0.3, vec![true, false], |_, _| true);
        let pos = rows3_f32(&g.vertices.positions);
        let uv = g.vertices.uvs[0].as_ref().unwrap().to_f32();
        assert!(pos.iter().zip(uv.chunks(2)).all(|(p, t)| [p[0], p[2]] == [t[0], t[1]] && p[1] == 0.));
        assert_eq!(g.vertices.normals.as_ref().unwrap().to_f32(), [0., -1., 0.].repeat(pos.len()));
        let (mut area, mut uses) = (0., HashMap::new());
        let faces = tris(&g.indices);
        assert_eq!(faces.len(), covers.len());
        for (f, cover) in faces.into_iter().zip(covers) {
            let [a, b, c] = f.map(|i| pos[i]);
            let twice = (b[0] - a[0]) * (c[2] - a[2]) - (b[2] - a[2]) * (c[0] - a[0]);
            assert!(twice > 0., "turned over");
            assert_eq!(cover, a[0] + b[0] + c[0] > a[2] + b[2] + c[2], "mark on the wrong piece");
            area += twice / 2.;
            for (p, q) in [(a, b), (b, c), (c, a)] {
                *uses.entry(edge(p, q)).or_insert(0) += 1;
            }
        }
        assert!((area - 1.).abs() < 1e-5);
        let rim = |e: &Edge| {
            [0, 2].iter().any(|&k| e.0[k] == e.1[k] && [0f32, 1.].contains(&f32::from_bits(e.0[k])))
        };
        assert!(uses.iter().all(|(e, &n)| n == if rim(e) { 1 } else { 2 }), "gap between pieces");
        assert!(uses.keys().all(|e| rim(e) || length(e.0.map(f32::from_bits), e.1.map(f32::from_bits)) < 1.));
    }

    #[test]
    fn unwanted_glass_stays_as_it_is() {
        for (cover, wanted) in [(true, false), (false, true)] {
            let (g, covers) = cut(pane(), 0.3, vec![cover; 2], |_, _| wanted);
            assert_eq!((g.indices.size(), g.vertices.count(), covers), (6, 6, vec![cover; 2]));
        }
    }
}
