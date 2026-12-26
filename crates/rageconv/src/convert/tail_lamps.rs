//! Tail lamps that GTA V never switches, and rear lamps without a joint.
//!
//! In GTA V a lamp with the number 0 always glows. Some authors leave the tail lamps at that, so the car has no lamp
//! with a tail lamp number at all. GTA VI only lights lamps on the joints of its lights. There such a lamp would stay
//! next to dark, by day and by night.
use super::lamps::{carrier, find_joint, has_same_light, HIGH_STOP, LAMP_JOINTS, LID, OUTER_TAILS};
use super::signals::{area, body_joint, gap, joint, lamps, renumber, zones, Lamp, Point, Zones, ALWAYS_ON};
use crate::gta6::island_indices;
use crate::ir::{Bone, Fragment};
use crate::skeleton::derive::cross;

/// GTA V lamp numbers of the tail lamps, left and right.
const TAILS: [u8; 2] = [3, 4];
/// Numbers of the brake, signal and reversing lamps.
const OTHERS: std::ops::RangeInclusive<i128> = 7..=13;
/// An always glowing piece this close to a lamp that switches is a part of the same light (metres).
pub(super) const NEAR_LAMP: f32 = 0.25;
/// Share of a lamp's surface that faces the ground when it lights the number plate or the road.
const FACING_DOWN: f32 = 0.7;

/// Gives always glowing tail lamps the numbers of tail lamps, on cars without any other. Also adds the joints that the
/// rear lamps on the body need. Returns the number of tail lamp triangles.
pub fn place_tail_lamps(frag: &mut Fragment) -> Result<usize, String> {
    let d = &mut frag.drawable;
    let Some(bones) = d.skeleton.as_ref().map(|s| s.bones.clone()) else { return Ok(0) };
    let Some(zones) = zones(&bones)? else { return Ok(0) };
    let mut levels: Vec<Vec<Lamp>> =
        d.lods.iter().map(|l| l.as_ref().map_or(vec![], |l| lamps(l, &d.shaders))).collect();
    let mut found = 0;
    // The highest level decides, the others only follow it.
    if levels.iter().find(|l| !l.is_empty()).is_some_and(|l| !has_tail_lamps(l, &zones, &bones)) {
        for (level, lamps) in d.lods.iter_mut().zip(&mut levels) {
            let tails = always_on(lamps, &zones, &bones);
            tails.iter().for_each(|&(i, number)| lamps[i].number = number.into());
            for (m, model) in level.iter_mut().flat_map(|l| &mut l.models).enumerate() {
                for (k, g) in model.geometries.iter_mut().enumerate() {
                    let own = tails.iter().map(|&(i, number)| (&lamps[i], number));
                    let own = own.filter(|(l, _)| (l.model, l.geometry) == (m, k));
                    renumber(g, &own.map(|(l, number)| (l.face, number)).collect::<Vec<_>>());
                }
            }
            found += tails.len();
        }
    }
    for (number, name) in LAMP_JOINTS {
        let lost = |l: &&Lamp| l.number == number && l.at[1] < zones.rear && !has_same_light(&bones[l.bone], name);
        let places = |level: &Vec<Lamp>| -> Vec<(usize, Point)> {
            level.iter().filter(lost).flat_map(|l| l.corners.map(|p| (l.bone, p))).collect()
        };
        let Some(places) = levels.iter().map(places).find(|p| !p.is_empty()) else { continue };
        if name != HIGH_STOP {
            body_joint(d, name, places)?;
        } else if d.skeleton.as_ref().is_some_and(|s| find_joint(&s.bones, name).is_none()) {
            joint(d, name, &places)?;
        }
    }
    Ok(found)
}

/// Whether a lamp behind the rear wheels has the number or the joint of a tail lamp.
fn has_tail_lamps(lamps: &[Lamp], zones: &Zones, bones: &[Bone]) -> bool {
    let tail = |l: &Lamp| {
        let named = OUTER_TAILS.iter().any(|name| bones[l.bone].name.eq_ignore_ascii_case(name));
        named || TAILS.iter().any(|&n| l.number == n.into())
    };
    lamps.iter().any(|l| l.at[1] < zones.rear && tail(l))
}

/// The always glowing lamps on the body and on the boot lid that belong to the rear lights, with their new numbers.
fn always_on(lamps: &[Lamp], zones: &Zones, bones: &[Bone]) -> Vec<(usize, u8)> {
    let behind: Vec<usize> = (0..lamps.len()).filter(|&i| lamps[i].at[1] < zones.rear).collect();
    let switched: Vec<Point> =
        behind.iter().map(|&i| &lamps[i]).filter(|l| OTHERS.contains(&l.number)).map(|l| l.at).collect();
    let mut groups: Vec<((usize, usize, usize), Vec<usize>)> = vec![];
    for i in behind {
        let l = &lamps[i];
        let part = &bones[carrier(bones, l.bone)];
        if l.number != ALWAYS_ON || part.parent >= 0 && !part.name.eq_ignore_ascii_case(LID) {
            continue;
        }
        let key = (l.model, l.geometry, l.bone);
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, group)) => group.push(i),
            None => groups.push((key, vec![i])),
        }
    }
    let near = |group: &[usize]| {
        let mut corners = group.iter().flat_map(|&i| lamps[i].corners);
        corners.any(|p| switched.iter().any(|&q| gap(p, q) < NEAR_LAMP))
    };
    let down = |group: &[usize]| {
        let faces = || group.iter().map(|&i| lamps[i].corners);
        faces().map(downwards).sum::<f32>() > FACING_DOWN * faces().map(area).sum::<f32>()
    };
    let mut tails = vec![];
    for (_, group) in groups.into_iter().filter(|(_, g)| near(g) && !down(g)) {
        // A strip across the middle of the car stays in one piece.
        for piece in island_indices(&group.iter().map(|&i| lamps[i].corners).collect::<Vec<_>>()) {
            let middle: f32 = piece.iter().map(|&k| lamps[group[k]].at[0]).sum();
            tails.extend(piece.iter().map(|&k| (group[k], TAILS[usize::from(middle > 0.)])));
        }
    }
    tails
}

/// Surface of a triangle as seen from below. Negative when it faces upwards.
fn downwards([a, b, c]: [Point; 3]) -> f32 {
    let side = |p: Point| [0, 1, 2].map(|k| (p[k] - a[k]) as f64);
    -cross(side(b), side(c))[2] as f32 / 2.
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::lamps::bind_lamps_to_joints;
    use crate::convert::signals::tests::{car, lamps_of};

    const BODY: i64 = 0;
    const BOOT: i64 = 3;

    fn check(parts: &[(i64, u8, Point, f32, f32)], found: usize, after: &[(&str, i128)]) -> Fragment {
        let mut frag = car(parts);
        frag.drawable.skeleton.as_mut().unwrap().bones[BOOT as usize].name = "boot".into();
        assert_eq!(place_tail_lamps(&mut frag), Ok(found));
        bind_lamps_to_joints(&mut frag, true).unwrap();
        assert_eq!(lamps_of(&frag), after.iter().map(|(n, k)| (n.to_string(), *k)).collect::<Vec<_>>());
        frag
    }

    /// A lamp that faces forwards. Its direction only matters when it is up or down.
    fn lamp(bone: i64, number: u8, x: f32) -> (i64, u8, Point, f32, f32) {
        (bone, number, [x, -2.3, 0.6], 0.1, 0.02)
    }

    #[test]
    fn always_glowing_lamps_become_the_tail_lamps_of_a_car_without_any() {
        let parts =
            [lamp(BODY, 9, -0.8), lamp(BODY, 0, -0.7), lamp(BODY, 0, 0.6), lamp(BOOT, 9, 0.4), lamp(BOOT, 0, 0.3)];
        // The brake lamps on the body brake with the tail lamps when both sides can. Here only the left one could.
        let after =
            [("brakelight_l", 9), ("taillight_l", 3), ("taillight_r", 4), ("brakelight_m1", 9), ("taillight_m", 4)];
        let frag = check(&parts, 6, &after);
        let bones = frag.drawable.skeleton.unwrap().bones;
        let parent = |name: &str| bones.iter().find(|b| b.name == name).unwrap().parent;
        assert_eq!(["taillight_l", "brakelight_l", "taillight_m"].map(parent), [BODY, BODY, BOOT]);
    }

    #[test]
    fn a_strip_across_the_middle_stays_whole() {
        let bar = (BOOT, 0, [-0.5, -2.3, 0.6], 0.9, 0.02);
        check(&[lamp(BOOT, 9, 0.4), bar], 2, &[("brakelight_m1", 9), ("taillight_m", 3)]);
    }

    #[test]
    fn other_always_glowing_lamps_stay() {
        let brake = lamp(BODY, 9, -0.8);
        // Next to real tail lamps they glow on purpose. So do those far from the rear lights.
        check(
            &[brake, lamp(BODY, 3, -0.7), lamp(BODY, 0, -0.6)],
            0,
            &[("brakelight_l", 9), ("taillight_l", 3), ("chassis", 0)],
        );
        check(&[brake, lamp(BODY, 0, 0.)], 0, &[("brakelight_l", 9), ("chassis", 0)]);
        // The lamp of the number plate shines downwards.
        let mut frag = car(&[brake, lamp(BODY, 0, -0.7)]);
        let g = &mut frag.drawable.lods[0].as_mut().unwrap().models[0].geometries[1];
        g.vertices.positions = crate::value::NdArray::from_f32(
            vec![4, 3],
            &[-0.7, -2.3, 0.6, -0.7, -2.2, 0.6, -0.6, -2.2, 0.6, -0.6, -2.3, 0.6],
        );
        let level = lamps(frag.drawable.lods[0].as_ref().unwrap(), &frag.drawable.shaders);
        let facing: f32 = level[2..].iter().map(|l| downwards(l.corners) / area(l.corners)).sum();
        assert!((facing - 2.).abs() < 1e-4, "{facing}");
        assert_eq!(place_tail_lamps(&mut frag), Ok(0));
    }

    #[test]
    fn a_high_brake_light_without_a_joint_gets_one() {
        let frag = check(&[lamp(BOOT, 11, 0.)], 0, &[("brakelight_m", 11)]);
        assert_eq!(frag.drawable.skeleton.unwrap().bones.last().unwrap().parent, BOOT);
    }
}
