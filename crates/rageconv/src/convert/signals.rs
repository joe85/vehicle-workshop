//! Turn signals.
//!
//! GTA V colours a signal by its texture and switches it by the number in its vertex colour alpha. GTA VI lights the
//! joint. Its cars either have front signals of their own, or daytime strips that turn orange, as on the Obey Animus.
//! Most real cars with LED strips do the latter. Their GTA V models have a second copy of the strip for the signal, or
//! no signal at all.
//!
//! At the rear and on the mirrors the game's own cars always have a separate lamp for the signal. Cars without one get
//! it here, from a part of another lamp and from the glass of the mirror signal.
use super::chunks::remap_glass_geometries;
use super::lamp_glass::is_glass;
use super::lamps::{attach, carrier, find_joint, is_lamp, HIGH_STOP, LID, SPARE};
use crate::gta6::island_indices;
use crate::gta6::lamp_lenses::{_subset, dominant, rows3_f32, tris};
use crate::ir::{Bone, Drawable, Fragment, Geometry, Lod, Shader};
use crate::skeleton::derive::{apply_plan, cross, worlds_any, DerivationPlan, DerivedBone};
use crate::value::NdArray;

/// Joints of the front lamps that glow with their light, left and right.
pub(crate) const FRONT: [&str; 2] = ["indicator_lf", "indicator_rf"];
pub(crate) const DAYTIME: [&str; 2] = ["drlight_lf", "drlight_rf"];
/// Signals on the mirrors. The boot lid uses the names without a number.
const MIRROR: [&str; 2] = ["indicator_lm1", "indicator_rm1"];
/// GTA V lamp numbers.
const ALWAYS_ON: i128 = 0;
const HEADLIGHTS: std::ops::RangeInclusive<i128> = 1..=2;
const SIGNALS: std::ops::RangeInclusive<i128> = 5..=8;
const REVERSING: std::ops::RangeInclusive<i128> = 12..=13;
const STOPS: std::ops::RangeInclusive<i128> = 9..=10;
const FRONT_SIGNALS: [u8; 2] = [5, 6];
const REAR_SIGNALS: [u8; 2] = [7, 8];
/// The names of all signal joints start like this, also those that only carry glass.
const SIGNAL_NAME: &str = "indicator";
/// The joints of the rear signals on the body, left and right.
const REAR: [&str; 2] = ["indicator_lr", "indicator_rr"];
/// A daytime strip lies this close to the headlight on its side (metres).
const NEAR_HEADLIGHT: f32 = 0.25;
/// Triangles of a signal that is a copy of the daytime strip lie this close to those of the strip (metres).
const SAME_SPOT: f32 = 0.004;
/// A strip covers less than this share of a square over its length. A round lens covers about half.
const STRIP_FILL: f32 = 0.2;
/// Shorter pieces of a headlight are trim (metres).
const STRIP_LENGTH: f32 = 0.15;
/// A lamp is only shared when both parts keep at least this much of its surface.
const SMALLEST_SHARE: f32 = 0.25;

type Point = [f32; 3];

/// One rigid triangle of a lamp.
struct Lamp {
    model: usize,
    geometry: usize,
    face: usize,
    bone: usize,
    number: i128,
    corners: [Point; 3],
    at: Point,
}

impl Lamp {
    /// 0 on the left, 1 on the right.
    fn side(&self) -> usize {
        usize::from(self.at[0] > 0.)
    }
}

/// Where the lamps of a car are, by the places of its wheels.
struct Zones {
    front: f32,
    rear: f32,
    side: f32,
}

impl Zones {
    /// Between the wheels and further out than them, where only the mirrors have lamps.
    fn is_beside(&self, p: Point) -> bool {
        (self.rear..=self.front).contains(&p[1]) && p[0].abs() > self.side
    }

    fn beside(&self, l: &Lamp) -> bool {
        SIGNALS.contains(&l.number) && self.is_beside(l.at)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Front {
    /// Signals with a place of their own.
    Own,
    /// The daytime strip also blinks.
    Daytime,
    /// The daytime strip is a part of the headlight and also blinks.
    Headlight,
    Nothing,
}

#[derive(Clone, Copy, PartialEq)]
enum Target {
    Joint(&'static str),
    /// All signals behind the rear wheels light up with the rear signals of their side.
    Rear(usize),
    /// A second copy of the daytime strip.
    Drop,
}

/// Whether the (lowercase) joint carries a front or mirror lamp that glows with its light.
pub(crate) fn is_signal_joint(name: &str) -> bool {
    [FRONT, DAYTIME, MIRROR].concat().contains(&name)
}

fn gap(a: Point, b: Point) -> f32 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt()
}

/// Surface of a triangle.
pub(crate) fn area([a, b, c]: [Point; 3]) -> f32 {
    let side = |p: Point| [0, 1, 2].map(|k| (p[k] - a[k]) as f64);
    cross(side(b), side(c)).iter().map(|x| x * x).sum::<f64>().sqrt() as f32 / 2.
}

fn zones(bones: &[Bone]) -> Result<Option<Zones>, String> {
    let worlds = worlds_any(bones)?;
    let place = |name: &str| {
        let i = bones.iter().position(|b| b.name.eq_ignore_ascii_case(name))?;
        Some([0, 1, 2].map(|k| worlds[i][k][3] as f32))
    };
    let (Some(front), Some(rear)) = (place("wheel_lf"), place("wheel_lr")) else { return Ok(None) };
    Ok((front[1] > rear[1]).then(|| Zones { front: front[1], rear: rear[1], side: front[0].abs() }))
}

/// The lamp triangles that follow one bone and have one lamp number.
fn lamps(level: &Lod, shaders: &[Shader]) -> Vec<Lamp> {
    let mut out = vec![];
    for (model, m) in level.models.iter().enumerate() {
        for (geometry, g) in m.geometries.iter().enumerate().filter(|(_, g)| is_lamp(shaders, g)) {
            let v = &g.vertices;
            let (Some(palette), Some(Some(colors))) = (&g.bone_palette, v.colors.first()) else { continue };
            if v.blend_indices.is_none() || v.blend_weights.is_none() || colors.shape.get(1) != Some(&4) {
                continue;
            }
            let points = rows3_f32(&v.positions);
            let (slots, weights) = dominant(v);
            let number = |i: usize| colors.get_int(4 * i + 3);
            for (face, f) in tris(&g.indices).into_iter().enumerate() {
                let one = f.iter().all(|&i| weights[i] == 255 && slots[i] == slots[f[0]] && number(i) == number(f[0]));
                let Some(&bone) = palette.get(slots[f[0]]).filter(|_| one) else { continue };
                let corners = f.map(|i| points[i]);
                let at = [0, 1, 2].map(|k| corners.iter().map(|p| p[k]).sum::<f32>() / 3.);
                out.push(Lamp { model, geometry, face, bone: bone as usize, number: number(f[0]), corners, at });
            }
        }
    }
    out
}

/// Always-on strips next to the headlights.
fn daytime<'a>(front: &[&'a Lamp], bones: &[Bone]) -> Vec<&'a Lamp> {
    let mut heads: Vec<_> = front.iter().filter(|l| HEADLIGHTS.contains(&l.number)).map(|l| l.at).collect();
    if heads.is_empty() {
        let named = |l: &&&Lamp| bones[l.bone].name.to_ascii_lowercase().starts_with("headlight_");
        heads = front.iter().filter(named).map(|l| l.at).collect();
    }
    let mut groups: Vec<((usize, usize, usize, usize), Vec<&Lamp>)> = vec![];
    for &l in front.iter().filter(|l| l.number == ALWAYS_ON) {
        let key = (l.model, l.geometry, l.bone, l.side());
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, group)) => group.push(l),
            None => groups.push((key, vec![l])),
        }
    }
    let near = |l: &&&Lamp| heads.iter().any(|&h| gap(h, l.at) < NEAR_HEADLIGHT);
    groups.retain(|(_, group)| 2 * group.iter().filter(near).count() > group.len());
    groups.into_iter().flat_map(|(_, group)| group).collect()
}

/// The long and thin pieces of the headlights.
fn strips<'a>(front: &[&'a Lamp]) -> Vec<&'a Lamp> {
    let heads: Vec<_> = front.iter().copied().filter(|l| HEADLIGHTS.contains(&l.number)).collect();
    let corners: Vec<_> = heads.iter().map(|l| l.corners).collect();
    let thin = |piece: &Vec<usize>| {
        let points = || piece.iter().flat_map(|&i| corners[i]);
        let lo = points().fold([f32::INFINITY; 3], |m, p| [0, 1, 2].map(|k| m[k].min(p[k])));
        let hi = points().fold([f32::NEG_INFINITY; 3], |m, p| [0, 1, 2].map(|k| m[k].max(p[k])));
        let length = gap(lo, hi);
        length > STRIP_LENGTH && piece.iter().map(|&i| area(corners[i])).sum::<f32>() < STRIP_FILL * length * length
    };
    island_indices(&corners).into_iter().filter(thin).flatten().map(|i| heads[i]).collect()
}

fn ahead<'a>(lamps: &'a [Lamp], zones: &Zones) -> Vec<&'a Lamp> {
    lamps.iter().filter(|l| l.at[1] > zones.front).collect()
}

fn front_kind(front: &[&Lamp], bones: &[Bone]) -> Front {
    let signals: Vec<_> = front.iter().filter(|l| SIGNALS.contains(&l.number)).collect();
    let day = daytime(front, bones);
    let copies = signals.iter().filter(|s| day.iter().any(|d| gap(s.at, d.at) < SAME_SPOT)).count();
    if !signals.is_empty() && 2 * copies <= signals.len() {
        Front::Own
    } else if !day.is_empty() {
        Front::Daytime
    } else if !strips(front).is_empty() {
        Front::Headlight
    } else {
        Front::Nothing
    }
}

/// What happens to the lamps of one level.
fn targets<'a>(lamps: &'a [Lamp], kind: Front, zones: &Zones, bones: &[Bone]) -> Vec<(&'a Lamp, Target)> {
    let front = ahead(lamps, zones);
    let signals: Vec<_> = front.iter().copied().filter(|l| SIGNALS.contains(&l.number)).collect();
    let to = |list: Vec<&'a Lamp>, joints: [&'static str; 2]| -> Vec<(&'a Lamp, Target)> {
        list.into_iter().map(|l| (l, Target::Joint(joints[l.side()]))).collect()
    };
    let mut out = match kind {
        Front::Own => to(signals, FRONT),
        Front::Daytime => match daytime(&front, bones) {
            // Coarse levels may only have one of the two copies.
            day if day.is_empty() => to(signals, DAYTIME),
            day => {
                let copies = signals.into_iter().map(|l| (l, Target::Drop));
                to(day, DAYTIME).into_iter().chain(copies).collect()
            }
        },
        Front::Headlight => to(strips(&front), DAYTIME),
        Front::Nothing => vec![],
    };
    out.extend(to(lamps.iter().filter(|l| zones.beside(l)).collect(), MIRROR));
    let behind = |l: &&Lamp| SIGNALS.contains(&l.number) && l.at[1] < zones.rear;
    out.extend(lamps.iter().filter(behind).map(|l| (l, Target::Rear(l.side()))));
    out
}

/// The joint `name` on the part that most of the lamps are fixed to. Adds it where the car has none there.
fn joint(d: &mut Drawable, name: &'static str, lamps: &[(usize, Point)]) -> Result<Option<usize>, String> {
    let Some(skeleton) = &mut d.skeleton else { return Ok(None) };
    let bones = &mut skeleton.bones;
    let parts: Vec<_> = lamps.iter().map(|l| carrier(bones, l.0)).collect();
    let Some(&part) = parts.iter().max_by_key(|&&p| parts.iter().filter(|&&q| q == p).count()) else {
        return Ok(None);
    };
    let named = |b: &Bone| b.name.eq_ignore_ascii_case(name);
    if let Some(own) = (0..bones.len()).find(|&i| named(&bones[i]) && carrier(bones, i) == part) {
        return Ok(Some(own));
    }
    let parent = bones[part].name.clone();
    if bones.iter().position(|b| b.name.eq_ignore_ascii_case(&parent)) != Some(part) {
        return Ok(None);
    }
    bones.iter_mut().filter(|b| named(b)).for_each(|b| b.name = format!("{name}{SPARE}"));
    let on_part = || lamps.iter().zip(&parts).filter(|(_, &p)| p == part).map(|(l, _)| l.1);
    let mut world = worlds_any(bones)?[0];
    for (k, row) in world.iter_mut().take(3).enumerate() {
        let (lo, hi) = on_part().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), p| (lo.min(p[k]), hi.max(p[k])));
        row[3] = (lo as f64 + hi as f64) / 2.;
    }
    let mut plan = DerivationPlan::new("native");
    let evidence = "VN signal hierarchy, HY placement";
    let sources = vec![parent.clone()];
    plan.bones.push(DerivedBone::new(name, &parent, world, "lamp", "centre of the lamp", sources, evidence, vec![]));
    let extended = apply_plan(skeleton, &plan)?;
    let added = extended.bones.len() - 1;
    d.skeleton = Some(extended);
    Ok(Some(added))
}

/// Some cars have no rear signal joint, or have it on the boot lid and a part of the lamp on the body. That part gets
/// the joint, because the lid has names of its own.
fn body_joint(d: &mut Drawable, name: &'static str, lamps: Vec<(usize, Point)>) -> Result<(), String> {
    let Some(bones) = d.skeleton.as_ref().map(|s| &s.bones) else { return Ok(()) };
    let on_lid = |b: usize| bones[carrier(bones, b)].name.eq_ignore_ascii_case(LID);
    let body: Vec<_> = lamps.into_iter().filter(|l| !on_lid(l.0)).collect();
    if !body.is_empty() && find_joint(bones, name).is_none_or(on_lid) {
        joint(d, name, &body)?;
    }
    Ok(())
}

/// Gives the signals behind the rear wheels the lamp number of their side.
fn renumber(g: &mut Geometry, faces: &[(usize, usize)]) {
    if faces.is_empty() {
        return;
    }
    let all = tris(&g.indices);
    let Some(Some(colors)) = g.vertices.colors.first_mut() else { return };
    let mut data: Vec<u8> = (0..colors.size()).map(|i| colors.get_int(i) as u8).collect();
    for &(face, side) in faces {
        all[face].iter().for_each(|&i| data[4 * i + 3] = REAR_SIGNALS[side]);
    }
    *colors = NdArray::from_u8(colors.shape.clone(), &data);
}

/// The part of a lamp that becomes the signal of its side: everything beyond `from` along `axis`.
struct Share {
    numbers: std::ops::RangeInclusive<i128>,
    side: usize,
    axis: usize,
    from: f32,
}

impl Share {
    /// Position along the axis, growing outwards or upwards.
    fn reach(axis: usize, p: Point) -> f32 {
        if axis == 0 { p[0].abs() } else { p[axis] }
    }

    fn takes(&self, l: &Lamp, zones: &Zones, bones: &[Bone]) -> bool {
        spare(l, &self.numbers, self.side, zones, bones) && Self::reach(self.axis, l.at) > self.from
    }

    /// Halves the lamp between two of its pieces, or through the middle of its surface when it is a single one.
    fn halve(numbers: &std::ops::RangeInclusive<i128>, side: usize, lamp: &[&Lamp]) -> Option<Self> {
        let corners: Vec<_> = lamp.iter().map(|l| l.corners).collect();
        let size = |k: usize| {
            let values = || corners.iter().flatten().map(|p| p[k]);
            values().fold(f32::NEG_INFINITY, f32::max) - values().fold(f32::INFINITY, f32::min)
        };
        let axis = if size(2) > size(0) { 2 } else { 0 };
        let along = |p: &Point| Self::reach(axis, *p);
        let total: f32 = corners.iter().map(|&t| area(t)).sum();
        let share = |from: f32| {
            let beyond = lamp.iter().filter(|l| Self::reach(axis, l.at) > from);
            beyond.map(|l| area(l.corners)).sum::<f32>() / total
        };
        let mut pieces: Vec<[f32; 2]> = island_indices(&corners)
            .into_iter()
            .map(|piece| {
                let values = || piece.iter().flat_map(|&i| &corners[i]).map(along);
                [values().fold(f32::INFINITY, f32::min), values().fold(f32::NEG_INFINITY, f32::max)]
            })
            .collect();
        pieces.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let mut gaps = vec![];
        let mut end = f32::INFINITY;
        for [low, high] in pieces {
            if low > end {
                gaps.push((low + end) / 2.);
            }
            end = if end.is_finite() { end.max(high) } else { high };
        }
        let mut centres: Vec<f32> = lamp.iter().map(|l| Self::reach(axis, l.at)).collect();
        centres.sort_by(f32::total_cmp);
        let fair = |from: &f32| (SMALLEST_SHARE..=1. - SMALLEST_SHARE).contains(&share(*from));
        let best = |places: Vec<f32>| {
            let off = |from: &f32| (share(*from) - 0.5).abs();
            places.into_iter().filter(fair).min_by(|a, b| off(a).total_cmp(&off(b)))
        };
        let between = centres.windows(2).map(|w| (w[0] + w[1]) / 2.).collect();
        let from = best(gaps).or_else(|| best(between))?;
        Some(Self { numbers: numbers.clone(), side, axis, from })
    }
}

/// Whether a lamp is one of those behind the car that can give a part to the signal. High brake lights can not.
fn spare(l: &Lamp, numbers: &std::ops::RangeInclusive<i128>, side: usize, zones: &Zones, bones: &[Bone]) -> bool {
    let high = bones[l.bone].name.to_ascii_lowercase().starts_with(HIGH_STOP);
    numbers.contains(&l.number) && l.at[1] < zones.rear && l.side() == side && !high
}

/// The parts of the reversing lamps, else of the brake lamps, that signal on a car without rear signals.
fn shares(lamps: &[Lamp], zones: &Zones, bones: &[Bone]) -> Vec<Share> {
    let signals = |l: &Lamp| {
        SIGNALS.contains(&l.number) || REAR.iter().any(|name| bones[l.bone].name.eq_ignore_ascii_case(name))
    };
    if lamps.iter().any(|l| l.at[1] < zones.rear && signals(l)) {
        return vec![];
    }
    let both = |numbers: std::ops::RangeInclusive<i128>| {
        let of = |side| -> Vec<&Lamp> { lamps.iter().filter(|l| spare(l, &numbers, side, zones, bones)).collect() };
        [0, 1].map(|side| Share::halve(&numbers, side, &of(side))).into_iter().collect::<Option<Vec<_>>>()
    };
    both(REVERSING).or_else(|| both(STOPS)).unwrap_or_default()
}

/// Takes the marked triangles out of a geometry, as a lamp of its own with the number `lamp`.
fn part(g: &Geometry, marked: &[bool], lamp: u8) -> Geometry {
    let mut own = _subset(g, marked);
    let n = own.vertices.count();
    let mut colors = match own.vertices.colors.first() {
        Some(Some(c)) if c.shape == [n, 4] => (0..c.size()).map(|i| c.get_int(i) as u8).collect(),
        _ => vec![255; 4 * n],
    };
    colors.iter_mut().skip(3).step_by(4).for_each(|a| *a = lamp);
    let colors = Some(NdArray::from_u8(vec![n, 4], &colors));
    match own.vertices.colors.first_mut() {
        Some(first) => *first = colors,
        None => own.vertices.colors.push(colors),
    }
    own
}

/// Gives cars without rear signals a part of another rear lamp for them.
fn share_rear_lamps(d: &mut Drawable, bones: &[Bone], zones: &Zones) {
    let levels: Vec<Vec<Lamp>> = d.lods.iter().map(|l| l.as_ref().map_or(vec![], |l| lamps(l, &d.shaders))).collect();
    let Some(shares) = levels.iter().find(|l| !l.is_empty()).map(|l| shares(l, zones, bones)) else { return };
    for (level, lamps) in d.lods.iter_mut().zip(&levels) {
        for (m, model) in level.iter_mut().flat_map(|l| &mut l.models).enumerate() {
            let mut added = vec![];
            for (i, g) in model.geometries.iter_mut().enumerate() {
                let mut keep = vec![true; g.indices.size() / 3];
                for share in &shares {
                    let own = lamps.iter().filter(|l| (l.model, l.geometry) == (m, i) && share.takes(l, zones, bones));
                    let mut mask = vec![false; keep.len()];
                    own.for_each(|l| (mask[l.face], keep[l.face]) = (true, false));
                    if mask.contains(&true) {
                        added.push(part(g, &mask, REAR_SIGNALS[share.side]));
                    }
                }
                if keep.contains(&false) && keep.contains(&true) {
                    *g = _subset(g, &keep);
                } else if keep.contains(&false) {
                    // Geometries are addressed by number, so this one stays in the place of the first part.
                    *g = added.pop().unwrap();
                }
            }
            model.geometries.extend(added);
        }
    }
}

/// Some cars only have the glass of a mirror signal. The lamp of other cars is a copy of that glass in the same place,
/// so these get one too.
fn light_mirror_glass(d: &mut Drawable, bones: &[Bone], zones: &Zones) {
    let Drawable { lods, shaders, .. } = d;
    let signal = |b: &i64| {
        let bone = usize::try_from(*b).ok().and_then(|b| bones.get(b));
        bone.is_some_and(|b| b.name.to_ascii_lowercase().starts_with(SIGNAL_NAME))
    };
    for level in lods.iter_mut().flatten() {
        let mut lit = [false; 2];
        lamps(level, shaders).iter().filter(|l| zones.beside(l)).for_each(|l| lit[l.side()] = true);
        let geometries = || level.models.iter().flat_map(|m| &m.geometries);
        let Some(lamp) = geometries().find(|g| is_lamp(shaders, g)).map(|g| g.shader_index) else { continue };
        for model in &mut level.models {
            let mut added = vec![];
            for g in model.geometries.iter().filter(|g| is_glass(shaders, g)) {
                let Some(palette) = g.bone_palette.as_ref().filter(|p| p.iter().any(signal)) else { continue };
                if g.vertices.blend_indices.is_none() || g.vertices.blend_weights.is_none() {
                    continue;
                }
                let points = rows3_f32(&g.vertices.positions);
                let (slots, _) = dominant(&g.vertices);
                for side in [0, 1].into_iter().filter(|&side| !lit[side]) {
                    let own = |f: &[usize; 3]| {
                        f.iter().all(|&i| {
                            let on_joint = palette.get(slots[i]).is_some_and(signal);
                            on_joint && zones.is_beside(points[i]) && usize::from(points[i][0] > 0.) == side
                        })
                    };
                    let mask: Vec<bool> = tris(&g.indices).iter().map(own).collect();
                    if mask.contains(&true) {
                        added.push(Geometry { shader_index: lamp, ..part(g, &mask, FRONT_SIGNALS[side]) });
                    }
                }
            }
            model.geometries.extend(added);
        }
    }
}

/// Moves front and mirror signals of every level to the joints that GTA VI lights. Returns the triangles per joint.
pub fn place_signals(frag: &mut Fragment) -> Result<Vec<(&'static str, usize)>, String> {
    let d = &mut frag.drawable;
    let Some(bones) = d.skeleton.as_ref().map(|s| s.bones.clone()) else { return Ok(vec![]) };
    let Some(zones) = zones(&bones)? else { return Ok(vec![]) };
    share_rear_lamps(d, &bones, &zones);
    light_mirror_glass(d, &bones, &zones);
    let levels: Vec<Vec<Lamp>> =
        d.lods.iter().map(|l| l.as_ref().map_or(vec![], |l| lamps(l, &d.shaders))).collect();
    // The highest level decides, the others only follow it.
    let Some(first) = levels.iter().find(|l| !l.is_empty()) else { return Ok(vec![]) };
    let kind = front_kind(&ahead(first, &zones), &bones);
    let plans: Vec<_> = levels.iter().map(|l| targets(l, kind, &zones, &bones)).collect();

    // The bones and corners of the lamps with a target, from the highest level that has any.
    let places = |target: Target| {
        let of = |plan: &Vec<(&Lamp, Target)>| -> Vec<(usize, Point)> {
            let own = plan.iter().filter(|(_, t)| *t == target);
            own.flat_map(|(l, _)| l.corners.map(|p| (l.bone, p))).collect()
        };
        plans.iter().map(of).find(|p| !p.is_empty())
    };
    let mut moved = vec![];
    for name in [FRONT, DAYTIME, MIRROR].concat() {
        let Some(places) = places(Target::Joint(name)) else { continue };
        let Some(joint) = joint(d, name, &places)? else { continue };
        let bones = &d.skeleton.as_ref().unwrap().bones;
        let part = carrier(bones, joint);
        let fixed: Vec<bool> = (0..bones.len()).map(|b| carrier(bones, b) == part).collect();
        let mut n = 0;
        for (level, plan) in d.lods.iter_mut().zip(&plans) {
            for (m, model) in level.iter_mut().flat_map(|l| &mut l.models).enumerate() {
                for (i, g) in model.geometries.iter_mut().enumerate() {
                    let mut mask = vec![false; g.indices.size() / 3];
                    let own = plan.iter().filter(|(l, t)| *t == Target::Joint(name) && (l.model, l.geometry) == (m, i));
                    own.filter(|(l, _)| fixed[l.bone]).for_each(|(l, _)| mask[l.face] = true);
                    if mask.contains(&true) {
                        n += attach(g, &mask, joint);
                    }
                }
            }
        }
        if n > 0 {
            moved.push((name, n));
        }
    }
    for (side, name) in REAR.into_iter().enumerate() {
        if let Some(places) = places(Target::Rear(side)) {
            body_joint(d, name, places)?;
        }
    }
    let mut first_model = None;
    let mut changed = false;
    for (level, plan) in d.lods.iter_mut().zip(&plans) {
        for (m, model) in level.iter_mut().flat_map(|l| &mut l.models).enumerate() {
            let mut map = vec![];
            let mut kept = vec![];
            for (i, mut g) in std::mem::take(&mut model.geometries).into_iter().enumerate() {
                map.push(kept.len());
                let mut keep = vec![true; g.indices.size() / 3];
                let mut rear = vec![];
                for (l, target) in plan.iter().filter(|(l, _)| (l.model, l.geometry) == (m, i)) {
                    match target {
                        Target::Rear(side) => rear.push((l.face, *side)),
                        Target::Drop => keep[l.face] = false,
                        Target::Joint(_) => {}
                    }
                }
                renumber(&mut g, &rear);
                if !keep.contains(&false) {
                    kept.push(g);
                } else if keep.contains(&true) {
                    kept.push(_subset(&g, &keep));
                }
            }
            changed |= kept.len() != map.len();
            model.geometries = kept;
            // The glass block addresses the first model of the first present level.
            first_model.get_or_insert(map);
        }
    }
    if let Some(map) = first_model.filter(|_| changed) {
        remap_glass_geometries(&mut frag.extras, &map)?;
    }
    Ok(moved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{Model, Skeleton, VertexData};

    const CHASSIS: i64 = 0;
    const DOOR: i64 = 3;
    const SIGNAL: i64 = 4;
    const HEADLIGHT: i64 = 5;

    /// chassis > wheel_lf, wheel_lr, door_dside_f, indicator_lf, headlight_l
    fn bones() -> Vec<Bone> {
        let bone = |name: &str, parent, at: Point| Bone {
            name: name.into(),
            parent,
            translation: NdArray::from_f32(vec![3], &at),
            rotation: NdArray::from_f32(vec![4], &[0., 0., 0., 1.]),
            scale: NdArray::from_f32(vec![3], &[1.; 3]),
            ..Default::default()
        };
        vec![
            bone("chassis", -1, [0.; 3]),
            bone("wheel_lf", 0, [-0.8, 1.4, 0.]),
            bone("wheel_lr", 0, [-0.8, -1.4, 0.]),
            bone("door_dside_f", 0, [-0.8, 0.8, 0.]),
            bone("indicator_lf", 0, [-0.8, 0., 0.]),
            bone("headlight_l", 0, [-0.6, 2., 0.4]),
        ]
    }

    /// One geometry per (bone, lamp number, corner, width, height): a rectangle that faces forwards.
    fn car(parts: &[(i64, u8, Point, f32, f32)]) -> Fragment {
        let geometries = parts.iter().map(|&(bone, number, [x, y, z], w, h)| Geometry {
            vertices: VertexData {
                positions: NdArray::from_f32(vec![4, 3], &[x, y, z, x + w, y, z, x + w, y, z + h, x, y, z + h]),
                colors: vec![Some(NdArray::from_u8(vec![4, 4], &[255, 255, 255, number].repeat(4)))],
                blend_indices: Some(NdArray::from_u8(vec![4, 4], &[0; 16])),
                blend_weights: Some(NdArray::from_u8(vec![4, 4], &[255, 0, 0, 0].repeat(4))),
                ..Default::default()
            },
            indices: NdArray::from_u32(vec![2, 3], &[0, 1, 2, 0, 2, 3]),
            bone_palette: Some(vec![bone]),
            ..Default::default()
        });
        let model = Model { geometries: geometries.collect(), ..Default::default() };
        let mut frag = Fragment::default();
        frag.drawable.skeleton = Some(Skeleton { bones: bones(), ..Default::default() });
        frag.drawable.shaders = vec![Shader { name: Some("vehicle_lightsemissive".into()), ..Default::default() }];
        frag.drawable.lods = vec![Some(Lod { models: vec![model], ..Default::default() })];
        frag
    }

    /// The bone and lamp number of every remaining geometry.
    fn lamps_of(frag: &Fragment) -> Vec<(String, i128)> {
        let d = &frag.drawable;
        let bones = &d.skeleton.as_ref().unwrap().bones;
        let geometries = &d.lods[0].as_ref().unwrap().models[0].geometries;
        let name = |g: &Geometry| bones[g.bone_palette.as_ref().unwrap()[dominant(&g.vertices).0[0]] as usize].name.clone();
        geometries.iter().map(|g| (name(g), g.vertices.colors[0].as_ref().unwrap().get_int(3))).collect()
    }

    const LENS: (i64, u8, Point, f32, f32) = (HEADLIGHT, 1, [-0.7, 2., 0.4], 0.1, 0.1);

    fn check(parts: &[(i64, u8, Point, f32, f32)], moved: &[(&'static str, usize)], after: &[(&str, i128)]) -> Fragment {
        let mut frag = car(parts);
        assert_eq!(place_signals(&mut frag).unwrap(), moved);
        assert_eq!(lamps_of(&frag), after.iter().map(|(n, k)| (n.to_string(), *k)).collect::<Vec<_>>());
        frag
    }

    #[test]
    fn a_signal_next_to_the_daytime_strip_keeps_its_own_light() {
        let (strip, signal) = ((CHASSIS, 0, [-0.8, 2., 0.5], 0.3, 0.01), (CHASSIS, 5, [-0.8, 2., 0.4], 0.05, 0.05));
        let after = [("headlight_l", 1), ("chassis", 0), ("indicator_lf", 5)];
        let frag = check(&[LENS, strip, signal], &[("indicator_lf", 2)], &after);
        assert_eq!(frag.drawable.skeleton.unwrap().bones.len(), 6);
    }

    #[test]
    fn a_daytime_strip_blinks_when_the_signal_is_a_copy_of_it_or_missing() {
        let place = |bone, number| (bone, number, [-0.8, 2., 0.5], 0.3, 0.01);
        let after = [("headlight_l", 1), ("drlight_lf", 0)];
        let frag = check(&[LENS, place(SIGNAL, 0), place(SIGNAL, 5)], &[("drlight_lf", 2)], &after);
        let bones = frag.drawable.skeleton.unwrap().bones;
        assert_eq!((bones[6].name.as_str(), bones[6].parent), ("drlight_lf", 0));
        let at = bones[6].translation.to_f32();
        assert!([-0.65, 2., 0.505].iter().zip(&at).all(|(a, b): (&f32, _)| (a - b).abs() < 1e-5), "{at:?}");
        check(&[LENS, place(CHASSIS, 0)], &[("drlight_lf", 2)], &after);
        // Trim that always glows elsewhere is no daytime strip.
        check(&[LENS, (CHASSIS, 0, [-0.1, 2.2, 0.], 0.3, 0.01)], &[], &[("headlight_l", 1), ("chassis", 0)]);
    }

    #[test]
    fn the_strip_in_a_headlight_blinks_when_the_car_has_no_other() {
        let strip = (HEADLIGHT, 1, [-0.8, 2., 0.55], 0.4, 0.01);
        check(&[LENS, strip], &[("drlight_lf", 2)], &[("headlight_l", 1), ("drlight_lf", 1)]);
        check(&[LENS], &[], &[("headlight_l", 1)]);
    }

    #[test]
    fn mirrors_blink_on_their_door_and_the_dashboard_stays() {
        let (mirror, dash) = ((DOOR, 7, [-1., 0.5, 0.6], 0.1, 0.01), (CHASSIS, 5, [-0.4, 0.5, 0.5], 0.01, 0.01));
        let after = [("indicator_lm1", 7), ("chassis", 5)];
        let frag = check(&[mirror, dash], &[("indicator_lm1", 2)], &after);
        assert_eq!(frag.drawable.skeleton.unwrap().bones[6].parent, DOOR);
    }

    #[test]
    fn a_front_signal_behind_the_rear_wheels_joins_the_rear_signal() {
        check(&[(SIGNAL, 5, [-0.7, -2.3, 0.7], 0.1, 0.01)], &[], &[("indicator_lf", 7)]);
    }

    #[test]
    fn a_rear_signal_on_the_body_gets_the_joint_that_was_on_the_lid() {
        let mut frag = car(&[(CHASSIS, 5, [-0.7, -2.3, 0.7], 0.1, 0.01), (4, 7, [-0.5, -2.4, 0.7], 0.1, 0.01)]);
        let bones = &mut frag.drawable.skeleton.as_mut().unwrap().bones;
        bones[3].name = "boot".into();
        bones[4].name = "indicator_lr".into();
        bones[4].parent = 3;
        assert_eq!(place_signals(&mut frag), Ok(vec![]));
        let moved = crate::convert::lamps::bind_lamps_to_joints(&mut frag, true);
        assert_eq!(moved, Ok(vec![("indicator_lr", 2), ("indicator_lm", 2)]));
        assert_eq!(lamps_of(&frag), [("indicator_lr".into(), 7), ("indicator_lm".into(), 7)]);
        let parents: Vec<_> = frag.drawable.skeleton.unwrap().bones[6..].iter().map(|b| b.parent).collect();
        assert_eq!(parents, [CHASSIS, 3]);
    }

    #[test]
    fn a_car_without_rear_signals_gets_the_outer_part_of_another_lamp() {
        let lamp = |number, x| (CHASSIS, number, [x, -2.3, 0.6], 0.04, 0.02);
        let both = |number| [lamp(number, -0.7), lamp(number, -0.6), lamp(number, 0.6), lamp(number, 0.7)];
        // The reversing lamps come before the brake lamps. Joints are bound later, by number.
        let after = |numbers: [i128; 4]| numbers.map(|n| ("chassis", n));
        check(&[both(12), both(9)].concat(), &[], &[after([7, 12, 12, 8]), after([9; 4])].concat());
        check(&both(9), &[], &after([7, 9, 9, 8]));
        // One lamp in a single piece is divided too.
        let frag = check(&[lamp(12, -0.7), lamp(12, 0.7)], &[], &[("chassis", 12), ("chassis", 12), ("chassis", 7), ("chassis", 8)]);
        assert_eq!(frag.drawable.skeleton.unwrap().bones[6].name, "indicator_lr");
        // Nothing changes on a car with a rear signal, or with a lamp on one side only.
        check(&[both(12).to_vec(), vec![lamp(7, -0.8)]].concat(), &[], &[after([12; 4]).to_vec(), vec![("chassis", 7)]].concat());
        check(&[lamp(12, -0.7), lamp(12, -0.6)], &[], &[("chassis", 12); 2]);
    }

    #[test]
    fn the_glass_of_a_mirror_signal_gets_a_lamp() {
        let glass = |x: f32| (SIGNAL, 255, [x, 0.5, 0.6], 0.1, 0.01);
        let car = |parts: &[(i64, u8, Point, f32, f32)], glasses: &[usize]| {
            let mut frag = car(parts);
            let d = &mut frag.drawable;
            d.shaders.push(Shader { name: Some("vehicle_vehglass".into()), ..Default::default() });
            d.skeleton.as_mut().unwrap().bones[SIGNAL as usize].name = "indicator_glass_lf".into();
            d.skeleton.as_mut().unwrap().bones[SIGNAL as usize].parent = DOOR;
            let geometries = &mut d.lods[0].as_mut().unwrap().models[0].geometries;
            glasses.iter().for_each(|&i| geometries[i].shader_index = 1);
            frag
        };
        let mut frag = car(&[LENS, glass(-1.)], &[1]);
        assert_eq!(place_signals(&mut frag), Ok(vec![("indicator_lm1", 2)]));
        let after = [("headlight_l".into(), 1), ("indicator_glass_lf".into(), 255), ("indicator_lm1".into(), 5)];
        assert_eq!(lamps_of(&frag), after);
        let geometries = &frag.drawable.lods[0].as_ref().unwrap().models[0].geometries;
        assert_eq!([1, 2].map(|i| geometries[i].shader_index), [1, 0]);
        // With a lamp of its own the glass stays glass, and so does other glass on the joint.
        let mut frag = car(&[LENS, glass(-1.), (DOOR, 5, [-1., 0.5, 0.6], 0.1, 0.01)], &[1]);
        assert_eq!(place_signals(&mut frag), Ok(vec![("indicator_lm1", 2)]));
        assert_eq!(lamps_of(&frag).len(), 3);
        let mut frag = car(&[LENS, glass(-0.4)], &[1]);
        assert_eq!(place_signals(&mut frag), Ok(vec![]));
        assert_eq!(lamps_of(&frag).len(), 2);
    }

    #[test]
    fn a_joint_on_another_part_makes_way() {
        let mut frag = car(&[(CHASSIS, 5, [-0.8, 2., 0.4], 0.05, 0.05)]);
        frag.drawable.skeleton.as_mut().unwrap().bones[SIGNAL as usize].parent = DOOR;
        assert_eq!(place_signals(&mut frag), Ok(vec![("indicator_lf", 2)]));
        let bones = &frag.drawable.skeleton.as_ref().unwrap().bones;
        assert_eq!((bones[4].name.as_str(), bones[6].name.as_str(), bones[6].parent), ("indicator_lf_spare", "indicator_lf", 0));
    }

    #[test]
    fn a_vehicle_without_four_wheels_is_left_alone() {
        let mut frag = car(&[(CHASSIS, 5, [-0.8, 2., 0.4], 0.05, 0.05)]);
        frag.drawable.skeleton.as_mut().unwrap().bones[1].name = "wheel_f".into();
        assert_eq!(place_signals(&mut frag), Ok(vec![]));
    }
}
