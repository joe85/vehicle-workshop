use std::f32::consts::TAU;

pub type Point = [f32; 3];
pub fn distance(a: Point, b: Point) -> f32 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt()
}

pub struct Rng(pub u32);
impl Rng {
    pub fn unit(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / 16777216.
    }
    pub fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.unit()
    }
}

#[derive(Default)]
pub struct Mesh {
    pub pos: Vec<Point>,
    pub normals: Vec<u32>,
    pub uv: Vec<[f32; 2]>,
    pub tris: Vec<[usize; 3]>,
}
const AXES: [Point; 6] = [
    [1., 0., 0.],
    [0., 1., 0.],
    [-1., 0., 0.],
    [0., -1., 0.],
    [0., 0., 1.],
    [0., 0., -1.],
];
impl Mesh {
    pub fn vert(&mut self, p: Point, n: Point, color: usize) {
        self.pos.push(p);
        let (x, y) = rageconv::geometry::formats::oct_encode(n.map(f64::from));
        let code = |v: f64| ((v + 1.) * 511.5).round() as u32;
        self.normals.push(code(x) | (code(y) << 10) | 0x80000000);
        self.uv.push([[0.5, 0.9], [0.7, 0.9], [0.7, 0.5]][color]);
    }
    fn facets(&mut self) {
        let b = self.pos.len() - 6;
        for i in 0..4 {
            let j = (i + 1) % 4;
            self.tris
                .extend([[b + i, b + j, b + 4], [b + j, b + i, b + 5]])
        }
    }
    pub fn crystal(&mut self, [x, y, z]: Point, r: f32, h: f32, color: usize) {
        for [a, b, c] in AXES {
            self.vert([x + r * a, y + r * b, z + h * c], [a, b, c], color)
        }
        self.facets();
    }
    pub fn wheel(&mut self, [x, y, z]: Point, layer: usize) {
        let x = x + 0.12f32.copysign(x);
        for (r, n) in [(z + 0.278, 95), (0.24, 75), (0.055, 15)] {
            for i in 0..n {
                let a = TAU * (i as f32 + layer as f32 / 3.) / n as f32;
                self.crystal(
                    [x, y + r * a.sin(), z + r * a.cos()],
                    0.011,
                    0.012,
                    layer % 2,
                );
            }
        }
        for i in 0..45 {
            let a = (i % 5) as f32 * TAU / 5. + layer as f32 * 0.02;
            let r = 0.052 + 0.021 * (i / 5) as f32;
            self.crystal([x, y + r * a.sin(), z + r * a.cos()], 0.009, 0.011, 0);
        }
    }
    fn arc(&mut self, rng: &mut Rng, path: &[Point], radius: f32, taper: bool) {
        let mut pts = vec![];
        for pair in path.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let steps = (distance(a, b) / 0.14).ceil() as usize;
            for i in 0..steps {
                let mut p = [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * i as f32 / steps as f32);
                if i > 0 {
                    p[0] += rng.range(-0.04, 0.04);
                    p[1] += rng.range(-0.04, 0.04)
                }
                pts.push(p);
            }
        }
        pts.push(*path.last().unwrap());
        let base = self.pos.len();
        for (i, &[x, y, z]) in pts.iter().enumerate() {
            let mut w = radius * rng.range(0.78, 1.16);
            if taper {
                w *= 1. - 0.89 * i as f32 / (pts.len() - 1) as f32
            }
            for j in 0..7 {
                let (s, c) = (TAU * j as f32 / 7.).sin_cos();
                self.vert([x + w * c, y + w * s, z - 12.], [c, s, 0.], 0);
                if i > 0 {
                    let a = base + (i - 1) * 7;
                    let (u, v) = (a + j, a + (j + 1) % 7);
                    self.tris.extend([[u, v, v + 7], [u, v + 7, u + 7]]);
                }
            }
        }
    }
}
pub fn lightning() -> Mesh {
    let mut m = Mesh::default();
    let mut rng = Rng(317);
    let trunk = [
        [0., 0., -0.12],
        [-0.14, 0.08, 0.65],
        [0.16, 0.05, 1.38],
        [-0.31, -0.04, 2.01],
        [0.09, 0.2, 2.44],
        [-0.66, 0.29, 3.38],
        [-0.37, 0.06, 3.96],
        [-1.01, -0.32, 4.74],
        [-0.16, -0.19, 5.6],
        [-0.31, 0.18, 6.4],
        [0.82, 0.5, 7.71],
        [0.23, 0.68, 8.36],
        [0.93, 0.11, 9.8],
        [-0.68, -0.35, 11.55],
        [-0.24, 0.12, 13.4],
        [-1.9, 0.5, 16.],
        [-1.21, 0.37, 17.2],
        [-2.5, 0.16, 19.4],
        [-0.47, -0.6, 22.],
        [-0.98, 0., 24.],
    ];
    m.arc(&mut rng, &trunk, 0.044, false);
    for (idx, side) in [
        (4, 1.),
        (5, -1.),
        (7, -1.),
        (8, 1.),
        (10, 1.),
        (12, -1.),
        (14, 1.),
        (16, -1.),
        (18, 1.),
    ] {
        let mut branch = vec![trunk[idx]];
        while branch.len() < 10 {
            let [x, y, z] = *branch.last().unwrap();
            if z <= 0.1 {
                break;
            }
            branch.push([
                x + side * rng.range(-0.26, 0.81),
                y + rng.range(-0.56, 0.56),
                (z - rng.range(0.19, 0.84)).max(0.04),
            ]);
        }
        m.arc(&mut rng, &branch, 0.022, true);
        for &[x, y, z] in branch[1..branch.len() - 1].iter().step_by(3) {
            if z > 0.9 {
                m.arc(
                    &mut rng,
                    &[
                        [x, y, z],
                        [x - 0.24 * side, y + 0.09, z - 0.36],
                        [x - 0.11 * side, y + 0.36, z - 0.6],
                        [x - 0.43 * side, y + 0.29, z - 0.91],
                    ],
                    0.009,
                    true,
                )
            }
        }
    }
    m
}
pub fn embers() -> Mesh {
    let mut m = Mesh::default();
    let mut rng = Rng(210);
    for i in 0..1250 {
        let (y, x) = rng.range(0., TAU).sin_cos();
        let (s, c) = rng.range(0.06, 1.4).sin_cos();
        let (r, w, h) = if i < 400 {
            (
                rng.range(0.32, 3.55),
                rng.range(0.004, 0.023),
                rng.range(0.06, 0.37),
            )
        } else {
            let w = rng.range(0.013, 0.065);
            (rng.range(0.15, 1.14), w, 2. * w)
        };
        for [u, v, t] in AXES {
            let d = r + h * t;
            let p = c * d - s * w * v;
            m.vert(
                [
                    p * x - w * u * y,
                    p * y + w * u * x,
                    (d * s + w * v * c) * 0.62,
                ],
                [-c * x, -c * y, -s],
                0,
            );
        }
        m.facets();
    }
    m
}
pub fn shaft(layer: u32) -> Mesh {
    let mut m = Mesh::default();
    let mut rng = Rng(888 + layer);
    for _ in 0..820 {
        let (s, c) = rng.range(0., TAU).sin_cos();
        let r = rng.unit().sqrt();
        let p = [1.18 * c * r, 2.48 * s * r, rng.range(-0.29, 1.98)];
        let size = rng.range(0.005, 0.015);
        m.crystal(
            p,
            size,
            size * rng.range(1., 2.),
            usize::from(rng.unit() > 0.5),
        );
    }
    for _ in 0..58 {
        let h = rng.range(0.31, 1.46);
        let p = [rng.range(-1.02, 1.02), rng.range(-2.28, 2.28), h - 0.28];
        m.crystal(p, 0.005, h, 1);
        m.crystal(p, 0.002, h * 0.72, 0);
    }
    m
}
