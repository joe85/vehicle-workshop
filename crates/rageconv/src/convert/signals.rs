//! Front lamps and turn signals.
//!
//! GTA V colours a signal by its texture and switches a lamp by the number in its vertex colour alpha. GTA VI lights the
//! joint. Its cars either have front signals of their own, or daytime strips that turn orange, as on the Obey Animus.
//! Most real cars with LED strips do the latter. Their GTA V models have a second copy of the strip for the signal, or
//! no signal at all.
//!
//! Headlights and daytime lights glow with the light of their joints too. Without one they would look the same whether
//! they are on or off.
//!
//! At the rear and on the mirrors the game's own cars always have a separate lamp for the signal. Cars without one get
//! it from their lens (see `lenses`) or from a part of another lamp.
use super::chunks::remap_glass_geometries;
use super::lamps::{attach_lamps, carrier, find_joint, is_lamp, plain_name, separate, HIGH_STOP, LID, SPARE};
use super::lenses::light_lenses;
use super::near::Near;
use crate::gta6::island_indices;
use crate::gta6::lamp_lenses::{_subset, dominant, rows3_f32, tris};
use crate::ir::{Bone, Drawable, Fragment, Geometry, Lod, Shader};
use crate::skeleton::derive::{apply_plan, cross, length, worlds_any, DerivationPlan, DerivedBone};
use crate::value::NdArray;
use std::collections::BTreeSet;

/// Joints of the front lamps that glow with their light, left and right.
pub(crate) const FRONT: [&str; 2] = ["indicator_lf", "indicator_rf"];
pub(crate) const DAYTIME: [&str; 2] = ["drlight_lf", "drlight_rf"];
/// Signals on the mirrors. The boot lid uses the names without a number.
pub(super) const MIRROR: [&str; 2] = ["indicator_lm1", "indicator_rm1"];
/// Headlights: the low beam, and the high beam of cars that have a separate one.
const LOW_BEAM: [&str; 2] = ["headlight_l", "headlight_r"];
const HIGH_BEAM: [&str; 2] = ["headlight_hi_l", "headlight_hi_r"];
/// GTA V lamp numbers.
pub(super) const ALWAYS_ON: i128 = 0;
const HEADLIGHTS: std::ops::RangeInclusive<i128> = 1..=2;
/// Extra lights. Authors use them for the lamps of the high beam and for fog lamps.
const EXTRA_LIGHTS: std::ops::RangeInclusive<i128> = 14..=17;
pub(super) const SIGNALS: std::ops::RangeInclusive<i128> = 5..=8;
const REVERSING: std::ops::RangeInclusive<i128> = 12..=13;
const STOPS: std::ops::RangeInclusive<i128> = 9..=10;
pub(super) const FRONT_SIGNALS: [u8; 2] = [5, 6];
pub(super) const REAR_SIGNALS: [u8; 2] = [7, 8];
/// The joints of the rear signals on the body, left and right.
pub(super) const REAR: [&str; 2] = ["indicator_lr", "indicator_rr"];
/// A daytime strip and a lamp of the high beam lie this close to the headlight on their side (metres).
const NEAR_HEADLIGHT: f32 = 0.25;
/// A lamp that looks sideways on average, within 30 degrees, is a side marker. The daytime strips of the test cars reach
/// 0.76, because they go round the corner of the car, and side markers have 0.99.
const SIDEWAYS: f64 = 0.87;
/// Triangles of a signal that is a copy of the daytime strip lie this close to those of the strip (metres).
pub(super) const SAME_SPOT: f32 = 0.004;
/// A strip covers less than this share of a square over its length, so it is ten times as long as wide. A row of three
/// modules in one piece covers 0.17, a round lens about half.
const STRIP_FILL: f32 = 0.1;
/// Shorter pieces of a headlight are trim (metres).
const STRIP_LENGTH: f32 = 0.15;
/// A lamp is only shared when both parts keep at least this much of its surface.
const SMALLEST_SHARE: f32 = 0.25;

pub(super) type Point = [f32; 3];

/// One rigid triangle of a lamp.
pub(super) struct Lamp {
    pub(super) model: usize,
    pub(super) geometry: usize,
    pub(super) face: usize,
    pub(super) bone: usize,
    pub(super) number: i128,
    pub(super) corners: [Point; 3],
    pub(super) at: Point,
}

impl Lamp {
    /// 0 on the left, 1 on the right.
    pub(super) fn side(&self) -> usize {
        usize::from(self.at[0] > 0.)
    }
}

/// Where the lamps of a car are, by the places of its wheels.
pub(super) struct Zones {
    pub(super) front: f32,
    pub(super) rear: f32,
    side: f32,
}

impl Zones {
    /// Between the wheels and further out than them, where only the mirrors have lamps.
    pub(super) fn is_beside(&self, p: Point) -> bool {
        (self.rear..=self.front).contains(&p[1]) && p[0].abs() > self.side
    }

    /// Whether both places are ahead of the front wheels, or both behind the rear wheels.
    pub(super) fn same_end(&self, a: Point, b: Point) -> bool {
        a[1].min(b[1]) > self.front || a[1].max(b[1]) < self.rear
    }

    pub(super) fn beside(&self, l: &Lamp) -> bool {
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

/// Whether the (lowercase) joint carries a headlight.
pub(crate) fn is_headlight_joint(name: &str) -> bool {
    [LOW_BEAM, HIGH_BEAM].concat().contains(&plain_name(name))
}

/// Whether the (lowercase) joint carries a lamp at the front or in a mirror that glows with its light.
pub(crate) fn is_front_joint(name: &str) -> bool {
    [FRONT, DAYTIME, MIRROR].concat().contains(&plain_name(name)) || is_headlight_joint(name)
}

/// Whether the high beam starts at a lamp of its own, or at the low beam (see `places`). Its other lamps can be anywhere.
pub(crate) fn is_placed(name: &str) -> bool {
    HIGH_BEAM.contains(&name)
}

/// The headlights of the stock vehicle that a conversion is based on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Beams {
    /// Most boats and aircraft have no light for them. Lamps that wait for it would stay dark.
    #[default]
    None,
    Low,
    LowAndHigh,
}

pub(super) fn gap(a: Point, b: Point) -> f32 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt()
}

/// Surface of a triangle.
pub(crate) fn area([a, b, c]: [Point; 3]) -> f32 {
    let side = |p: Point| [0, 1, 2].map(|k| (p[k] - a[k]) as f64);
    cross(side(b), side(c)).iter().map(|x| x * x).sum::<f64>().sqrt() as f32 / 2.
}

pub(super) fn zones(bones: &[Bone]) -> Result<Option<Zones>, String> {
    let worlds = worlds_any(bones)?;
    let place = |name: &str| {
        let i = bones.iter().position(|b| b.name.eq_ignore_ascii_case(name))?;
        Some([0, 1, 2].map(|k| worlds[i][k][3] as f32))
    };
    let (Some(front), Some(rear)) = (place("wheel_lf"), place("wheel_lr")) else { return Ok(None) };
    Ok((front[1] > rear[1]).then(|| Zones { front: front[1], rear: rear[1], side: front[0].abs() }))
}

/// The lamp triangles that follow one bone and have one lamp number.
pub(super) fn lamps(level: &Lod, shaders: &[Shader]) -> Vec<Lamp> {
    let numbered = |g: &Geometry| matches!(g.vertices.colors.first(), Some(Some(c)) if c.shape.get(1) == Some(&4));
    faces(level, |g| is_lamp(shaders, g) && numbered(g), true)
}

/// The triangles of some geometries that follow one bone. If they are `numbered`, they also have one lamp number.
pub(super) fn faces(level: &Lod, wanted: impl Fn(&Geometry) -> bool, numbered: bool) -> Vec<Lamp> {
    let mut out = vec![];
    for (model, m) in level.models.iter().enumerate() {
        for (geometry, g) in m.geometries.iter().enumerate().filter(|(_, g)| wanted(g)) {
            let v = &g.vertices;
            let Some(palette) = &g.bone_palette else { continue };
            if v.blend_indices.is_none() || v.blend_weights.is_none() {
                continue;
            }
            let colors = v.colors.first().and_then(Option::as_ref).filter(|_| numbered);
            let points = rows3_f32(&v.positions);
            let (slots, weights) = dominant(v);
            let number = |i: usize| colors.map_or(ALWAYS_ON, |c| c.get_int(4 * i + 3));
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

fn on_headlight(l: &Lamp, bones: &[Bone]) -> bool {
    LOW_BEAM.iter().any(|name| bones[l.bone].name.eq_ignore_ascii_case(name))
}

/// The lamps of the headlights.
///
/// Some authors let all front lamps glow all the time. Then they are the ones on the joints of the headlights, unless
/// the car has no other front lamps for the day.
fn headlights<'a>(front: &[&'a Lamp], bones: &[Bone]) -> Vec<&'a Lamp> {
    let numbered: Vec<_> = front.iter().copied().filter(|l| HEADLIGHTS.contains(&l.number)).collect();
    if !numbered.is_empty() {
        return numbered;
    }
    let always_on = front.iter().copied().filter(|l| l.number == ALWAYS_ON);
    let (heads, others): (Vec<_>, Vec<_>) = always_on.partition(|l| on_headlight(l, bones));
    if others.is_empty() {
        vec![]
    } else {
        heads
    }
}

/// Always-on lamps that are no headlights, as strips: the lamps of a draw on the same joint and side. Without the side
/// markers, because those can be amber and daytime lights are white.
fn always_on<'a>(front: &[&'a Lamp], bones: &[Bone]) -> Vec<Vec<&'a Lamp>> {
    let heads = headlights(front, bones);
    let other = |l: &&Lamp| l.number == ALWAYS_ON && !heads.iter().any(|h| std::ptr::eq(*h, *l));
    let mut strips: Vec<Vec<&Lamp>> = vec![];
    let key = |l: &Lamp| (l.model, l.geometry, l.bone, l.side());
    for l in front.iter().copied().filter(other) {
        match strips.iter_mut().find(|strip| key(strip[0]) == key(l)) {
            Some(strip) => strip.push(l),
            None => strips.push(vec![l]),
        }
    }
    strips.retain(|strip| !faces_sideways(strip));
    strips
}

/// Whether a lamp lies on the side of the car, by the share of its surface that looks outwards.
fn faces_sideways(lamp: &[&Lamp]) -> bool {
    let normal = |l: &&Lamp| {
        let [a, b, c] = l.corners.map(|p| p.map(f64::from));
        let side = |p: [f64; 3]| [0, 1, 2].map(|k| p[k] - a[k]);
        (cross(side(b), side(c)), a[0].signum())
    };
    let add = |[out, fwd, all]: [f64; 3], (n, side): ([f64; 3], f64)| {
        [out + (side * n[0]).max(0.), fwd + n[1].max(0.), all + length(n)]
    };
    let [out, fwd, all] = lamp.iter().map(normal).fold([0.; 3], add);
    // A flat side marker exceeds SIDEWAYS * all; a 3D side marker housing has top/bottom/end faces
    // that dilute `out / all`, yet still has negligible forward (+Y) area compared to its outward face.
    out > SIDEWAYS * all || (out > 0. && fwd < 0.25 * out)
}

/// Always-on strips next to the headlights.
fn daytime<'a>(front: &[&'a Lamp], bones: &[Bone]) -> Vec<&'a Lamp> {
    let mut heads: Vec<_> = front.iter().filter(|l| HEADLIGHTS.contains(&l.number)).map(|l| l.at).collect();
    if heads.is_empty() {
        heads = front.iter().filter(|l| on_headlight(l, bones)).map(|l| l.at).collect();
    }
    let near = |l: &&&Lamp| heads.iter().any(|&h| gap(h, l.at) < NEAR_HEADLIGHT);
    let mut strips = always_on(front, bones);
    strips.retain(|strip| 2 * strip.iter().filter(near).count() > strip.len());
    strips.into_iter().flatten().collect()
}

/// The headlights without their long and thin pieces, and those pieces. They are daytime strips.
fn strips<'a>(front: &[&'a Lamp], bones: &[Bone]) -> [Vec<&'a Lamp>; 2] {
    let heads = headlights(front, bones);
    let corners: Vec<_> = heads.iter().map(|l| l.corners).collect();
    let thin = |piece: &Vec<usize>| {
        let points = || piece.iter().flat_map(|&i| corners[i]);
        let lo = points().fold([f32::INFINITY; 3], |m, p| [0, 1, 2].map(|k| m[k].min(p[k])));
        let hi = points().fold([f32::NEG_INFINITY; 3], |m, p| [0, 1, 2].map(|k| m[k].max(p[k])));
        let length = gap(lo, hi);
        length > STRIP_LENGTH && piece.iter().map(|&i| area(corners[i])).sum::<f32>() < STRIP_FILL * length * length
    };
    let (strips, modules): (Vec<_>, Vec<_>) = island_indices(&corners).into_iter().partition(thin);
    [modules, strips].map(|pieces| pieces.into_iter().flatten().map(|i| heads[i]).collect())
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
    } else if !strips(front, bones)[1].is_empty() {
        Front::Headlight
    } else {
        Front::Nothing
    }
}

/// Whether a car has any lamps that can blink at its front.
pub(super) fn has_front_signals(lamps: &[Lamp], zones: &Zones, bones: &[Bone]) -> bool {
    front_kind(&ahead(lamps, zones), bones) != Front::Nothing
}

/// What the highest level says about the front lamps of a car.
#[derive(Clone, Copy)]
struct Plan {
    kind: Front,
    /// The headlights have daytime strips.
    strips: bool,
    beams: Beams,
}

impl Plan {
    fn new(lamps: &[Lamp], zones: &Zones, bones: &[Bone], beams: Beams) -> Self {
        let front = ahead(lamps, zones);
        let kind = front_kind(&front, bones);
        let [modules, strips] = strips(&front, bones);
        // Headlights that are nothing but strips have to light up with the beam, unless the car can't blink otherwise.
        let strips = !strips.is_empty() && (!modules.is_empty() || kind == Front::Headlight);
        Self { kind, strips, beams }
    }
}

/// What happens to the lamps of one level.
fn targets<'a>(lamps: &'a [Lamp], plan: Plan, zones: &Zones, bones: &[Bone]) -> Vec<(&'a Lamp, Target)> {
    let front = ahead(lamps, zones);
    let signals: Vec<_> = front.iter().copied().filter(|l| SIGNALS.contains(&l.number)).collect();
    let to = |list: Vec<&'a Lamp>, joints: [&'static str; 2]| -> Vec<(&'a Lamp, Target)> {
        list.into_iter().map(|l| (l, Target::Joint(joints[l.side()]))).collect()
    };
    let mut out = match plan.kind {
        // Nothing but the signals blinks, so all other lamps can be daytime lights.
        Front::Own => [to(signals, FRONT), to(always_on(&front, bones).concat(), DAYTIME)].concat(),
        Front::Daytime => match daytime(&front, bones) {
            // Coarse levels may only have one of the two copies.
            day if day.is_empty() => to(signals, DAYTIME),
            day => {
                let copies = signals.into_iter().map(|l| (l, Target::Drop));
                to(day, DAYTIME).into_iter().chain(copies).collect()
            }
        },
        Front::Headlight | Front::Nothing => vec![],
    };
    let [mut modules, strips] = strips(&front, bones);
    if plan.strips {
        out.extend(to(strips, DAYTIME));
    } else {
        modules.extend(strips);
    }
    // A fixed bumper indicator can share the low beam's lamp number.
    // Moving its mesh to a retractable headlight lifts it out of the bumper.
    if let Some(cover) = bones.iter().position(|b| b.name.eq_ignore_ascii_case("light_cover")) {
        let moving = LOW_BEAM.map(|name| bones.iter().any(|b| b.name.eq_ignore_ascii_case(name) && b.parent == cover as i64));
        modules.retain(|l| !moving[l.side()] || !bones[l.bone].name.eq_ignore_ascii_case(FRONT[l.side()]));
    }
    let extra = front.iter().copied().filter(|l| EXTRA_LIGHTS.contains(&l.number)).collect();
    match plan.beams {
        Beams::None => {}
        Beams::Low => out.extend(to([modules, extra].concat(), LOW_BEAM)),
        Beams::LowAndHigh => out.extend([to(modules, LOW_BEAM), to(extra, HIGH_BEAM)].concat()),
    }
    out.extend(to(lamps.iter().filter(|l| zones.beside(l)).collect(), MIRROR));
    let behind = |l: &&Lamp| SIGNALS.contains(&l.number) && l.at[1] < zones.rear;
    out.extend(lamps.iter().filter(behind).map(|l| (l, Target::Rear(l.side()))));
    out
}

/// The bones and corners of the lamps that tell where the joint for a target belongs.
///
/// The high beam starts at its lamps next to the low beam, or else at the low beam. Lamps further away, such as fog lamps
/// in the bumper, only glow with it.
fn places(plan: &[(&Lamp, Target)], target: Target) -> Vec<(usize, Point)> {
    let with = |target: Target| plan.iter().filter(move |(_, t)| *t == target).map(|(l, _)| *l);
    let mut lamps: Vec<&Lamp> = with(target).collect();
    if let Some(side) = HIGH_BEAM.iter().position(|name| target == Target::Joint(name)).filter(|_| !lamps.is_empty()) {
        let low: Vec<_> = with(Target::Joint(LOW_BEAM[side])).collect();
        if !low.is_empty() {
            let neighbours = Near::new(low.iter().map(|h| h.at), NEAR_HEADLIGHT);
            lamps.retain(|l| neighbours.any(l.at, |_| true));
            if lamps.is_empty() {
                lamps = low;
            }
        }
    }
    lamps.into_iter().flat_map(|l| l.corners.map(|p| (l.bone, p))).collect()
}

/// The joint `name` on a part that the lamps are fixed to: the author's own one, or else a new one on the part with most
/// of them. The game finds a light by the name of the joint, so other bones lose it.
pub(super) fn joint(d: &mut Drawable, name: &'static str, lamps: &[(usize, Point)]) -> Result<Option<usize>, String> {
    let Some(skeleton) = &mut d.skeleton else { return Ok(None) };
    let bones = &mut skeleton.bones;
    let parts: Vec<_> = lamps.iter().map(|l| carrier(bones, l.0)).collect();
    // Count each corner once. Keep the original order so the last corner wins a tie.
    let mut counts = vec![0usize; bones.len()];
    for &part in &parts {
        counts[part] += 1;
    }
    let Some(&most) = parts.iter().max_by_key(|&&part| counts[part]) else {
        return Ok(None);
    };
    let named = |b: &Bone| b.name.eq_ignore_ascii_case(name);
    let own = (0..bones.len()).find(|&i| named(&bones[i]) && counts[carrier(bones, i)] > 0);
    if own.is_none() && !has_own_name(bones, most) {
        return Ok(None);
    }
    let others = bones.iter_mut().enumerate().filter(|(i, b)| Some(*i) != own && named(b));
    others.for_each(|(_, b)| b.name = format!("{name}{SPARE}"));
    if own.is_some() {
        return Ok(own);
    }
    let on_part: Vec<_> = lamps.iter().zip(&parts).filter(|(_, &p)| p == most).map(|(l, _)| l.1).collect();
    add_joint(d, name, most, &on_part)
}

/// New joints find their part by its name.
fn has_own_name(bones: &[Bone], part: usize) -> bool {
    bones.iter().position(|b| b.name.eq_ignore_ascii_case(&bones[part].name)) == Some(part)
}

/// Adds a joint in the middle of a lamp on a moving part.
pub(super) fn add_joint(d: &mut Drawable, name: &str, part: usize, lamp: &[Point]) -> Result<Option<usize>, String> {
    let Some(skeleton) = d.skeleton.as_ref().filter(|s| has_own_name(&s.bones, part)) else { return Ok(None) };
    let parent = skeleton.bones[part].name.clone();
    let mut world = worlds_any(&skeleton.bones)?[0];
    for (k, row) in world.iter_mut().take(3).enumerate() {
        let (lo, hi) = lamp.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), p| (lo.min(p[k]), hi.max(p[k])));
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

/// Some cars have no joint for a rear lamp, or have it on the boot lid and a part of the lamp on the body. That part gets
/// the joint, because the lid has names of its own.
pub(super) fn body_joint(d: &mut Drawable, name: &'static str, lamps: Vec<(usize, Point)>) -> Result<(), String> {
    let Some(bones) = d.skeleton.as_ref().map(|s| &s.bones) else { return Ok(()) };
    let on_lid = |b: usize| bones[carrier(bones, b)].name.eq_ignore_ascii_case(LID);
    let body: Vec<_> = lamps.into_iter().filter(|l| !on_lid(l.0)).collect();
    if !body.is_empty() && find_joint(bones, name).is_none_or(on_lid) {
        joint(d, name, &body)?;
    }
    Ok(())
}

/// Gives lamp triangles another lamp number.
pub(super) fn renumber(g: &mut Geometry, faces: &[(usize, u8)]) {
    if faces.is_empty() {
        return;
    }
    let count = g.indices.size() / 3;
    for number in faces.iter().map(|x| x.1).collect::<BTreeSet<_>>() {
        let mut own = vec![false; count];
        faces.iter().filter(|x| x.1 == number).for_each(|x| own[x.0] = true);
        separate(g, &own);
    }
    let all = tris(&g.indices);
    let Some(Some(colors)) = g.vertices.colors.first_mut() else { return };
    let mut data: Vec<u8> = (0..colors.size()).map(|i| colors.get_int(i) as u8).collect();
    for &(face, number) in faces {
        all[face].iter().for_each(|&i| data[4 * i + 3] = number);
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

/// A copy of the marked triangles of a geometry, as a lamp with the number `lamp` and another material.
pub(super) fn part(g: &Geometry, marked: &[bool], lamp: u8, shader_index: i64) -> Geometry {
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
    Geometry { shader_index, ..own }
}

/// Takes lamps out of a geometry: the marked triangles of each, with its number and material. Returns them as geometries
/// of their own. When nothing else is left, one of them stays, because geometries are addressed by number.
pub(super) fn take(g: &mut Geometry, lamps: &[(Vec<bool>, u8, i64)]) -> Vec<Geometry> {
    let keep: Vec<bool> = (0..g.indices.size() / 3).map(|face| !lamps.iter().any(|(mask, ..)| mask[face])).collect();
    let mut own: Vec<_> = lamps.iter().map(|(mask, number, shader)| part(g, mask, *number, *shader)).collect();
    if keep.contains(&true) && keep.contains(&false) {
        *g = _subset(g, &keep);
    } else if keep.contains(&false) {
        *g = own.pop().unwrap();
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
                let own = |share: &Share| {
                    let mut mask = vec![false; g.indices.size() / 3];
                    let own = lamps.iter().filter(|l| (l.model, l.geometry) == (m, i) && share.takes(l, zones, bones));
                    own.for_each(|l| mask[l.face] = true);
                    mask.contains(&true).then_some((mask, REAR_SIGNALS[share.side], g.shader_index))
                };
                let parts: Vec<_> = shares.iter().filter_map(own).collect();
                added.extend(take(g, &parts));
            }
            model.geometries.extend(added);
        }
    }
}

/// Moves the front lamps and mirror signals of every level to the joints that GTA VI lights. Returns the triangles per
/// joint.
pub fn place_signals(frag: &mut Fragment, beams: Beams) -> Result<Vec<(&'static str, usize)>, String> {
    let d = &mut frag.drawable;
    let Some(bones) = d.skeleton.as_ref().map(|s| s.bones.clone()) else { return Ok(vec![]) };
    let Some(zones) = zones(&bones)? else { return Ok(vec![]) };
    light_lenses(d, &bones, &zones);
    share_rear_lamps(d, &bones, &zones);
    let levels: Vec<Vec<Lamp>> =
        d.lods.iter().map(|l| l.as_ref().map_or(vec![], |l| lamps(l, &d.shaders))).collect();
    // The highest level decides, the others only follow it.
    let Some(first) = levels.iter().find(|l| !l.is_empty()) else { return Ok(vec![]) };
    let plan = Plan::new(first, &zones, &bones, beams);
    let plans: Vec<_> = levels.iter().map(|l| targets(l, plan, &zones, &bones)).collect();

    let places = |target: Target| plans.iter().map(|plan| places(plan, target)).find(|p| !p.is_empty());
    let mut moved = vec![];
    for name in [FRONT, DAYTIME, MIRROR, LOW_BEAM, HIGH_BEAM].concat() {
        let Some(places) = places(Target::Joint(name)) else { continue };
        let Some(joint) = joint(d, name, &places)? else { continue };
        let own = |x: &(&_, Target)| x.1 == Target::Joint(name);
        let lamps: Vec<Vec<&Lamp>> =
            plans.iter().map(|plan| plan.iter().filter(|x| own(x)).map(|x| x.0).collect()).collect();
        let n = attach_lamps(d, joint, &lamps)?;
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
                        Target::Rear(side) => rear.push((l.face, REAR_SIGNALS[*side])),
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
pub(super) mod tests {
    use super::*;
    use crate::convert::lamps::shared_lights;
    use crate::ir::{Model, Skeleton, VertexData};
    use crate::skeleton::derive::lamp_points;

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
    pub(in crate::convert) fn car(parts: &[(i64, u8, Point, f32, f32)]) -> Fragment {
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
    pub(in crate::convert) fn lamps_of(frag: &Fragment) -> Vec<(String, i128)> {
        let d = &frag.drawable;
        let bones = &d.skeleton.as_ref().unwrap().bones;
        let geometries = &d.lods[0].as_ref().unwrap().models[0].geometries;
        let name = |g: &Geometry| bones[g.bone_palette.as_ref().unwrap()[dominant(&g.vertices).0[0]] as usize].name.clone();
        geometries.iter().map(|g| (name(g), g.vertices.colors[0].as_ref().unwrap().get_int(3))).collect()
    }

    #[test]
    fn the_two_halves_of_a_strip_get_their_own_corners() {
        // Three rectangles in a row, the middle one across the centre line.
        let mut frag = car(&[(CHASSIS, 7, [-0.5, -2.3, 0.6], 0.4, 0.02)]);
        let g = &mut frag.drawable.lods[0].as_mut().unwrap().models[0].geometries[0];
        let points = [-0.5, -0.1, 0.1, 0.5].map(|x| [[x, -2.3, 0.6], [x, -2.3, 0.62]]);
        let faces = [0, 2, 4].map(|i| [[i, i + 2, i + 1], [i + 1, i + 2, i + 3]]);
        g.vertices.positions = NdArray::from_f32(vec![8, 3], points.as_flattened().as_flattened());
        g.vertices.colors = vec![Some(NdArray::from_u8(vec![8, 4], &[7; 32]))];
        (g.vertices.blend_indices, g.vertices.blend_weights) = (None, None);
        g.indices = NdArray::from_u32(vec![6, 3], faces.as_flattened().as_flattened());
        renumber(g, &[(0, 7), (1, 7), (2, 7), (3, 8), (4, 8), (5, 8)]);
        let number = |i: usize| g.vertices.colors[0].as_ref().unwrap().get_int(4 * i + 3);
        let numbers: Vec<_> = tris(&g.indices).iter().map(|f| f.map(number)).collect();
        assert_eq!(numbers, [[7; 3], [7; 3], [7; 3], [8; 3], [8; 3], [8; 3]]);
    }

    const LENS: (i64, u8, Point, f32, f32) = (HEADLIGHT, 1, [-0.7, 2., 0.4], 0.1, 0.1);

    #[test]
    fn lamp_joint_counts_corners_by_carrier_and_breaks_ties_in_source_order() {
        let parent = |parts: &[i64]| {
            let mut d = car(&[]).drawable;
            let places: Vec<_> = parts.iter().map(|&p| (p as usize, [0.; 3])).collect();
            let index = joint(&mut d, "drlight_lf", &places).unwrap()?;
            Some(d.skeleton.unwrap().bones[index].parent)
        };
        assert_eq!(parent(&[]), None);
        // The headlight and the chassis move together. The door moves independently.
        assert_eq!(parent(&[HEADLIGHT, CHASSIS, DOOR]), Some(CHASSIS));
        assert_eq!(parent(&[DOOR, CHASSIS]), Some(CHASSIS));
        assert_eq!(parent(&[CHASSIS, DOOR]), Some(DOOR));
    }

    fn check(parts: &[(i64, u8, Point, f32, f32)], moved: &[(&'static str, usize)], after: &[(&str, i128)]) -> Fragment {
        let mut frag = car(parts);
        assert_eq!(place_signals(&mut frag, Beams::LowAndHigh).unwrap(), moved);
        assert_eq!(lamps_of(&frag), after.iter().map(|(n, k)| (n.to_string(), *k)).collect::<Vec<_>>());
        frag
    }

    #[test]
    fn a_signal_next_to_the_daytime_strip_keeps_its_own_light() {
        let (strip, signal) = ((CHASSIS, 0, [-0.8, 2., 0.5], 0.3, 0.01), (CHASSIS, 5, [-0.8, 2., 0.4], 0.05, 0.05));
        let after = [("headlight_l", 1), ("drlight_lf", 0), ("indicator_lf", 5)];
        let moved = [("indicator_lf", 2), ("drlight_lf", 2), ("headlight_l", 2)];
        let frag = check(&[LENS, strip, signal], &moved, &after);
        assert_eq!(frag.drawable.skeleton.unwrap().bones.len(), 7);
        // No daytime strip blinks here, so every lamp that always glows can be one.
        let bumper = (CHASSIS, 0, [-0.8, 2., -0.3], 0.1, 0.05);
        let after = [("headlight_l", 1), ("drlight_lf", 0), ("indicator_lf", 5)];
        check(&[LENS, bumper, signal], &moved, &after);
    }

    #[test]
    fn a_daytime_strip_blinks_when_the_signal_is_a_copy_of_it_or_missing() {
        let place = |bone, number| (bone, number, [-0.8, 2., 0.5], 0.3, 0.01);
        let after = [("headlight_l", 1), ("drlight_lf", 0)];
        let moved = [("drlight_lf", 2), ("headlight_l", 2)];
        let frag = check(&[LENS, place(SIGNAL, 0), place(SIGNAL, 5)], &moved, &after);
        let bones = frag.drawable.skeleton.unwrap().bones;
        assert_eq!((bones[6].name.as_str(), bones[6].parent), ("drlight_lf", 0));
        let at = bones[6].translation.to_f32();
        assert!([-0.65, 2., 0.505].iter().zip(&at).all(|(a, b): (&f32, _)| (a - b).abs() < 1e-5), "{at:?}");
        check(&[LENS, place(CHASSIS, 0)], &moved, &after);
        // Trim that always glows elsewhere is no daytime strip.
        let trim = (CHASSIS, 0, [-0.1, 2.2, 0.], 0.3, 0.01);
        check(&[LENS, trim], &[("headlight_l", 2)], &[("headlight_l", 1), ("chassis", 0)]);
    }

    #[test]
    fn the_strip_in_a_headlight_blinks_when_the_car_has_no_other() {
        let strip = (HEADLIGHT, 1, [-0.8, 2., 0.55], 0.4, 0.01);
        let moved = [("drlight_lf", 2), ("headlight_l", 2)];
        check(&[LENS, strip], &moved, &[("headlight_l", 1), ("drlight_lf", 1)]);
        check(&[LENS], &[("headlight_l", 2)], &[("headlight_l", 1)]);
        check(&[strip], &[("drlight_lf", 2)], &[("drlight_lf", 1)]);
    }

    #[test]
    fn strips_in_a_headlight_are_daytime_lights_and_rows_of_modules_are_not() {
        let day = (CHASSIS, 0, [-0.8, 2., 0.6], 0.3, 0.05);
        let in_headlight = |height| (HEADLIGHT, 1, [-0.8, 2., 0.45], 0.3, height);
        let after = |joint| [("headlight_l", 1), ("drlight_lf", 0), (joint, 1)];
        check(&[LENS, day, in_headlight(0.02)], &[("drlight_lf", 4), ("headlight_l", 2)], &after("drlight_lf"));
        check(&[LENS, day, in_headlight(0.06)], &[("drlight_lf", 2), ("headlight_l", 4)], &after("headlight_l"));
        // A car with another daytime light needs something for its low beam.
        let moved = [("drlight_lf", 2), ("headlight_l", 2)];
        check(&[day, in_headlight(0.02)], &moved, &[("drlight_lf", 0), ("headlight_l", 1)]);
    }

    #[test]
    fn bumper_lens_stays_fixed_when_it_shares_the_popup_lamp_number() {
        let parts = [
            (HEADLIGHT, 1, [-0.65, 2., 0.4], 0.1, 0.1),
            (SIGNAL, 1, [-0.65, 2.2, 0.1], 0.1, 0.1),
        ];
        let mut frag = car(&parts);
        let bones = &mut frag.drawable.skeleton.as_mut().unwrap().bones;
        let mut cover = bones[CHASSIS as usize].clone();
        cover.name = "light_cover".into();
        cover.parent = CHASSIS;
        bones[HEADLIGHT as usize].parent = bones.len() as i64;
        bones.push(cover);
        place_signals(&mut frag, Beams::LowAndHigh).unwrap();
        assert_eq!(lamps_of(&frag), [("headlight_l".into(), 1), ("indicator_lf".into(), 1)]);

        let mut fixed = car(&parts);
        place_signals(&mut fixed, Beams::LowAndHigh).unwrap();
        assert!(lamps_of(&fixed).iter().all(|(name, _)| name == "headlight_l"));
    }

    #[test]
    fn headlights_on_trim_light_up_with_the_beam_of_their_side() {
        let on_trim = |x| (CHASSIS, 1, [x, 2., 0.4], 0.1, 0.1);
        // Authors number the lights of the dashboard like headlights.
        let dash = (CHASSIS, 1, [-0.4, 0.5, 0.5], 0.1, 0.1);
        let moved = [("headlight_l", 2), ("headlight_r", 2)];
        check(&[on_trim(-0.7), on_trim(0.6), dash], &moved, &[("headlight_l", 1), ("headlight_r", 1), ("chassis", 1)]);
    }

    #[test]
    fn extra_lights_are_the_high_beam() {
        let (inner, fog) = ((CHASSIS, 14, [-0.5, 2., 0.4], 0.1, 0.1), (CHASSIS, 15, [-0.7, 2., -0.1], 0.1, 0.1));
        let place = |frag: Fragment| {
            let bones = frag.drawable.skeleton.unwrap().bones;
            let joint = bones.iter().find(|b| b.name == "headlight_hi_l").unwrap();
            joint.translation.as_f64_vec().iter().map(|x| (x * 100.).round() as i32).collect::<Vec<_>>()
        };
        let moved = |n| [("headlight_l", 2), ("headlight_hi_l", n)];
        let after = [("headlight_l", 1), ("headlight_hi_l", 14), ("headlight_hi_l", 15)];
        assert_eq!(place(check(&[LENS, inner, fog], &moved(4), &after)), [-45, 200, 45]);
        // The beam of a car that only has fog lamps starts at its headlight.
        assert_eq!(place(check(&[LENS, fog], &moved(2), &[after[0], after[2]])), [-65, 200, 45]);
        for (beams, moved) in [(Beams::Low, vec![("headlight_l", 4)]), (Beams::None, vec![])] {
            assert_eq!(place_signals(&mut car(&[LENS, inner]), beams), Ok(moved));
        }
    }

    #[test]
    fn front_signals_keep_their_light_next_to_daytime_lamps() {
        let strip = |number| (CHASSIS, number, [-0.8, 2., 0.5], 0.3, 0.01);
        let lights = |frag: Fragment| {
            let points = lamp_points(&frag.drawable, frag.drawable.skeleton.as_ref().unwrap()).unwrap();
            points.into_iter().map(|p| p.0).filter(|n| !n.starts_with("headlight_")).collect::<Vec<_>>()
        };
        let mut own = car(&[LENS, strip(0), (SIGNAL, 5, [-0.8, 2., 0.4], 0.05, 0.05)]);
        place_signals(&mut own, Beams::LowAndHigh).unwrap();
        assert_eq!(lights(own), ["indicator_lf", "drlight_lf"]);
        let mut blinking = car(&[LENS, strip(0)]);
        place_signals(&mut blinking, Beams::LowAndHigh).unwrap();
        assert_eq!(lights(blinking), ["drlight_lf"]);
    }

    #[test]
    fn lamps_that_all_glow_are_told_apart_by_their_joints() {
        let (bulb, ring) = ((HEADLIGHT, 0, [-0.7, 2., 0.4], 0.1, 0.1), (CHASSIS, 0, [-0.7, 2., 0.4], 0.2, 0.2));
        let moved = [("drlight_lf", 2), ("headlight_l", 2)];
        check(&[bulb, ring], &moved, &[("headlight_l", 0), ("drlight_lf", 0)]);
        check(&[bulb], &[("drlight_lf", 2)], &[("drlight_lf", 0)]);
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
        assert_eq!(place_signals(&mut frag, Beams::LowAndHigh), Ok(vec![]));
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
        assert_eq!(place_signals(&mut frag, Beams::LowAndHigh), Ok(vec![("indicator_lm1", 2), ("headlight_l", 2)]));
        let after = [("headlight_l".into(), 1), ("indicator_glass_lf".into(), 255), ("indicator_lm1".into(), 5)];
        assert_eq!(lamps_of(&frag), after);
        let geometries = &frag.drawable.lods[0].as_ref().unwrap().models[0].geometries;
        // The lamp gets a material without the pictures of other lamps.
        assert_eq!([1, 2].map(|i| geometries[i].shader_index), [1, 2]);
        assert_eq!(frag.drawable.shaders[2].name, frag.drawable.shaders[0].name);
        // With a lamp of its own the glass stays glass, and so does other glass on the joint.
        let mut frag = car(&[LENS, glass(-1.), (DOOR, 5, [-1., 0.5, 0.6], 0.1, 0.01)], &[1]);
        assert_eq!(place_signals(&mut frag, Beams::LowAndHigh), Ok(vec![("indicator_lm1", 2), ("headlight_l", 2)]));
        assert_eq!(lamps_of(&frag).len(), 3);
        let mut frag = car(&[LENS, glass(-0.4)], &[1]);
        assert_eq!(place_signals(&mut frag, Beams::LowAndHigh), Ok(vec![("headlight_l", 2)]));
        assert_eq!(lamps_of(&frag).len(), 2);
    }

    #[test]
    fn a_headlight_on_two_parts_lights_up_on_both() {
        let lamp = |bone, z| (bone, 1, [-0.8, 2., z], 0.05, 0.05);
        // The joint of the author stays, also with more lamps on the other part.
        let mut frag = car(&[lamp(HEADLIGHT, 0.4), lamp(DOOR, 0.1), lamp(DOOR, 0.2)]);
        assert_eq!(place_signals(&mut frag, Beams::LowAndHigh), Ok(vec![("headlight_l", 6)]));
        let spare = "headlight_l_spare_door_dside_f";
        assert_eq!(lamps_of(&frag), [("headlight_l", 1), (spare, 1), (spare, 1)].map(|(n, k)| (n.to_string(), k)));
        let bone = &frag.drawable.skeleton.as_ref().unwrap().bones[6];
        assert_eq!((bone.name.as_str(), bone.parent), (spare, DOOR));
        assert_eq!(shared_lights(&frag.drawable), [(6, HEADLIGHT as usize)]);
        assert!(is_headlight_joint(spare) && is_front_joint(spare));
    }

    #[test]
    fn side_markers_are_no_daytime_lights() {
        let strip = |x: f32| (CHASSIS, 0, [x, 2.1, 0.4], 0.1, 0.02);
        let mut frag = car(&[(SIGNAL, 5, [-0.8, 2., 0.4], 0.05, 0.05), strip(-0.7), strip(-0.95)]);
        // The second strip faces to the left.
        let marker = &mut frag.drawable.lods[0].as_mut().unwrap().models[0].geometries[2];
        let corners = [[-0.95, 2.1, 0.4], [-0.95, 2., 0.4], [-0.95, 2., 0.42], [-0.95, 2.1, 0.42]];
        marker.vertices.positions = NdArray::from_f32(vec![4, 3], corners.as_flattened());
        assert_eq!(place_signals(&mut frag, Beams::LowAndHigh), Ok(vec![("indicator_lf", 2), ("drlight_lf", 2)]));
        let after = [("indicator_lf", 5), ("drlight_lf", 0), ("chassis", 0)].map(|(n, k)| (n.to_string(), k));
        assert_eq!(lamps_of(&frag), after);
    }

    #[test]
    fn side_marker_box_is_not_a_daytime_light() {
        let mut frag = car(&[(SIGNAL, 5, [-0.8, 2., 0.4], 0.05, 0.05), (CHASSIS, 0, [-1.3, 2.1, 0.4], 0.02, 0.14)]);
        let marker = &mut frag.drawable.lods[0].as_mut().unwrap().models[0].geometries[1];
        // A 3D box on the left side: outer X face (2 tris) + top/bottom/back faces (6 tris).
        // Outward area is ~0.007, forward area is 0 (or tiny), total area > 0.013 -> out / all < 0.87.
        let pos = [
            -1.34f32, 2.00, 0.35, -1.34, 2.14, 0.35, -1.34, 2.14, 0.40, -1.34, 2.00, 0.40, // outer -X
            -1.32, 2.00, 0.40, -1.32, 2.14, 0.40, // top
            -1.32, 2.00, 0.35, -1.32, 2.14, 0.35, // bottom
        ];
        marker.vertices.positions = NdArray::from_f32(vec![8, 3], &pos);
        marker.indices = NdArray::from_u16(vec![18], &[
            0, 2, 1, 0, 3, 2, // outer -X
            3, 4, 5, 3, 5, 2, // top +Z
            0, 1, 7, 0, 7, 6, // bottom -Z
        ]);
        marker.vertices.colors = vec![Some(NdArray::from_u8(vec![8, 4], &[0; 32]))];
        marker.vertices.blend_indices = Some(NdArray::from_u8(vec![8, 4], &[0; 32]));
        marker.vertices.blend_weights = Some(NdArray::from_u8(vec![8, 4], &[255, 0, 0, 0].repeat(8)));
        assert_eq!(place_signals(&mut frag, Beams::LowAndHigh), Ok(vec![("indicator_lf", 2)]));
        assert_eq!(lamps_of(&frag), [("indicator_lf".into(), 5), ("chassis".into(), 0)]);
    }

    #[test]
    fn a_joint_on_another_part_makes_way() {
        let mut frag = car(&[(CHASSIS, 5, [-0.8, 2., 0.4], 0.05, 0.05)]);
        frag.drawable.skeleton.as_mut().unwrap().bones[SIGNAL as usize].parent = DOOR;
        assert_eq!(place_signals(&mut frag, Beams::LowAndHigh), Ok(vec![("indicator_lf", 2)]));
        let bones = &frag.drawable.skeleton.as_ref().unwrap().bones;
        assert_eq!((bones[4].name.as_str(), bones[6].name.as_str(), bones[6].parent), ("indicator_lf_spare", "indicator_lf", 0));
        // Of two on the same part the first stays.
        let mut frag = car(&[(CHASSIS, 1, [-0.8, 2., 0.4], 0.05, 0.05)]);
        frag.drawable.skeleton.as_mut().unwrap().bones[SIGNAL as usize].name = "headlight_l".into();
        assert_eq!(place_signals(&mut frag, Beams::LowAndHigh), Ok(vec![("headlight_l", 2)]));
        assert_eq!(lamps_of(&frag), [("headlight_l".into(), 1)]);
        assert_eq!(frag.drawable.skeleton.unwrap().bones[HEADLIGHT as usize].name, "headlight_l_spare");
    }

    #[test]
    fn a_vehicle_without_four_wheels_is_left_alone() {
        let mut frag = car(&[(CHASSIS, 5, [-0.8, 2., 0.4], 0.05, 0.05)]);
        frag.drawable.skeleton.as_mut().unwrap().bones[1].name = "wheel_f".into();
        assert_eq!(place_signals(&mut frag, Beams::LowAndHigh), Ok(vec![]));
    }
}
