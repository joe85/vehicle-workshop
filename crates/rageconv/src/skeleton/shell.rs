//! The outside of a car as people see it from all around, to tell how deep a point lies inside.
use super::derive::{cross, Face};

type Point = [f64; 3];

/// Directions around the car, and their heights above the ground (degrees).
const AROUND: usize = 12;
const HEIGHTS: [f64; 4] = [0., 15., 35., 60.];
/// Size of a cell in the picture of one direction (metres).
const CELL: f64 = 0.01;
/// The core of a light is about this large (metres). Narrow gaps between panels do not show it.
const CORE: f64 = 0.02;
const NOTHING: f32 = f32::NEG_INFINITY;

fn dot(a: Point, b: Point) -> f64 {
    (0..3).map(|k| a[k] * b[k]).sum()
}

/// The car from one direction. Every cell has the height of the outermost surface towards the viewer.
struct View {
    towards: Point,
    axes: [Point; 2],
    low: [i64; 2],
    size: [usize; 2],
    heights: Vec<f32>,
}

impl View {
    /// `normals` are those of the faces.
    fn new(faces: &[Face], normals: &[Point], around: f64, height: f64) -> Self {
        let ((sin, cos), (up, level)) = (around.sin_cos(), height.sin_cos());
        let towards = [sin * level, cos * level, up];
        let axes = [[cos, -sin, 0.], [-sin * up, -cos * up, level]];
        let place = |p: Point| axes.map(|a| dot(p, a) / CELL);
        let mut range = [[f64::INFINITY, f64::NEG_INFINITY]; 2];
        for q in faces.iter().flatten().map(|&p| place(p)) {
            (0..2).for_each(|k| range[k] = [range[k][0].min(q[k]), range[k][1].max(q[k])]);
        }
        let low = range.map(|r| if r[0].is_finite() { r[0].floor() as i64 } else { 0 });
        let size = [0, 1].map(|k| if range[k][0].is_finite() { (range[k][1].ceil() as i64 - low[k] + 1) as usize } else { 0 });
        let mut view = Self { towards, axes, low, size, heights: vec![NOTHING; size[0] * size[1]] };
        for (face, &normal) in faces.iter().zip(normals) {
            // The backs of surfaces are not drawn.
            if dot(normal, towards) > 0. {
                view.draw(face.map(place), face.map(|p| dot(p, towards)));
            }
        }
        view
    }

    fn draw(&mut self, [a, b, c]: [[f64; 2]; 3], heights: [f64; 3]) {
        let cells = |k: usize| {
            let (lo, hi) = (a[k].min(b[k]).min(c[k]), a[k].max(b[k]).max(c[k]));
            lo.ceil() as i64..=hi.floor() as i64
        };
        // Most triangles of a detailed car lie between the middles of the cells.
        let (columns, rows) = (cells(0), cells(1));
        if columns.is_empty() || rows.is_empty() {
            return;
        }
        let area = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
        if area.abs() < 1e-12 {
            return;
        }
        for y in rows {
            for x in columns.clone() {
                let (dx, dy) = (x as f64 - a[0], y as f64 - a[1]);
                let u = (dx * (c[1] - a[1]) - (c[0] - a[0]) * dy) / area;
                let v = ((b[0] - a[0]) * dy - dx * (b[1] - a[1])) / area;
                if u >= 0. && v >= 0. && u + v <= 1. {
                    let height = heights[0] + u * (heights[1] - heights[0]) + v * (heights[2] - heights[0]);
                    let cell = (y - self.low[1]) as usize * self.size[0] + (x - self.low[0]) as usize;
                    self.heights[cell] = self.heights[cell].max(height as f32);
                }
            }
        }
    }

    /// Depth of `p` below the surface that covers it, `aside` metres next to it in the picture.
    fn depth(&self, p: Point, aside: [f64; 2]) -> f64 {
        let cell = [0, 1].map(|k| ((dot(p, self.axes[k]) + aside[k]) / CELL).round() as i64 - self.low[k]);
        let inside = (0..2).all(|k| (0..self.size[k] as i64).contains(&cell[k]));
        let height = if inside { self.heights[cell[1] as usize * self.size[0] + cell[0] as usize] } else { NOTHING };
        f64::from(height) - dot(p, self.towards)
    }
}

pub(super) struct Shell(Vec<View>);

impl Shell {
    /// `faces` are the surfaces that nobody can see through.
    pub(super) fn new(faces: &[Face]) -> Self {
        let step = std::f64::consts::TAU / AROUND as f64;
        // The same triangles are projected from every direction. Only their facing changes.
        let normals: Vec<Point> = faces.iter().map(|[a, b, c]| {
            cross([0, 1, 2].map(|k| b[k] - a[k]), [0, 1, 2].map(|k| c[k] - a[k]))
        }).collect();
        let normals = normals.as_slice();
        let row = |height: f64| (0..AROUND).map(move |i| View::new(faces, normals, i as f64 * step, height.to_radians()));
        // On large shells build one row per height in parallel, keeping the original view order.
        if faces.len() < 4096 || std::thread::available_parallelism().map_or(1, usize::from) < HEIGHTS.len() {
            return Self(HEIGHTS.into_iter().flat_map(row).collect());
        }
        std::thread::scope(|scope| {
            let workers: Vec<_> = HEIGHTS[1..].iter().map(|&h| scope.spawn(move || row(h).collect::<Vec<_>>())).collect();
            let mut views: Vec<_> = row(HEIGHTS[0]).collect();
            for worker in workers {
                views.extend(worker.join().unwrap_or_else(|e| std::panic::resume_unwind(e)));
            }
            Self(views)
        })
    }

    /// Share of the views in which less than `depth` metres of the car cover a light at `p`.
    pub(super) fn shows(&self, p: Point, depth: f64) -> f64 {
        let asides = || [-CORE, 0., CORE].into_iter().flat_map(|x| [-CORE, 0., CORE].map(|y| [x, y]));
        let open: usize = self.0.iter().map(|v| asides().filter(|&a| v.depth(p, a) < depth).count()).sum();
        open as f64 / (self.0.len() * asides().count()) as f64
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A box from `lo` to `hi` without some sides: (axis, whether it is the one at `hi`).
    pub(crate) fn solid(lo: Point, hi: Point, without: &[(usize, bool)]) -> Vec<Face> {
        let mut faces = vec![];
        for axis in 0..3 {
            for up in [false, true] {
                if without.contains(&(axis, up)) {
                    continue;
                }
                let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                let corner = |s: bool, t: bool| {
                    let mut p = [0.; 3];
                    p[axis] = if up { hi[axis] } else { lo[axis] };
                    p[u] = if s { hi[u] } else { lo[u] };
                    p[v] = if t { hi[v] } else { lo[v] };
                    p
                };
                let q = [corner(false, false), corner(true, false), corner(true, true), corner(false, true)];
                let q = if up { q } else { [q[3], q[2], q[1], q[0]] };
                faces.extend([[q[0], q[1], q[2]], [q[0], q[2], q[3]]]);
            }
        }
        faces
    }

    #[test]
    fn only_deep_points_are_hidden_from_all_sides() {
        let shell = Shell::new(&solid([-0.9, -2.3, -0.2], [0.9, 2.3, 0.8], &[]));
        assert_eq!(shell.shows([0.5, -1.9, 0.3], 0.25), 0.);
        assert!(shell.shows([0.5, -2.2, 0.3], 0.25) > 0.1);
        assert_eq!(shell.shows([0.5, -2.2, 0.3], 0.05), 0.);
        assert_eq!(Shell::new(&[]).shows([0.; 3], 0.1), 1.);
    }

    #[test]
    fn open_sides_show_the_inside() {
        let shell = Shell::new(&solid([-0.9, -2.3, -0.2], [0.9, 2.3, 0.8], &[(1, false)]));
        assert!(shell.shows([0., -1.9, 0.3], 0.25) > 0.05);
        // Deep inside, only the view straight through the opening is left.
        assert!(shell.shows([0., 1., 0.3], 0.25) < 0.03);
    }
}
