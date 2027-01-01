//! Candidate triangles projected onto the width and height of the vehicle.
use crate::skeleton::derive::Face;

/// Indices into an unchanged mesh. A lamp can keep this beside its faces without copying them.
pub(super) struct FaceGrid {
    side: usize,
    low: [f64; 2],
    high: [f64; 2],
    scale: [f64; 2],
    cells: Vec<Vec<usize>>,
    wide: Vec<usize>,
}

impl FaceGrid {
    pub(super) fn new(faces: &[Face]) -> Self {
        // Aim for one triangle per cell on small covers, up to a 32 by 32 grid.
        let side = (faces.len() as f64).sqrt().ceil().clamp(1., 32.) as usize;
        let edge = |start, pick: fn(f64, f64) -> f64| {
            [0, 2].map(|k| faces.iter().flatten().map(|p| p[k]).fold(start, pick))
        };
        let low = edge(f64::INFINITY, f64::min);
        let high = edge(f64::NEG_INFINITY, f64::max);
        let scale = [0, 1].map(|k| if high[k] > low[k] { side as f64 / (high[k] - low[k]) } else { 0. });
        let mut grid = Self { side, low, high, scale, cells: vec![vec![]; side * side], wide: vec![] };
        for (i, face) in faces.iter().enumerate() {
            let [a, b, c] = face.map(|p| grid.cell(p));
            let span = |k: usize| a[k].min(b[k]).min(c[k])..=a[k].max(b[k]).max(c[k]);
            let (xs, zs) = (span(0), span(1));
            // Bound memory for long triangles that cross most of the cover.
            if xs.clone().count() * zs.clone().count() > 32 {
                grid.wide.push(i);
                continue;
            }
            for z in zs {
                for x in xs.clone() {
                    grid.cells[z * side + x].push(i);
                }
            }
        }
        grid
    }

    // The upper edge belongs to the last cell, for both triangle corners and samples.
    fn cell(&self, p: [f64; 3]) -> [usize; 2] {
        [0, 1].map(|k| (((p[2 * k] - self.low[k]) * self.scale[k]) as usize).min(self.side - 1))
    }

    /// From a point on the cover the view can fall by up to `drop` metres before hitting
    /// a lamp. Faces spanning several rows may repeat, so use this for existence or minimum depth.
    pub(super) fn near<'a>(
        &'a self, faces: &'a [Face], p: [f32; 3], drop: f64,
    ) -> impl Iterator<Item = &'a Face> + 'a {
        let p = p.map(f64::from);
        let bottom = p[2] - drop;
        let inside = self.low[0] <= p[0] && p[0] <= self.high[0] && self.low[1] <= p[2] && bottom <= self.high[1];
        inside.then(move || {
            let [x, top] = self.cell(p);
            let first = if drop == 0. { top } else { self.cell([p[0], p[1], bottom])[1] };
            (first..=top).flat_map(move |z| &self.cells[z * self.side + x])
                .chain(&self.wide).map(move |&i| &faces[i])
        }).into_iter().flatten()
    }
}
