//! Tells whether a point is close to any point of a large group.
use super::signals::Point;
use std::collections::{HashMap, HashSet};

pub(super) struct Near {
    reach: f32,
    low: Point,
    high: Point,
    cells: HashMap<[i32; 3], Vec<Point>>,
}

impl Near {
    pub(super) fn new(points: impl IntoIterator<Item = Point>, reach: f32) -> Self {
        let mut near = Self { reach, low: [f32::INFINITY; 3], high: [f32::NEG_INFINITY; 3], cells: HashMap::new() };
        // Neighbouring triangles share their corners.
        let mut seen = HashSet::new();
        for p in points.into_iter().filter(|p| seen.insert(p.map(f32::to_bits))) {
            for k in 0..3 {
                near.low[k] = near.low[k].min(p[k]);
                near.high[k] = near.high[k].max(p[k]);
            }
            near.cells.entry(near.cell(p)).or_default().push(p);
        }
        near
    }

    /// A little larger than the reach, so that rounding can't hide a neighbour.
    fn cell(&self, p: Point) -> [i32; 3] {
        p.map(|x| (f64::from(x) / (1.01 * f64::from(self.reach))).floor() as i32)
    }

    /// Whether a point less than the reach away from `p` passes the test.
    pub(super) fn any(&self, p: Point, test: impl Fn(Point) -> bool) -> bool {
        let far = 1.01 * self.reach;
        if (0..3).any(|k| p[k] < self.low[k] - far || p[k] > self.high[k] + far) {
            return false;
        }
        let [x, y, z] = self.cell(p);
        let around = |i: i32| i.saturating_sub(1)..=i.saturating_add(1);
        around(x).any(|x| {
            around(y).any(|y| {
                around(z).any(|z| {
                    self.cells.get(&[x, y, z]).is_some_and(|c| c.iter().any(|&q| super::signals::gap(p, q) < self.reach && test(q)))
                })
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::signals::gap;
    use super::*;

    #[test]
    fn finds_the_same_neighbours_as_a_full_search() {
        let mut state = 3u64;
        let mut point = || [0; 3].map(|_| {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (state >> 40) as f32 / (1u64 << 24) as f32 * 2. - 1.
        });
        let points: Vec<Point> = (0..300).map(|_| point()).collect();
        for reach in [0.05, 0.25] {
            let near = Near::new(points.iter().copied(), reach);
            for _ in 0..500 {
                let p = point();
                assert_eq!(near.any(p, |q| q[0] > 0.), points.iter().any(|&q| q[0] > 0. && gap(p, q) < reach));
            }
        }
        assert!(!Near::new([], 1.).any([0.; 3], |_| true));
    }
}
