//! Vertex values of the windows.
//!
//! GTA V glass has one vertex colour, and only for dirt. GTA VI reads three from every window: which window it is, how
//! much it reflects, whether a face is on the outside or on the inside, and which windows share a tint in the shop. The
//! values here are those of the stock cars.
use super::front_lenses::normals;
use super::lamp_lenses::{dominant, rows3_f32, tris};
use super::recovery;
use crate::convert::signals::area;
use crate::ir::{Bone, Drawable, Geometry};
use crate::skeleton::derive::{emitter_faces, worlds_any, Face};
use crate::skeleton::lamp_light::closest;
use crate::value::{DType, NdArray};

type Piece = [[f32; 3]; 3];

/// Windows from this size on are found on joints with any name (m²). The smallest quarter windows have 0.045.
const WINDOW_AREA: f32 = 0.04;
/// Height of the middle of a window above the joint of the driver's seat (metres). That joint fixes where people sit, so
/// windows are 0.49 to 0.92 above it on every car. Lamp covers of that size and dials end at 0.41.
const WINDOW_HEIGHT: f32 = 0.45;
/// The middle of a front window is less than this behind the driver's seat, that of a rear one is more.
const PILLAR: f32 = 0.35;
/// Sides of windows point sideways more than this.
const SIDEWAYS: f32 = 0.5;
/// Glass roofs point forwards or backwards less than this. The flattest rear windows have 0.24.
const LEVEL: f32 = 0.16;
/// Eyes of the people above the joint of their seat (metres).
const EYES: f32 = 0.6;
/// Glass that is this far in front of or behind the driver's seat is outside. Dials end at 0.6, lamps start at 1.9.
const CABIN: f32 = 1.2;
/// Glass that only the people in the car see, like that of dials, faces them with this share of its surface.
const FACING: f32 = 0.9;
/// Glass this close to a lamp lies on it (metres).
const ON_LAMP: f32 = 0.003;
/// Share of a surface that counts as most of it.
const MOST: f32 = 0.5;

/// First value of glass that is no window.
const NO_WINDOW: u8 = 63;
/// How much of the reflection is blocked: almost nothing on windows.
const WINDOW_SHADE: u8 = 13;
/// Usual value of the weather channel on windows.
const WEATHER: u8 = 79;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Glass {
    /// Number of the window, and what it is.
    Window(u8, Place),
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Windscreen,
    FrontSide,
    RearScreen,
    /// Side windows of the back seats, and roofs.
    Rear,
}

/// Start of the joint name, numbers of the window on the left and on the right, place. The first match counts.
const WINDOWS: [(&str, [u8; 2], Place); 12] = [
    ("windscreen_r", [97, 98], Place::RearScreen),
    ("windscreen", [93, 94], Place::Windscreen),
    ("sunroof", [95, 95], Place::Rear),
    ("window_quarter_lf", [101, 101], Place::FrontSide),
    ("window_quarter_rf", [105, 105], Place::FrontSide),
    ("window_quarter_lr", [104, 104], Place::Rear),
    ("window_quarter_rr", [108, 108], Place::Rear),
    ("window_lf", [101, 101], Place::FrontSide),
    ("window_rf", [105, 105], Place::FrontSide),
    ("window_lr", [103, 103], Place::Rear),
    ("window_rr", [107, 107], Place::Rear),
    ("window_", [104, 108], Place::Rear),
];

impl Glass {
    /// The window with this joint name. `x` is negative on the left.
    fn named(joint: &str, x: f32) -> Option<Self> {
        let (_, numbers, place) = WINDOWS.iter().find(|(start, ..)| joint.starts_with(start))?;
        Some(Self::Window(numbers[usize::from(x > 0.)], *place))
    }

    fn colours(self, inside: bool, opacity: u8) -> [[u8; 4]; 3] {
        let side = [255, 255, 0, u8::from(inside)];
        match self {
            Self::Window(number, place) => {
                let screens = match place {
                    Place::Windscreen => [255, 255, 0],
                    Place::FrontSide => [0, 0, 1],
                    Place::RearScreen => [255, 0, 2],
                    Place::Rear => [0, 0, 3],
                };
                [[number, WINDOW_SHADE, 255, opacity], side, [WEATHER, screens[0], screens[1], screens[2]]]
            }
            Self::Other => [[NO_WINDOW, 255, 255, opacity], side, [64, 128, 0, 255]],
        }
    }
}

#[derive(Default)]
pub(super) struct WindowGlass {
    /// Where the driver sits.
    seat: Option<[f32; 3]>,
    /// The lamps of each joint, separately for the left and the right side of the car.
    lamps: Vec<Vec<Face>>,
}

/// Mean place and direction of a connected piece of glass.
struct Shape {
    area: f32,
    middle: [f32; 3],
    /// Away from the car, also for the inner side of a pane.
    direction: [f32; 3],
    /// Share of the surface that faces the eyes of the people in the car.
    facing: f32,
}

impl WindowGlass {
    pub(super) fn new(d: &Drawable, bones: &[Bone]) -> Result<Self, String> {
        let seats = ["seat_dside_f", "seat_pside_f"];
        let seat = seats.iter().find_map(|s| bones.iter().position(|b| b.name.eq_ignore_ascii_case(s)));
        let seat = match seat {
            Some(i) => Some(worlds_any(bones)?[i]).map(|w| [0, 1, 2].map(|k| w[k][3] as f32)),
            None => None,
        };
        let mut lamps = vec![];
        for (_, faces) in emitter_faces(d, bones) {
            let (left, right) = faces.into_iter().partition(|f| f.iter().map(|p| p[0]).sum::<f64>() < 0.);
            lamps.extend([left, right].into_iter().filter(|side: &Vec<Face>| !side.is_empty()));
        }
        Ok(Self { seat, lamps })
    }

    /// Whether something at `p` that points to `normal` faces away from the people in the car.
    fn faces_out(&self, p: [f32; 3], normal: [f32; 3]) -> bool {
        let height = self.seat.map_or(0., |s| s[2]);
        p[0] * normal[0] + p[1] * normal[1] + (p[2] - height) * normal[2] >= 0.
    }

    fn shape(&self, faces: &[Piece], normals: &[Piece]) -> Shape {
        let eyes = self.seat.map_or([0.; 3], |[_, y, z]| [0., y, z + EYES]);
        let (mut total, mut facing) = (0., 0.);
        let (mut middle, mut direction) = ([0.; 3], [0.; 3]);
        for (face, normal) in faces.iter().zip(normals) {
            let mean = |of: &Piece| [0, 1, 2].map(|k| of.iter().map(|v| v[k]).sum::<f32>() / 3.);
            let (at, normal, size) = (mean(face), mean(normal), area(*face));
            let outwards = self.faces_out(at, normal);
            total += size;
            facing += if (0..3).map(|k| normal[k] * (eyes[k] - at[k])).sum::<f32>() > 0. { size } else { 0. };
            for k in 0..3 {
                middle[k] += size * at[k];
                direction[k] += if outwards { size * normal[k] } else { -size * normal[k] };
            }
        }
        let share = total.max(f32::MIN_POSITIVE);
        let length = direction.iter().map(|v| v * v).sum::<f32>().sqrt().max(f32::MIN_POSITIVE);
        Shape {
            area: total,
            middle: middle.map(|v| v / share),
            direction: direction.map(|v| v / length),
            facing: facing / share,
        }
    }

    /// The window that a piece of glass is by its size, place and direction. Authors put windows on any joint, and roofs
    /// on the joint of the windscreen.
    fn placed(&self, shape: &Shape) -> Option<Glass> {
        let seat = self.seat?;
        if shape.area < WINDOW_AREA || shape.middle[2] - seat[2] < WINDOW_HEIGHT {
            return None;
        }
        let [x, y, _] = shape.direction;
        let ahead = shape.middle[1] > seat[1] - PILLAR;
        let joint = match (x.abs() > SIDEWAYS, y.abs() < LEVEL) {
            (true, _) => match (shape.middle[0] < 0., ahead) {
                (true, true) => "window_lf",
                (false, true) => "window_rf",
                (true, false) => "window_lr",
                (false, false) => "window_rr",
            },
            (_, true) => "sunroof",
            _ if y > 0. => "windscreen",
            _ => "windscreen_r",
        };
        Glass::named(joint, shape.middle[0])
    }

    /// Whether most of a piece lies on a lamp. What is left there are pictures of the unlit lamp, which GTA V draws
    /// behind the light.
    pub(super) fn on_lamp(&self, faces: &[Piece]) -> bool {
        self.near_lamp(faces, ON_LAMP)
    }

    /// Whether most of a piece has a lamp within `reach`.
    pub(super) fn near_lamp(&self, faces: &[Piece], reach: f32) -> bool {
        share_near(faces, self.lamps.iter().flatten(), reach) >= MOST
    }

    /// Whether a piece lies on most of a lamp. The same rule for rear lamps is in `RearLenses::looks`.
    pub(super) fn hides_lamp(&self, faces: &[Piece]) -> bool {
        let cover: Vec<Face> = faces.iter().map(|f| f.map(|p| p.map(f64::from))).collect();
        self.on_lamp(faces)
            && self.lamps.iter().any(|lamp| {
                let lamp: Vec<Piece> = lamp.iter().map(|f| f.map(|p| p.map(|x| x as f32))).collect();
                share_near(&lamp, cover.iter(), ON_LAMP) >= MOST
            })
    }

    /// Whether a piece is in the cabin and only the people there see it.
    fn is_dial(&self, shape: &Shape) -> bool {
        self.seat.is_some_and(|seat| (shape.middle[1] - seat[1]).abs() < CABIN)
            && shape.facing > FACING
            && self.placed(shape).is_none()
    }

    /// Whether only the people in the car see a piece of glass.
    pub(super) fn faces_in(&self, faces: &[Piece], normals: &[Piece]) -> bool {
        self.is_dial(&self.shape(faces, normals))
    }

    pub(super) fn is_window(&self, faces: &[Piece], normals: &[Piece]) -> bool {
        self.placed(&self.shape(faces, normals)).is_some()
    }

    /// Writes the vertex values of glass that is not the cover of a lamp. Returns how many vertices become visible.
    ///
    /// GTA V takes the opacity of glass from the picture alone. Authors leave any value in the vertex colour, often 0,
    /// even on solid red trim. GTA VI multiplies the two. Glass on lamps and in front of dials keeps the value: the
    /// stock cars have none there, and it would hide them. `solid`: the picture is not see-through, so it is trim.
    pub(super) fn apply(&self, g: &mut Geometry, bones: &[Bone], solid: bool) -> usize {
        let v = &g.vertices;
        let n = v.count();
        let Some(palette) = g.bone_palette.as_ref().filter(|_| v.blend_indices.is_some() && v.blend_weights.is_some())
        else {
            return 0;
        };
        let authored: Vec<u8> = match v.colors.first() {
            Some(Some(c)) if c.dtype == DType::U8 && c.shape == [n, 4] => {
                c.data.chunks_exact(4).map(|c| c[3]).collect()
            }
            _ => vec![255; n],
        };
        let (pos, normals) = (rows3_f32(&v.positions), normals(g));
        let (faces, (joints, _)) = (tris(&g.indices), dominant(v));
        let names: Vec<String> = palette
            .iter()
            .map(|&b| bones.get(b as usize).map_or(String::new(), |b| b.name.to_ascii_lowercase()))
            .collect();
        let name = |i: usize| names.get(joints[i]).map_or("", String::as_str);
        let mut kinds: Vec<Glass> = (0..n).map(|i| Glass::named(name(i), pos[i][0]).unwrap_or(Glass::Other)).collect();
        let mut opacity = vec![255; n];
        for slot in 0..names.len() {
            let group: Vec<[usize; 3]> =
                faces.iter().filter(|f| f.iter().all(|&i| joints[i] == slot)).copied().collect();
            let places: Vec<Piece> = group.iter().map(|f| f.map(|i| pos[i])).collect();
            for island in recovery::island_indices(&places) {
                let piece: Vec<Piece> = island.iter().map(|&i| places[i]).collect();
                let shape =
                    self.shape(&piece, &island.iter().map(|&i| group[i].map(|j| normals[j])).collect::<Vec<_>>());
                let placed = self.placed(&shape);
                let window = |i: usize| matches!(kinds[i], Glass::Window(..));
                let keep = placed.is_none()
                    && !window(group[island[0]][0])
                    && (self.is_dial(&shape) && !solid || self.on_lamp(&piece));
                for &i in island.iter().flat_map(|&i| &group[i]) {
                    kinds[i] = match (kinds[i], placed) {
                        // The joint says which window breaks.
                        (Glass::Window(number, _), Some(Glass::Window(_, place))) => Glass::Window(number, place),
                        (Glass::Other, Some(window)) => window,
                        (known, _) => known,
                    };
                    if keep {
                        opacity[i] = authored[i];
                    }
                }
            }
        }
        let values: Vec<[[u8; 4]; 3]> =
            (0..n).map(|i| kinds[i].colours(!self.faces_out(pos[i], normals[i]), opacity[i])).collect();
        g.vertices.colors = (0..3)
            .map(|k| Some(NdArray::from_u8(vec![n, 4], &values.iter().flat_map(|v| v[k]).collect::<Vec<u8>>())))
            .collect();
        authored.iter().zip(&opacity).filter(|(old, new)| **old == 0 && **new > 0).count()
    }
}

/// Share of a surface that has one of `others` within `reach`, in any direction.
fn share_near<'a>(faces: &[Piece], others: impl Iterator<Item = &'a Face>, reach: f32) -> f32 {
    let reach = f64::from(reach);
    let edge = |pick: fn(f64, f64) -> f64, from: f64| {
        [0, 1, 2].map(|k| faces.iter().flatten().map(|p| f64::from(p[k])).fold(from, pick))
    };
    let (lo, hi) = (edge(f64::min, f64::INFINITY), edge(f64::max, f64::NEG_INFINITY));
    let beside =
        |f: &&Face| (0..3).any(|k| f.iter().all(|p| p[k] < lo[k] - reach) || f.iter().all(|p| p[k] > hi[k] + reach));
    let others: Vec<&Face> = others.filter(|f| !beside(f)).collect();
    let near = |p: [f64; 3]| {
        others.iter().any(|f| {
            let c = closest(p, f);
            (0..3).map(|k| (c[k] - p[k]).powi(2)).sum::<f64>() <= reach * reach
        })
    };
    let (mut covered, mut total) = (0., 0.);
    for f in faces {
        let size = area(*f);
        total += size;
        if near([0, 1, 2].map(|k| f.iter().map(|p| f64::from(p[k])).sum::<f64>() / 3.)) {
            covered += size;
        }
    }
    if total > 0. {
        covered / total
    } else {
        0.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::VertexData;

    const SEAT: [f32; 3] = [-0.4, 0., 0.];
    const JOINTS: [&str; 4] = ["misc_a", "windscreen", "window_rr", "door_dside_f"];

    /// Rectangle: joint, middle, half of two of its sides, normal, opacity.
    type Pane = (u8, [f32; 3], [[f32; 3]; 2], [f32; 3], u8);

    fn bones() -> Vec<Bone> {
        JOINTS.iter().map(|b| Bone { name: b.to_string(), parent: -1, ..Default::default() }).collect()
    }

    fn corners((_, at, [a, b], ..): &Pane) -> [[f32; 3]; 4] {
        [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)].map(|(s, t)| [0, 1, 2].map(|k| at[k] + s * a[k] + t * b[k]))
    }

    fn geometry(panes: &[Pane]) -> Geometry {
        let n = 4 * panes.len();
        let each = |f: fn(&Pane) -> Vec<u8>| panes.iter().flat_map(|p| f(p).repeat(4)).collect::<Vec<u8>>();
        let faces: Vec<u32> = (0..panes.len() as u32).flat_map(|i| [0, 1, 2, 0, 2, 3].map(|k| 4 * i + k)).collect();
        Geometry {
            bone_palette: Some((0..JOINTS.len() as i64).collect()),
            indices: NdArray::from_u32(vec![2 * panes.len(), 3], &faces),
            vertices: VertexData {
                positions: NdArray::from_f32(
                    vec![n, 3],
                    panes.iter().flat_map(corners).flatten().collect::<Vec<_>>().as_slice(),
                ),
                normals: Some(NdArray::from_f32(
                    vec![n, 3],
                    &panes.iter().flat_map(|p| p.3.repeat(4)).collect::<Vec<_>>(),
                )),
                blend_indices: Some(NdArray::from_u8(vec![n, 1], &each(|p| vec![p.0]))),
                blend_weights: Some(NdArray::from_u8(vec![n, 1], &vec![255; n])),
                colors: vec![Some(NdArray::from_u8(vec![n, 4], &each(|p| vec![1, 2, 3, p.4])))],
                ..Default::default()
            },
            ..Default::default()
        }
    }

    /// The three colours of the first corner of every pane, and the number of vertices that became visible.
    fn convert(panes: &[Pane], lamps: Vec<Vec<Face>>, solid: bool) -> (Vec<[[u8; 4]; 3]>, usize) {
        let mut g = geometry(panes);
        let shown = WindowGlass { seat: Some(SEAT), lamps }.apply(&mut g, &bones(), solid);
        let colour =
            |k: usize, i: usize| g.vertices.colors[k].as_ref().unwrap().data[16 * i..16 * i + 4].try_into().unwrap();
        ((0..panes.len()).map(|i| [0, 1, 2].map(|k| colour(k, i))).collect(), shown)
    }

    /// Side window on `joint` with its middle `y` ahead of the seat and `z` above it, seen from outside.
    fn side(joint: u8, x: f32, y: f32, z: f32) -> Pane {
        (joint, [x, y, z], [[0., 0.4, 0.], [0., 0., 0.2]], [x.signum(), 0., 0.], 0)
    }

    const ROOF: Pane = (0, [0., -0.2, 0.9], [[0.4, 0., 0.], [0., 0.3, 0.]], [0., 0., 1.], 0);

    #[test]
    fn windows_on_any_joint_get_their_number_and_place() {
        let screen =
            |y: f32, slope: f32| (0, [0., y, 0.7], [[0.6, 0., 0.], [0., -0.2 * slope, 0.2]], [0., 0.7 * slope, 0.7], 0);
        let panes = [
            side(0, -0.8, 0.1, 0.6),
            side(0, 0.8, 0.1, 0.6),
            side(0, -0.8, -0.8, 0.6),
            side(0, 0.8, -0.8, 0.6),
            screen(0.8, 1.),
            screen(-1.6, -1.),
            ROOF,
        ];
        let (colours, shown) = convert(&panes, vec![], false);
        // The left half of a screen has the first number.
        assert_eq!(colours.iter().map(|c| c[0][0]).collect::<Vec<_>>(), [101, 105, 103, 107, 93, 97, 95]);
        assert_eq!(
            colours.iter().map(|c| c[2]).collect::<Vec<_>>(),
            [
                [79, 0, 0, 1],
                [79, 0, 0, 1],
                [79, 0, 0, 3],
                [79, 0, 0, 3],
                [79, 255, 255, 0],
                [79, 255, 0, 2],
                [79, 0, 0, 3],
            ]
        );
        assert!(colours.iter().all(|c| c[0][1..] == [WINDOW_SHADE, 255, 255]));
        assert_eq!(shown, 4 * panes.len());
    }

    #[test]
    fn a_window_joint_keeps_its_number_and_a_roof_on_it_becomes_a_roof() {
        let quarter = (2, [0.8, -0.8, 0.6], [[0., 0.05, 0.], [0., 0., 0.05]], [1., 0., 0.], 0);
        let (colours, _) = convert(&[(1, ROOF.1, ROOF.2, ROOF.3, 0), quarter], vec![], false);
        assert_eq!([colours[0][0][0], colours[0][2][3]], [93, 3]);
        assert_eq!([colours[1][0][0], colours[1][2][3]], [107, 3]);
    }

    #[test]
    fn low_and_small_glass_is_no_window() {
        let small = (0, [0.8, -0.8, 0.6], [[0., 0.05, 0.], [0., 0., 0.05]], [1., 0., 0.], 0);
        let (colours, _) = convert(&[side(0, 0.8, 0., 0.4), small], vec![], false);
        assert!(
            colours.iter().all(|c| *c == [[NO_WINDOW, 255, 255, 255], [255, 255, 0, 0], [64, 128, 0, 255]]),
            "{colours:?}"
        );
    }

    #[test]
    fn the_inner_layer_of_a_window_is_marked() {
        let outer = side(2, 0.8, -0.8, 0.6);
        let inner = (2, [0.795, -0.8, 0.6], outer.2, [-1., 0., 0.], 0);
        let (colours, _) = convert(&[outer, inner], vec![], false);
        assert_eq!(colours.iter().map(|c| c[1]).collect::<Vec<_>>(), [[255, 255, 0, 0], [255, 255, 0, 1]]);
        assert_eq!(colours[0][0], colours[1][0]);
    }

    #[test]
    fn glass_of_dials_and_on_lamps_keeps_its_opacity_unless_it_is_trim() {
        // The dial faces the driver.
        let dial = |opacity| (0, [-0.4, 0.6, 0.3], [[0.1, 0., 0.], [0., 0., 0.05]], [0., -1., 0.], opacity);
        let mirror = (3, [-1., 0.6, 0.3], [[0.05, 0., 0.], [0., 0., 0.02]], [0., 1., 0.], 0);
        let [a, b, c, d] = corners(&(3, [-1., 0.599, 0.3], mirror.2, mirror.3, 0)).map(|p| p.map(f64::from));
        let lamp = vec![vec![[a, b, c], [a, c, d]]];
        let opacity = |solid| {
            let (colours, _) = convert(&[dial(0), dial(90), mirror], lamp.clone(), solid);
            colours.iter().map(|c| c[0][3]).collect::<Vec<_>>()
        };
        assert_eq!(opacity(false), [0, 90, 0]);
        assert_eq!(opacity(true), [255, 255, 0]);
        // Without the lamp the glass of the mirror is visible.
        assert_eq!(convert(&[mirror], vec![], false).0[0][0][3], 255);
    }

    #[test]
    fn glass_of_a_plate_lamp_is_no_dial() {
        // It faces the road, and glass inside a headlamp can face the driver.
        let plate = (0, [0.1, -2.3, 0.3], [[0.03, 0., 0.], [0., 0.02, 0.]], [0., 0., -1.], 0);
        let headlamp = (0, [0.7, 2., 0.1], [[0.1, 0., 0.], [0., 0., 0.05]], [0., -1., 0.], 0);
        let (colours, _) = convert(&[plate, headlamp], vec![], false);
        assert_eq!(colours.iter().map(|c| c[0][3]).collect::<Vec<_>>(), [255, 255]);
    }

    #[test]
    fn glass_without_normals_still_gets_its_number() {
        let mut g = geometry(&[side(2, 0.8, -0.8, 0.6)]);
        g.vertices.normals = None;
        assert_eq!(WindowGlass { seat: Some(SEAT), lamps: vec![] }.apply(&mut g, &bones(), false), 4);
        assert_eq!(g.vertices.colors[0].as_ref().unwrap().data[..4], [107, WINDOW_SHADE, 255, 255]);
    }

    #[test]
    fn without_a_seat_only_named_windows_count() {
        let mut g = geometry(&[side(0, 0.8, -0.8, 0.6), side(2, 0.8, -0.8, 0.6)]);
        WindowGlass::default().apply(&mut g, &bones(), false);
        let numbers = g.vertices.colors[0].as_ref().unwrap();
        assert_eq!([numbers.data[0], numbers.data[16]], [NO_WINDOW, 107]);
    }
}
