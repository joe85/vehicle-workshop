//! Trace diffuse visibility once in model space and share across all views.
//! This BVH is private to the preview and independent of collision bounds.
use super::*;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_geometry_between_surface_and_lamp_casts_a_shadow() {
        let mut triangles = [Triangle {
            a: [-1., -1., 2.],
            b: [1., -1., 2.],
            c: [0., 1., 2.],
        }];
        let mut nodes = Vec::new();
        build(&mut nodes, &mut triangles, 0);
        let ray = Ray::new([0., 0., 1.]);
        assert!(!ray.blocked([0.; 3], &nodes, &triangles, 0.001, 1.));
        assert!(ray.blocked([0.; 3], &nodes, &triangles, 0.001, 3.));
        assert!(!ray.blocked([0., 0., 2.], &nodes, &triangles, 0.001, 3.));
    }
}

fn cross(a: Point, b: Point) -> Point {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
struct Triangle {
    a: Point,
    b: Point,
    c: Point,
}
struct Node {
    lo: Point,
    hi: Point,
    end: usize,
    range: std::ops::Range<usize>,
}
fn build(nodes: &mut Vec<Node>, tris: &mut [Triangle], start: usize) {
    let (lo, hi) = bounds(tris.iter().flat_map(|t| [t.a, t.b, t.c]));
    let id = nodes.len();
    let leaf = tris.len() <= 6;
    nodes.push(Node {
        lo,
        hi,
        end: 0,
        range: if leaf {
            start..start + tris.len()
        } else {
            0..0
        },
    });
    if !leaf {
        let size = sub(hi, lo);
        let k = (0..3).max_by(|&a, &b| size[a].total_cmp(&size[b])).unwrap();
        let mid = tris.len() / 2;
        let centroid = |t: &Triangle| t.a[k] + t.b[k] + t.c[k];
        tris.select_nth_unstable_by(mid, |a, b| centroid(a).total_cmp(&centroid(b)));
        let (left, right) = tris.split_at_mut(mid);
        build(nodes, left, start);
        build(nodes, right, start + mid);
    }
    nodes[id].end = nodes.len();
}

struct Ray {
    dir: Point,
    inv: Point,
}
impl Ray {
    fn new(dir: Point) -> Self {
        Self {
            dir,
            inv: dir.map(|v| if v.abs() < 1e-12 { 1e12 } else { 1. / v }),
        }
    }
    fn blocked(
        &self,
        origin: Point,
        nodes: &[Node],
        tris: &[Triangle],
        bias: f32,
        limit: f32,
    ) -> bool {
        let mut i = 0;
        while i < nodes.len() {
            let node = &nodes[i];
            let mut near = bias;
            let mut far = limit;
            for k in 0..3 {
                let a = (node.lo[k] - origin[k]) * self.inv[k];
                let b = (node.hi[k] - origin[k]) * self.inv[k];
                near = near.max(a.min(b));
                far = far.min(a.max(b));
            }
            if near > far {
                i = node.end;
                continue;
            }
            for tri in &tris[node.range.clone()] {
                let e = sub(tri.b, tri.a);
                let f = sub(tri.c, tri.a);
                let p = cross(self.dir, f);
                let det = dot(e, p);
                if det.abs() < 1e-12 {
                    continue;
                }
                let s = sub(origin, tri.a);
                let u = dot(s, p) / det;
                if !(0.0..=1.).contains(&u) {
                    continue;
                }
                let q = cross(s, e);
                let v = dot(self.dir, q) / det;
                let distance = dot(f, q) / det;
                if v >= 0. && u + v <= 1. && distance > bias && distance < limit {
                    return true;
                }
            }
            i += 1;
        }
        false
    }
}

pub(in crate::preview) fn bake_visibility(draws: &mut [Draw], mats: &[Material]) {
    let opaque = |d: &Draw| !mats[d.mat].glass;
    let mut tris: Vec<_> = draws
        .iter()
        .filter(|d| opaque(d))
        .flat_map(|d| {
            d.faces.iter().map(|face| {
                let [a, b, c] = face.map(|i| d.verts[i].p);
                Triangle { a, b, c }
            })
        })
        .collect();
    if tris.is_empty() {
        return;
    }
    let mut nodes = Vec::new();
    build(&mut nodes, &mut tris, 0);
    let bias = sub(nodes[0].hi, nodes[0].lo).into_iter().fold(0., f32::max) * 0.00015;
    // A fixed spherical Fibonacci lattice keeps lighting stable across angles.
    let rays: Vec<_> = (0..32)
        .map(|i| {
            let z = (i as f32 + 0.5) / 16. - 1.;
            let r = (1. - z * z).sqrt();
            let (s, c) = (2.399963 * i as f32 + 0.27).sin_cos();
            Ray::new([r * c, r * s, z])
        })
        .collect();
    let (lo, hi) = bounds(draws.iter().flat_map(points));
    let span = sub(hi, lo).into_iter().fold(0.01, f32::max);
    let lamps = studio_lights().map(|l| {
        [-0.75, -0.25, 0.25, 0.75].map(|x| {
            std::array::from_fn(|k| {
                (lo[k] + hi[k]) * 0.5 + span * (l.center[k] + l.horizontal[k] * l.half[0] * x)
            })
        })
    });
    let bake = |v: &mut Vertex| {
        let n = unit(v.n);
        let origin = std::array::from_fn(|k| v.p[k] + bias * n[k]);
        let mut total = 0.;
        let mut open = 0.;
        for ray in &rays {
            let cos = dot(n, ray.dir);
            if cos <= 0.02 {
                continue;
            }
            let key = dot(ray.dir, [-0.47, 0.51, 0.72]).max(0.);
            let weight = cos * (0.65 + 0.45 * ray.dir[2] + 1.7 * key.powi(4));
            total += weight;
            if !ray.blocked(origin, &nodes, &tris, bias, f32::INFINITY) {
                open += weight
            }
        }
        if total > 0. {
            v.visibility = open / total
        }
        for (value, samples) in v.light.iter_mut().zip(&lamps) {
            let mut visible = 0;
            for &sample in samples {
                let delta = sub(sample, origin);
                if dot(n, delta) <= 0. {
                    continue;
                }
                if !Ray::new(unit(delta)).blocked(
                    origin,
                    &nodes,
                    &tris,
                    bias,
                    dot(delta, delta).sqrt(),
                ) {
                    visible += 1;
                }
            }
            *value = (visible * 255 / 4) as u8;
        }
    };
    let count = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .clamp(1, 8);
    let jobs: Vec<_> = draws
        .iter_mut()
        .filter(|d| opaque(d))
        .flat_map(|d| d.verts.chunks_mut(1024))
        .collect();
    let jobs = std::sync::Mutex::new(jobs);
    std::thread::scope(|scope| {
        for _ in 0..count {
            scope.spawn(|| loop {
                let job = jobs.lock().unwrap().pop();
                let Some(chunk) = job else { break };
                chunk.iter_mut().for_each(&bake)
            });
        }
    });
    drop(jobs);
    // Denoise only along adjacent, similarly oriented surfaces. Never blend
    // across the gap between panels or across a hard edge.
    for d in draws.iter_mut().filter(|d| opaque(d)) {
        let mut sums = vec![[0.; 2]; d.verts.len()];
        for &[a, b, c] in &d.faces {
            for (i, j) in [(a, b), (b, c), (c, a)] {
                let (u, v) = (d.verts[i], d.verts[j]);
                if dot(u.n, v.n) < 0.94 {
                    continue;
                }
                sums[i][0] += v.visibility;
                sums[j][0] += u.visibility;
                sums[i][1] += 1.;
                sums[j][1] += 1.;
            }
        }
        for (v, [sum, count]) in d.verts.iter_mut().zip(sums) {
            if count > 0. {
                v.visibility = 0.45 * v.visibility + 0.55 * sum / count
            }
        }
    }
}
