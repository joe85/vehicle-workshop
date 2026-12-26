//! Find places for lights where nobody sees the light itself.
//!
//! In GTA VI a lamp glows evenly with the light of its joint, wherever that light is. The light also has a bright core
//! of its own, which shows as a dot on the lamp or, up to 13 cm deep, right through the bodywork. Lights that were
//! 15 cm deep did not show in the game. So the best place is well inside the car.
use super::derive::{cross, first_hit, length, Face};
use super::shell::Shell;

type Point = [f64; 3];

/// Share of the views that may still see a hidden light, through gaps or a window.
const LEAK: f64 = 0.02;

/// Where to look for a place (metres): the wanted depths, best first, and a grid around the lamp.
struct Search {
    depths: &'static [f64],
    reach: f64,
    step: f64,
}

/// Well inside the car.
const DEEP: Search = Search { depths: &[0.3, 0.2, 0.15], reach: 0.7, step: 0.05 };
/// Inside a thin part such as a mirror or a spoiler. The small signal in a lid did not show from 1.5 cm on. The place is
/// close to the lamp, so that a core that still shows is at least on it.
const THIN: Search = Search { depths: &[0.1, 0.08, 0.06, 0.05, 0.04, 0.03, 0.02], reach: 0.12, step: 0.01 };
/// How much the game's camera looks down on a car: fall of its view per metre.
const CAMERA_SLOPE: f64 = 0.2;
/// How far a light may be from the camera's line through its lamp, best first (steps of `THIN`).
const OFF_LINE: [f64; 4] = [0.5, 1.5, 2.5, f64::INFINITY];
/// Parts this close to the light can hide it (metres).
pub(super) const COVER: f64 = 0.3;
/// Angles from the direction of a lamp at which people look at it (degrees).
const VIEWS: [f64; 3] = [30., 60., 80.];
/// A visible surface 1 cm in front of the light looks normal. At this distance it counts as much as a view of the light
/// itself (metres).
const BURNT: f64 = 0.007;
/// A surface is looked at from outside its own plane (metres).
const OFF_SURFACE: f64 = 1e-4;

fn dot(a: Point, b: Point) -> f64 {
    (0..3).map(|k| a[k] * b[k]).sum()
}

/// `a` plus `by` times `b`.
fn along(a: Point, b: Point, by: f64) -> Point {
    [0, 1, 2].map(|k| a[k] + by * b[k])
}

fn unit(a: Point) -> Option<Point> {
    let size = length(a);
    (size > 1e-12).then(|| a.map(|x| x / size))
}

/// The point of a triangle next to `p`.
pub(crate) fn closest(p: Point, &[a, b, c]: &Face) -> Point {
    let on_edge = |a: Point, b: Point| {
        let side = along(b, a, -1.);
        let t = dot(along(p, a, -1.), side) / dot(side, side).max(f64::MIN_POSITIVE);
        along(a, side, t.clamp(0., 1.))
    };
    let normal = cross(along(b, a, -1.), along(c, a, -1.));
    let inside = |a: Point, b: Point| dot(cross(along(b, a, -1.), along(p, a, -1.)), normal) >= 0.;
    if let Some(n) = unit(normal).filter(|_| inside(a, b) && inside(b, c) && inside(c, a)) {
        return along(p, n, dot(along(a, p, -1.), n));
    }
    let far = |q: &Point| length(along(*q, p, -1.));
    [(a, b), (b, c), (c, a)].map(|(a, b)| on_edge(a, b)).into_iter().min_by(|a, b| far(a).total_cmp(&far(b))).unwrap()
}

/// Directions from the lamp to the people who see it.
pub(super) fn views(dir: Point, across: Point, up: Point) -> Vec<Point> {
    let mut out = vec![dir];
    for tilt in VIEWS.map(f64::to_radians) {
        out.extend((0..8).map(|i| {
            let (sin, cos) = (f64::from(i) * std::f64::consts::FRAC_PI_4).sin_cos();
            along(along(dir.map(|x| x * tilt.cos()), across, tilt.sin() * cos), up, tilt.sin() * sin)
        }));
    }
    out
}

/// How much of a light at `p` shows: the number of views that see it, plus the brightest visible surface next to it.
pub(super) fn visible(p: Point, views: &[Point], solid: &[Face]) -> usize {
    let open = |p: Point, view: Point| first_hit(solid, p, view).is_none_or(|t| t > COVER);
    let burnt = solid.iter().filter_map(|face| {
        let normal = unit(cross(along(face[1], face[0], -1.), along(face[2], face[0], -1.)))?;
        let at = closest(p, face);
        let to_light = along(p, at, -1.);
        let far = length(to_light);
        // Light that falls on the back of a surface does not show.
        let facing = dot(to_light, normal) / far;
        let seen = || {
            let above = along(at, normal, OFF_SURFACE);
            views.iter().any(|&v| dot(v, normal) > 0. && open(above, v))
        };
        (far < BURNT && facing > 0. && seen()).then(|| facing * (BURNT / far).powi(2))
    });
    views.iter().filter(|&&v| open(p, v)).count() + burnt.fold(0., f64::max) as usize
}

/// The best place to hide the light of a lamp at `spot` in the car, or else in the part that the lamp sits on.
pub(super) fn hide(spot: Point, shell: &Shell) -> Point {
    find(spot, shell, &DEEP, |_| true).unwrap_or_else(|| hide_in_part(spot, shell))
}

/// The same for a lamp on a part that sticks out of the car. Such a part is too thin to hide the core, so it goes as
/// close as possible to the line from the game's camera through the lamp, where the glow of the lamp covers it. Without
/// any cover the light stays on the lamp.
pub(super) fn hide_in_part(spot: Point, shell: &Shell) -> Point {
    let off_line = |[x, y, z]: [i32; 3]| (f64::from(z) + CAMERA_SLOPE * f64::from(x).hypot(f64::from(y))).abs();
    OFF_LINE.iter().find_map(|&most| find(spot, shell, &THIN, |step| off_line(step) <= most)).unwrap_or(spot)
}

/// The place closest to the `spot` with the best depth, towards the middle of the car and at any height. `fits` tells
/// which steps from the spot are allowed.
fn find(
    spot: Point,
    shell: &Shell,
    &Search { depths, reach, step }: &Search,
    fits: impl Fn([i32; 3]) -> bool,
) -> Option<Point> {
    let steps = (reach / step).round() as i32;
    let mut ways: Vec<[i32; 3]> = (0..=steps)
        .flat_map(|x| (0..=steps).flat_map(move |y| (-steps..=steps).map(move |z| [x, y, z])))
        .filter(|w| w.iter().map(|k| k * k).sum::<i32>() <= steps * steps && fits(*w))
        .collect();
    ways.sort_by_key(|w| w.iter().map(|k| k * k).sum::<i32>());
    let inwards = |at: f64, by: i32| at - at.signum() * (step * f64::from(by)).min(at.abs());
    let places = || ways.iter().map(|&[x, y, z]| [inwards(spot[0], x), inwards(spot[1], y), spot[2] + step * f64::from(z)]);
    depths.iter().find_map(|&depth| places().find(|&p| shell.shows(p, depth) <= LEAK))
}

#[cfg(test)]
mod tests {
    use super::super::shell::tests::solid;
    use super::*;

    const SPOT: Point = [0.5, -2., 0.505];

    /// A square around the spot that faces backwards.
    fn wall(y: f64, size: f64) -> Vec<Face> {
        let p = |x: f64, z: f64| [SPOT[0] + x * size, y, SPOT[2] + z * size];
        vec![[p(-1., -1.), p(1., -1.), p(1., 1.)], [p(-1., -1.), p(1., 1.), p(-1., 1.)]]
    }

    #[test]
    fn the_light_goes_deep_into_the_car() {
        let (lo, hi) = ([-0.9, -2.3, -0.2], [0.9, 2.3, 0.8]);
        let spot = [0.7, -2.3, 0.5];
        let p = hide(spot, &Shell::new(&solid(lo, hi, &[])));
        assert!((0..3).all(|k| p[k] > lo[k] + 0.29 && p[k] < hi[k] - 0.29), "{p:?}");
        assert!(length(along(p, spot, -1.)) < 0.4, "{p:?}");
        // Less room is better than none.
        let p = hide([0.7, -2.3, 0.1], &Shell::new(&solid([-0.9, -2.3, 0.], [0.9, 2.3, 0.25], &[])));
        assert!((0.02..0.06).contains(&p[2]) && p[1] > -2.11, "{p:?}");
    }

    #[test]
    fn a_thin_part_hides_the_light_in_its_middle() {
        // A spoiler, and a mirror next to a door that would hide the light better.
        let spot = [0.7, -2.3, 1.1];
        let p = hide(spot, &Shell::new(&solid([-0.8, -2.3, 1.05], [0.8, -2.1, 1.15], &[])));
        assert!((1.05..1.12).contains(&p[2]) && (-2.28..-2.18).contains(&p[1]), "{p:?}");
        let mut car = solid([-0.85, -2.3, -0.2], [0.85, 2.3, 0.8], &[]);
        car.extend(solid([0.9, 0.4, 0.6], [1.1, 0.55, 0.75], &[]));
        let p = hide_in_part([1.05, 0.55, 0.68], &Shell::new(&car));
        assert!(p[0] > 0.93 && (0.43..0.52).contains(&p[1]) && (0.63..0.72).contains(&p[2]), "{p:?}");
        // The camera looks down on it, so the light has to be a little lower than the lamp to end up behind it.
        let (away, lower) = ((1.05 - p[0]).hypot(0.55 - p[1]), 0.68 - p[2]);
        assert!(away > 0.03 && (lower - CAMERA_SLOPE * away).abs() <= 0.006, "{p:?}");
    }

    #[test]
    fn without_any_cover_it_stays_on_the_lamp() {
        let spot = [0.7, -2.3, 1.1];
        assert_eq!(hide(spot, &Shell::new(&[])), spot);
    }

    #[test]
    fn it_keeps_away_from_surfaces_that_people_see() {
        // The back of the housing starts 1 mm in front of a light that is 10 mm deep, and the lamp hides neither.
        let deep = |y: f64| visible([SPOT[0], y, SPOT[2]], &views([0., -1., 0.], [1., 0., 0.], [0., 0., 1.]), &wall(-1.989, 1.));
        assert!(deep(-1.99) > 25 + 40, "{}", deep(-1.99));
        assert_eq!(deep(-1.988), 0);
    }

    #[test]
    fn the_closest_point_is_inside_on_an_edge_or_a_corner() {
        let face = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]];
        for (p, q) in [([0.2, 0.2, 0.5], [0.2, 0.2, 0.]), ([0.5, -1., 0.], [0.5, 0., 0.]), ([-1., -1., 1.], [0.; 3])] {
            assert!(length(along(closest(p, &face), q, -1.)) < 1e-12, "{p:?}");
        }
    }
}
