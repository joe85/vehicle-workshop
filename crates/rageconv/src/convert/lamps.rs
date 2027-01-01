//! Attach rear lamps to their own light joints. Front lamps and mirror signals are in `signals`.
//!
//! GTA V switches a lamp by the number in its vertex colour alpha, whatever bone it is skinned to, so many cars
//! leave their lamp strips on trim bones (`misc_v`, `chassis`) or on another lamp's joint. GTA VI switches a lamp by
//! its bone. Such a strip therefore stays permanently on or off, or lights up with the wrong lamp.
//!
//! A triangle moves to its lamp's joint only when both bones are fixed to the same part. Moving a strip from the boot
//! lid to a joint on the body would leave it hanging in the air when the lid opens. Lamps on the lid get joints of
//! their own, with the names and the parent that stock cars use. Lamps on other moving parts, such as a bumper or a rear
//! door, also get joints there, which borrow the light (see `attach_lamps`).
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::lamp_cover::{lamp_light, LEAST_LIGHT};
use super::signals::{add_joint, is_front_joint, joint, lamps, zones, Lamp, Point, SAME_SPOT};
use crate::geometry::encode::permute_vertexdata;
use crate::gta6::lamp_lenses::{dominant, rows3_f32, tri_all, tris};
use crate::ir::{Bone, Drawable, Fragment, Geometry, Shader, Texture};
use crate::skeleton::derive::{apply_plan, worlds_any, DerivationPlan, DerivedBone};
use crate::value::{NdArray, Value};

pub(super) const LAMP_SHADER: &str = "vehicle_lightsemissive";
/// GTA V lamp numbers of the rear lamps, with the joint that switches them in GTA VI.
pub(super) const LAMP_JOINTS: [(i128, &str); 9] = [
    (3, "taillight_l"),
    (4, "taillight_r"),
    (7, "indicator_lr"),
    (8, "indicator_rr"),
    (9, "brakelight_l"),
    (10, "brakelight_r"),
    (11, HIGH_STOP),
    (12, "reversinglight_l"),
    (13, "reversinglight_r"),
];
pub(super) const LID: &str = "boot";
/// The third brake light, behind or above the rear window.
pub(super) const HIGH_STOP: &str = "brakelight_m";
/// Left and right lamp number, with the joints for lamps on the boot lid. See `shared_lights` for their light.
const LID_JOINTS: [([i128; 2], [&str; 2]); 4] = [
    ([3, 4], ["taillight_m", "taillight_m1"]),
    ([7, 8], ["indicator_lm", "indicator_rm"]),
    ([9, 10], ["brakelight_m1", "brakelight_m2"]),
    ([12, 13], ["reversinglight_m", "reversinglight_m1"]),
];
/// Start of the names of all joints for tail lamps.
const TAIL: &str = "taillight_";
const PAIRED_LAMPS: [&str; 3] = [TAIL, "brakelight_", "reversinglight_"];
/// Starts of the names of GTA V bones that move or come off, so nothing on them is fixed to the body.
const MOVING_PARTS: [&str; 12] = [
    "door_", "bumper_", "wheel", "hub_", "suspension_", "steering", "window", "windscreen", "wing_", "spoiler", "roof",
    "extra_",
];
/// The lids have exactly these names. Authors give trim on them longer ones, such as `boot_st`.
const LIDS: [&str; 2] = ["bonnet", LID];
/// Outer lamps on the body.
pub(crate) const OUTER_TAILS: [&str; 2] = ["taillight_l", "taillight_r"];
pub(crate) const OUTER_STOPS: [&str; 2] = ["brakelight_l", "brakelight_r"];
/// Range of the surface that the stock cars list for the lamps that glow with their light, times the factor that some of
/// them have for it (one detail level, square metres). The game divides the light by it, so a tiny lamp would blind and
/// a huge one would stay dark.
///
/// Only a few stock cars have such lamps as rear signals and reversing lights, and theirs are large. The lower limit of
/// those is that of the other signals, because the same light on a small lamp has to be as easy to see.
const GLOW_AREAS: [(&str, [f32; 2]); 12] = [
    (HIGH_STOP, [0.0033, 0.0067]),
    ("brakelight_", [0.0007, 0.017]),
    ("indicator_lm", [0.0011, 0.0032]),
    ("indicator_rm", [0.0011, 0.0032]),
    ("indicator_lf", [0.0011, 0.0103]),
    ("indicator_rf", [0.0011, 0.0103]),
    ("indicator_", [0.0011, 0.025]),
    ("drlight_", [0.0014, 0.0291]),
    ("headlight_hi_", [0.0004, 0.0675]),
    ("headlight_", [0.0007, 0.106]),
    ("reversinglight_", [0.0011, 0.0075]),
    (TAIL, [0.0037, 0.032]),
];
/// A lamp disappears behind another one when that covers more than this share of it.
pub(super) const MOST: f32 = 0.5;
/// Key of the lamp surface in the extras of a converted geometry, by the bones of the light and of the lamp.
pub(crate) const GLOW_FACES: &str = "lamp_areas";
/// Key of the bone of every joint number that the vertices of such a geometry use.
pub(crate) const GLOW_BONES: &str = "lamp_bones";
/// Follows the name of a lamp joint in that of another bone for the same lamp. The game finds a light by the joint's name,
/// so this one has none.
pub(crate) const SPARE: &str = "_spare";
/// Palette positions are stored in one byte per vertex.
const MAX_PALETTE: usize = 256;
/// Vertices that one draw can address.
const MAX_VERTICES: usize = 1 << 16;
const FULL_WEIGHT: i128 = 255;

fn moves(bone: &Bone) -> bool {
    let name = bone.name.to_ascii_lowercase();
    LIDS.contains(&name.as_str()) || MOVING_PARTS.iter().any(|p| name.starts_with(p))
}

/// The bone whose movement `bone` follows: itself when it can move, else its closest moving ancestor or the root.
pub(crate) fn carrier(bones: &[Bone], mut bone: usize) -> usize {
    for _ in 0..bones.len() {
        match usize::try_from(bones[bone].parent) {
            Ok(parent) if parent < bones.len() && !moves(&bones[bone]) => bone = parent,
            _ => break,
        }
    }
    bone
}

fn find(bones: &[Bone], name: &str) -> Option<usize> {
    bones.iter().position(|b| b.name.eq_ignore_ascii_case(name))
}

/// The bone that switches the lamp `name`. Some cars have several with that name, for instance one on the body and one
/// on a door. Then it is the first that is fixed to the body.
pub(super) fn find_joint(bones: &[Bone], name: &str) -> Option<usize> {
    let fixed = |i: &usize| bones[*i].name.eq_ignore_ascii_case(name) && !moves(&bones[carrier(bones, *i)]);
    (0..bones.len()).find(fixed).or_else(|| find(bones, name))
}

/// Leaves one bone with the name of each rear lamp joint. GTA VI finds a light by name, so with a second bone of that
/// name the lamps, their glass and their light could end up on different ones.
fn merge_joints(drawable: &mut Drawable) {
    let Some(skeleton) = &mut drawable.skeleton else { return };
    let bones = &mut skeleton.bones;
    let mut moved = vec![];
    for (_, name) in LAMP_JOINTS {
        let Some(joint) = find_joint(bones, name) else { continue };
        let part = carrier(bones, joint);
        for i in (0..bones.len()).filter(|&i| i != joint) {
            if bones[i].name.eq_ignore_ascii_case(name) {
                if carrier(bones, i) == part {
                    moved.push((i as i64, joint as i64));
                }
                bones[i].name = format!("{name}{SPARE}");
            }
        }
    }
    let geometries = drawable.lods.iter_mut().flatten().flat_map(|l| &mut l.models).flat_map(|m| &mut m.geometries);
    for bone in geometries.filter_map(|g| g.bone_palette.as_mut()).flatten() {
        if let Some((_, joint)) = moved.iter().find(|(spare, _)| spare == bone) {
            *bone = *joint;
        }
    }
}

/// The (lowercase) name of a lamp joint without the ending that keeps the game from finding a light for it.
pub(crate) fn plain_name(name: &str) -> &str {
    name.split_once(SPARE).map_or(name, |(plain, _)| plain)
}

/// Whether the game can find a light for the (lowercase) joint `name`.
pub(crate) fn has_light(name: &str) -> bool {
    !name.contains(SPARE)
}

/// Whether a lamp on `bone` already has a light that works like the one of `joint`. The left and right lamps of these
/// kinds always light up together, and authors often give both the same number.
pub(super) fn has_same_light(bone: &Bone, joint: &str) -> bool {
    let name = bone.name.to_ascii_lowercase();
    let known = LAMP_JOINTS.iter().map(|j| j.1).chain(LID_JOINTS.iter().flat_map(|j| j.1)).any(|j| j == name);
    known && PAIRED_LAMPS.iter().any(|kind| name.starts_with(kind) && joint.starts_with(kind))
}

/// Whether each vertex belongs to the lamp and follows one of the palette bones that `on` accepts.
fn lit_vertices(g: &Geometry, lamp: i128, on: impl Fn(usize) -> bool) -> Option<Vec<bool>> {
    let v = &g.vertices;
    let palette = g.bone_palette.as_ref().filter(|p| !p.is_empty())?;
    let (ids, weights) = (v.blend_indices.as_ref()?, v.blend_weights.as_ref()?);
    let colors = v.colors.first()?.as_ref()?;
    if colors.shape.get(1) != Some(&4) || ids.shape != weights.shape {
        return None;
    }
    let accepted: Vec<bool> = palette.iter().map(|&b| usize::try_from(b).is_ok_and(&on)).collect();
    let (slots, full) = dominant(v);
    Some(
        (0..v.count())
            .map(|i| {
                colors.get_int(4 * i + 3) == lamp
                    && full[i] == FULL_WEIGHT
                    && accepted.get(slots[i]).copied().unwrap_or(false)
            })
            .collect(),
    )
}

/// Centre of the lamp's triangles that move with the lid and need `joint` for their light.
fn centre_on_lid<'a>(
    lamps: impl Iterator<Item = &'a Geometry>,
    bones: &[Bone],
    lid: usize,
    (lamp, joint): (i128, &str),
) -> Option<[f64; 3]> {
    let needs = |b: usize| {
        carrier(bones, b) == lid && (bones[b].name.eq_ignore_ascii_case(joint) || !has_same_light(&bones[b], joint))
    };
    let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for g in lamps {
        let Some(lit) = lit_vertices(g, lamp, |b| b < bones.len() && needs(b)) else {
            continue;
        };
        let faces = tris(&g.indices);
        let points = rows3_f32(&g.vertices.positions);
        for (face, _) in faces.iter().zip(tri_all(&faces, &lit)).filter(|(_, whole)| *whole) {
            for &i in face {
                for k in 0..3 {
                    lo[k] = lo[k].min(points[i][k]);
                    hi[k] = hi[k].max(points[i][k]);
                }
            }
        }
    }
    (lo[0] <= hi[0]).then(|| [0, 1, 2].map(|k| (lo[k] as f64 + hi[k] as f64) / 2.))
}

/// Adds the joints that the lamps on the boot lid need. Returns each lamp number with its joint.
fn add_lid_joints(frag: &mut Fragment) -> Result<Vec<(i128, &'static str)>, String> {
    let drawable = &mut frag.drawable;
    let Some(skeleton) = &drawable.skeleton else {
        return Ok(vec![]);
    };
    let bones = &skeleton.bones;
    let Some(lid) = find(bones, LID) else {
        return Ok(vec![]);
    };
    let worlds = worlds_any(bones)?;
    let mut plan = DerivationPlan::new("native");
    let mut joints = vec![];
    for (numbers, names) in LID_JOINTS {
        // The highest level decides, the others only follow it.
        let centres = [(numbers[0], names[0]), (numbers[1], names[1])].map(|(lamp, joint)| {
            let body = LAMP_JOINTS.iter().find(|j| j.0 == lamp).and_then(|j| find(bones, j.1));
            if body.is_some_and(|b| carrier(bones, b) == lid) {
                return None;
            }
            drawable.lods.iter().flatten().find_map(|level| {
                let lamps = level.models.iter().flat_map(|m| &m.geometries).filter(|g| is_lamp(&drawable.shaders, g));
                centre_on_lid(lamps, bones, lid, (lamp, joint))
            })
        });
        let mut present: Vec<_> = numbers
            .into_iter()
            .zip(centres)
            .zip(names)
            .filter_map(|((lamp, c), name)| Some((lamp, c?, name)))
            .collect();
        // One lamp in the middle uses the first name, but a signal has to blink with its side.
        if PAIRED_LAMPS.iter().any(|kind| names[0].starts_with(kind)) {
            present.iter_mut().zip(names).for_each(|(lamp, name)| lamp.2 = name);
        }
        for (lamp, centre, name) in present {
            match find(bones, name) {
                Some(own) if carrier(bones, own) != lid => continue,
                Some(_) => {}
                None => {
                    let mut world = worlds[0];
                    for (row, c) in world.iter_mut().zip(centre) {
                        row[3] = c;
                    }
                    plan.bones.push(DerivedBone::new(
                        name,
                        LID,
                        world,
                        "lamp",
                        "centre of the lamp on the boot lid",
                        vec![LID.into()],
                        "VN lid lamp hierarchy, HY placement",
                        vec![],
                    ));
                }
            }
            joints.push((lamp, name));
        }
    }
    if !plan.bones.is_empty() {
        drawable.skeleton = Some(apply_plan(skeleton, &plan)?);
    }
    Ok(joints)
}

/// The lamps that shine with the light of another joint, as (joint of the lamp, joint of the light).
///
/// The game has lights for the joints on the lid, but weaker ones: the signals there would blink with the light of the
/// mirrors, and tail lamps would not get brighter with outer ones that brake. The joints on other moving parts have no
/// light at all. The game looks up the light of a lamp by the first joint of each vertex, whatever its weight, and moves
/// the vertex with the joints that have weight. So these lamps can have the light of the lamp on the body and still move
/// with their part. The light on the body only is on when that joint has a lamp.
pub(crate) fn shared_lights(d: &Drawable) -> Vec<(usize, usize)> {
    let Some(bones) = d.skeleton.as_ref().map(|s| &s.bones) else { return vec![] };
    let lit: HashSet<usize> = d.lods.iter().flatten().flat_map(|l| lamps(l, &d.shaders)).map(|l| l.bone).collect();
    let outer = |number: i128| LAMP_JOINTS.iter().find(|j| j.0 == number).and_then(|j| find_joint(bones, j.1));
    let pairs = LID_JOINTS.iter().flat_map(|(numbers, names)| numbers.iter().zip(names));
    let on_lid = pairs.filter_map(|(&number, name)| Some((find(bones, name)?, outer(number)?)));
    let on_lid = on_lid.filter(|&(lid, o)| lit.contains(&o) && carrier(bones, lid) != carrier(bones, o));
    let on_parts = (0..bones.len()).filter_map(|i| Some((i, light_of_spare(bones, i, &lit)?)));
    on_lid.chain(on_parts).collect()
}

/// The joint that a lamp on a joint without a light of its own borrows the light from. Outer lamps that brake with the
/// tail lamps leave no lamp on the joint for the brakes (see `share_outer_stops`).
fn light_of_spare(bones: &[Bone], spare: usize, lit: &HashSet<usize>) -> Option<usize> {
    let name = bones[spare].name.to_ascii_lowercase();
    if has_light(&name) {
        return None;
    }
    let own = find_joint(bones, plain_name(&name))?;
    let tail = OUTER_STOPS.iter().position(|&stop| stop == plain_name(&name)).map(|side| OUTER_TAILS[side]);
    let tail = tail.and_then(|name| find_joint(bones, name)).filter(|tail| lit.contains(tail));
    Some(if lit.contains(&own) { own } else { tail.unwrap_or(own) })
}

pub(super) fn is_lamp(shaders: &[Shader], g: &Geometry) -> bool {
    let shader = usize::try_from(g.shader_index).ok().and_then(|i| shaders.get(i));
    shader.and_then(|s| s.name.as_deref()) == Some(LAMP_SHADER)
}

/// Moves lamp triangles of every level to their light joints. Returns the triangle count per joint.
/// `lid_joints` adds the joints for lamps on the boot lid and lets the outer lamps brake with the tail lamps on cars that
/// need it.
pub fn bind_lamps_to_joints(frag: &mut Fragment, lid_joints: bool) -> Result<Vec<(&'static str, usize)>, String> {
    let lid = if lid_joints {
        merge_joints(&mut frag.drawable);
        add_missing_joints(&mut frag.drawable)?;
        add_lid_joints(frag)?
    } else {
        vec![]
    };
    let drawable = &mut frag.drawable;
    let Some(bones) = drawable.skeleton.as_ref().map(|s| s.bones.clone()) else {
        return Ok(vec![]);
    };
    let joints: Vec<(i128, &'static str, usize)> = LAMP_JOINTS
        .into_iter()
        .chain(lid)
        .filter_map(|(lamp, name)| Some((lamp, name, find(&bones, name)?)))
        .collect();
    let mut moved: Vec<(&'static str, usize)> = vec![];
    for g in drawable
        .lods
        .iter_mut()
        .flatten()
        .flat_map(|l| &mut l.models)
        .flat_map(|m| &mut m.geometries)
    {
        if !is_lamp(&drawable.shaders, g) {
            continue;
        }
        for &(lamp, name, joint) in &joints {
            let n = bind(g, &bones, lamp, joint);
            if n == 0 {
                continue;
            }
            match moved.iter_mut().find(|(k, _)| *k == name) {
                Some((_, total)) => *total += n,
                None => moved.push((name, n)),
            }
        }
    }
    if lid_joints {
        for (name, n) in bind_lamps_on_parts(drawable)? {
            match moved.iter_mut().find(|(k, _)| *k == name) {
                Some((_, total)) => *total += n,
                None => moved.push((name, n)),
            }
        }
        share_outer_stops(drawable, &bones);
    }
    Ok(moved)
}

/// The lamps behind the rear wheels with the number `lamp`, for every level.
fn behind(levels: &[Vec<Lamp>], lamp: i128, rear: f32) -> impl Iterator<Item = Vec<&Lamp>> {
    levels.iter().map(move |lamps| lamps.iter().filter(|l| l.number == lamp && l.at[1] < rear).collect())
}

fn lamps_by_level(d: &Drawable) -> Vec<Vec<Lamp>> {
    d.lods.iter().map(|level| level.as_ref().map_or(vec![], |level| lamps(level, &d.shaders))).collect()
}

/// Adds the joints that the rear lamps of a car have no bone for. Those on the boot lid get their own (see
/// `add_lid_joints`), but the high brake light has the same name everywhere.
fn add_missing_joints(d: &mut Drawable) -> Result<(), String> {
    let Some(bones) = d.skeleton.as_ref().map(|s| s.bones.clone()) else { return Ok(()) };
    let Some(zones) = zones(&bones)? else { return Ok(()) };
    let levels = lamps_by_level(d);
    for (lamp, name) in LAMP_JOINTS.into_iter().filter(|j| find(&bones, j.1).is_none()) {
        let on_lid = |l: &Lamp| bones[carrier(&bones, l.bone)].name.eq_ignore_ascii_case(LID);
        let wanted = |l: &&&Lamp| name == HIGH_STOP || !on_lid(l);
        // The highest level decides, the others only follow it.
        let found = behind(&levels, lamp, zones.rear)
            .map(|lamps| lamps.iter().filter(wanted).flat_map(|l| l.corners.map(|p| (l.bone, p))).collect::<Vec<_>>())
            .find(|places| !places.is_empty());
        if let Some(places) = found {
            joint(d, name, &places)?;
        }
    }
    Ok(())
}

/// Lights the rear lamps that are on another moving part than the joint of their light. Returns the triangles per joint.
fn bind_lamps_on_parts(d: &mut Drawable) -> Result<Vec<(&'static str, usize)>, String> {
    let Some(bones) = d.skeleton.as_ref().map(|s| s.bones.clone()) else { return Ok(vec![]) };
    let Some(zones) = zones(&bones)? else { return Ok(vec![]) };
    let levels = lamps_by_level(d);
    let mut moved = vec![];
    for (lamp, name) in LAMP_JOINTS {
        let Some(joint) = find_joint(&bones, name) else { continue };
        let lit = |bone: &Bone| has_same_light(bone, name) || is_lid_joint(bone);
        let dark = |l: &&Lamp| l.bone != joint && !lit(&bones[l.bone]);
        let lamps: Vec<Vec<_>> =
            behind(&levels, lamp, zones.rear).map(|lamps| lamps.into_iter().filter(dark).collect()).collect();
        let n = attach_lamps(d, joint, &lamps)?;
        if n > 0 {
            moved.push((name, n));
        }
    }
    Ok(moved)
}

fn is_lid_joint(bone: &Bone) -> bool {
    LID_JOINTS.iter().flat_map(|j| j.1).any(|name| bone.name.eq_ignore_ascii_case(name))
}

/// Fixes the lamps of every level to `joint`, and those on other moving parts to a joint of their own there. On the first
/// one, they would hang in the air when their part opens or comes off. Returns how many triangles moved.
pub(super) fn attach_lamps(d: &mut Drawable, joint: usize, levels: &[Vec<&Lamp>]) -> Result<usize, String> {
    let Some(bones) = d.skeleton.as_ref().map(|s| s.bones.clone()) else { return Ok(0) };
    let part = |bone: usize| carrier(&bones, bone);
    let mut n = 0;
    for own in levels.iter().flatten().map(|l| part(l.bone)).collect::<BTreeSet<_>>() {
        let here = |lamps: &Vec<&Lamp>| -> Vec<Point> {
            lamps.iter().filter(|l| part(l.bone) == own).flat_map(|l| l.corners).collect()
        };
        let places = levels.iter().map(here).find(|places| !places.is_empty()).unwrap_or_default();
        let target = if own == part(joint) { Some(joint) } else { spare_joint(d, &bones[joint].name, own, &places)? };
        let Some(target) = target else { continue };
        for (level, lamps) in d.lods.iter_mut().zip(levels) {
            for (m, model) in level.iter_mut().flat_map(|l| &mut l.models).enumerate() {
                for (i, g) in model.geometries.iter_mut().enumerate() {
                    let mut mask = vec![false; g.indices.size() / 3];
                    let lamps = lamps.iter().filter(|l| (l.model, l.geometry) == (m, i) && part(l.bone) == own);
                    lamps.for_each(|l| mask[l.face] = true);
                    if mask.contains(&true) {
                        n += attach(g, &mask, target);
                    }
                }
            }
        }
    }
    Ok(n)
}

/// The joint for the lamps called `name` on another moving part. The author can have one there. None if the part has no
/// name of its own.
fn spare_joint(d: &mut Drawable, name: &str, part: usize, places: &[Point]) -> Result<Option<usize>, String> {
    let Some(bones) = d.skeleton.as_ref().map(|s| &s.bones) else { return Ok(None) };
    let is_spare = |b: &Bone| {
        let other = b.name.to_ascii_lowercase();
        !has_light(&other) && plain_name(&other).eq_ignore_ascii_case(name)
    };
    if let Some(known) = (0..bones.len()).find(|&i| is_spare(&bones[i]) && carrier(bones, i) == part) {
        return Ok(Some(known));
    }
    let own_name = format!("{name}{SPARE}_{}", bones[part].name).to_ascii_lowercase();
    add_joint(d, &own_name, part, places)
}

/// Use the native dim tail / bright brake light on both outer clusters, when the car has no separate brake lamps there
/// or they would hide the running light (see `need_the_tails`).
///
/// The light type is selected for the whole vehicle, so only switch when both sides can follow their
/// respective tail joint without moving between body parts. The high stop and lid joints stay independent.
fn share_outer_stops(drawable: &mut Drawable, bones: &[Bone]) {
    let mut pairs = vec![];
    for (tail, stop) in OUTER_TAILS.into_iter().zip(OUTER_STOPS) {
        let (Some(tail), Some(stop)) = (find_joint(bones, tail), find_joint(bones, stop)) else { return };
        if carrier(bones, tail) != carrier(bones, stop) {
            return;
        }
        pairs.push((tail, stop));
    }
    if !need_the_tails(drawable, &pairs) {
        return;
    }
    // Remap all influences, including the vertices on the boundary with a turn signal.
    // Moving only whole triangles can strand a single brake vertex on the other joint.
    for g in drawable.lods.iter_mut().flatten().flat_map(|l| &mut l.models).flat_map(|m| &mut m.geometries) {
        let Some(palette) = g.bone_palette.as_mut() else { continue };
        for &(tail, stop) in &pairs {
            let Some(from) = palette.iter().position(|&b| b == stop as i64) else { continue };
            if let (Some(to), Some(ids)) = (
                palette.iter().position(|&b| b == tail as i64),
                g.vertices.blend_indices.as_mut(),
            ) {
                let mut indices = bytes(ids);
                for id in &mut indices {
                    if palette.get(*id as usize) == Some(&(stop as i64)) {
                        *id = to as u8;
                    }
                }
                *ids = NdArray::from_u8(ids.shape.clone(), &indices);
            } else {
                palette[from] = tail as i64;
            }
        }
    }
}

/// Whether the outer lamps have to brake with the tail lamps, by the (tail, brake) joints of each side.
///
/// The game spreads the light of a joint over the surface of its lamps. On the tail joint, the brake light would also
/// have to light the whole tail lamp and be too weak by day. The stock cars with a separate brake strip therefore have
/// it on its own joint. That needs both lamps on both sides, and neither may disappear behind the other.
fn need_the_tails(drawable: &Drawable, pairs: &[(usize, usize)]) -> bool {
    let mut levels = drawable.lods.iter().flatten().map(|level| lamps(level, &drawable.shaders));
    // The highest level decides, the others only follow it.
    let Some(lamps) = levels.find(|lamps| !lamps.is_empty()) else { return true };
    let on = |joint: usize| -> Vec<_> { lamps.iter().filter(|l| l.bone == joint).map(|l| l.corners).collect() };
    pairs.iter().map(|&(tail, stop)| (on(tail), on(stop))).any(|(tail, stop)| {
        tail.is_empty() || stop.is_empty() || hidden(&tail, &stop) > MOST || hidden(&stop, &tail) > MOST
    })
}

/// Share of a rear lamp that lies behind another one, or in the same place, as seen from behind the car.
fn hidden(lamp: &[[Point; 3]], other: &[[Point; 3]]) -> f32 {
    let (mut all, mut covered) = (0., 0.);
    for face in lamp {
        let [x, y, z] = [0, 1, 2].map(|k| face.iter().map(|p| p[k]).sum::<f32>() / 3.);
        let size = seen_from_behind(face).abs();
        all += size;
        if other.iter().filter_map(|o| depth(o, x, z)).any(|front| front < y + SAME_SPOT) {
            covered += size;
        }
    }
    if all > 0. { covered / all } else { 0. }
}

/// Twice the surface of a triangle as seen from behind. The sign tells which way round its corners are.
pub(super) fn seen_from_behind([a, b, c]: &[Point; 3]) -> f32 {
    (b[0] - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (b[2] - a[2])
}

/// Where along the car a triangle covers the place (x, z), as seen from behind.
pub(super) fn depth(face: &[Point; 3], x: f32, z: f32) -> Option<f32> {
    places_on(face, x, z).map(|shares| shares.iter().zip(face).map(|(s, p)| s * p[1]).sum())
}

/// The shares of the corners of a triangle at the place (x, z), as seen from behind. None beside the triangle.
pub(super) fn places_on(face: &[Point; 3], x: f32, z: f32) -> Option<[f32; 3]> {
    let [a, b, c] = face;
    let all = seen_from_behind(face);
    let p = [x, 0., z];
    let shares = [[p, *b, *c], [*a, p, *c], [*a, *b, p]].map(|part| seen_from_behind(&part) / all);
    // A triangle seen from its edge has no surface, and its shares are no numbers.
    shares.iter().all(|&s| s >= 0.).then_some(shares)
}

/// The lamps that look like one, by the (lowercase) joint name of one of them.
///
/// All tail lamps, all brake lamps but the high one and all reversing lamps light up together. A front lamp or signal
/// only has the one on the other side.
pub(crate) fn family(name: &str) -> String {
    let name = plain_name(name);
    let paired = |kind: &&&str| name.starts_with(**kind) && name != HIGH_STOP;
    PAIRED_LAMPS.iter().find(paired).map_or_else(|| both_sides(name), |kind| kind.to_string())
}

/// One name for a lamp and the same lamp on the other side of the car, by the (lowercase) joint of either.
pub(crate) fn both_sides(name: &str) -> String {
    let name = plain_name(name);
    if let Some((_, [left, _])) = LID_JOINTS.iter().find(|(_, pair)| pair.contains(&name)) {
        return left.to_string();
    }
    match name.rsplit_once('_') {
        Some((kind, place)) => format!("{kind}_{}", place.strip_prefix(['l', 'r']).unwrap_or(place)),
        None => name.into(),
    }
}

/// Surface that the game spreads the light of each lamp joint over: (bone, square metres). `levels` is the number of
/// detail levels that the stock cars add up in this file.
///
/// Every joint of a kind has the same light, so a small lamp would outshine the large one next to it. The lamps of a
/// family therefore all list their average, also those that share one light (see `shared_lights`). A lamp that goes on
/// over other moving parts still counts as one, or a scrap on the bumper would make it twice as bright. If the car has dark
/// glass in front of them, they list as much less as the glass takes away, and shine through it as brightly as the lamps
/// of the stock cars behind their clear covers. Tail lamps keep their dark glass, because they only have to show at
/// night.
///
/// The strips of the stock cars look outwards everywhere. Some authors give theirs a back or build them as solid bodies,
/// and nobody sees the light on the inside. It only counts for a lamp without any other surface.
pub(crate) fn glow_areas(d: &Drawable, levels: usize, textures: &[Texture]) -> Vec<(usize, f32)> {
    let (Some(skeleton), Some(lod)) = (&d.skeleton, d.lods.iter().flatten().next()) else { return vec![] };
    // Surface by the joint of the light and the joint of the lamp: what looks outwards, and all.
    let mut areas: BTreeMap<(usize, usize), [f64; 2]> = BTreeMap::new();
    for g in lod.models.iter().flat_map(|m| &m.geometries) {
        for row in g.extras.get(GLOW_FACES).and_then(Value::as_seq).into_iter().flatten() {
            let row: Vec<f64> = row.as_seq().into_iter().flatten().filter_map(Value::as_f64).collect();
            if let [light, lamp, outwards, all] = row[..] {
                let sum = areas.entry((light as usize, lamp as usize)).or_default();
                *sum = [sum[0] + outwards, sum[1] + all];
            }
        }
    }
    // The names of the brake lamps on the lid start like that of the high one.
    let fits = |name: &str, start: &str| if start == HIGH_STOP { name == start } else { name.starts_with(start) };
    let range = |name: &str| GLOW_AREAS.iter().find(|(start, _)| fits(name, start)).map(|x| x.1);
    let lit: Vec<_> = (areas.into_iter())
        .map(|(joints, [outwards, all])| (joints, if outwards > 0. { outwards } else { all }))
        .filter(|(_, area)| *area > 0.)
        .map(|(joints, area)| (joints, skeleton.bones[joints.0].name.to_ascii_lowercase(), area))
        .filter(|(_, name, _)| has_light(name))
        .collect();
    let is_whole = |lamp: usize| has_light(&skeleton.bones[lamp].name.to_ascii_lowercase());
    let average = |name: &str| {
        let alike = || lit.iter().filter(|(_, other, _)| family(other) == family(name));
        let whole = alike().filter(|x| is_whole(x.0 .1)).count();
        let lamps = if whole > 0 { whole } else { alike().count() };
        (alike().map(|x| x.2).sum::<f64>() / lamps as f64) as f32
    };
    let ahead = |bone: usize| is_front_joint(&skeleton.bones[bone].name.to_ascii_lowercase());
    let light = lamp_light(lod, &d.shaders, textures, ahead);
    let through_glass = |name: &str| {
        let alike = lit.iter().filter(|(_, other, _)| family(other) == family(name)).filter_map(|x| light.get(&x.0 .1));
        let [seen, left] = alike.fold([0.; 2], |sum, x| [sum[0] + x[0], sum[1] + x[1]]);
        if seen > 0. && !name.starts_with(TAIL) { (left / seen).max(LEAST_LIGHT) } else { 1. }
    };
    let listed = |((joint, _), name, area): &((usize, usize), String, f64)| {
        if let Some(face) = super::emergency::emitting_area(name, *area as f32) {
            // Each channel flashes independently, even within the same bar.
            return Some((*joint, face * levels as f32));
        }
        let [low, high] = range(name)?;
        Some((*joint, average(name).clamp(low, high) * through_glass(name) * levels as f32))
    };
    lit.iter().filter_map(listed).collect::<BTreeMap<_, _>>().into_iter().collect()
}

/// Moves the triangles of one lamp to `joint` and returns how many moved.
fn bind(g: &mut Geometry, bones: &[Bone], lamp: i128, joint: usize) -> usize {
    let part = carrier(bones, joint);
    let name = bones[joint].name.to_ascii_lowercase();
    let strays =
        |b: usize| b < bones.len() && b != joint && carrier(bones, b) == part && !has_same_light(&bones[b], &name);
    let Some(lit) = lit_vertices(g, lamp, strays) else {
        return 0;
    };
    let whole = tri_all(&tris(&g.indices), &lit);
    attach(g, &whole, joint)
}

/// Which vertices the triangles that are (or are not) marked have.
fn vertices_of(g: &Geometry, faces: &[[usize; 3]], marked: &[bool], wanted: bool) -> Vec<bool> {
    let mut own = vec![false; g.vertices.count()];
    faces.iter().zip(marked).filter(|(_, &m)| m == wanted).flat_map(|(face, _)| face).for_each(|&i| own[i] = true);
    own
}

/// Gives the marked triangles vertices of their own where they share some with the others. A triangle between two lamps
/// would otherwise light up with neither.
pub(super) fn separate(g: &mut Geometry, marked: &[bool]) {
    let mut faces = tris(&g.indices);
    let shared = vertices_of(g, &faces, marked, false);
    let mut order: Vec<i64> = (0..g.vertices.count() as i64).collect();
    let mut copies: HashMap<usize, usize> = HashMap::new();
    for i in faces.iter_mut().zip(marked).filter(|(_, &m)| m).flat_map(|(face, _)| face) {
        if shared[*i] {
            *i = *copies.entry(*i).or_insert_with(|| {
                order.push(*i as i64);
                order.len() - 1
            });
        }
    }
    if copies.is_empty() || order.len() > MAX_VERTICES {
        return;
    }
    g.vertices = permute_vertexdata(&g.vertices, &order);
    let faces: Vec<u32> = faces.iter().flatten().map(|&i| i as u32).collect();
    g.indices = NdArray::from_u32(vec![faces.len() / 3, 3], &faces);
}

/// Fixes the marked triangles to `joint` and returns how many moved.
pub(super) fn attach(g: &mut Geometry, marked: &[bool], joint: usize) -> usize {
    let slots = |palette: &Vec<i64>| {
        let known = palette.iter().position(|&b| b == joint as i64);
        (known, known.unwrap_or(palette.len()))
    };
    let Some((known, slot)) = g.bone_palette.as_ref().map(slots).filter(|x| x.1 < MAX_PALETTE) else { return 0 };
    separate(g, marked);
    let v = &g.vertices;
    let (Some(ids), Some(weights)) = (&v.blend_indices, &v.blend_weights) else { return 0 };
    let faces = tris(&g.indices);
    // Vertices that are still shared stay with the other triangles.
    let [own, others] = [true, false].map(|wanted| vertices_of(g, &faces, marked, wanted));
    let free: Vec<bool> = own.iter().zip(&others).map(|(own, other)| *own && !other).collect();
    let count = tri_all(&faces, &free).iter().filter(|&&m| m).count();
    if count == 0 {
        return 0;
    }
    let width = ids.shape[1];
    let (mut new_ids, mut new_weights) = (bytes(ids), bytes(weights));
    for i in (0..free.len()).filter(|&i| free[i]) {
        new_ids[i * width..(i + 1) * width].fill(slot as u8);
        new_weights[i * width..(i + 1) * width].fill(0);
        new_weights[i * width] = FULL_WEIGHT as u8;
    }
    let shape = ids.shape.clone();
    g.vertices.blend_indices = Some(NdArray::from_u8(shape.clone(), &new_ids));
    g.vertices.blend_weights = Some(NdArray::from_u8(shape, &new_weights));
    if known.is_none() {
        g.bone_palette.as_mut().unwrap().push(joint as i64);
    }
    count
}

fn bytes(a: &NdArray) -> Vec<u8> {
    (0..a.size()).map(|i| a.get_int(i) as u8).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::VertexData;

    /// chassis > misc_v, taillight_l; chassis > boot > misc_c
    fn bones() -> Vec<Bone> {
        [("chassis", -1), ("misc_v", 0), ("taillight_l", 0), ("boot", 0), ("misc_c", 3)]
            .map(|(name, parent)| Bone { name: name.into(), parent, ..Default::default() })
            .to_vec()
    }

    /// One separate triangle per (palette position, lamp number), with the palette `[misc_v, misc_c]`.
    fn strip(parts: &[(u8, u8)]) -> Geometry {
        let n = 3 * parts.len();
        let mut g = Geometry { bone_palette: Some(vec![1, 4]), ..Default::default() };
        g.vertices = VertexData {
            positions: NdArray::from_f32(vec![n, 3], &vec![0.; 3 * n]),
            colors: vec![Some(NdArray::from_u8(
                vec![n, 4],
                &parts.iter().flat_map(|p| [255, 255, 255, p.1].repeat(3)).collect::<Vec<_>>(),
            ))],
            blend_indices: Some(NdArray::from_u8(
                vec![n, 4],
                &parts.iter().flat_map(|p| [p.0, 0, 0, 0].repeat(3)).collect::<Vec<_>>(),
            )),
            blend_weights: Some(NdArray::from_u8(vec![n, 4], &[255, 0, 0, 0].repeat(n))),
            ..Default::default()
        };
        g.indices = NdArray::from_u32(vec![parts.len(), 3], &(0..n as u32).collect::<Vec<_>>());
        g
    }

    #[test]
    fn a_tail_strip_on_body_trim_moves_to_its_joint() {
        let mut g = strip(&[(0, 3), (0, 7)]);
        assert_eq!(bind(&mut g, &bones(), 3, 2), 1);
        assert_eq!(g.bone_palette, Some(vec![1, 4, 2]));
        let (slots, weights) = dominant(&g.vertices);
        assert_eq!(slots, [2, 2, 2, 0, 0, 0], "the indicator stays on its trim bone");
        assert!(weights.iter().all(|&w| w == FULL_WEIGHT));
    }

    #[test]
    fn a_strip_on_the_boot_lid_stays_on_the_lid() {
        let mut g = strip(&[(1, 3)]);
        assert_eq!(bind(&mut g, &bones(), 3, 2), 0);
        assert_eq!(g.bone_palette, Some(vec![1, 4]));
    }

    /// chassis > taillight_l, taillight_r, boot > reversinglight_r
    fn car(parts: &[(u8, u8)]) -> Fragment {
        let bones = [("chassis", -1), ("taillight_l", 0), ("taillight_r", 0), ("boot", 0), ("reversinglight_r", 3)].map(
            |(name, parent)| Bone {
                name: name.into(),
                parent,
                translation: NdArray::from_f32(vec![3], &[0.; 3]),
                rotation: NdArray::from_f32(vec![4], &[0., 0., 0., 1.]),
                scale: NdArray::from_f32(vec![3], &[1.; 3]),
                ..Default::default()
            },
        );
        let mut g = strip(parts);
        g.bone_palette = Some(vec![4]);
        let n = g.vertices.count();
        g.vertices.positions = NdArray::from_f32(vec![n, 3], &[0.2, -2., 0.5, 0.4, -2., 0.5, 0.4, -2., 0.7].repeat(n / 3));
        let mut frag = Fragment::default();
        frag.drawable.skeleton = Some(crate::ir::Skeleton { bones: bones.to_vec(), ..Default::default() });
        frag.drawable.shaders = vec![Shader { name: Some(LAMP_SHADER.into()), ..Default::default() }];
        let model = crate::ir::Model { geometries: vec![g], ..Default::default() };
        frag.drawable.lods = vec![Some(crate::ir::Lod { models: vec![model], ..Default::default() })];
        frag
    }

    #[test]
    fn lamps_on_the_lid_get_their_own_joint_there() {
        // A tail lamp on the reversing joint, next to the real reversing lamp.
        let mut frag = car(&[(0, 4), (0, 13)]);
        assert_eq!(bind_lamps_to_joints(&mut frag, true), Ok(vec![("taillight_m", 1)]));
        let bones = &frag.drawable.skeleton.as_ref().unwrap().bones;
        let new = &bones[5];
        assert_eq!((bones.len(), new.name.as_str(), new.parent), (6, "taillight_m", 3));
        let at = new.translation.to_f32();
        assert!([0.3, -2., 0.6].iter().zip(&at).all(|(a, b): (&f32, _)| (a - b).abs() < 1e-5), "{at:?}");
        let g = &frag.drawable.lods[0].as_ref().unwrap().models[0].geometries[0];
        assert_eq!(g.bone_palette, Some(vec![4, 5]));
        assert_eq!(dominant(&g.vertices).0, [1, 1, 1, 0, 0, 0]);
    }

    #[test]
    fn a_pair_on_the_lid_uses_both_names_and_the_body_stays_alone() {
        let mut frag = car(&[(0, 4), (0, 3)]);
        assert_eq!(bind_lamps_to_joints(&mut frag, true), Ok(vec![("taillight_m", 1), ("taillight_m1", 1)]));
        let mut frag = car(&[(0, 4)]);
        assert_eq!(bind_lamps_to_joints(&mut frag, false), Ok(vec![]));
        assert_eq!(frag.drawable.skeleton.unwrap().bones.len(), 5);
    }

    #[test]
    fn outer_stops_share_the_tail_light_only_when_one_hides_the_other() {
        // In the same place, in front of the tail lamp, behind it, and above it with a light of their own.
        let (shared, own) = ([0, 1, 0, 1], [0, 1, 2, 3]);
        for (gap, rise, expected) in [(0.0004, 0., shared), (0.05, 0., shared), (-0.05, 0., shared), (0.01, 0.3, own)] {
            let mut frag = car(&[(0, 3), (1, 4), (2, 9), (3, 10)]);
            let d = &mut frag.drawable;
            let names = ["chassis", "taillight_l", "taillight_r", "brakelight_l", "brakelight_r"];
            let bones = &mut d.skeleton.as_mut().unwrap().bones;
            bones.iter_mut().zip(names).for_each(|(b, n)| (b.name, b.parent) = (n.into(), if n == "chassis" { -1 } else { 0 }));
            let g = &mut d.lods[0].as_mut().unwrap().models[0].geometries[0];
            g.bone_palette = Some(vec![1, 2, 3, 4]);
            let lamp = |side: f32, y: f32| [[0.2 * side, y, 0.5], [0.4 * side, y, 0.5], [0.4 * side, y, 0.7]].concat();
            let mut points = [lamp(-1., -2.), lamp(1., -2.), lamp(-1., -2. - gap), lamp(1., -2. - gap)].concat();
            for p in points[18..].chunks_exact_mut(3) {
                p[2] += rise;
            }
            g.vertices.positions = NdArray::from_f32(vec![12, 3], &points);
            bind_lamps_to_joints(&mut frag, true).unwrap();
            let g = &frag.drawable.lods[0].as_ref().unwrap().models[0].geometries[0];
            let on: Vec<_> = dominant(&g.vertices).0.chunks(3).map(|c| c[0]).collect();
            assert_eq!(on, expected);
        }
    }

    #[test]
    fn shared_stops_leave_other_channels_and_moving_parts_alone() {
        for (parent, expected) in [(0, [0, 1, 4, 5, 6]), (8, [2, 3, 4, 5, 6])] {
            let mut frag = car(&[(2, 9), (3, 10), (4, 11), (5, 7), (6, 12)]);
            let d = &mut frag.drawable;
            let bones = named(&[
                ("chassis", -1), ("taillight_l", 0), ("taillight_r", 0), ("brakelight_l", 0),
                ("brakelight_r", parent), ("brakelight_m", 0), ("indicator_lr", 0),
                ("reversinglight_l", 0), ("boot", 0),
            ]);
            d.lods[0].as_mut().unwrap().models[0].geometries[0].bone_palette = Some((1..=7).collect());
            share_outer_stops(d, &bones);
            let g = &d.lods[0].as_ref().unwrap().models[0].geometries[0];
            let on: Vec<_> = dominant(&g.vertices).0.chunks(3).map(|c| c[0]).collect();
            assert_eq!(on, expected);
        }
    }

    #[test]
    fn a_mixed_signal_triangle_follows_the_tail_lamp_too() {
        let mut frag = car(&[(0, 3), (1, 4), (2, 9), (3, 10), (4, 7)]);
        let d = &mut frag.drawable;
        let bones = named(&[
            ("chassis", -1), ("taillight_l", 0), ("taillight_r", 0), ("brakelight_l", 0),
            ("brakelight_r", 0), ("indicator_lr", 0),
        ]);
        d.skeleton.as_mut().unwrap().bones = bones.clone();
        let g = &mut d.lods[0].as_mut().unwrap().models[0].geometries[0];
        g.bone_palette = Some((1..=5).collect());
        let ids = g.vertices.blend_indices.as_mut().unwrap();
        let mut mixed = bytes(ids);
        mixed[12 * 4] = 2;
        *ids = NdArray::from_u8(ids.shape.clone(), &mixed);
        share_outer_stops(d, &bones);
        let g = &d.lods[0].as_ref().unwrap().models[0].geometries[0];
        assert_eq!(&dominant(&g.vertices).0[12..], &[0, 4, 4]);
    }

    /// Lamp surface by the bones of the light and of the lamp: what looks outwards, and all.
    fn two_sided(rows: &[(usize, usize, [f64; 2])]) -> Value {
        let row = |&(light, lamp, areas): &(usize, usize, [f64; 2])| {
            let bones = [light, lamp].map(|bone| Value::Int(bone as i128));
            Value::List(bones.into_iter().chain(areas.map(Value::Float)).collect())
        };
        Value::List(rows.iter().map(row).collect())
    }

    /// The same for lamps without a back.
    fn surface(rows: &[(usize, usize, f64)]) -> Value {
        two_sided(&rows.iter().map(|&(light, lamp, area)| (light, lamp, [area; 2])).collect::<Vec<_>>())
    }

    #[test]
    fn emergency_reflectors_get_independent_skeleton_areas() {
        let mut frag = car(&[(0, 0)]);
        let d = &mut frag.drawable;
        let names = ["chassis", "roof_siren1", "roof_siren_m", "emg_grill_bar1_siren1", "roof_siren1_glass"];
        for (b,n) in d.skeleton.as_mut().unwrap().bones.iter_mut().zip(names) { b.name = n.into(); }
        let rows = surface(&[(1,1,0.02), (2,2,0.08), (3,3,0.02), (4,4,0.008)]);
        d.lods[0].as_mut().unwrap().models[0].geometries[0].extras.set(GLOW_FACES, rows);
        assert_eq!(glow_areas(d, 1, &[]), [(1,0.0012),(2,0.0025),(3,0.001314)]);
        assert_eq!(glow_areas(d, 2, &[]), [(1,0.0024),(2,0.005),(3,0.002628)]);
    }

    #[test]
    fn the_back_of_a_lamp_only_counts_without_a_front() {
        let mut frag = car(&[(0, 0)]);
        let d = &mut frag.drawable;
        let names = ["chassis", "brakelight_l", "indicator_lr"];
        d.skeleton.as_mut().unwrap().bones.iter_mut().zip(names).for_each(|(b, n)| b.name = n.into());
        let rows = two_sided(&[(1, 1, [0.005, 0.01]), (2, 2, [0., 0.008])]);
        d.lods[0].as_mut().unwrap().models[0].geometries[0].extras.set(GLOW_FACES, rows);
        assert_eq!(glow_areas(d, 1, &[]), [(1, 0.005), (2, 0.008)]);
    }

    #[test]
    fn the_glowing_surface_stays_within_that_of_stock_lamps() {
        let mut frag = car(&[(0, 0)]);
        let d = &mut frag.drawable;
        let names = ["chassis", "brakelight_l", "indicator_lr", "indicator_lm", "brakelight_m"];
        d.skeleton.as_mut().unwrap().bones.iter_mut().zip(names).for_each(|(b, n)| b.name = n.into());
        let geometries = &mut d.lods[0].as_mut().unwrap().models[0].geometries;
        geometries[0].extras.set(GLOW_FACES, surface(&[(0, 0, 1.), (1, 1, 0.004), (2, 2, 0.001), (3, 3, 0.002)]));
        let mut second = geometries[0].clone();
        second.extras.set(GLOW_FACES, surface(&[(1, 1, 0.006), (4, 4, 0.5)]));
        geometries.push(second);
        let near = |a: Vec<(usize, f32)>, b: [(usize, f32); 4]| {
            assert!(a.len() == 4 && a.iter().zip(b).all(|(x, y)| x.0 == y.0 && (x.1 - y.1).abs() < 1e-6), "{a:?}")
        };
        near(glow_areas(d, 1, &[]), [(1, 0.01), (2, 0.0011), (3, 0.002), (4, 0.0067)]);
        near(glow_areas(d, 2, &[]), [(1, 0.02), (2, 0.0022), (3, 0.004), (4, 0.0134)]);
    }

    #[test]
    fn brake_lamps_on_the_lid_have_the_range_of_the_outer_ones() {
        let mut frag = car(&[(0, 0)]);
        let d = &mut frag.drawable;
        let names = ["chassis", "brakelight_l", "brakelight_m1", "brakelight_m"];
        d.skeleton.as_mut().unwrap().bones.iter_mut().zip(names).for_each(|(b, n)| b.name = n.into());
        let rows = surface(&[1, 2, 3].map(|b| (b, b, 0.012)));
        d.lods[0].as_mut().unwrap().models[0].geometries[0].extras.set(GLOW_FACES, rows);
        assert_eq!(glow_areas(d, 1, &[]), [(1, 0.012), (2, 0.012), (3, 0.0067)]);
    }

    #[test]
    fn a_lamp_on_two_parts_counts_as_one() {
        let mut frag = car(&[(0, 0)]);
        let d = &mut frag.drawable;
        let names = ["indicator_lr", "indicator_rr", "indicator_lr_spare", "indicator_rr_spare_bumper_r"];
        d.skeleton.as_mut().unwrap().bones.iter_mut().zip(names).for_each(|(b, n)| b.name = n.into());
        let mut listed = |rows: &[(usize, usize, f64)]| {
            d.lods[0].as_mut().unwrap().models[0].geometries[0].extras.set(GLOW_FACES, surface(rows));
            glow_areas(d, 1, &[]).into_iter().map(|(joint, area)| (joint, (area * 1e4).round())).collect::<Vec<_>>()
        };
        assert_eq!(listed(&[(0, 0, 0.012), (1, 1, 0.012)]), [(0, 120.), (1, 120.)]);
        assert_eq!(listed(&[(0, 0, 0.012), (1, 1, 0.012), (0, 2, 0.002), (1, 3, 0.002)]), [(0, 140.), (1, 140.)]);
        // The joints of the light can be on a part without a lamp.
        assert_eq!(listed(&[(0, 2, 0.012), (1, 3, 0.012)]), [(0, 120.), (1, 120.)]);
    }

    #[test]
    fn a_lamp_has_one_name_for_both_sides() {
        let pairs = [
            ("taillight_l", "taillight_r"),
            ("taillight_m", "taillight_m1"),
            ("brakelight_m1", "brakelight_m2"),
            ("indicator_lr", "indicator_rr"),
            ("indicator_lm", "indicator_rm"),
            ("indicator_lm1", "indicator_rm1"),
            ("drlight_lf", "drlight_rf"),
            ("headlight_l", "headlight_r"),
            ("headlight_hi_l", "headlight_hi_r"),
        ];
        for (left, right) in pairs {
            assert_eq!(both_sides(left), both_sides(right));
        }
        let names: HashSet<_> = pairs.iter().map(|p| both_sides(p.0)).collect();
        assert_eq!(names.len(), pairs.len());
        assert_ne!(both_sides(HIGH_STOP), both_sides("brakelight_m1"));
    }

    #[test]
    fn lamps_that_light_up_together_list_the_same_surface() {
        let mut frag = car(&[(0, 0)]);
        let d = &mut frag.drawable;
        let names = ["taillight_l", "taillight_m", "indicator_lr", "indicator_rr", "indicator_lm1"];
        d.skeleton.as_mut().unwrap().bones.iter_mut().zip(names).for_each(|(b, n)| b.name = n.into());
        let rows = surface(&[(0, 0, 0.02), (1, 1, 0.005), (2, 2, 0.01), (3, 3, 0.02), (4, 4, 0.002)]);
        d.lods[0].as_mut().unwrap().models[0].geometries[0].extras.set(GLOW_FACES, rows);
        let expected = [0.0125, 0.0125, 0.015, 0.015, 0.002];
        let listed = glow_areas(d, 1, &[]);
        assert!(listed.len() == 5 && listed.iter().zip(expected).all(|(a, b)| (a.1 - b).abs() < 1e-6), "{listed:?}");
        for (a, b, same) in [
            ("brakelight_l", "brakelight_m2", true),
            ("brakelight_l", HIGH_STOP, false),
            ("reversinglight_r", "reversinglight_m", true),
            ("taillight_l", "brakelight_l", false),
            ("indicator_lf", "indicator_rf", true),
            ("indicator_lm1", "indicator_rm1", true),
            ("indicator_lr", "indicator_lm", false),
            ("indicator_lm", "indicator_lm1", false),
            ("drlight_lf", "drlight_rf", true),
            ("headlight_hi_l", "headlight_hi_r", true),
            ("headlight_l", "headlight_hi_l", false),
        ] {
            assert_eq!(family(a) == family(b), same, "{a} {b}");
        }
    }

    #[test]
    fn a_shared_light_lists_its_lamps_once() {
        let mut frag = car(&[(0, 0)]);
        let d = &mut frag.drawable;
        let names = ["chassis", "indicator_lr", "indicator_rr", "boot", "indicator_lm"];
        d.skeleton.as_mut().unwrap().bones.iter_mut().zip(names).for_each(|(b, n)| b.name = n.into());
        // The lamp on the lid has the light of the outer one, and counts as one more lamp of that kind.
        let rows = surface(&[(1, 1, 0.01), (1, 4, 0.004), (2, 2, 0.01)]);
        d.lods[0].as_mut().unwrap().models[0].geometries[0].extras.set(GLOW_FACES, rows);
        let listed = glow_areas(d, 1, &[]);
        assert_eq!(listed.iter().map(|x| x.0).collect::<Vec<_>>(), [1, 2]);
        assert!(listed.iter().all(|x| (x.1 - 0.008).abs() < 1e-6), "{listed:?}");
    }

    #[test]
    fn lamps_on_the_lid_share_the_light_of_an_outer_lamp() {
        // (palette position, lamp number) on taillight_l, taillight_r and the lid, with the expected (lid, outer) joints.
        let both = [("taillight_m", "taillight_l"), ("taillight_m1", "taillight_r")];
        for (parts, expected) in [
            (vec![(0, 3), (1, 4), (2, 3), (2, 4)], &both[..]),
            // One lamp in the middle of the lid.
            (vec![(0, 3), (1, 4), (2, 4)], &both[..1]),
            // The outer joints have no lamps.
            (vec![(2, 3), (2, 4)], &[]),
            (vec![(0, 3), (1, 4)], &[]),
        ] {
            let mut frag = car(&parts);
            let d = &mut frag.drawable;
            d.lods[0].as_mut().unwrap().models[0].geometries[0].bone_palette = Some(vec![1, 2, 3]);
            bind_lamps_to_joints(&mut frag, true).unwrap();
            let bones = &frag.drawable.skeleton.as_ref().unwrap().bones;
            let name = |i: usize| bones[i].name.as_str();
            let shared: Vec<_> = shared_lights(&frag.drawable).into_iter().map(|(a, b)| (name(a), name(b))).collect();
            assert_eq!(shared, expected, "{parts:?}");
        }
    }

    #[test]
    fn a_single_signal_on_the_lid_keeps_its_side() {
        for (number, name) in [(7, "indicator_lm"), (8, "indicator_rm")] {
            assert_eq!(bind_lamps_to_joints(&mut car(&[(0, number)]), true), Ok(vec![(name, 1)]));
        }
    }

    #[test]
    fn trim_on_a_lid_moves_with_the_lid() {
        let bones = [("chassis", -1), ("boot", 0), ("boot_st", 1), ("bonnet_trim", 0), ("window_lr", 0), ("glass", 4)]
            .map(|(name, parent)| Bone { name: name.into(), parent, ..Default::default() });
        assert_eq!([0, 1, 2, 3, 4, 5].map(|b| carrier(&bones, b)), [0, 1, 1, 0, 4, 4]);
    }

    fn named(list: &[(&str, i64)]) -> Vec<Bone> {
        list.iter().map(|&(name, parent)| Bone { name: name.into(), parent, ..Default::default() }).collect()
    }

    #[test]
    fn of_joints_with_one_name_the_lamps_use_the_one_on_the_body() {
        let bones = named(&[("chassis", -1), ("door_dside_f", 0), ("indicator_lr", 1), ("indicator_lr", 0), ("misc_a", 0)]);
        assert_eq!(find_joint(&bones, "indicator_lr"), Some(3));
        // Without one on the body, the first one counts.
        assert_eq!(find_joint(&bones[..3], "indicator_lr"), Some(2));
        let mut frag = car(&[(0, 0)]);
        let d = &mut frag.drawable;
        d.skeleton.as_mut().unwrap().bones = [bones, named(&[("Indicator_lr", 4)])].concat();
        d.lods[0].as_mut().unwrap().models[0].geometries[0].bone_palette = Some(vec![5, 0, 2, 3]);
        merge_joints(d);
        let names: Vec<_> = d.skeleton.as_ref().unwrap().bones.iter().map(|b| b.name.as_str()).collect();
        let spare = "indicator_lr_spare";
        assert_eq!(names, ["chassis", "door_dside_f", spare, "indicator_lr", "misc_a", spare]);
        // Pieces on the same part keep their light. The door keeps its own.
        assert_eq!(d.lods[0].as_ref().unwrap().models[0].geometries[0].bone_palette, Some(vec![3, 0, 2, 3]));
        assert!(has_light("indicator_lr") && !has_light(spare));
        assert!(crate::gta6::lamp_lenses::is_rear_joint(spare));
    }

    #[test]
    fn rear_lamps_on_another_part_borrow_the_light() {
        use crate::convert::signals::tests::{car, lamps_of};
        const DOOR: i64 = 3;
        let lamp = |bone, number, x: f32| (bone, number, [x, -2.3, 0.6], 0.1, 0.05);
        // The car has no joints for its rear lamps. One lamp of the cabin has the number of the tail lamp.
        let mut frag = car(&[
            lamp(0, 3, -0.7),
            lamp(0, 3, -0.6),
            lamp(DOOR, 3, -0.5),
            lamp(0, 9, -0.7),
            lamp(0, 9, -0.6),
            lamp(DOOR, 9, -0.5),
            (DOOR, 3, [-0.7, 0.4, 0.5], 0.01, 0.01),
        ]);
        assert_eq!(bind_lamps_to_joints(&mut frag, true), Ok(vec![("taillight_l", 6), ("brakelight_l", 6)]));
        let [tail, stop] = ["taillight_l", "brakelight_l"].map(|n| [n.to_string(), format!("{n}_spare_door_dside_f")]);
        let names: Vec<_> = lamps_of(&frag).into_iter().map(|x| x.0).collect();
        assert_eq!(names, [&tail[0], &tail[0], &tail[1], &stop[0], &stop[0], &stop[1], "door_dside_f"]);
        let bones = &frag.drawable.skeleton.as_ref().unwrap().bones;
        let at = |name: &str| find(bones, name).unwrap();
        assert!([&tail, &stop].iter().all(|n| (bones[at(&n[0])].parent, bones[at(&n[1])].parent) == (0, DOOR)));
        let mut shared = shared_lights(&frag.drawable);
        shared.sort_unstable();
        let mut expected = [&tail, &stop].map(|n| (at(&n[1]), at(&n[0])));
        expected.sort_unstable();
        assert_eq!(shared, expected);
        // Outer lamps that brake with the tail lamps leave the joint for the brakes empty.
        let lit = HashSet::from([at(&tail[0])]);
        assert_eq!(light_of_spare(bones, at(&stop[1]), &lit), Some(at(&tail[0])));
    }

    #[test]
    fn a_brake_lamp_with_the_number_of_the_other_side_keeps_its_joint() {
        let list = [("chassis", -1), ("brakelight_l", 0), ("brakelight_r", 0), ("indicator_lr", 0), ("brakelight_l_spare", 0)];
        let bones = named(&list);
        for (bone, moved) in [(2, 0), (0, 1), (3, 1), (4, 1)] {
            let mut g = strip(&[(0, 9)]);
            g.bone_palette = Some(vec![bone]);
            assert_eq!(bind(&mut g, &bones, 9, 1), moved, "{bone}");
        }
        // Signals of the two sides blink separately.
        let sides = named(&[("chassis", -1), ("indicator_lr", 0), ("indicator_rr", 0)]);
        let mut g = strip(&[(0, 7)]);
        g.bone_palette = Some(vec![2]);
        assert_eq!(bind(&mut g, &sides, 7, 1), 1);
    }

    #[test]
    fn a_corner_shared_with_another_lamp_is_copied() {
        let mut g = strip(&[(0, 3), (0, 3), (0, 3)]);
        let faces = [[0, 1, 2], [2, 1, 3], [2, 3, 4]];
        g.indices = NdArray::from_u32(vec![3, 3], faces.as_flattened());
        assert_eq!(attach(&mut g, &[true, true, false], 2), 2);
        // The last triangle keeps its corners and its joint.
        let (faces, (slots, _)) = (tris(&g.indices), dominant(&g.vertices));
        assert_eq!((g.vertices.count(), faces[2]), (11, [2, 3, 4]));
        let joints: Vec<_> = faces.iter().map(|f| f.map(|i| slots[i])).collect();
        assert_eq!(joints, [[2; 3], [2; 3], [0; 3]]);
    }

    #[test]
    fn a_joint_on_the_boot_lid_takes_only_lamps_of_the_lid() {
        let mut b = bones();
        b[2].parent = 3;
        assert_eq!(bind(&mut strip(&[(1, 3)]), &b, 3, 2), 1);
        assert_eq!(bind(&mut strip(&[(0, 3)]), &b, 3, 2), 0);
    }
}
