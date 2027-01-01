//! Finds the triangles in front of and behind a place without a look at every triangle of the car.
use super::signals::Point;
use std::collections::BTreeMap;

/// Side of the squares (metres). Detailed lamps have thousands of triangles in a few centimetres.
const SIDE: f32 = 0.005;

fn square(v: f32) -> i32 {
    (v / SIDE).floor() as i32
}

/// Triangles sorted into squares of x and z, as the car is seen from behind. Only squares with a place that is looked up
/// later are kept.
pub(super) struct Squares<'a, T>(BTreeMap<[i32; 2], Vec<(Extent, &'a T)>>);

/// Lowest and highest x, then the same for z.
type Extent = [[f32; 2]; 2];

/// Slack for rounding in the exact test that follows (metres).
const SLACK: f32 = 0.0001;

impl<'a, T> Squares<'a, T> {
    /// Triangles that end up to `reach` beside a square are in it too.
    pub(super) fn new(
        places: impl IntoIterator<Item = Point>,
        faces: impl IntoIterator<Item = &'a T>,
        corners: impl Fn(&T) -> &[Point; 3],
        reach: f32,
    ) -> Self {
        let mut squares: BTreeMap<_, Vec<(Extent, &T)>> = places.into_iter().map(|p| (Self::key(p), vec![])).collect();
        for face in faces {
            let extent = [0, 2].map(|k| {
                let range = corners(face).iter().map(|p| p[k]);
                let low = range.clone().fold(f32::INFINITY, f32::min) - reach;
                [low, range.fold(f32::NEG_INFINITY, f32::max) + reach]
            });
            let [x, z] = extent.map(|range| range.map(square));
            let columns = squares.range_mut([x[0], i32::MIN]..=[x[1], i32::MAX]);
            columns.filter(|(at, _)| (z[0]..=z[1]).contains(&at[1])).for_each(|(_, list)| list.push((extent, face)));
        }
        Self(squares)
    }

    fn key(place: Point) -> [i32; 2] {
        [square(place[0]), square(place[2])]
    }

    /// The triangles that can cover one of the places, in their old order.
    pub(super) fn at(&self, place: Point) -> impl Iterator<Item = &'a T> + '_ {
        let over = move |[x, z]: &Extent| {
            (place[0] >= x[0] - SLACK) & (place[0] <= x[1] + SLACK) & (place[2] >= z[0] - SLACK) & (place[2] <= z[1] + SLACK)
        };
        self.0.get(&Self::key(place)).into_iter().flatten().filter(move |(extent, _)| over(extent)).map(|x| x.1)
    }
}

pub(super) fn middle(corners: &[Point; 3]) -> Point {
    [0, 1, 2].map(|k| corners.iter().map(|p| p[k]).sum::<f32>() / 3.)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_gets_the_triangles_over_it_in_their_order() {
        let face = |x: f32, z: f32, size: f32| [[x, 0., z], [x + size, 0., z], [x, 1., z + size]];
        let faces = [face(-1., -1., 3.), face(0.5, 0.5, 0.01), face(0.5, 5., 0.01), face(0.4, 0.4, 0.2)];
        let place = [0.505, 7., 0.505];
        let squares = Squares::new([place, [9.; 3]], &faces, |f| f, 0.);
        let found: Vec<_> = squares.at(place).map(|f| f[0][0]).collect();
        assert_eq!(found, [-1., 0.5, 0.4]);
        assert!(squares.at([9.; 3]).next().is_none() && squares.at([-3.; 3]).next().is_none());
        // Just beside the square.
        let place = [0.51999, 7., 0.505];
        let near = [face(0.5201, 0.5, 0.01)];
        assert_eq!([0., 0.0002].map(|reach| Squares::new([place], &near, |f| f, reach).at(place).count()), [0, 1]);
    }
}
