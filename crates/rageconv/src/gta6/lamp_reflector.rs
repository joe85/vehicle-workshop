//! Lay the game's lamp texture over converted lamp surfaces the way stock cars do.
//!
//! All stock rear reflectors share one texture with several patterns and plain areas. The coordinates of a GTA V lamp
//! belong to the lamp's own texture and end up anywhere in it, also in areas that no stock lamp uses.
use super::lamp_lenses::{dominant, permute_vertexdata, rows3_f32, tris};
use crate::ir::Geometry;
use crate::value::NdArray;
use std::collections::HashMap;

type Vec3 = [f32; 3];

/// A part of a texture that a lamp may use, and the size at which stock lamps show it.
struct Patch {
    centre: [f32; 2],
    size: [f32; 2],
    /// Texture widths per metre of lamp.
    scale: f32,
}

/// Ribbed area for surfaces that face the viewer. The Obey Animus uses it on 81% of its brake lamps and on all of its
/// reversing lamps.
const PATTERN: Patch = Patch { centre: [0.23, 0.1875], size: [0.38, 0.115], scale: 1.4 };
/// Plain area for the walls between them: 84% of the walls on the Animus and half of those on 71 sampled cars.
const PLAIN: Patch = Patch { centre: [0.36, 0.43], size: [0.1, 0.02], scale: 0.1 };
/// The second coordinates only cover a small spot on every stock lamp. This is the most common one.
const SECOND: Patch = Patch { centre: [0.19, 0.62], size: [0.1, 0.1], scale: 0.2 };
/// Surfaces within about 70 degrees of the direction of the lamp face the viewer. On the Animus 98% of them have a
/// pattern, and almost none of the steeper ones.
const FACING: f32 = 0.35;
/// Below this share of its surface, a lamp has no direction of its own, for example when it has two sides.
const DIRECTED: f32 = 0.2;
const REARWARD: Vec3 = [0., -1., 0.];

fn dot(a: Vec3, b: Vec3) -> f32 {
    (0..3).map(|k| a[k] * b[k]).sum()
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn unit(a: Vec3) -> Option<Vec3> {
    let length = dot(a, a).sqrt();
    (length > 1e-9).then(|| a.map(|x| x / length))
}

/// Normal of a triangle, as long as twice its area.
fn normal(f: &[Vec3; 3]) -> Vec3 {
    let side = |i: usize| [0, 1, 2].map(|k| f[i][k] - f[0][k]);
    cross(side(1), side(2))
}

/// The plane through a lamp that the viewer looks at, with its middle and extent.
struct Front {
    normal: Vec3,
    axes: [Vec3; 2],
    middle: [f32; 2],
    extent: [f32; 2],
}

impl Front {
    fn new(faces: &[[Vec3; 3]]) -> Self {
        let normals: Vec<Vec3> = faces.iter().map(normal).collect();
        let sum = normals.iter().fold([0.; 3], |s, n| [0, 1, 2].map(|k| s[k] + n[k]));
        let total: f32 = normals.iter().map(|&n| dot(n, n).sqrt()).sum();
        // Most lamps look along the road. A single wall above or below them must not turn that up or down.
        let level = [sum[0], sum[1], 0.];
        let main = if dot(level, level) > sum[2] * sum[2] { level } else { sum };
        let normal = unit(main).filter(|_| dot(main, main).sqrt() > DIRECTED * total).unwrap_or(REARWARD);
        // Across the car and up. A lamp that lies flat has no "up", so its length takes that role.
        let mut across = unit(cross([0., 0., 1.], normal)).unwrap_or([1., 0., 0.]);
        let mut down = cross(normal, across);
        if down[2] > 0. {
            down = down.map(|x| -x);
        }
        // The two sides of a car mirror each other.
        let points = || faces.iter().flatten();
        if (points().map(|p| p[0]).sum::<f32>() < 0.) != (across[0] < 0.) {
            across = across.map(|x| -x);
        }
        let axes = [across, down];
        let range = axes.map(|a| {
            points().map(|&p| dot(p, a)).fold([f32::INFINITY, f32::NEG_INFINITY], |[lo, hi], x| [lo.min(x), hi.max(x)])
        });
        Self { normal, axes, middle: range.map(|[lo, hi]| (lo + hi) / 2.), extent: range.map(|[lo, hi]| hi - lo) }
    }

    fn faces_viewer(&self, face: &[Vec3; 3]) -> bool {
        unit(normal(face)).is_some_and(|n| dot(n, self.normal).abs() > FACING)
    }

    /// Texture coordinates within the patch, at its stock scale unless the lamp is too large for that.
    fn place(&self, p: Vec3, patch: &Patch) -> [f32; 2] {
        let scale = [0, 1].map(|k| patch.size[k] / self.extent[k].max(1e-6)).into_iter().fold(patch.scale, f32::min);
        [0, 1].map(|k| patch.centre[k] + scale * (dot(p, self.axes[k]) - self.middle[k]))
    }
}

/// The common emergency bar has a different region of the reflector atlas
/// for the actual LED faces. Fit it to each separate lens, including the
/// angled end pieces, without changing the surrounding case or glass.
pub(super) fn siren_pattern(g: &mut Geometry, roof: bool) {
    let pos = rows3_f32(&g.vertices.positions);
    let n = pos.len();
    let faces = tris(&g.indices);
    let shape: Vec<_> = faces.iter().map(|f| f.map(|i| pos[i])).collect();
    let mut uv = [[0.9375, 0.7185], [0.207, 0.84], [0.0039, 0.9965], [0.5, 1.]].map(|p| vec![p; n]);
    for island in super::recovery::island_indices(&shape) {
        let piece: Vec<_> = island.iter().map(|&i| shape[i]).collect();
        let front = Front::new(&piece);
        // The bright band of a square LED cup runs across the module.
        // On thin bars keep the stripe tall enough to survive mipmapping.
        let [width, height] = front.extent;
        let square = roof && height >= 0.013 && width < 2.4 * height;
        let span = if roof && height < 0.013 {
            [0.018, 0.026]
        } else if square {
            [0.022, 0.032]
        } else {
            [0.033, 0.042]
        };
        for i in island.into_iter().flat_map(|i| faces[i]) {
            let [s, t] = [0, 1].map(|k| (dot(pos[i], front.axes[k]) - front.middle[k]) / front.extent[k].max(1e-6));
            // One LED per panel. Sample the light and the dark surround,
            // leaving the yellow backing to the car's own housing.
            let (u, v) = if square { (t, -s) } else { (s, t) };
            uv[0][i] = [0.90625 + u * span[0], 0.7185 + v * span[1]];
            uv[1][i] = [0.207 + s * 0.046, 0.840 + t * 0.008];
            uv[3][i] = [0.5 + s * 0.958, 1.];
        }
    }
    g.vertices.uvs = uv.map(|x| Some(NdArray::from_f32(vec![n, 2], &x.concat()))).to_vec();
    g.vertices.colors = [[0u8, 0, 0, 11], [0, 128, 128, 63], [255, 35, 0, 0]]
        .map(|c| Some(NdArray::from_u8(vec![n, 4], &c.repeat(n)))).to_vec();
    g.vertices.tangents = None;
    g.vertices.extra_tangents = Default::default();
}

/// Lay out the native glow on UV1. Only the stock reflector needs new diffuse coordinates.
pub(super) fn lay_pattern(g: Geometry, keep_diffuse: bool) -> Geometry {
    let pos = rows3_f32(&g.vertices.positions);
    let (slots, _) = dominant(&g.vertices);
    let faces = tris(&g.indices);
    let mut lamps: HashMap<usize, Vec<[Vec3; 3]>> = HashMap::new();
    for f in &faces {
        lamps.entry(slots[f[0]]).or_default().push(f.map(|i| pos[i]));
    }
    let fronts: HashMap<usize, Front> = lamps.iter().map(|(&slot, f)| (slot, Front::new(f))).collect();
    // A vertex on the edge between a front and a wall needs a copy for each.
    let mut order = vec![];
    let mut copies = HashMap::new();
    let (mut first, mut second) = (vec![], vec![]);
    let indices: Vec<u32> = faces
        .iter()
        .flat_map(|f| {
            let front = &fronts[&slots[f[0]]];
            let facing = !keep_diffuse && front.faces_viewer(&f.map(|i| pos[i]));
            f.map(|i| {
                *copies.entry((i, facing)).or_insert_with(|| {
                    order.push(i);
                    if !keep_diffuse {
                        first.extend(front.place(pos[i], if facing { &PATTERN } else { &PLAIN }));
                    }
                    second.extend(front.place(pos[i], &SECOND));
                    order.len() as u32 - 1
                })
            })
        })
        .collect();
    let mut g = g;
    g.vertices = permute_vertexdata(&g.vertices, &order);
    g.vertices.uvs.resize(2, None);
    if !keep_diffuse {
        g.vertices.uvs[0] = Some(NdArray::from_f32(vec![order.len(), 2], &first));
    }
    g.vertices.uvs[1] = Some(NdArray::from_f32(vec![order.len(), 2], &second));
    // They follow the texture coordinates and are derived again later.
    g.vertices.tangents = None;
    g.vertices.extra_tangents = Default::default();
    g.indices = NdArray::from_u32(vec![faces.len(), 3], &indices);
    g
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::VertexData;

    fn lay_pattern(g: Geometry) -> Geometry {
        super::lay_pattern(g, false)
    }

    /// Quads with shared corners: (joint, corners).
    fn lamps(quads: &[(u8, [Vec3; 4])]) -> Geometry {
        let mut points: Vec<(u8, Vec3)> = vec![];
        let mut indices = vec![];
        for (slot, quad) in quads {
            let q = quad.map(|p| {
                points.iter().position(|x| *x == (*slot, p)).unwrap_or_else(|| {
                    points.push((*slot, p));
                    points.len() - 1
                }) as u32
            });
            indices.extend([q[0], q[1], q[2], q[0], q[2], q[3]]);
        }
        let n = points.len();
        let flat: Vec<f32> = points.iter().flat_map(|x| x.1).collect();
        let slots: Vec<u8> = points.iter().map(|x| x.0).collect();
        Geometry {
            indices: NdArray::from_u32(vec![indices.len() / 3, 3], &indices),
            vertices: VertexData {
                positions: NdArray::from_f32(vec![n, 3], &flat),
                uvs: vec![Some(NdArray::from_f32(vec![n, 2], &vec![0.9; 2 * n]))],
                blend_indices: Some(NdArray::from_u8(vec![n, 1], &slots)),
                blend_weights: Some(NdArray::from_u8(vec![n, 1], &vec![255; n])),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn rear(x: [f32; 2], z: [f32; 2]) -> [Vec3; 4] {
        [[x[0], -2., z[0]], [x[1], -2., z[0]], [x[1], -2., z[1]], [x[0], -2., z[1]]]
    }

    /// (position, first coordinates, second coordinates) of every corner.
    fn corners(g: &Geometry) -> Vec<(Vec3, [f32; 2], [f32; 2])> {
        let pos = rows3_f32(&g.vertices.positions);
        let uv = [0, 1].map(|k| g.vertices.uvs[k].as_ref().unwrap().to_f32());
        tris(&g.indices).iter().flatten().map(|&i| (pos[i], [0, 1].map(|c| uv[0][2 * i + c]), [0, 1].map(|c| uv[1][2 * i + c]))).collect()
    }

    fn within(uv: [f32; 2], patch: &Patch) -> bool {
        (0..2).all(|k| (uv[k] - patch.centre[k]).abs() <= patch.size[k] / 2. + 1e-5)
    }

    #[test]
    fn fronts_get_the_pattern_and_walls_the_plain_area() {
        let wall = [[-0.7, -2., 0.45], [-0.6, -2., 0.45], [-0.6, -1.96, 0.45], [-0.7, -1.96, 0.45]];
        let g = lay_pattern(lamps(&[(0, rear([-0.7, -0.6], [0.45, 0.5])), (0, wall)]));
        // The two corners that they share are doubled.
        assert_eq!((g.vertices.count(), g.indices.size()), (8, 12));
        for (i, (p, uv, second)) in corners(&g).into_iter().enumerate() {
            assert!(within(uv, if i < 6 { &PATTERN } else { &PLAIN }), "{p:?} {uv:?}");
            assert!(within(second, &SECOND));
        }
        assert!(g.vertices.tangents.is_none());
    }

    #[test]
    fn lamps_keep_the_stock_scale_until_they_outgrow_the_pattern() {
        let small = corners(&lay_pattern(lamps(&[(0, rear([-0.7, -0.6], [0.45, 0.5]))])));
        let width = |c: &[(Vec3, [f32; 2], [f32; 2])]| (c[1].1[0] - c[0].1[0]).abs();
        assert!((width(&small) - 0.14).abs() < 1e-5);
        // Upright: the texture runs down the lamp.
        assert!(small[0].1[1] > small[2].1[1]);
        let large = corners(&lay_pattern(lamps(&[(0, rear([-0.8, 0.8], [0.45, 0.46]))])));
        assert!((width(&large) - PATTERN.size[0]).abs() < 1e-5);
        assert!(large.iter().all(|c| within(c.1, &PATTERN)));
    }

    #[test]
    fn every_joint_is_laid_out_by_itself_and_sides_mirror() {
        let g = lamps(&[(0, rear([-0.7, -0.6], [0.45, 0.5])), (1, rear([0.6, 0.7], [0.45, 0.5]))]);
        let c = corners(&lay_pattern(g));
        let (left, right) = c.split_at(6);
        for (p, uv, _) in left {
            let twin = right.iter().find(|r| (r.0[0] + p[0]).abs() < 1e-6 && r.0[2] == p[2]).unwrap();
            assert!((0..2).all(|k| (twin.1[k] - uv[k]).abs() < 1e-5));
        }
    }

    #[test]
    fn each_separate_siren_lens_gets_the_full_led_pattern() {
        let mut g = lamps(&[(0, rear([-0.52, -0.4], [0.45, 0.49])), (0, rear([-0.2, -0.13], [0.45, 0.49]))]);
        let positions = g.vertices.positions.to_f32();
        siren_pattern(&mut g, false);
        assert_eq!(positions, g.vertices.positions.to_f32());
        let c = corners(&g);
        for face in c.chunks_exact(6) {
            for (k, range) in [(0, 0.033), (1, 0.042)] {
                let lo = face.iter().map(|v| v.1[k]).fold(f32::INFINITY, f32::min);
                let hi = face.iter().map(|v| v.1[k]).fold(f32::NEG_INFINITY, f32::max);
                assert!((hi - lo - range).abs() < 1e-5);
            }
        }
        siren_pattern(&mut g, true);
        let roof = corners(&g);
        let span = |face: &[(Vec3, [f32; 2], [f32; 2])]| {
            face.iter().map(|v| (v.1[0] - 0.90625).abs()).fold(0., f32::max)
        };
        assert!(span(&roof[6..]) < span(&roof[..6]));
    }

    #[test]
    fn two_sided_and_flat_lying_lamps_work() {
        let quad = rear([-0.7, -0.6], [0.45, 0.5]);
        let back = [quad[3], quad[2], quad[1], quad[0]];
        assert!(corners(&lay_pattern(lamps(&[(0, quad), (0, back)]))).iter().all(|c| within(c.1, &PATTERN)));
        let lying = [[-0.1, -2., 1.], [0.1, -2., 1.], [0.1, -1.9, 1.], [-0.1, -1.9, 1.]];
        let c = corners(&lay_pattern(lamps(&[(0, lying)])));
        assert!(c.iter().all(|c| within(c.1, &PATTERN)));
        assert!(c[0].1 != c[1].1 && c[0].1 != c[2].1);
        // High stop lamps can lean far back.
        let leaning = [[-0.1, -2., 1.], [0.1, -2., 1.], [0.1, -1.9, 1.03], [-0.1, -1.9, 1.03]];
        assert!(corners(&lay_pattern(lamps(&[(0, leaning)]))).iter().all(|c| within(c.1, &PATTERN)));
    }
}
