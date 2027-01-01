//! Lamps that lie exactly on their glass, and glass that lies exactly on a solid panel.
use crate::convert::lamps::is_lamp;
use crate::convert::squares::{middle, Squares};
use crate::gta6::island_indices;
use crate::gta6::lamp_lenses::{rows3_f32, tris};
use crate::ir::{Fragment, Geometry, Shader};
use crate::value::NdArray;
use std::collections::HashSet;

/// Distance between a lamp and its glass (metres). Some authors leave only 0.4 mm between a lamp and its housing.
const LAMP_CLEARANCE: f32 = 0.0003;
/// GTA VI flickers between surfaces in the same place. Its own cars keep their glass 1 to 5 mm above solid panels.
pub(super) const GLASS_CLEARANCE: f32 = 0.001;
/// Points closer than this are in the same place (metres).
pub(super) const SAME_PLACE: f32 = 0.0001;
/// GTA V draw bucket of materials without transparency.
const SOLID_BUCKET: i64 = 0;
const GLASS_SHADER: &str = "vehicle_vehglass";

type Point = [f32; 3];

pub(super) fn faces_of(g: &Geometry) -> Vec<[Point; 3]> {
    let points = rows3_f32(&g.vertices.positions);
    tris(&g.indices).iter().map(|f| f.map(|i| points[i])).collect()
}

fn shader<'a>(shaders: &'a [Shader], g: &Geometry) -> Option<&'a Shader> {
    shaders.get(usize::try_from(g.shader_index).ok()?)
}

pub(super) fn is_glass(shaders: &[Shader], g: &Geometry) -> bool {
    shader(shaders, g).and_then(|s| s.name.as_deref()).is_some_and(|n| n.starts_with(GLASS_SHADER))
}

pub(super) fn is_solid(shaders: &[Shader], g: &Geometry) -> bool {
    shader(shaders, g).is_some_and(|s| s.draw_bucket == SOLID_BUCKET)
}

fn area(f: &[Point; 3]) -> f32 {
    let [a, b] = [1, 2].map(|i| [0, 1, 2].map(|k| f[i][k] - f[0][k]));
    let n = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    n.iter().map(|x| x * x).sum::<f32>().sqrt() / 2.
}

/// The corners of a triangle in steps of `SAME_PLACE`, in a fixed order.
fn corners(face: &[Point; 3]) -> [[i32; 3]; 3] {
    let mut key = face.map(|p| p.map(|x| (x / SAME_PLACE).round() as i32));
    key.sort_unstable();
    key
}

/// Raises pieces of glass that lie on a solid panel with the same triangles, such as the black border of a
/// windshield. Returns the number of raised triangles.
pub fn raise_glass_off_panels(frag: &mut Fragment) -> usize {
    let drawable = &mut frag.drawable;
    let mut raised = 0;
    for level in drawable.lods.iter_mut().flatten() {
        let all = || level.models.iter().flat_map(|m| &m.geometries);
        let glass = all().filter(|g| is_glass(&drawable.shaders, g)).flat_map(faces_of);
        let glass: HashSet<_> = glass.map(|f| corners(&f)).collect();
        if glass.is_empty() {
            continue;
        }
        let solid = all().filter(|g| is_solid(&drawable.shaders, g)).flat_map(faces_of).map(|f| corners(&f));
        let solid: HashSet<_> = solid.filter(|c| glass.contains(c)).collect();
        for g in level.models.iter_mut().flat_map(|m| &mut m.geometries) {
            if is_glass(&drawable.shaders, g) {
                raised += raise(g, |f| solid.contains(&corners(f)), |_| GLASS_CLEARANCE);
            }
        }
    }
    raised
}

/// Moves lamps off glass in the same place, which may be cut into other triangles. The dark window glass in front of a
/// mirror signal would hide it, so front and mirror lamps go in front. Rear lamps go behind their red or clear cover.
/// Returns the number of triangles.
pub fn part_lamps_from_glass(frag: &mut Fragment) -> usize {
    let drawable = &mut frag.drawable;
    let mut moved = 0;
    for level in drawable.lods.iter_mut().flatten() {
        let glass = level.models.iter().flat_map(|m| &m.geometries).filter(|g| is_glass(&drawable.shaders, g));
        let glass: Vec<_> = glass.flat_map(faces_of).collect();
        let lamps = level.models.iter().flat_map(|m| &m.geometries).filter(|g| is_lamp(&drawable.shaders, g));
        let places: Vec<_> = lamps.flat_map(faces_of).map(|f| middle(&f)).collect();
        // Twice the slack of `lies_on`, so that rounding loses no pane.
        let glass = Squares::new(places, &glass, |f| f, 2. * SAME_PLACE);
        for g in level.models.iter_mut().flat_map(|m| &mut m.geometries) {
            if is_lamp(&drawable.shaders, g) {
                let covered = |f: &[Point; 3]| glass.at(middle(f)).any(|pane| lies_on(middle(f), pane));
                moved += raise(g, covered, |p| if p[1] < 0. { -LAMP_CLEARANCE } else { LAMP_CLEARANCE });
            }
        }
    }
    moved
}

/// Whether `p` is on a triangle.
fn lies_on(p: Point, face: &[Point; 3]) -> bool {
    let slack = SAME_PLACE;
    let beside = |k: usize| face.iter().all(|q| q[k] < p[k] - slack) || face.iter().all(|q| q[k] > p[k] + slack);
    if (0..3).any(beside) {
        return false;
    }
    let sub = |a: Point, b: Point| [0, 1, 2].map(|k| f64::from(a[k]) - f64::from(b[k]));
    let dot = |a: [f64; 3], b: [f64; 3]| (0..3).map(|k| a[k] * b[k]).sum::<f64>();
    let (u, v, q) = (sub(face[1], face[0]), sub(face[2], face[0]), sub(p, face[0]));
    let (uu, uv, vv, qu, qv) = (dot(u, u), dot(u, v), dot(v, v), dot(q, u), dot(q, v));
    let area = uu * vv - uv * uv;
    if area <= 0. {
        return false;
    }
    let (s, t) = ((vv * qu - uv * qv) / area, (uu * qv - uv * qu) / area);
    let off = [0, 1, 2].map(|k| q[k] - s * u[k] - t * v[k]);
    s >= 0. && t >= 0. && s + t <= 1. && dot(off, off).sqrt() < f64::from(slack)
}

/// Moves the connected pieces with mostly `lying` faces along their normals, by a distance that depends on the place.
/// Whole pieces move, so they get no steps.
fn raise(g: &mut Geometry, lying: impl Fn(&[Point; 3]) -> bool, by: impl Fn(Point) -> f32) -> usize {
    let Some(normals) = g.vertices.normals.as_ref().filter(|n| n.shape.get(1).is_some_and(|&w| w >= 3)) else {
        return 0;
    };
    let faces = faces_of(g);
    let mut moved = vec![false; g.vertices.count()];
    let ids = tris(&g.indices);
    let mut count = 0;
    for piece in island_indices(&faces) {
        let (mut all, mut down) = (0., 0.);
        for &i in &piece {
            let a = area(&faces[i]);
            all += a;
            down += if lying(&faces[i]) { a } else { 0. };
        }
        if down * 2. <= all {
            continue;
        }
        count += piece.len();
        for &i in &piece {
            ids[i].iter().for_each(|&v| moved[v] = true);
        }
    }
    if count == 0 {
        return 0;
    }
    let width = normals.shape[1];
    let mut points = rows3_f32(&g.vertices.positions);
    for (i, p) in points.iter_mut().enumerate().filter(|(i, _)| moved[*i]) {
        let n = [0, 1, 2].map(|k| normals.get_f64(i * width + k) as f32);
        let length = n.iter().map(|x| x * x).sum::<f32>().sqrt();
        if length > 0. {
            let by = by(*p) / length;
            (0..3).for_each(|k| p[k] += n[k] * by);
        }
    }
    g.vertices.positions = NdArray::from_f32(vec![points.len(), 3], points.as_flattened());
    (g.aabb_min, g.aabb_max) = (None, None);
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{Drawable, Lod, Model};

    const PAINT: i64 = 0;
    const LIGHT: i64 = 1;
    const GLASS: i64 = 2;

    /// Flat squares given by one corner, the size and the height, facing up.
    fn sheets(shader: i64, squares: &[[f32; 4]]) -> Geometry {
        let mut g = Geometry { shader_index: shader, ..Default::default() };
        let points: Vec<f32> = squares
            .iter()
            .flat_map(|&[x, y, s, z]| [x, y, z, x + s, y, z, x + s, y + s, z, x, y + s, z])
            .collect();
        let n = points.len() / 3;
        g.vertices.positions = NdArray::from_f32(vec![n, 3], &points);
        g.vertices.normals = Some(NdArray::from_f32(vec![n, 3], &[0., 0., 2.].repeat(n)));
        let ids: Vec<u32> = (0..squares.len() as u32).flat_map(|q| [0, 1, 2, 0, 2, 3].map(|i| 4 * q + i)).collect();
        g.indices = NdArray::from_u32(vec![ids.len() / 3, 3], &ids);
        g
    }

    fn car(geometries: Vec<Geometry>) -> Fragment {
        let named = |name: &str, bucket| Shader { name: Some(name.into()), draw_bucket: bucket, ..Default::default() };
        let level = Lod { models: vec![Model { geometries, ..Default::default() }], ..Default::default() };
        Fragment {
            drawable: Drawable {
                shaders: vec![named("vehicle_paint1", 0), named("vehicle_lightsemissive", 1), named(GLASS_SHADER, 1)],
                lods: vec![Some(level)],
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn geometries(frag: &Fragment) -> &[Geometry] {
        &frag.drawable.lods[0].as_ref().unwrap().models[0].geometries
    }

    fn heights(g: &Geometry) -> Vec<f32> {
        rows3_f32(&g.vertices.positions).iter().map(|p| p[2]).collect()
    }

    #[test]
    fn glass_on_a_panel_rises_as_a_whole_and_a_window_stays() {
        // The border has a third square that sticks out. Only a small part of the window lies on its frame.
        let border = [[0., 0., 1., 1.], [1., 0., 1., 1.], [2., 0., 1., 1.]];
        let window = [[5., 0., 1., 1.], [6., 0., 3., 1.]];
        let mut frag = car(vec![
            sheets(PAINT, &[border[0], border[1], window[0]]),
            sheets(GLASS, &[border[0], border[1], border[2], window[0], window[1]]),
            sheets(LIGHT, &[border[0]]),
        ]);
        assert_eq!(raise_glass_off_panels(&mut frag), 6);
        let [paint, glass, light] = geometries(&frag) else { panic!() };
        let up = 1. + GLASS_CLEARANCE;
        assert_eq!(heights(glass), [[up; 12].as_slice(), &[1.; 8]].concat());
        assert!(heights(paint).iter().chain(&heights(light)).all(|&z| z == 1.));
    }

    #[test]
    fn lamps_leave_the_glass_they_lie_on() {
        // A front lamp on a copy of it, a rear lamp on a larger pane, and a lamp 1 mm behind its window.
        let squares = [[0., 1., 1., 1.], [0., -3., 1., 1.], [5., 1., 1., 1.]];
        let window = [5., 1., 2., 1.001];
        let mut frag = car(vec![
            sheets(LIGHT, &squares),
            sheets(GLASS, &[squares[0], [-0.5, -3.5, 2., 1.], window]),
            sheets(PAINT, &[squares[2]]),
        ]);
        assert_eq!(part_lamps_from_glass(&mut frag), 4);
        let [light, glass, paint] = geometries(&frag) else { panic!() };
        let want = [1. + LAMP_CLEARANCE, 1. - LAMP_CLEARANCE, 1.].map(|z| [z; 4]).concat();
        assert!(heights(light).iter().zip(want).all(|(z, want)| (z - want).abs() < 1e-6), "{:?}", heights(light));
        assert!(heights(glass)[..8].iter().chain(&heights(paint)).all(|&z| z == 1.));
    }
}
