//! Lamps of which a car only has the lens.
//!
//! GTA V shows a light at the joint of a lamp, with or without a lamp there. Some authors therefore put nothing but glass
//! on the joint. GTA VI spreads the light of a joint over its lamp, so without one nothing lights up. The lamps of other
//! cars are a copy of their lens in the same place, so these cars get such a copy too.
//!
//! A lens can lie deep inside of the lamp, behind parts of the housing, with another glass over all of it. Then the copy
//! goes to that outer glass, where nothing hides it.
//!
//! Tail lamps need no copy. Every car has other lamps for them (see `tail_lamps` and `lamps`).
use super::lamp_glass::{is_glass, GLASS_CLEARANCE};
use super::lamps::{carrier, depth, is_lamp, HIGH_STOP, LAMP_SHADER, MOST, OUTER_STOPS};
use super::signals::{
    area, faces, has_front_signals, lamps, part, take, Lamp, Point, Zones, FRONT, FRONT_SIGNALS, REAR, REAR_SIGNALS,
    SIGNALS,
};
use crate::gta6::lamp_lenses::rows3_f32;
use crate::ir::{Bone, Drawable, Geometry, Lod, Shader};
use crate::skeleton::derive::{cross, length};
use crate::value::NdArray;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::RangeInclusive;

/// The largest signal, brake and reversing lamps in the lists of the stock cars have about this surface (square metres).
/// Most of these have no strip that glows, so the limits of `GLOW_AREAS` are lower. Anything larger on a joint is the
/// cover of several lamps.
const LARGEST_LENS: f32 = 0.06;
/// Pieces with less than this share of the largest one are trim.
const SMALLEST_SHARE: f32 = 0.25;
/// Glass on a front door is the lens of a mirror signal when it looks forwards with at least this share of its surface.
/// On 14 cars, side windows have at most 0.05 and mirror lenses at least 0.5.
const LOOKS_AHEAD: f64 = 0.25;
/// Glass further away than this belongs to something else (metres). The deepest lamps of the test cars lie 0.12 m behind
/// their cover.
const DEEPEST_LAMP: f32 = 0.15;
/// Index of the lamp material that a lens material is a copy of.
const SOURCE: &str = "workshop_lens_source";
/// Index of the material of the solid strip that a lamp was before.
const STRIP: &str = "workshop_lens_strip";
/// The names of all signal joints start like this, also those that only carry glass.
const SIGNAL_NAME: &str = "indicator";

/// Index of the lamp material that this material is a copy of, without its pictures.
pub fn source(shader: &Shader) -> Option<usize> {
    shader.extras.get(SOURCE)?.as_int().and_then(|i| usize::try_from(i).ok())
}

/// Index of the material that a lamp had as a solid strip.
pub(super) fn strip(shader: &Shader) -> Option<usize> {
    shader.extras.get(STRIP)?.as_int().and_then(|i| usize::try_from(i).ok())
}

/// The left and the right lamp for one purpose.
struct Kind {
    numbers: [u8; 2],
    /// Every GTA V lamp number for this purpose.
    all: RangeInclusive<i128>,
    joints: [&'static str; 2],
}

const FRONT_KIND: Kind = Kind { numbers: FRONT_SIGNALS, all: SIGNALS, joints: FRONT };
const REAR_KINDS: [Kind; 4] = [
    Kind { numbers: REAR_SIGNALS, all: SIGNALS, joints: REAR },
    Kind { numbers: [9, 10], all: 9..=10, joints: OUTER_STOPS },
    Kind { numbers: [11, 11], all: 11..=11, joints: [HIGH_STOP; 2] },
    Kind { numbers: [12, 13], all: 12..=13, joints: ["reversinglight_l", "reversinglight_r"] },
];

impl Kind {
    fn is_joint(&self, bone: &Bone) -> bool {
        self.joints.iter().any(|joint| bone.name.eq_ignore_ascii_case(joint))
    }

    /// Whether a car has rear lamps for this purpose. The numbers of the rear signals also occur elsewhere.
    fn is_lit(&self, lamps: &[Lamp], zones: &Zones, bones: &[Bone]) -> bool {
        let here = |l: &Lamp| self.all != SIGNALS || l.at[1] < zones.rear;
        lamps.iter().any(|l| here(l) && (self.all.contains(&l.number) || self.is_joint(&bones[l.bone])))
    }
}

/// The triangles of a lens and the number of its lamp.
struct Lens<'a> {
    faces: Vec<&'a Lamp>,
    number: u8,
    glass: bool,
}

/// The rigid triangles of one level that may belong to a lens.
struct Pieces<'a> {
    level: &'a Lod,
    shaders: &'a [Shader],
    bones: &'a [Bone],
    faces: Vec<Lamp>,
}

impl<'a> Pieces<'a> {
    fn new(level: &'a Lod, shaders: &'a [Shader], bones: &'a [Bone], missing: &[&Kind]) -> Self {
        let joint = |b: &i64| {
            let bone = usize::try_from(*b).ok().and_then(|b| bones.get(b));
            bone.is_some_and(|b| missing.iter().any(|kind| kind.is_joint(b)))
        };
        let wanted =
            |g: &Geometry| !is_lamp(shaders, g) && (is_glass(shaders, g) || g.bone_palette.iter().flatten().any(joint));
        Self { level, shaders, bones, faces: faces(level, wanted, false) }
    }

    fn geometry(&self, l: &Lamp) -> &Geometry {
        &self.level.models[l.model].geometries[l.geometry]
    }

    /// The lens among some triangles: glass if there is any, and of several pieces the smallest that is no trim. The
    /// cover over a lens is larger.
    fn lens<'b>(
        &'b self,
        own: impl Iterator<Item = &'b Lamp>,
        number: u8,
        fits: fn(&[&Lamp]) -> bool,
    ) -> Option<Lens<'b>> {
        let mut pieces: BTreeMap<i64, Vec<&Lamp>> = BTreeMap::new();
        own.for_each(|l| pieces.entry(self.geometry(l).shader_index).or_default().push(l));
        let is_glass = |piece: &[&Lamp]| is_glass(self.shaders, self.geometry(piece[0]));
        let glass = pieces.values().any(|piece| is_glass(piece));
        let surface = |piece: &[&Lamp]| piece.iter().map(|l| area(l.corners)).sum::<f32>();
        let sizes = pieces.into_values().filter(|piece| is_glass(piece) == glass && fits(piece));
        let sizes: Vec<_> = sizes.map(|piece| (surface(&piece), piece)).filter(|x| x.0 <= LARGEST_LENS).collect();
        let largest = sizes.iter().map(|x| x.0).fold(0., f32::max);
        let lens = sizes.into_iter().filter(|x| x.0 >= SMALLEST_SHARE * largest).min_by(|a, b| a.0.total_cmp(&b.0));
        lens.map(|(_, faces)| Lens { faces, number, glass })
    }

    /// The other glass on the same part of the car as a lens.
    fn covers(&self, lens: &Lens) -> Vec<[Point; 3]> {
        let part = |l: &Lamp| carrier(self.bones, l.bone);
        let place = |l: &Lamp| (l.model, l.geometry, l.face);
        let own: BTreeSet<_> = lens.faces.iter().map(|l| place(l)).collect();
        let others = self.faces.iter().filter(|l| is_glass(self.shaders, self.geometry(l)) && !own.contains(&place(l)));
        others.filter(|l| part(l) == part(lens.faces[0])).map(|l| l.corners).collect()
    }

    fn on_joints(&self, kind: &Kind, zones: &Zones) -> Vec<Lens<'_>> {
        // Glass of a mirror signal can be on the joint of the front one.
        let here = |l: &Lamp| kind.joints != FRONT || l.at[1] > zones.front;
        let mut sides: Vec<_> = kind.joints.into_iter().zip(kind.numbers).collect();
        sides.dedup();
        let lens = |(joint, number): (&str, u8)| {
            let own = self.faces.iter().filter(|l| here(l) && self.bones[l.bone].name.eq_ignore_ascii_case(joint));
            self.lens(own, number, |_| true)
        };
        sides.into_iter().filter_map(lens).collect()
    }

    /// The lens of a mirror signal: glass on a signal joint, else on the front door. The mirror itself faces backwards.
    fn on_mirror(&self, side: usize, zones: &Zones) -> Option<Lens<'_>> {
        let here = |l: &&Lamp| {
            let out = l.corners.iter().all(|&p| zones.is_beside(p));
            out && l.side() == side && is_glass(self.shaders, self.geometry(l))
        };
        let named = |l: &&Lamp| self.bones[l.bone].name.to_ascii_lowercase().starts_with(SIGNAL_NAME);
        let on_door = |l: &&Lamp| {
            let part = self.bones[carrier(self.bones, l.bone)].name.to_ascii_lowercase();
            part.starts_with("door_") && part.ends_with("_f")
        };
        let own = || self.faces.iter().filter(here);
        let number = FRONT_SIGNALS[side];
        self.lens(own().filter(named), number, |_| true)
            .or_else(|| self.lens(own().filter(on_door), number, faces_forwards))
    }
}

/// Moves a lamp to right behind the outermost glass in front of it. Signals of the front and the mirrors are looked at
/// from ahead of the car, the others from behind.
fn move_to_cover(lamp: &mut Geometry, covers: &[[Point; 3]], ahead: bool) {
    let mut points = rows3_f32(&lamp.vertices.positions);
    let outwards = if ahead { 1. } else { -1. };
    let way = |p: &Point| {
        let distances = covers.iter().filter_map(|c| depth(c, p[0], p[2])).map(|y| (y - p[1]) * outwards);
        distances.filter(|d| (GLASS_CLEARANCE..DEEPEST_LAMP).contains(d)).reduce(f32::max).map(|d| d - GLASS_CLEARANCE)
    };
    let ways: Vec<_> = points.iter().map(way).collect();
    let covered: Vec<_> = points.iter().zip(&ways).filter_map(|(p, way)| Some((*p, (*way)?))).collect();
    if covered.len() as f32 <= MOST * points.len() as f32 {
        return;
    }
    for (p, way) in points.iter_mut().zip(ways) {
        let distance = |q: Point| (0..3).map(|k| (q[k] - p[k]).powi(2)).sum::<f32>();
        // The edge of a lens can stick out beside its cover.
        let nearest = || covered.iter().min_by(|a, b| distance(a.0).total_cmp(&distance(b.0))).map_or(0., |x| x.1);
        let way = way.unwrap_or_else(nearest);
        p[1] += way * outwards;
    }
    lamp.vertices.positions = NdArray::from_f32(vec![points.len(), 3], points.as_flattened());
    (lamp.aabb_min, lamp.aabb_max) = (None, None);
}

fn faces_forwards(piece: &[&Lamp]) -> bool {
    let normal = |l: &&Lamp| {
        let [a, b, c] = l.corners.map(|p| p.map(f64::from));
        let side = |p: [f64; 3]| [0, 1, 2].map(|k| p[k] - a[k]);
        cross(side(b), side(c))
    };
    let [ahead, all] = piece.iter().map(normal).fold([0.; 2], |[ahead, all], n| [ahead + n[1], all + length(n)]);
    ahead > LOOKS_AHEAD * all
}

/// Gives the lamps that are only a lens a lamp in the same place, or behind the glass over the lens.
pub(super) fn light_lenses(d: &mut Drawable, bones: &[Bone], zones: &Zones) {
    let Drawable { lods, shaders, .. } = d;
    // The highest level decides, the others only follow it.
    let Some(first) = lods.iter().flatten().map(|l| lamps(l, shaders)).find(|l| !l.is_empty()) else { return };
    let mut missing: Vec<&Kind> = REAR_KINDS.iter().filter(|kind| !kind.is_lit(&first, zones, bones)).collect();
    if !has_front_signals(&first, zones, bones) {
        missing.push(&FRONT_KIND);
    }
    let Some(lamp) = shaders.iter().position(|s| s.name.as_deref() == Some(LAMP_SHADER)) else { return };
    // The texture coordinates of a lens do not fit the pictures of the other lamps.
    let mut plain = Shader { params: vec![], ..shaders[lamp].clone() };
    plain.extras.set(SOURCE, lamp as i64);
    let index = shaders.len() as i64;
    // The materials of the lamps that are a solid strip, and None for those that are a copy of a lens.
    let mut materials: Vec<Option<i64>> = vec![];
    let mut material = |strip: Option<i64>| {
        let known = materials.iter().position(|m| *m == strip).unwrap_or(materials.len());
        if known == materials.len() {
            materials.push(strip);
        }
        index + known as i64
    };
    for level in lods.iter_mut().flatten() {
        let mut lit = [false; 2];
        lamps(level, shaders).iter().filter(|l| zones.beside(l)).for_each(|l| lit[l.side()] = true);
        let pieces = Pieces::new(level, shaders, bones, &missing);
        let mut lenses: Vec<Lens> = missing.iter().flat_map(|kind| pieces.on_joints(kind, zones)).collect();
        lenses.extend([0, 1].into_iter().filter(|&side| !lit[side]).filter_map(|side| pieces.on_mirror(side, zones)));
        let lenses: Vec<_> = lenses
            .into_iter()
            .map(|lens| {
                let covers = lens.glass.then(|| pieces.covers(&lens));
                let faces: Vec<_> = lens.faces.iter().map(|l| (l.model, l.geometry, l.face)).collect();
                (faces, lens.number, covers)
            })
            .collect();
        for (m, model) in level.models.iter_mut().enumerate() {
            let mut added = vec![];
            for (i, g) in model.geometries.iter_mut().enumerate() {
                let mut strips = vec![];
                for (faces, number, covers) in &lenses {
                    let mut mask = vec![false; g.indices.size() / 3];
                    let own = faces.iter().filter(|(model, geometry, _)| (*model, *geometry) == (m, i));
                    own.for_each(|x| mask[x.2] = true);
                    if !mask.contains(&true) {
                        continue;
                    }
                    if let Some(covers) = covers {
                        let mut lamp = part(g, &mask, *number, material(None));
                        move_to_cover(&mut lamp, covers, FRONT_SIGNALS.contains(number));
                        added.push(lamp);
                    } else {
                        strips.push((mask, *number, material(Some(g.shader_index))));
                    }
                }
                // A solid strip would hide the lamp in the same place, so it becomes the lamp.
                added.extend(take(g, &strips));
            }
            model.geometries.extend(added);
        }
    }
    for strip in materials {
        let mut lamp = plain.clone();
        if let Some(material) = strip {
            lamp.extras.set(STRIP, material);
        }
        shaders.push(lamp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::signals::tests::{car, lamps_of};
    use crate::convert::signals::{place_signals, Beams};
    use crate::gta6::lamp_lenses::tris;
    use crate::ir::Fragment;
    use crate::value::NdArray;

    const CHASSIS: i64 = 0;
    const DOOR: i64 = 3;
    const JOINT: i64 = 4;
    /// Number of a lamp that every car has, so that its other lamps can be missing.
    const STOP: i128 = 9;

    type Part = (i64, u8, Point, f32, f32);

    /// A brake lamp, and pieces of the materials 1 and 2 (glass) or 3 (solid) on a joint with this name.
    fn check(joint: &str, parts: &[(i64, Part)], after: &[(&str, i128)]) -> Fragment {
        let all: Vec<_> = [(CHASSIS, STOP as u8, [-0.7, -2.3, 0.6], 0.1, 0.02)]
            .into_iter()
            .chain(parts.iter().map(|p| p.1))
            .collect();
        let mut frag = car(&all);
        let d = &mut frag.drawable;
        let material = |name: &str| Shader { name: Some(name.into()), ..Default::default() };
        d.shaders.extend(["vehicle_vehglass", "vehicle_vehglass_inner", "vehicle_mesh"].map(material));
        d.skeleton.as_mut().unwrap().bones[JOINT as usize].name = joint.into();
        let geometries = &mut d.lods[0].as_mut().unwrap().models[0].geometries;
        geometries[1..].iter_mut().zip(parts).for_each(|(g, p)| g.shader_index = p.0);
        place_signals(&mut frag, Beams::LowAndHigh).unwrap();
        let expected: Vec<_> = [("chassis", STOP)].iter().chain(after).map(|(n, k)| (n.to_string(), *k)).collect();
        assert_eq!(lamps_of(&frag), expected);
        frag
    }

    /// A piece at the rear with some surface (square metres).
    fn rear(size: f32) -> Part {
        (JOINT, 255, [-0.6, -2.3, 0.5], size / 0.1, 0.1)
    }

    /// A piece on the left mirror that faces backwards.
    fn mirror(bone: i64) -> Part {
        (bone, 255, [-1., 0.5, 0.6], 0.1, 0.02)
    }

    #[test]
    fn a_lens_on_the_joint_of_a_missing_lamp_gets_one() {
        let name = "reversinglight_l";
        let frag = check(name, &[(1, rear(0.005))], &[(name, 255), (name, 12)]);
        let g = &frag.drawable.lods[0].as_ref().unwrap().models[0].geometries;
        assert_eq!([g[1].shader_index, g[2].shader_index], [1, 4]);
        check("indicator_lr", &[(1, rear(0.005))], &[("indicator_lr", 255), ("indicator_lr", 7)]);
        // The joint of the high brake light counts once.
        check(HIGH_STOP, &[(1, rear(0.005))], &[(HIGH_STOP, 255), (HIGH_STOP, 11)]);
        // This car has brake lamps, so other glass on their joint stays glass.
        check("brakelight_l", &[(1, rear(0.005))], &[("brakelight_l", 255)]);
    }

    #[test]
    fn the_cover_of_several_lamps_is_no_lens() {
        let name = "reversinglight_l";
        check(name, &[(1, rear(0.1))], &[(name, 255)]);
        // Of a lens and its own cover the smaller one is the lamp, but not a bit of trim.
        let frag = check(name, &[(1, rear(0.006)), (2, rear(0.005))], &[(name, 255), (name, 255), (name, 12)]);
        let size = |i: usize| {
            let g = &frag.drawable.lods[0].as_ref().unwrap().models[0].geometries[i];
            g.vertices.positions.to_f32()[3] - g.vertices.positions.to_f32()[0]
        };
        assert_eq!(size(3), size(2));
        let frag = check(name, &[(1, rear(0.006)), (2, rear(0.0005))], &[(name, 255), (name, 255), (name, 12)]);
        let g = &frag.drawable.lods[0].as_ref().unwrap().models[0].geometries;
        assert_eq!(g[3].vertices.positions, g[1].vertices.positions);
    }

    #[test]
    fn a_lens_inside_of_the_lamp_shines_right_behind_the_outer_glass() {
        const LENS: f32 = -2.3;
        let name = "reversinglight_l";
        let at = |bone: i64, y: f32, width: f32| (bone, 255, [-0.6, y, 0.5], width, 0.1);
        // The cover is on the same part, narrower than the lens, on another part, and too far away.
        for (bone, cover, width, lamp) in [
            (CHASSIS, -2.34, 0.2, -2.34 + GLASS_CLEARANCE),
            (CHASSIS, -2.34, 0.02, LENS),
            (DOOR, -2.34, 0.2, LENS),
            (CHASSIS, -2.5, 0.2, LENS),
        ] {
            let parts = [(1, at(JOINT, LENS, 0.05)), (3, at(CHASSIS, -2.32, 0.05)), (2, at(bone, cover, width))];
            let glass = if bone == DOOR { "door_dside_f" } else { "chassis" };
            let frag = check(name, &parts, &[(name, 255), ("chassis", 255), (glass, 255), (name, 12)]);
            let g = &frag.drawable.lods[0].as_ref().unwrap().models[0].geometries[4];
            let depths: Vec<f32> = rows3_f32(&g.vertices.positions).iter().map(|p| p[1]).collect();
            assert!(depths.iter().all(|y| (y - lamp).abs() < 1e-5), "{cover} {width}: {depths:?}");
        }
    }

    #[test]
    fn a_solid_strip_becomes_the_lamp() {
        let frag = check(HIGH_STOP, &[(3, rear(0.0025))], &[(HIGH_STOP, 11)]);
        assert_eq!(frag.drawable.lods[0].as_ref().unwrap().models[0].geometries[1].shader_index, 4);
        assert_eq!((source(&frag.drawable.shaders[4]), strip(&frag.drawable.shaders[4])), (Some(0), Some(3)));
        // Next to glass it is the housing.
        check(
            HIGH_STOP,
            &[(3, rear(0.0025)), (1, rear(0.005))],
            &[(HIGH_STOP, 255), (HIGH_STOP, 255), (HIGH_STOP, 11)],
        );
    }

    #[test]
    fn glass_on_the_door_is_a_mirror_signal_when_it_faces_forwards() {
        // The mirror itself faces backwards.
        check("misc_a", &[(1, mirror(DOOR))], &[("door_dside_f", 255)]);
        let mut frag = check("misc_a", &[(1, mirror(DOOR))], &[("door_dside_f", 255)]);
        let glass = &mut frag.drawable.lods[0].as_mut().unwrap().models[0].geometries[1];
        let turned: Vec<u32> = tris(&glass.indices).iter().flat_map(|f| [f[0], f[2], f[1]]).map(|i| i as u32).collect();
        glass.indices = NdArray::from_u32(vec![2, 3], &turned);
        place_signals(&mut frag, Beams::LowAndHigh).unwrap();
        let lamps = lamps_of(&frag);
        assert_eq!(lamps[1..], [("door_dside_f".into(), 255), ("indicator_lm1".into(), 5)]);
    }

    #[test]
    fn a_small_side_window_that_leans_forwards_is_no_mirror_signal() {
        // Glass on the left door whose rear end is `lean` further out per metre.
        let looks_ahead = |lean: f32| {
            let corners = [[0., 0.], [-0.1, 0.], [-0.1, 0.1]].map(|[y, z]| [y * lean - 1., y + 0.5, z + 0.6]);
            let lamp = Lamp { model: 0, geometry: 0, face: 0, bone: 0, number: 0, corners, at: corners[0] };
            faces_forwards(&[&lamp])
        };
        assert_eq!([-1., 0., 0.1, 0.6].map(looks_ahead), [false, false, false, true]);
    }
}
