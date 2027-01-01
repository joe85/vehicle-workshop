//! Motorcycle markers and stock riding positions. All comparisons use differences
//! between joints so changing the origin of an imported drawable has no effect.
use crate::ir::Drawable;
use crate::skeleton::{derive::worlds_any, la};

type Point = [f64; 3];

#[derive(Clone, Copy, Debug)]
pub struct Bike {
    seat: Point,
    grips: [Point; 2],
    front: Point,
    rear: Point,
}

impl Bike {
    pub fn measure(d: &Drawable) -> Option<Self> {
        let bones = &d.skeleton.as_ref()?.bones;
        let w = worlds_any(bones).ok()?;
        let p = |key: &str| {
            let i = bones
                .iter()
                .position(|b| b.name.eq_ignore_ascii_case(key))?;
            Some(la::trans(&w[i]))
        };
        p("forks_u")?;
        p("handlebars")?;
        if p("wheel_rf").is_some() {
            return None;
        }
        let bike = Self {
            seat: p("seat_f").or_else(|| p("seat_dside_f"))?,
            grips: [p("hbgrip_l")?, p("hbgrip_r")?],
            front: p("wheel_lf")?,
            rear: p("wheel_lr")?,
        };
        let [base, height, width, reach, rise] = bike.dimensions();
        ((800.0..2500.).contains(&base)
            && (150.0..1100.).contains(&height)
            && (120.0..650.).contains(&width)
            && (200.0..1100.).contains(&reach)
            && rise.abs() < 900.
            && bike.grips[0][0] < bike.seat[0]
            && bike.seat[0] < bike.grips[1][0]
            && bike.grips.iter().flatten().all(|x| x.abs() < 3.))
        .then_some(bike)
    }

    fn dimensions(&self) -> [f64; 5] {
        let [l, r] = self.grips;
        [
            self.front[1] - self.rear[1],
            self.seat[2] - self.rear[2],
            (r[0] - l[0]) / 2.,
            (l[1] + r[1]) / 2. - self.seat[1],
            (l[2] + r[2]) / 2. - self.seat[2],
        ]
        .map(|x| x * 1000.)
    }

    // Measurements in mm from the native 1.0.2.1 rigs. Use the shape on
    // the grip, not the handlebars pivot at the steering axis.
    pub fn score(&self, donor: &str, layout: &str) -> Option<f64> {
        // Wheelbase, seat above rear axle, grip half-span, reach and rise.
        let reference = match donor {
            "double" => [1399, 586, 300, 721, -3],
            "carbonrs" => [1396, 631, 301, 711, -46],
            "sfb1000" => [1420, 559, 300, 727, 13],
            "nimbe" => [1276, 642, 285, 666, 159],
            "ragno" => [1375, 657, 294, 667, 163],
            "avarus" => [1783, 313, 356, 532, 361],
            "cliffhanger" => [1438, 414, 366, 572, 264],
            "nightblade2" => [1777, 421, 371, 583, 270],
            // Its bars stream separately. Estimate the final three values
            // from the occupied stock grip between the curled fingers.
            "zombieb" => [1619, 376, 370, 460, 480],
            "sanchez" => [1529, 632, 357, 532, 228],
            "enduro" => [1442, 619, 359, 519, 224],
            _ => return None,
        };
        // A step-through can share handlebar geometry with a dirt bike.
        // The declared floorboard layout resolves this ambiguity. Other
        // layout names are hints, since authors also reuse dirt and Bati
        // metadata for low-slung customs.
        let scooter = matches!(donor, "nimbe" | "ragno");
        let cruiser = matches!(donor, "avarus" | "cliffhanger" | "nightblade2" | "zombieb");
        let dims = self.dimensions();
        let hint = match layout {
            "LAYOUT_BIKE_SCOOTER" | "LAYOUT_BIKE_MOPED" if scooter => 20.,
            "LAYOUT_BIKE_FREEWAY" | "LAYOUT_BIKE_CHOPPER" | "LAYOUT_BIKE_CRUISER" if cruiser => 4.,
            "LAYOUT_BIKE_DIRT" if donor == "sanchez" && dims[1] > 530. => 0.35,
            "LAYOUT_BIKE_STREET" if donor == "enduro" => 0.35,
            s if s.starts_with("LAYOUT_BIKE_SPORT")
                && matches!(donor, "double" | "sfb1000" | "carbonrs") =>
            {
                1.
            }
            // Break ambiguous upright matches using seat height. Stock
            // forward-control bikes sit 313-421 mm above the rear axle,
            // whereas the upright off-road bikes sit over 610 mm above it.
            _ if cruiser && dims[1] < 530. => 0.5,
            _ => 0.,
        };
        // Scale by the separation of the stock families. Wheelbase varies
        // considerably even within one family, seat height and rise less so.
        let scales = [260., 100., 45., 150., 120.];
        Some(
            hint - (0..5)
                .map(|i| ((dims[i] - reference[i] as f64) / scales[i]).powi(2))
                .sum::<f64>(),
        )
    }
}

// Positions and axes are still in model space. Express them in each output
// skeleton's bone frames only after deriving and reparenting the steering rig.
#[derive(Clone, Copy, Debug)]
pub struct Contacts {
    pub(crate) saddle: Option<Point>,
    pub(crate) grips: [(Point, Point); 2],
    pub(crate) pegs: Option<([Point; 2], f64)>,
}

impl Contacts {
    pub fn measure(d: &Drawable, donor: &str) -> Option<Self> {
        let bike = Bike::measure(d)?;
        let mut points = Vec::new();
        for m in &d.lods.iter().flatten().next()?.models {
            if !m.skinned && m.bone_index != 0 {
                continue;
            }
            for g in &m.geometries {
                let v = &g.vertices.positions;
                for i in 0..v.size() / 3 {
                    let p = [0, 1, 2].map(|j| v.get_f64(3 * i + j));
                    if p.iter().all(|v| v.abs() < 3.) {
                        points.push(p)
                    }
                }
            }
        }
        let saddle = surface(&points, bike.seat);
        let grips =
            std::array::from_fn(|i| grip(&points, bike.grips[i], if i == 0 { -1. } else { 1. }));
        let pegs = saddle.and_then(|seat| rests(&points, seat, donor));
        Some(Self {
            saddle,
            grips,
            pegs,
        })
    }
}

// Search the upper surface near the rider marker. The bottom of this short
// longitudinal profile avoids the tank and the step up to the pillion.
fn surface(points: &[Point], marker: Point) -> Option<Point> {
    let [x, y, z] = marker;
    let mut best = None;
    for i in -4..=4 {
        let at = y + 0.025 * i as f64;
        let mut top = f64::NEG_INFINITY;
        let mut sides = [false; 2];
        for &[a, b, c] in points {
            if (a - x).abs() < 0.085 && (b - at).abs() < 0.05 && c > z - 0.18 && c < z + 0.14 {
                top = top.max(c);
                sides[(a > x) as usize] = true;
            }
        }
        if sides == [true, true] && top > z - 0.15 {
            let cost = top + 0.17 * (y - at).abs();
            if best.is_none_or(|(s, _)| cost < s) {
                best = Some((cost, [x, at, top]))
            }
        }
    }
    best.map(|v| v.1)
}

// The grip markers identify the region but their rotation is often copied
// from the forks. Fit the axis to a roughly 36 mm diameter rubber sleeve.
// Cap votes in each axial band so a detailed bar end cannot win on its own.
fn grip(points: &[Point], marker: Point, side: f64) -> (Point, Point) {
    let near: Vec<Point> = points
        .iter()
        .filter_map(|p| {
            let v = std::array::from_fn(|i| p[i] - marker[i]);
            (la::dot3_seq(v, v) < 0.095 * 0.095).then_some(v)
        })
        .collect();
    let mut best = (0., [side, -0.25, 0.], [0.; 3]);
    for yaw in -1..=9 {
        for slope in -5..=4 {
            let v = [side, -0.08 * yaw as f64, 0.06 * slope as f64];
            let axis = v.map(|x| x / la::norm3(v));
            let mut bands = [0f64; 8];
            let mut offset = [0.; 3];
            let mut sum = 0.;
            for &v in &near {
                let t = la::dot3_seq(v, axis);
                if t.abs() >= 0.08 {
                    continue;
                }
                let radius = (la::dot3_seq(v, v) - t * t).max(0.).sqrt();
                let weight = (1. - (radius - 0.018).abs() / 0.012).max(0.);
                let band = &mut bands[((t + 0.08) * 50.).min(7.) as usize];
                *band += weight;
                for j in 0..3 {
                    offset[j] += weight * (v[j] - axis[j] * t)
                }
                sum += weight;
            }
            let score = bands.iter().map(|b| b.min(12.)).sum::<f64>();
            if score > best.0 && sum > 10. {
                best = (
                    score,
                    axis,
                    offset.map(|v| (2. * v / sum).clamp(-0.008, 0.008)),
                );
            }
        }
    }
    (std::array::from_fn(|j| marker[j] + best.2[j]), best.1)
}

// Find paired, laterally projecting supports in the expected riding region.
// A shared Y/Z cell must have vertices on both sides in several lateral bins.
// This rejects the usual one-sided exhaust, chain and stand.
fn rests(points: &[Point], seat: Point, donor: &str) -> Option<([Point; 2], f64)> {
    let [x, y, z] = seat;
    let (forward, drop, span, pitch) = match donor {
        "double" | "sfb1000" | "carbonrs" => (-0.02, 0.42, 0.22, -0.48),
        "avarus" | "zombieb" => (0.62, 0.42, 0.22, 0.78),
        "nightblade2" | "cliffhanger" => (0.55, 0.46, 0.22, 0.1),
        "sanchez" | "enduro" => (0.13, 0.53, 0.20, 0.),
        "nimbe" | "ragno" => (0.37, 0.53, 0.15, 0.),
        _ => return None,
    };
    let cy = y + forward;
    let cz = z - drop;
    let mut cells = std::collections::BTreeMap::<(i32, i32), [u32; 2]>::new();
    for &[a, b, c] in points {
        let lateral = (a - x).abs();
        if (lateral - span).abs() > 0.11 || (b - cy).abs() > 0.255 || (c - cz).abs() > 0.15 {
            continue;
        }
        let column = ((lateral - 0.03) * 100.).floor() as u32;
        let key = (
            ((b - cy) / 0.03).round() as i32,
            ((c - cz) / 0.03).round() as i32,
        );
        cells.entry(key).or_default()[(a > x) as usize] |= 1 << column.min(31);
    }
    let mut best = None;
    for ((dy, dz), [left, right]) in cells {
        let common = left & right;
        if common.count_ones() < 3 {
            continue;
        }
        let outer = (31 - common.leading_zeros()) as f64 * 0.01 + 0.035;
        if outer < span - 0.01 {
            continue;
        }
        let width = common.count_ones().min(8) as f64;
        let distance = (dy as f64 / 5.).powi(2) + (dz as f64 / 3.).powi(2);
        let score = width * 0.5 - distance;
        if best.is_none_or(|(s, _)| score > s) {
            let a = (outer - 0.045).clamp(span - 0.035, span + 0.05);
            let b = cy + dy as f64 * 0.03;
            let c = cz + dz as f64 * 0.03;
            best = Some((score, [[x - a, b, c], [x + a, b, c]]))
        }
    }
    best.map(|(_, pair)| (pair, pitch))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bike(base: f64, height: f64, span: f64, reach: f64, rise: f64) -> Bike {
        Bike {
            seat: [0., 0., height],
            grips: [[-span, reach, height + rise], [span, reach, height + rise]],
            front: [0., 0.5 * base, 0.],
            rear: [0., -0.5 * base, 0.],
        }
    }
    fn select(b: Bike, hint: &str) -> &'static str {
        [
            "double",
            "sfb1000",
            "carbonrs",
            "nimbe",
            "ragno",
            "sanchez",
            "enduro",
            "zombieb",
            "nightblade2",
            "cliffhanger",
            "avarus",
        ]
        .into_iter()
        .max_by(|a, b2| {
            b.score(a, hint)
                .unwrap()
                .total_cmp(&b.score(b2, hint).unwrap())
        })
        .unwrap()
    }
    #[test]
    fn low_wide_seats_and_tall_bars_survive_bad_metadata() {
        assert_eq!(
            select(bike(1.54, 0.36, 0.38, 0.54, 0.26), ""),
            "cliffhanger"
        );
        assert_eq!(
            select(bike(1.62, 0.35, 0.46, 0.76, 0.25), "LAYOUT_BIKE_SPORT_BATI"),
            "nightblade2"
        );
        assert_eq!(
            select(bike(1.53, 0.516, 0.378, 0.52, 0.243), "LAYOUT_BIKE_DIRT"),
            "cliffhanger"
        );
        assert_eq!(
            select(bike(1.65, 0.48, 0.36, 0.58, 0.57), "LAYOUT_BIKE_CHOPPER"),
            "zombieb"
        );
    }
    #[test]
    fn step_through_layout_disambiguates_upright_bikes() {
        let b = bike(1.45, 0.68, 0.35, 0.51, 0.23);
        assert_eq!(select(b, "LAYOUT_BIKE_SCOOTER"), "ragno");
        assert_eq!(select(b, "LAYOUT_BIKE_MOPED"), "ragno");
        assert_eq!(select(b, "LAYOUT_BIKE_STREET"), "enduro");
        assert_eq!(
            select(bike(1.52, 0.62, 0.35, 0.54, 0.225), "LAYOUT_BIKE_DIRT"),
            "sanchez"
        );
        assert_eq!(select(bike(1.27, 0.64, 0.28, 0.66, 0.16), ""), "nimbe");
    }
    #[test]
    fn low_clip_ons_and_high_seat_select_a_sports_bike() {
        let mut b = bike(1.42, 0.62, 0.28, 0.70, -0.06);
        assert_eq!(select(b, "LAYOUT_BIKE_SPORT_BATI"), "carbonrs");
        let before = b.dimensions();
        for p in [&mut b.seat, &mut b.front, &mut b.rear]
            .into_iter()
            .chain(&mut b.grips)
        {
            p[1] -= 0.63;
            p[2] += 0.19;
        }
        assert!(before
            .into_iter()
            .zip(b.dimensions())
            .all(|(a, b)| (a - b).abs() < 1e-9));
        assert_eq!(select(b, ""), "carbonrs");
    }
    #[test]
    fn supports_follow_the_surface_and_require_a_matching_pair() {
        let mut v = Vec::new();
        for i in -7..=7 {
            for x in [-0.06, 0.06] {
                v.push([x, 0.025 * i as f64, if i > 3 { 0.42 } else { 0.31 }]);
            }
        }
        let seat = surface(&v, [0., 0., 0.38]).unwrap();
        assert_eq!(seat, [0., 0., 0.31]);
        assert!(surface(&[], [0.; 3]).is_none());
        for sign in [-1., 1.] {
            for i in 0..=10 {
                v.push([sign * (0.18 + 0.01 * i as f64), -0.05, -0.11]);
            }
            if sign < 0. {
                assert!(rests(&v, seat, "double").is_none())
            }
        }
        let (pegs, _) = rests(&v, seat, "double").unwrap();
        assert_eq!(pegs[0][0], -pegs[1][0]);
        assert!((pegs[0][1] + 0.05).abs() < 1e-6);
        assert!((pegs[1][2] + 0.11).abs() < 1e-6);
    }
}
