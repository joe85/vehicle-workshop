//! Attach rear lamps to their own light joints. Front and mirror signals are in `signals`.
//!
//! GTA V switches a lamp by the number in its vertex colour alpha, whatever bone it is skinned to, so many cars
//! leave their lamp strips on trim bones (`misc_v`, `chassis`) or on another lamp's joint. GTA VI switches a lamp by
//! its bone. Such a strip therefore stays permanently on or off, or lights up with the wrong lamp.
//!
//! A triangle moves to its lamp's joint only when both bones are fixed to the same part. Moving a strip from the boot
//! lid to a joint on the body would leave it hanging in the air when the lid opens. Lamps on the lid get joints of
//! their own, with the names and the parent that stock cars use.
use crate::gta6::lamp_lenses::{dominant, rows3_f32, tri_all, tris};
use crate::ir::{Bone, Drawable, Fragment, Geometry, Shader};
use crate::skeleton::derive::{apply_plan, worlds_any, DerivationPlan, DerivedBone};
use crate::value::{NdArray, Value};

const LAMP_SHADER: &str = "vehicle_lightsemissive";
/// GTA V lamp numbers of the rear lamps, with the joint that switches them in GTA VI.
const LAMP_JOINTS: [(i128, &str); 9] = [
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
/// Left and right lamp number, with the joints for lamps on the boot lid. A lid with one lamp of a pair uses the first.
const LID_JOINTS: [([i128; 2], [&str; 2]); 4] = [
    ([3, 4], ["taillight_m", "taillight_m1"]),
    ([7, 8], ["indicator_lm", "indicator_rm"]),
    ([9, 10], ["brakelight_m1", "brakelight_m2"]),
    ([12, 13], ["reversinglight_m", "reversinglight_m1"]),
];
const PAIRED_LAMPS: [&str; 3] = ["taillight_", "brakelight_", "reversinglight_"];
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
/// Surface of one detail level of the lamps that glow with their light, on the stock cars (square metres). The game
/// divides the light by the surface, so a tiny lamp would blind and a huge one would stay dark.
const GLOW_AREAS: [(&str, [f32; 2]); 10] = [
    (HIGH_STOP, [0.0033, 0.0067]),
    ("brakelight_", [0.004, 0.017]),
    ("indicator_lm", [0.0011, 0.0032]),
    ("indicator_rm", [0.0011, 0.0032]),
    ("indicator_lf", [0.0033, 0.0103]),
    ("indicator_rf", [0.0033, 0.0103]),
    ("indicator_", [0.007, 0.025]),
    ("drlight_", [0.0033, 0.0291]),
    ("reversinglight_", [0.006, 0.0075]),
    ("taillight_", [0.0037, 0.032]),
];
/// Key of the lamp surface per bone in the extras of a converted geometry.
pub(crate) const GLOW_FACES: &str = "lamp_areas";
/// Ending of a tail lamp joint without a light. The game finds a light by the joint's name.
pub(crate) const UNLIT: &str = "_strip";
/// Ending of a second bone that had the name of a lamp joint.
pub(crate) const SPARE: &str = "_spare";
/// Palette positions are stored in one byte per vertex.
const MAX_PALETTE: usize = 256;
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

/// The name of a joint without the endings that keep the game from finding a light for it.
pub(crate) fn plain_name(name: &str) -> &str {
    [UNLIT, SPARE].iter().find_map(|ending| name.strip_suffix(ending)).unwrap_or(name)
}

/// Whether the game can find a light for the (lowercase) joint `name`.
pub(crate) fn has_light(name: &str) -> bool {
    !name.ends_with(UNLIT) && !name.ends_with(SPARE)
}

/// Whether a lamp on `bone` already has a light that works like the one of `joint`. The left and right lamps of these
/// kinds always light up together, and authors often give both the same number.
fn has_same_light(bone: &Bone, joint: &str) -> bool {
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
        let present = numbers.into_iter().zip(centres).filter_map(|(lamp, c)| Some((lamp, c?)));
        for ((lamp, centre), name) in present.zip(names) {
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

pub(super) fn is_lamp(shaders: &[Shader], g: &Geometry) -> bool {
    let shader = usize::try_from(g.shader_index).ok().and_then(|i| shaders.get(i));
    shader.and_then(|s| s.name.as_deref()) == Some(LAMP_SHADER)
}

/// Moves lamp triangles of every level to their light joints. Returns the triangle count per joint.
/// `lid_joints` adds the joints for lamps on the boot lid and takes the lights off tail strips that glow by themselves.
pub fn bind_lamps_to_joints(frag: &mut Fragment, lid_joints: bool) -> Result<Vec<(&'static str, usize)>, String> {
    if lid_joints {
        merge_joints(&mut frag.drawable);
    }
    let lid = if lid_joints { add_lid_joints(frag)? } else { vec![] };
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
        share_outer_stops(drawable, &bones);
        unlight_tail_strips(drawable);
    }
    Ok(moved)
}

/// Use the native dim tail / bright brake light on both outer clusters. A separate brake surface can hide
/// the running light several centimetres behind it or occupy a different part of the same lens.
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
    // Remap all influences, including the vertices on the boundary with a turn signal.
    // Moving only whole triangles can strand a single brake vertex, which disables shared
    // lighting for the entire car in unlight_tail_strips.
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

/// Tail strips glow by themselves. The light on their joint would only add bright dots in front of them.
///
/// A car without stop lamps of their own brakes with its outer tail lamps, as about half of the stock cars do. Their
/// joints keep the light, which glows a little with the lights and strongly when braking.
fn unlight_tail_strips(drawable: &mut Drawable) {
    let Some(skeleton) = &mut drawable.skeleton else { return };
    let mut lit = vec![false; skeleton.bones.len()];
    for g in drawable.lods.iter().flatten().flat_map(|l| &l.models).flat_map(|m| &m.geometries) {
        let Some(palette) = g.bone_palette.as_ref().filter(|p| !p.is_empty() && is_lamp(&drawable.shaders, g)) else {
            continue;
        };
        if g.vertices.blend_indices.is_none() || g.vertices.blend_weights.is_none() {
            continue;
        }
        for slot in dominant(&g.vertices).0 {
            if let Some(used) = palette.get(slot).and_then(|&b| lit.get_mut(usize::try_from(b).ok()?)) {
                *used = true;
            }
        }
    }
    let has = |names: [&str; 2]| {
        skeleton.bones.iter().zip(&lit).any(|(b, &lit)| lit && names.iter().any(|n| b.name.eq_ignore_ascii_case(n)))
    };
    let shared = !has(OUTER_STOPS);
    for (bone, _) in skeleton.bones.iter_mut().zip(lit).filter(|(_, lit)| *lit) {
        let name = bone.name.to_ascii_lowercase();
        if shared && OUTER_TAILS.contains(&name.as_str()) {
            continue;
        }
        if name.starts_with("taillight_") && has_light(&name) {
            bone.name = name + UNLIT;
        }
    }
}

/// Surface that the game spreads the light of each lamp joint over: (bone, square metres). `levels` is the number of
/// detail levels that the stock cars add up in this file.
pub(crate) fn glow_areas(d: &Drawable, levels: usize) -> Vec<(usize, f32)> {
    let (Some(skeleton), Some(lod)) = (&d.skeleton, d.lods.iter().flatten().next()) else { return vec![] };
    let mut areas = vec![0f64; skeleton.bones.len()];
    for g in lod.models.iter().flat_map(|m| &m.geometries) {
        for row in g.extras.get(GLOW_FACES).and_then(Value::as_seq).into_iter().flatten() {
            let row: Vec<f64> = row.as_seq().into_iter().flatten().filter_map(Value::as_f64).collect();
            if let [bone, area] = row[..] {
                areas[bone as usize] += area;
            }
        }
    }
    let range = |name: &str| GLOW_AREAS.iter().find(|(start, _)| name.starts_with(start)).map(|x| x.1);
    let rows = skeleton.bones.iter().zip(areas).enumerate().filter(|(_, (_, area))| *area > 0.);
    rows.filter_map(|(i, (bone, area))| {
        let name = bone.name.to_ascii_lowercase();
        let [low, high] = range(&name).filter(|_| has_light(&name))?;
        Some((i, (area as f32).clamp(low, high) * levels as f32))
    })
    .collect()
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

/// Fixes the marked triangles to `joint` and returns how many moved.
pub(super) fn attach(g: &mut Geometry, marked: &[bool], joint: usize) -> usize {
    let v = &g.vertices;
    let (Some(palette), Some(ids), Some(weights)) = (&g.bone_palette, &v.blend_indices, &v.blend_weights) else {
        return 0;
    };
    let faces = tris(&g.indices);
    let mut free = vec![false; v.count()];
    for &i in faces.iter().zip(marked).filter(|(_, &m)| m).flat_map(|(face, _)| face) {
        free[i] = true;
    }
    // A vertex shared with a triangle that stays must stay too.
    for &i in faces.iter().zip(marked).filter(|(_, &m)| !m).flat_map(|(face, _)| face) {
        free[i] = false;
    }
    let count = tri_all(&faces, &free).iter().filter(|&&m| m).count();
    if count == 0 {
        return 0;
    }
    let known = palette.iter().position(|&b| b == joint as i64);
    let slot = known.unwrap_or(palette.len());
    if slot >= MAX_PALETTE {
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
        assert_eq!((bones.len(), new.name.as_str(), new.parent), (6, "taillight_m_strip", 3));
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
    fn outer_tail_lamps_keep_their_light_when_nothing_else_brakes() {
        // The lamps are on the bones 1 to 4 of these.
        for (names, kept) in [
            (["taillight_l", "taillight_r", "brakelight_m", "taillight_m"], true),
            (["taillight_l", "taillight_r", "brakelight_l", "taillight_m"], false),
        ] {
            let mut frag = car(&[(0, 0), (1, 0), (2, 0), (3, 0)]);
            let bones = &mut frag.drawable.skeleton.as_mut().unwrap().bones;
            bones.iter_mut().skip(1).zip(names).for_each(|(b, n)| b.name = n.into());
            frag.drawable.lods[0].as_mut().unwrap().models[0].geometries[0].bone_palette = Some(vec![1, 2, 3, 4]);
            unlight_tail_strips(&mut frag.drawable);
            let after: Vec<_> = frag.drawable.skeleton.unwrap().bones.into_iter().skip(1).map(|b| b.name).collect();
            let tails = names[..2].iter().map(|n| if kept { n.to_string() } else { format!("{n}{UNLIT}") });
            // The lamp on the lid always glows by itself.
            let expected: Vec<_> = tails.chain([names[2].into(), format!("taillight_m{UNLIT}")]).collect();
            assert_eq!(after, expected);
        }
    }

    #[test]
    fn outer_stops_share_the_tail_light_even_when_recessed_or_separate() {
        // Front-to-back separation and vertical offset do not change the light function.
        for (gap, rise) in [(0.0004, 0.), (0.05, 0.), (0.01, 0.3)] {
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
            assert_eq!(on, [0, 1, 0, 1]);
            let lit = frag.drawable.skeleton.unwrap().bones.iter().any(|b| b.name == "taillight_l");
            assert!(lit, "joined tail lamps keep their light");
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
    fn a_mixed_signal_triangle_does_not_disable_both_running_lights() {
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
        unlight_tail_strips(d);
        let g = &d.lods[0].as_ref().unwrap().models[0].geometries[0];
        assert_eq!(&dominant(&g.vertices).0[12..], &[0, 4, 4]);
        let names = &d.skeleton.as_ref().unwrap().bones;
        assert_eq!(names[1].name, "taillight_l");
        assert_eq!(names[2].name, "taillight_r");
    }

    #[test]
    fn the_glowing_surface_stays_within_that_of_stock_lamps() {
        let mut frag = car(&[(0, 0)]);
        let d = &mut frag.drawable;
        let names = ["chassis", "brakelight_l", "indicator_lr", "indicator_lm", "brakelight_m"];
        d.skeleton.as_mut().unwrap().bones.iter_mut().zip(names).for_each(|(b, n)| b.name = n.into());
        let row = |b: usize, a: f64| Value::List(vec![Value::Int(b as i128), Value::Float(a)]);
        let geometries = &mut d.lods[0].as_mut().unwrap().models[0].geometries;
        geometries[0].extras.set(GLOW_FACES, Value::List(vec![row(0, 1.), row(1, 0.004), row(2, 0.001), row(3, 0.002)]));
        let mut second = geometries[0].clone();
        second.extras.set(GLOW_FACES, Value::List(vec![row(1, 0.006), row(4, 0.5)]));
        geometries.push(second);
        let near = |a: Vec<(usize, f32)>, b: [(usize, f32); 4]| {
            assert!(a.len() == 4 && a.iter().zip(b).all(|(x, y)| x.0 == y.0 && (x.1 - y.1).abs() < 1e-6), "{a:?}")
        };
        near(glow_areas(d, 1), [(1, 0.01), (2, 0.007), (3, 0.002), (4, 0.0067)]);
        near(glow_areas(d, 2), [(1, 0.02), (2, 0.014), (3, 0.004), (4, 0.0134)]);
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
    fn a_vertex_shared_with_another_lamp_stays() {
        let mut g = strip(&[(0, 3), (0, 7)]);
        g.indices = NdArray::from_u32(vec![2, 3], &[0, 1, 2, 2, 3, 4]);
        assert_eq!(bind(&mut g, &bones(), 3, 2), 0);
    }

    #[test]
    fn a_joint_on_the_boot_lid_takes_only_lamps_of_the_lid() {
        let mut b = bones();
        b[2].parent = 3;
        assert_eq!(bind(&mut strip(&[(1, 3)]), &b, 3, 2), 1);
        assert_eq!(bind(&mut strip(&[(0, 3)]), &b, 3, 2), 0);
    }
}
