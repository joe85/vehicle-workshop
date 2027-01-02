use super::*;
mod rays;
pub(super) use rays::bake_visibility;
fn sub(a: Point, b: Point) -> Point {
    std::array::from_fn(|k| a[k] - b[k])
}
fn unit(a: Point) -> Point {
    let len = dot(a, a).sqrt().max(0.00001);
    a.map(|v| v / len)
}
fn bounds(points: impl Iterator<Item = Point>) -> (Point, Point) {
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    for p in points {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k])
        }
    }
    (lo, hi)
}
// Use indexed vertices only. Unused vertices and low-hanging bodywork are
// unreliable guides to where the contact plane belongs.
fn points(d: &Draw) -> impl Iterator<Item = Point> + '_ {
    d.faces.iter().flatten().map(|&i| d.verts[i].p)
}
pub(super) fn ground(draws: &mut [Draw], mats: &[Material], kind: &str) {
    let (lo, hi) = bounds(draws.iter().flat_map(points));
    let mut base = lo[2];
    let mut slope = 0.;
    if kind == "boat" {
        // Tall masts and sails say little about the hull's draft.
        base += (0.19 * (hi[2] - base)).min(0.05 * (hi[1] - lo[1]));
    } else {
        let tires: Vec<_> = draws
            .iter()
            .filter(|d| mats[d.mat].tire)
            .flat_map(points)
            .collect();
        if !tires.is_empty() {
            let (min, max) = bounds(tires.iter().copied());
            let mid = (min[1] + max[1]) * 0.5;
            let lowest = |s: f32| {
                let mut z = [f32::INFINITY; 2];
                for p in &tires {
                    let i = (p[1] > mid) as usize;
                    z[i] = z[i].min(p[2] + s * p[1])
                }
                z
            };
            if max[1] - min[1] > (hi[1] - lo[1]) * 0.32 {
                let (mut l, mut r) = (-0.24, 0.24);
                for _ in 0..17 {
                    let m = (l + r) * 0.5;
                    let [a, b] = lowest(m);
                    if a > b {
                        l = m
                    } else {
                        r = m
                    }
                }
                if l.abs() < 0.239 {
                    slope = l
                }
            }
            let [a, b] = lowest(slope);
            base = a.min(b);
        }
    }
    let c = (1. + slope * slope).sqrt().recip();
    let rotate = |[x, y, z]: Point| [x, c * (y - slope * z), c * (z + slope * y)];
    for v in draws.iter_mut().flat_map(|d| &mut d.verts) {
        v.p = rotate(v.p);
        v.p[2] -= base * c;
        v.n = rotate(v.n)
    }
}

#[derive(Clone, Copy)]
enum Cull {
    None,
    Front,
    Mirror,
}

// Shared triangle coverage for the camera, mirror and ground projection.
fn raster(
    d: &Draw,
    w: usize,
    h: usize,
    cull: Cull,
    project: impl Fn(Point) -> Point,
    mut hit: impl FnMut(usize, f32, [Vertex; 3], Point, Point),
) {
    let verts: Vec<_> = d.verts.iter().map(|v| project(v.p)).collect();
    for &[i, j, k] in &d.faces {
        let [a, b, c] = [verts[i], verts[j], verts[k]];
        let u = sub(b, a);
        let v = sub(c, a);
        let det = u[0] * v[1] - u[1] * v[0];
        let visible = match cull {
            Cull::None => det.abs() >= 0.00001,
            Cull::Front => det <= -0.00001,
            Cull::Mirror => det >= 0.00001,
        };
        if !visible {
            continue;
        }
        let range = |k: usize, max: usize| {
            (a[k].min(b[k]).min(c[k]).ceil() as usize)
                ..((a[k].max(b[k]).max(c[k]) + 1.) as usize).min(max)
        };
        for y in range(1, h) {
            for x in range(0, w) {
                let dx = x as f32 - a[0];
                let dy = y as f32 - a[1];
                let t = (dx * v[1] - dy * v[0]) / det;
                let s = (dy * u[0] - dx * u[1]) / det;
                if t >= 0. && s >= 0. && t + s <= 1. {
                    hit(
                        y * w + x,
                        a[2] + t * u[2] + s * v[2],
                        [d.verts[i], d.verts[j], d.verts[k]],
                        [1. - t - s, t, s],
                        [a[2], b[2], c[2]],
                    )
                }
            }
        }
    }
}
const N: usize = 768;
pub(super) struct Floor {
    center: Point,
    span: f32,
    shadow: Vec<f32>,
}
fn blur(buf: &mut [f32], w: usize, r: usize) {
    let mut tmp = vec![0.; buf.len()];
    for (a, b) in [(w, buf.len() / w), (buf.len() / w, w)] {
        for y in 0..b {
            let row = &buf[y * a..(y + 1) * a];
            let mut sum = row[..r].iter().sum::<f32>();
            for x in 0..a {
                if x + r < a {
                    sum += row[x + r]
                }
                if x > r {
                    sum -= row[x - r - 1]
                }
                tmp[x * b + y] = sum / (2 * r + 1) as f32;
            }
        }
        buf.copy_from_slice(&tmp);
    }
}
impl Floor {
    fn project(&self, p: Point) -> Point {
        let q = sub(p, self.center);
        let f = N as f32 / (self.span * 1.5);
        [q[0] * f + N as f32 * 0.5, q[1] * f + N as f32 * 0.5, p[2]]
    }
    pub(super) fn new(draws: &[Draw], mats: &[Material]) -> Self {
        let (lo, hi) = bounds(draws.iter().flat_map(points));
        let center = std::array::from_fn(|k| (lo[k] + hi[k]) * 0.5);
        let span = sub(hi, lo).into_iter().fold(0.01, f32::max);
        let mut floor = Self {
            center,
            span,
            shadow: vec![0.; N * N],
        };
        let mut bottom = vec![f32::INFINITY; N * N];
        for d in draws.iter().filter(|d| !mats[d.mat].glass) {
            raster(
                d,
                N,
                N,
                Cull::None,
                |p| floor.project(p),
                |i, z, _, _, _| bottom[i] = bottom[i].min(z),
            );
        }
        // The penumbra broadens with distance from the floor.
        for (radius, height, strength) in [(2, 0.008, 0.85), (10, 0.045, 0.68), (36, 0.18, 0.86)] {
            let mut layer: Vec<_> = bottom
                .iter()
                .map(|z| (-z.max(0.) / (height * span)).exp())
                .collect();
            for _ in 0..2 {
                blur(&mut layer, N, radius)
            }
            for (a, b) in floor.shadow.iter_mut().zip(layer) {
                *a += strength * b * (1. - *a)
            }
        }
        floor
    }
    fn shade(&self, p: Point) -> f32 {
        let [x, y, _] = self.project(p);
        if x >= 0. && y >= 0. && x < N as f32 && y < N as f32 {
            1. - self.shadow[y as usize * N + x as usize]
        } else {
            1.
        }
    }
}

fn concrete(x: f32, y: f32) -> f32 {
    let hash = |i: i32, j: i32| {
        let h = (i as u32).wrapping_mul(0x9e3779b1) ^ (j as u32).wrapping_mul(0x85ebca6b);
        ((h ^ (h >> 16)).wrapping_mul(0xc2b2ae35) >> 24) as f32 / 255. - 0.5
    };
    let (i, j) = (x.floor() as i32, y.floor() as i32);
    let (u, v) = (x - x.floor(), y - y.floor());
    let row = |k| hash(i, k) * (1. - u) + hash(i + 1, k) * u;
    row(j) * (1. - v) + row(j + 1) * v
}
// Two receding shutter walls with separate warm and cool pools of light.
fn garage(x: f32, y: f32, ground: f32) -> [u8; 3] {
    let u = x + 110.;
    let perspective = 1. + u.abs() * 0.00039;
    let wall = 452. + (ground - 452.) * 0.58 * perspective;
    let glow = |d: f32, w: f32| (-(d / w).powi(2)).exp();
    let warm = [1., 0.74, 0.53];
    let cool = [0.65, 0.8, 1.];
    if y < wall {
        let h = (y - 452.) / perspective;
        let edge = if u < 0. {
            (u + 401.).abs().min((u + 829.).abs())
        } else {
            (u - 408.).abs().min((u - 847.).abs())
        };
        let post = edge < 19. * perspective || u.abs() < 18.;
        let rib = h.rem_euclid(22.);
        let groove = if post {
            0.
        } else {
            5. * glow(rib - 2., 2.) - 12. * glow(rib - 21., 1.25)
        };
        let lamp = if u < 0. {
            edge.hypot(((h - 69.).abs() - 74.).max(0.))
        } else {
            ((u - 649.).abs() - 108.).max(0.).hypot(h + 16.)
        };
        let hot = 300. * glow(lamp, 5.) + 26. * glow(lamp, 13.);
        let amber = if u < 0. {
            76. * glow(u + 675., 260.) * glow(h + 36., 197.)
        } else {
            74. * glow(h - 23., 75.) * glow(u - 650., 325.)
        };
        let blue = 126. * glow(u - 735., 235.) * glow(h + 257., 145.);
        let shade = if post {
            0.19
        } else {
            1. - 0.69 * glow(edge, 64.)
        };
        let base = 11. + groove + 12. * glow(u.abs() - 610., 410.) - 8. * glow(wall - y, 22.);
        return std::array::from_fn(|k| {
            (base + shade * (amber * warm[k] + blue * cool[k]) + hot * [1., 0.92, 0.79][k]) as u8
        });
    }
    let depth = (y - wall) / (H as f32 - wall).max(1.);
    let t = (y - 450.).max(10.) / 405.;
    let a = (x + 302.) / t;
    let b = 820. / t;
    let seam = if (a + 0.75 * b).rem_euclid(510.) < 2. || (a - 1.33 * b).rem_euclid(510.) < 2. {
        10.
    } else {
        0.
    };
    let stone = 9. * concrete(a / 46., b / 46.)
        + 6. * concrete(a / 14., b / 14.)
        + 4. * concrete(a / 4., b / 5.);
    let lamp = glow(x + 510., 67.) + glow(x - 665., 195.);
    let light = (21. + 43. * lamp + stone) * (0.3 + depth.sqrt()) * (1. - 0.76 * glow(x, 460.));
    std::array::from_fn(|k| (14. + 9. * depth + stone - seam + light * warm[k]) as u8)
}
// Rectangular softboxes in units of vehicle span. The reflected ray starts
// at the surface, so a highlight moves continuously across a curved panel.
struct Softbox {
    center: Point,
    normal: Point,
    horizontal: Point,
    vertical: Point,
    half: [f32; 2],
    radiance: Point,
}
impl Softbox {
    fn new(center: Point, width: f32, height: f32, radiance: Point) -> Self {
        let normal = unit(center);
        let horizontal = unit([-normal[1], normal[0], 0.]);
        let vertical = [
            -horizontal[1] * normal[2],
            horizontal[0] * normal[2],
            horizontal[1] * normal[0] - horizontal[0] * normal[1],
        ];
        Self {
            center,
            normal,
            horizontal,
            vertical,
            half: [width * 0.5, height * 0.5],
            radiance,
        }
    }
    fn sample(&self, p: Point, r: Point, softness: f32) -> f32 {
        let direction = dot(r, self.normal);
        if direction <= 0.001 {
            return 0.;
        }
        let offset = sub(p, self.center);
        let distance = -dot(offset, self.normal) / direction;
        if distance <= 0. {
            return 0.;
        }
        let hit = std::array::from_fn(|k| offset[k] + distance * r[k]);
        let x = (dot(hit, self.horizontal).abs() - self.half[0]).max(0.);
        let y = (dot(hit, self.vertical).abs() - self.half[1]).max(0.);
        let d = (x * x + y * y) / (softness * softness);
        0.78 / (1. + d * d) + 0.22 / (1. + 0.06 * d)
    }
}
fn studio_lights() -> [Softbox; 5] {
    [
        Softbox::new([-0.6, 0.6, 0.72], 1., 0.18, [167., 155., 140.]),
        Softbox::new([0.4, -0.1, 0.83], 1., 0.09, [164., 185., 212.]),
        Softbox::new([0.2, -0.72, 0.34], 0.7, 0.06, [216., 145., 100.]),
        Softbox::new([-0.8, -0.2, 0.22], 1.2, 0.052, [133., 157., 193.]),
        Softbox::new([0.4, 0.8, 0.18], 0.5, 0.13, [178., 162., 140.]),
    ]
}

fn glazing(background: Point, reflection: Point, facing: f32, inner: bool) -> Point {
    // Keep a clear view straight through the pane. Schlick's angular term
    // transfers more light to the reflected scene at grazing incidence.
    let grazing = (1. - facing).powi(5);
    let transmission = if inner { 0.945 } else { 0.83 };
    let strength = if inner { 0.1 } else { 0.47 };
    std::array::from_fn(|k| {
        let transmitted = background[k] * transmission * [0.97, 0.99, 1.][k];
        let environment = [23., 29., 37.][k];
        (transmitted * (1. - grazing)
            + environment * grazing
            + reflection[k] * (strength + (1. - strength) * grazing))
            .min(255.)
    })
}

fn lighting(
    m: &Material,
    col: Point,
    n: Point,
    view: Point,
    p: Point,
    z: f32,
    lights: &[Softbox],
    background: Point,
    visibility: f32,
    light_mask: [f32; 5],
) -> Point {
    let facing = dot(n, view).abs().min(1.);
    let r: Point = std::array::from_fn(|k| 2. * dot(n, view) * n[k] - view[k]);
    let fresnel = (1. - facing).powi(4);
    let mut reflection = [0.; 3];
    let mut irradiance = [0.; 3];
    let softness = 0.019 + 0.25 * (1. - m.gloss).powi(2);
    // Integrate direct illumination in linear intensity. Each rectangle
    // subtends less solid angle as the panel retreats or turns away.
    for (i, light) in lights.iter().enumerate() {
        let delta = sub(light.center, p);
        let d2 = dot(delta, delta).max(0.04);
        let l = delta.map(|x| x / d2.sqrt());
        let power = [1.75, 0.96, 0.95, 0.89, 0.94][i];
        let coverage = light_mask[i];
        let diffuse =
            dot(n, l).max(0.) * dot(l, light.normal).max(0.) * power * coverage / (d2 + 0.08);
        let amount = light.sample(p, r, softness);
        let broad = dot(r, l).max(0.).powi(5) * power / (d2 + 0.3);
        let amount = if m.glass {
            amount
        } else {
            amount + 0.46 * broad
        };
        for k in 0..3 {
            irradiance[k] += diffuse * light.radiance[k] / 165.;
            reflection[k] +=
                amount * light.radiance[k] * (if m.glass { 1. } else { 0.15 + 0.85 * coverage })
        }
    }
    if m.glass {
        return glazing(background, reflection, facing, m.inner);
    }
    let sky = (-((r[2] - 0.64) / 0.39).powi(2)).exp();
    let contact = 0.44 + 0.56 * (1. - (-z.max(0.) * 65.).exp());
    let matte = m.paint && m.gloss < 0.1;
    let metal = m.trim_metal.unwrap_or(0.);
    let sheen = if m.trim_metal.is_some() {
        m.gloss
    } else if matte {
        0.045
    } else if m.tire {
        0.11
    } else if !m.paint && m.gloss < 0.2 {
        0.42
    } else {
        m.gloss
    };
    let exposure = if matte {
        1.08
    } else if m.paint && m.tex.is_none() {
        0.53
    } else {
        1.
    };
    let color = std::array::from_fn(|k| {
        let ambient = (0.026 + 0.145 * visibility) * (1. + 0.52 * n[2]);
        let diffuse = if m.lit { 1.4 } else { ambient + irradiance[k] };
        let base = col[k] * col[k] * diffuse * exposure * (1. - metal);
        // Metals reflect the room instead of scattering diffuse light. Use
        // the same ground, dark walls and overhead lighting as the backdrop.
        let room = if r[2] < 0. { 56. } else { 22. + sky * 86. };
        let reflected = metal * col[k] / 255. * room * visibility.sqrt();
        let spec = sheen
            * (1. + 0.9 * fresnel)
            * (reflection[k] * 1.92 + sky * 29. + 12. * fresnel)
            * visibility.sqrt();
        let pearl = m.pearl.map_or(0., |p| p.reflectivity * (p.colour[k] as f32 / 255.).powi(2));
        (base + reflected * reflected + spec * spec * (1. + pearl)).sqrt() * contact
    });
    tone_map(color)
}

// Apply a shared shoulder so a bright blue panel stays blue as it approaches white.
fn tone_map(rgb: Point) -> Point {
    let peak = rgb.into_iter().fold(0., f32::max);
    if peak <= 170. {
        return rgb;
    }
    let mapped = 170. + 85. * (1. - (-(peak - 170.) / 85.).exp());
    rgb.map(|v| v * (mapped / peak))
}
// Eight stratified locations, each in a different row and column of the pixel.
// Coordinates are relative to pixel center in sixteenths of a pixel.
const SAMPLES: [(i8, i8); 8] = [
    (1, -3),
    (-1, 3),
    (5, 1),
    (-3, -5),
    (-5, 5),
    (-7, -1),
    (3, 7),
    (7, -7),
];

fn filtered_texel(data: &[u8], width: usize, height: usize, uv: [f32; 2]) -> [f32; 4] {
    // Texel centers are half a texel from the UV boundary. Wrap both
    // neighbors so repeated textures stay continuous across the seam.
    let axis = |coord: f32, size: usize| {
        let pos = coord.rem_euclid(1.) * size as f32 - 0.5;
        let i = (pos.floor() as isize).rem_euclid(size as isize) as usize;
        (i, (i + 1) % size, pos - pos.floor())
    };
    let (x, x1, u) = axis(uv[0], width);
    let (y, y1, v) = axis(uv[1], height);
    std::array::from_fn(|k| {
        let row = |j: usize| {
            let a = data[(j * width + x) * 4 + k] as f32;
            let b = data[(j * width + x1) * 4 + k] as f32;
            a + (b - a) * u
        };
        row(y) * (1. - v) + row(y1) * v
    })
}

pub(super) fn render(
    draws: &[Draw],
    mats: &[Material],
    angle: f32,
    kind: &str,
    floor: &Floor,
) -> Vec<u8> {
    let (s, c) = angle.to_radians().sin_cos();
    let garage_view = matches!(kind, "car" | "bike");
    let (up, flat) = if kind == "aircraft" {
        0.20f32
    } else if garage_view {
        0.024
    } else {
        0.105
    }
    .sin_cos();
    let right = [-c, s, 0.];
    let eye = [s * flat, c * flat, up];
    let vertical = [-s * up, -c * up, flat];
    let dist = floor.span * if garage_view { 4.2 } else { 2.35 };
    let cam: Point = std::array::from_fn(|k| floor.center[k] + eye[k] * dist);
    let project = |p: Point| {
        let v = sub(p, floor.center);
        let z = dot(v, eye);
        let q = dist / (dist - z);
        [dot(v, right) * q, -dot(v, vertical) * q, q]
    };
    let (lo, hi) = bounds(draws.iter().flat_map(points).map(project));
    let scale = (W as f32 * 0.875 / (hi[0] - lo[0]))
        .min(H as f32 * (if garage_view { 0.887 } else { 0.80 }) / (hi[1] - lo[1]));
    let cx = W as f32 * 0.5 - scale * (lo[0] + hi[0]) * 0.5;
    let cy = H as f32 * 0.51 - scale * (lo[1] + hi[1]) * 0.5;
    let screen = |p: Point| {
        let [u, v, q] = project(p);
        [cx + scale * u, cy + scale * v, q]
    };
    let water = kind == "boat";
    let mut img = vec![[0.; 3]; W * H];
    let mut shadow = vec![1.; W * H];
    for (i, pix) in img.iter_mut().enumerate() {
        let x = (i % W) as f32;
        let y = (i / W) as f32;
        let u = x - W as f32 * 0.5;
        let bg = match kind {
            "aircraft" => hangar(u, y, scale, 1.),
            "boat" => bay(u, y, 1.),
            _ => garage(u, y, cy + scale * floor.center[2] * flat),
        };
        *pix = bg.map(|v| v as f32);
        let ray: Point = std::array::from_fn(|k| {
            eye[k] * dist + ((y - cy) * vertical[k] - (x - cx) * right[k]) / scale
        });
        if ray[2] > 0. {
            let t = cam[2] / ray[2];
            let p = std::array::from_fn(|k| cam[k] - ray[k] * t);
            shadow[i] = floor.shade(p);
        }
    }
    let lights = studio_lights();
    let mut depth = vec![0.; W * H];
    // Reuse the soft reflection and background. Each camera sample gets
    // independent coverage, visibility, glass compositing and shading.
    let mut sum = vec![[0.; 3]; W * H];
    for pass in std::iter::once(None).chain(SAMPLES.map(Some)) {
        let mirror = pass.is_none();
        let (dx, dy) = pass.unwrap_or_default();
        depth.fill(0.);
        let mut target = if mirror {
            vec![[0.; 3]; W * H]
        } else {
            img.clone()
        };
        let reflect = |mut p: Point| {
            if mirror {
                p[2] = -p[2]
            }
            p
        };
        // Glass is sorted last. Always shade the nearest pane against the
        // opaque scene, even when the mesh also has an inner shell.
        let mut opaque = None;
        for d in draws {
            let m = &mats[d.mat];
            if m.glass && opaque.is_none() {
                opaque = Some(target.clone());
            }
            raster(
                d,
                W,
                H,
                if mirror { Cull::Mirror } else { Cull::Front },
                |p| {
                    let [x, y, z] = screen(reflect(p));
                    [x - dx as f32 / 16., y - dy as f32 / 16., z]
                },
                |i, q, tri, b, vertex_q| {
                    if q <= depth[i] {
                        return;
                    }
                    let weights: Point = std::array::from_fn(|j| b[j] * vertex_q[j] / q);
                    let interpolate = |f: fn(Vertex) -> Point| -> Point {
                        std::array::from_fn(|k| dot(weights, tri.map(|v| f(v)[k])))
                    };
                    let p = interpolate(|v| v.p);
                    if p[2] < -0.001 * floor.span {
                        return;
                    }
                    let mut col = m.color;
                    if let Some((w, h, data)) = &m.tex {
                        let uv = std::array::from_fn(|k| dot(weights, tri.map(|v| v.uv[k])));
                        let pixel = filtered_texel(data, *w, *h, uv);
                        if m.lit && pixel[3] < 40. {
                            return;
                        }
                        let alpha = if m.paint { pixel[3] / 255. } else { 1. };
                        for k in 0..3 {
                            col[k] += (pixel[k] - col[k]) * alpha
                        }
                    }
                    let n = unit(interpolate(|v| v.n));
                    let view = unit(sub(reflect(cam), p));
                    let pos = sub(p, floor.center).map(|v| v / floor.span);
                    let background = opaque.as_ref().map_or([0.; 3], |v| v[i]);
                    let visibility = dot(weights, tri.map(|v| v.visibility)).clamp(0., 1.);
                    target[i] = lighting(
                        m,
                        col,
                        n,
                        view,
                        pos,
                        p[2] / floor.span,
                        &lights,
                        background,
                        visibility,
                        std::array::from_fn(|k| {
                            dot(weights, tri.map(|v| v.light[k] as f32)) / 255.
                        }),
                    );
                    depth[i] = q;
                },
            )
        }
        if mirror {
            let mut mask: Vec<_> = depth
                .iter()
                .map(|q| if *q > 0. { 1. } else { 0. })
                .collect();
            let soften = |buf: &mut [f32]| {
                if water {
                    blur(buf, W, 7)
                } else {
                    for _ in 0..3 {
                        blur(buf, W, 34)
                    }
                }
            };
            soften(&mut mask);
            for k in 0..3 {
                let mut channel: Vec<_> = target.iter().map(|p| p[k]).collect();
                soften(&mut channel);
                for i in 0..W * H {
                    let x = (i % W) as f32;
                    let y = (i / W) as f32;
                    let j = if water {
                        i.saturating_add_signed((14. * (y * 0.42 + x * 0.031).sin()) as isize)
                            .min(W * H - 1)
                    } else {
                        i
                    };
                    let mix = if water { 0.46 } else { 0.045 };
                    img[i][k] = (img[i][k] * (1. - mask[j] * mix) + channel[j] * mix) * shadow[i];
                }
            }
        } else {
            accumulate(&mut sum, &target, &depth, dist * scale);
        }
    }
    let mut out = Vec::with_capacity(W * H * 3);
    for (i, rgb) in sum.into_iter().enumerate() {
        let x = (i % W) as f32 / W as f32 - 0.5;
        let y = (i / W) as f32 / H as f32 - 0.5;
        let vignette = 1. - 0.54 * x * x - 0.36 * y * y;
        // Decorrelate adjacent pixels so quantization doesn't draw diagonal
        // stripes across smooth panels. Dither only the final byte conversion.
        let hash = (i as u32).wrapping_mul(2654435761);
        let noise = ((hash ^ (hash >> 16)).wrapping_mul(0x85ebca6b) >> 24) as f32 / 256.;
        out.extend(rgb.map(|v| (v / SAMPLES.len() as f32 * vignette + noise) as u8));
    }
    out
}

pub(super) fn render_part(
    draws: &[Draw],
    mats: &[Material],
    angle: f32,
    w: usize,
    h: usize,
    floor: &Floor,
) -> Vec<u8> {
    const PART_SAMPLES: [(i32, i32); 4] = [(0, 0), (4, 4), (-4, 4), (4, -4)];
    let (s, c) = angle.to_radians().sin_cos();
    let (up, flat) = 0.28f32.sin_cos();
    let right = [-c, s, 0.];
    let eye = [s * flat, c * flat, up];
    let vertical = [-s * up, -c * up, flat];
    let dist = floor.span.max(0.1) * 3.0;
    let cam: Point = std::array::from_fn(|k| floor.center[k] + eye[k] * dist);
    let project = |p: Point| {
        let v = sub(p, floor.center);
        let z = dot(v, eye);
        let q = dist / (dist - z).max(0.01);
        [dot(v, right) * q, -dot(v, vertical) * q, q]
    };
    let (lo, hi) = bounds(draws.iter().flat_map(points).map(project));
    let dx_span = (hi[0] - lo[0]).max(1e-4);
    let dy_span = (hi[1] - lo[1]).max(1e-4);
    let scale = (w as f32 * 0.80 / dx_span).min(h as f32 * 0.80 / dy_span);
    let cx = w as f32 * 0.5 - scale * (lo[0] + hi[0]) * 0.5;
    let cy = h as f32 * 0.5 - scale * (lo[1] + hi[1]) * 0.5;
    let screen = |p: Point| {
        let [u, v, q] = project(p);
        [cx + scale * u, cy + scale * v, q]
    };

    let mut img = vec![[0.; 3]; w * h];
    for (i, pix) in img.iter_mut().enumerate() {
        let x = (i % w) as f32 / w as f32 - 0.5;
        let y = (i / w) as f32 / h as f32;
        let v = 32. + (1. - y) * 18. - x * x * 12.;
        *pix = [v, v + 2., v + 6.];
    }

    let lights = studio_lights();
    let mut depth = vec![0.; w * h];
    let mut sum = vec![[0.; 3]; w * h];
    for (dx, dy) in PART_SAMPLES {
        depth.fill(0.);
        let mut target = img.clone();
        let mut opaque = None;
        for d in draws {
            let m = &mats[d.mat];
            if m.glass && opaque.is_none() {
                opaque = Some(target.clone());
            }
            raster(
                d,
                w,
                h,
                Cull::Front,
                |p| {
                    let [x, y, z] = screen(p);
                    [x - dx as f32 / 16., y - dy as f32 / 16., z]
                },
                |i, q, tri, b, vertex_q| {
                    if q <= depth[i] {
                        return;
                    }
                    let weights: Point = std::array::from_fn(|j| b[j] * vertex_q[j] / q);
                    let interpolate = |f: fn(Vertex) -> Point| -> Point {
                        std::array::from_fn(|k| dot(weights, tri.map(|v| f(v)[k])))
                    };
                    let p = interpolate(|v| v.p);
                    let mut col = m.color;
                    if let Some((tw, th, data)) = &m.tex {
                        let uv = std::array::from_fn(|k| dot(weights, tri.map(|v| v.uv[k])));
                        let pixel = filtered_texel(data, *tw, *th, uv);
                        if m.lit && pixel[3] < 40. {
                            return;
                        }
                        let alpha = if m.paint { pixel[3] / 255. } else { 1. };
                        for k in 0..3 {
                            col[k] += (pixel[k] - col[k]) * alpha
                        }
                    }
                    let n = unit(interpolate(|v| v.n));
                    let view = unit(sub(cam, p));
                    let pos = sub(p, floor.center).map(|v| v / floor.span.max(0.1));
                    let background = opaque.as_ref().map_or([0.; 3], |v| v[i]);
                    let visibility = dot(weights, tri.map(|v| v.visibility)).clamp(0., 1.);
                    target[i] = lighting(
                        m,
                        col,
                        n,
                        view,
                        pos,
                        p[2] / floor.span.max(0.1),
                        &lights,
                        background,
                        visibility,
                        std::array::from_fn(|k| {
                            dot(weights, tri.map(|v| v.light[k] as f32)) / 255.
                        }),
                    );
                    depth[i] = q;
                },
            );
        }
        for (s, t) in sum.iter_mut().zip(&target) {
            for k in 0..3 {
                s[k] += t[k];
            }
        }
    }

    let mut out = Vec::with_capacity(w * h * 3);
    for (i, rgb) in sum.into_iter().enumerate() {
        let hash = (i as u32).wrapping_mul(2654435761);
        let noise = ((hash ^ (hash >> 16)).wrapping_mul(0x85ebca6b) >> 24) as f32 / 256.;
        out.extend(rgb.map(|v| (v / PART_SAMPLES.len() as f32 + noise) as u8));
    }
    out
}

fn accumulate(sum: &mut [Point], img: &[Point], depth: &[f32], depth_scale: f32) {
    // Paired samples cancel the slope of flat panels. Fade out large depth
    // discontinuities so foreground parts don't darken distant surfaces.
    let offsets = [
        (4, 0),
        (0, 4),
        (7, 7),
        (-7, 7),
        (23, 0),
        (0, 23),
        (36, 36),
        (-36, 36),
    ];
    for (i, rgb) in img.iter().enumerate() {
        let mut shade = 1.;
        if depth[i] > 0. && (36..W - 36).contains(&(i % W)) && (36..H - 36).contains(&(i / W)) {
            let mut occlusion = 0.;
            for (dx, dy) in offsets {
                let offset = (dy * W as i32 + dx).unsigned_abs() as usize;
                let slope = |q: f32| {
                    let dz = (q - depth[i]) * depth_scale;
                    let r2 = (dx * dx + dy * dy) as f32;
                    dz / (dz * dz + r2).sqrt() * (1. - dz.abs() / 190.).max(0.)
                };
                occlusion += (slope(depth[i + offset]) + slope(depth[i - offset])).max(0.);
            }
            shade -= (occlusion * 0.076).min(0.62);
        }
        for k in 0..3 {
            sum[i][k] += rgb[k] * shade;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn highlight_rolloff_keeps_paint_channel_ratios() {
        let [r, g, b] = tone_map([0., 200., 400.]);
        assert_eq!(r, 0.);
        assert!(b < 255. && b > 230.);
        assert_eq!(g * 2., b);
    }
    #[test]
    fn aircraft_paint_is_matte_but_glass_is_unchanged() {
        let make = |name: &str, flying| {
            material(
                &Shader {
                    name: Some(name.into()),
                    ..Default::default()
                },
                &HashMap::new(),
                &("606060".into(), "ffffff".into()),
                flying,
                None,
                None,
            )
        };
        let plane = make("vehicle_paint1", true);
        let car = make("vehicle_paint1", false);
        assert_eq!(plane.color, car.color);
        assert!(plane.gloss < 0.1 && car.gloss > 0.7);
        assert_eq!(
            make("vehicle_glass", true).gloss,
            make("vehicle_glass", false).gloss
        );
    }

    #[test]
    fn overhead_mesh_blocks_light_unless_it_is_glass() {
        let mut body = triangle(0., 0.);
        let mut roof = triangle(0., 1.);
        roof.mat = 1;
        for v in &mut roof.verts {
            v.p = [v.p[0] * 100., v.p[1] * 100. - 5., 1.];
        }
        body.verts.truncate(3);
        // The receiver must be horizontal to match its upward normals.
        body.verts[2].p[2] = 0.;
        let mut draws = [body, roof];
        let mut mats = std::array::from_fn::<_, 2, _>(|_| {
            material(
                &Shader::default(),
                &HashMap::new(),
                &Default::default(),
                false,
                None,
                None,
            )
        });
        bake_visibility(&mut draws, &mats);
        assert!(draws[0].verts[0].visibility < 0.15);
        mats[1].glass = true;
        bake_visibility(&mut draws, &mats);
        assert!(draws[0].verts[0].visibility > 0.98);
    }
    #[test]
    fn glass_preserves_cabin_contrast_and_reflects_at_grazing_angles() {
        let dark = [0.; 3];
        let cabin = [100.; 3];
        assert_eq!(glazing(dark, dark, 1., false), dark);
        let outer = glazing(cabin, dark, 1., false);
        let inner = glazing(cabin, dark, 1., true);
        assert!(outer.iter().all(|v| (80.0..=84.0).contains(v)));
        assert!(inner[2] > outer[2]);
        assert!(glazing(dark, cabin, 0.05, false)[0] > glazing(dark, cabin, 1., false)[0]);
    }

    #[test]
    fn softbox_reflection_depends_on_position_and_direction() {
        let light = Softbox::new([1., 0., 0.], 1., 0.1, [100.; 3]);
        let ray = [1., 0., 0.];
        assert!(light.sample([0.; 3], ray, 0.02) > 0.99);
        assert!(light.sample([0., 0., 0.3], ray, 0.02) < 0.05);
        assert_eq!(light.sample([0.; 3], [-1., 0., 0.], 0.02), 0.);
    }
    #[test]
    fn texture_blends_between_texels_and_across_wrap() {
        let data = [0, 0, 0, 0, 200, 80, 40, 255];
        assert_eq!(
            filtered_texel(&data, 2, 1, [0.75, 0.5]),
            [200., 80., 40., 255.]
        );
        for u in [-1., 0., 0.5, 1.] {
            assert_eq!(
                filtered_texel(&data, 2, 1, [u, 0.5]),
                [100., 40., 20., 127.5]
            );
        }
    }
    #[test]
    fn sloping_silhouette_has_partial_coverage() {
        let d = triangle(0., 0.);
        let mut hits = [0; 9];
        for (dx, dy) in SAMPLES {
            raster(
                &d,
                3,
                3,
                Cull::None,
                |[x, y, z]| [x * 4. + 1. - dx as f32 / 16., y * 10. - dy as f32 / 16., z],
                |i, _, _, _, _| hits[i] += 1,
            );
        }
        assert_eq!(hits[1], 4);
        assert!(hits[4] > 4 && hits[4] < 8);
        assert_eq!(hits[6], 0);
    }
    fn triangle(y: f32, z: f32) -> Draw {
        Draw {
            verts: [
                [-0.2, y, z],
                [0.2, y, z],
                [0., y + 0.2, z + 0.2],
                [0., y, -5.],
            ]
            .map(|p| Vertex {
                dirt_uv: [0.; 2],
                tangent: [0.; 4],
                light: [255; 5],
                visibility: 1.,
                p,
                n: [0., 0., 1.],
                uv: [0.; 2],
            })
            .to_vec(),
            faces: vec![[0, 1, 2]],
            mat: 0,
        }
    }
    #[test]
    fn a_tall_mast_does_not_sink_the_hull() {
        let mut draws = [triangle(0., 0.), triangle(10., 20.)];
        ground(&mut draws, &[], "boat");
        assert!((draws[0].verts[0].p[2] + 0.51).abs() < 0.001);
    }
    #[test]
    fn settles_both_axles_and_ignores_unused_vertices() {
        let mut draws = [triangle(-1., 0.2), triangle(1., 0.4)];
        let mats = [Material {
            tire: true,
            glass: false,
            mirror: false,
            inner: false,
            paint: false,
            gloss: 0.,
            tex: None,
            color: [0.; 3],
            uses_livery_uv: false,
            body_atlas: false,
            trim_metal: None,
            pearl: None,
            lit: false,
        }];
        ground(&mut draws, &mats, "bike");
        for d in &draws {
            assert!(bounds(points(d)).0[2].abs() < 0.00001);
            assert!((dot(d.verts[0].n, d.verts[0].n) - 1.).abs() < 0.00001);
        }
    }
    #[test]
    fn shadow_follows_the_mesh_instead_of_the_frame_center() {
        let d = triangle(0., 0.);
        let mats = [Material {
            tire: false,
            glass: false,
            mirror: false,
            inner: false,
            paint: false,
            gloss: 0.,
            tex: None,
            color: [0.; 3],
            uses_livery_uv: false,
            body_atlas: false,
            trim_metal: None,
            pearl: None,
            lit: false,
        }];
        let floor = Floor::new(&[d], &mats);
        assert!(floor.shade([0., 0.004, 0.]) < 0.55);
        assert!(floor.shade([0.15, 0.18, 0.]) > 0.95);
    }

    #[test]
    fn studio_culls_backfacing_triangles() {
        let make = |faces: Vec<[usize; 3]>| {
            let verts = [[-1., 0., 0.], [1., 0., 0.], [0., 0., 1.]]
                .map(|p| Vertex {
                    dirt_uv: [0.; 2],
                    tangent: [0.; 4],
                    light: [255; 5],
                    visibility: 1.,
                    p,
                    n: [0., 1., 0.],
                    uv: [0.; 2],
                })
                .to_vec();
            Draw { verts, faces, mat: 0 }
        };
        let mats = [Material {
            tire: false,
            glass: false,
            mirror: false,
            inner: false,
            paint: false,
            gloss: 0.,
            tex: None,
            color: [220., 40., 40.],
            uses_livery_uv: false,
            body_atlas: false,
            trim_metal: None,
            pearl: None,
            lit: false,
        }];
        // Camera at angle=0 looks from +Y toward -Y:
        // (p1 - p0) x (p2 - p0) = [2,0,0] x [1,0,1] = [0,-2,0] (away from camera, backfacing).
        let back = make(vec![[0, 1, 2]]);
        // Reversed winding [0, 2, 1] has normal [0, +2, 0] (toward camera, front-facing).
        let front = make(vec![[0, 2, 1]]);
        let floor_back = Floor::new(&[back], &mats);
        let floor_front = Floor::new(&[front], &mats);
        let back_img = render_part(&[make(vec![[0, 1, 2]])], &mats, 0., 64, 64, &floor_back);
        let front_img = render_part(&[make(vec![[0, 2, 1]])], &mats, 0., 64, 64, &floor_front);
        let center = (32 * 64 + 32) * 3;
        // Front-facing red triangle renders warm/red; back-facing is culled to cool grey background.
        assert!(front_img[center] > front_img[center + 2] + 20);
        assert!(back_img[center + 2] >= back_img[center]);
    }
}
