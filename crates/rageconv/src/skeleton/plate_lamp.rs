//! Place the lamps of the rear plate like the stock cars do.
//!
//! The light of a plate lamp follows its joint. Most stock cars have two such joints side by side above the plate, but
//! GTA V cars only have one, often so close to the plate that it burns out the middle.
use super::derive::{cross, emitter_faces, local, m4_nd, set_local, solid_faces_near, worlds_any};
use super::la::{self, M4};
use super::lamp_light::{views, visible, COVER};
use crate::convert::lamps::carrier;
use crate::hashes::{bone_tag, joaat};
use crate::ir::{Bone, Drawable, Skeleton};

type Point = [f64; 3];

const LEFT: &str = "platelight";
const RIGHT: &str = "platelight1";
/// Distance of both lamps from the middle of the plate, as on the stock cars (metres).
const SIDE: f64 = 0.075;
/// Best place above the middle of the plate and in front of it (metres). Stock lamps are at 0.085 and 0.015, where they
/// burn out the upper edge.
const BEST: [f64; 2] = [0.14, 0.035];
/// Places to try where the car hides the lamp better.
const ABOVE: std::ops::RangeInclusive<i32> = -4..=4;
const IN_FRONT: std::ops::RangeInclusive<i32> = -3..=4;
const STEP: f64 = 0.005;
/// The plate is close to the ground, so nobody looks up at its lamps more steeply than this (sine of the angle).
const FROM_BELOW: f64 = 0.55;

/// Whether a lamp sits at this plate.
pub(super) fn at_plate(lamp: Point, plate: Point) -> bool {
    (0.0..0.2).contains(&(lamp[2] - plate[2])) && (lamp[1] - plate[1]).abs() < 0.1
}

fn find(bones: &[Bone], name: &str) -> Option<usize> {
    bones.iter().position(|b| b.name.eq_ignore_ascii_case(name))
}

/// Whether this file has a plate lamp that the joints of the files before it do not place yet.
pub(crate) fn unplaced(before: &[Bone], own: &[Bone]) -> bool {
    find(own, LEFT).is_some() && [LEFT, RIGHT].iter().any(|name| find(before, name).is_none())
}

/// Moves the plate lamp to a better place and gives it a twin on the other side. The light table is made from the joints.
/// Without `search`, lamps that need the slow search stay in the middle of the plate. Only use that if another file
/// decides where they are.
pub(super) fn place(rig: &mut Skeleton, d: &Drawable, search: bool) -> Result<(), String> {
    let worlds = worlds_any(&rig.bones)?;
    let (Some(left), Some(plate)) = (find(&rig.bones, LEFT), find(&rig.bones, "plate_r")) else { return Ok(()) };
    if rig.bones[left].parent < 0 || !at_plate(la::trans(&worlds[left]), la::trans(&worlds[plate])) {
        return Ok(());
    }
    let middle = la::trans(&worlds[plate]);
    let places = if let Some(pair) = lens_pair(d, middle) {
        pair
    } else if let Some((boot, pair)) = boot_pair(d, rig, left, middle, la::trans(&worlds[left])) {
        // The twin below inherits this parent. Recompute both local transforms from
        // the lens positions, so they follow the lid when it opens.
        rig.bones[left].parent = boot as i64;
        pair
    } else if search {
        best_places(d, &worlds[plate])
    } else {
        [middle; 2]
    };
    let right = find(&rig.bones, RIGHT).filter(|&i| rig.bones[i].parent >= 0).unwrap_or_else(|| {
        let twin = &rig.bones[left];
        let (name, name_hash, tag) = (RIGHT.into(), joaat(RIGHT) as i64, bone_tag(RIGHT) as i64);
        rig.bones.push(Bone { name, name_hash, tag, ..twin.clone() });
        rig.bones.len() - 1
    });
    for (i, to) in [left, right].into_iter().zip(places) {
        let mut pose = worlds[left];
        (0..3).for_each(|k| pose[k][3] = to[k]);
        let (t, q) = local(&worlds[rig.bones[i].parent as usize], &pose)?;
        set_local(&mut rig.bones[i], t, q);
    }
    // Meshes on a lamp or its lens stay where they are.
    for (i, world) in worlds_any(&rig.bones)?.iter().enumerate() {
        if [i as i64, rig.bones[i].parent].iter().any(|&b| b == left as i64 || b == right as i64) {
            rig.bones[i].inverse_bind = Some(m4_nd(&la::try_inv4(world)?));
        }
    }
    Ok(())
}

/// Some models have two small, nearly horizontal emissive lenses above the plate, but only one lamp joint.
/// Require both lenses on the same part. A single strip or an ambiguous pair keeps the stock placement.
fn lens_pair(d: &Drawable, plate: Point) -> Option<[Point; 2]> {
    let bones = &d.skeleton.as_ref()?.bones;
    let mount = carrier(bones, find(bones, LEFT)?);
    lenses_on(d, plate, mount)
}

/// Some imports put a single dummy on the chassis between two working lenses
/// on the boot. Only move an unused leaf, never a lens mesh or an existing pair.
fn boot_pair(d: &Drawable, rig: &Skeleton, left: usize, plate: Point, lamp: Point) -> Option<(usize, [Point; 2])> {
    let bones = &d.skeleton.as_ref()?.bones;
    let boot = find(&rig.bones, "boot")?;
    let parent = rig.bones.get(rig.bones[left].parent as usize)?;
    if !parent.name.eq_ignore_ascii_case("chassis") || boot >= left || find(&rig.bones, RIGHT).is_some()
        || rig.bones.iter().any(|b| b.parent == left as i64) {
        return None;
    }
    let pair = lenses_on(d, plate, find(bones, "boot")?)?;
    // GTA V's single lamp should sit within 3.5 cm of the midpoint.
    let gap = [0, 1, 2].map(|k| lamp[k] - (pair[0][k] + pair[1][k]) * 0.5);
    if gap.iter().map(|x| x*x).sum::<f64>() > 0.035f64.powi(2) { return None }
    let source = find(bones, LEFT)? as i64;
    for g in d.lods.iter().flatten().flat_map(|l| &l.models).flat_map(|m| &m.geometries) {
        let Some(palette) = &g.bone_palette else { continue };
        if !palette.contains(&source) { continue }
        let ids = g.vertices.blend_indices.as_ref()?;
        let weights = g.vertices.blend_weights.as_ref()?;
        if ids.size() != weights.size() || (0..ids.size()).any(|i| weights.get_int(i) > 0
            && palette.get(ids.get_int(i) as usize) == Some(&source)) {
            return None;
        }
    }
    Some((boot, pair))
}

fn lenses_on(d: &Drawable, plate: Point, mount: usize) -> Option<[Point; 2]> {
    let bones = &d.skeleton.as_ref()?.bones;
    let mut pair = None;
    for (owner, faces) in emitter_faces(d, bones) {
        // Both lenses must move together.
        if carrier(bones, find(bones, &owner)?) != mount {
            continue;
        }
        let mut lo = [[f64::INFINITY; 3]; 2];
        let mut hi = [[f64::NEG_INFINITY; 3]; 2];
        for face in faces {
            if !face.iter().all(|p| (p[0] - plate[0]).abs() < 0.22 && (p[1] - plate[1]).abs() < 0.08
                && (0.05..0.16).contains(&(p[2] - plate[2]))) {
                continue;
            }
            for p in face {
                let side = usize::from(p[0] > plate[0]);
                for k in 0..3 {
                    lo[side][k] = lo[side][k].min(p[k]);
                    hi[side][k] = hi[side][k].max(p[k]);
                }
            }
        }
        let sizes = [0, 1].map(|i| [0, 1, 2].map(|k| hi[i][k] - lo[i][k]));
        if !sizes.iter().all(|&[width, depth, height]| (0.01..0.11).contains(&width)
            && (0.005..0.06).contains(&depth) && height < 0.02) {
            continue;
        }
        let [left, right] = [0, 1].map(|i| [0, 1, 2].map(|k| (hi[i][k] + lo[i][k]) * 0.5));
        if hi[0][0] >= plate[0] - 0.02 || lo[1][0] <= plate[0] + 0.02
            || ((left[0] + right[0]) * 0.5 - plate[0]).abs() > 0.01
            || (left[1] - right[1]).abs() > 0.01 || (left[2] - right[2]).abs() > 0.01 {
            continue;
        }
        if pair.is_some() {
            return None;
        }
        pair = Some([left, right]);
    }
    pair
}

/// Places for the left and right lamp where bodywork hides them best, next to the best place for the plate.
fn best_places(d: &Drawable, plate: &M4) -> [Point; 2] {
    let axis = |k: usize| [0, 1, 2].map(|r| plate[r][k]);
    let (mut out, mut up) = (axis(1), axis(2));
    if out[1] > -0.8 {
        (out, up) = ([0., -1., 0.], [0., 0., 1.]);
    }
    let across = cross(out, up);
    let middle = la::trans(plate);
    let solid = solid_faces_near(d, middle, COVER + BEST[0] + SIDE);
    let mut views = views(out, across, up);
    views.retain(|v| v[2] > -FROM_BELOW);
    let mut offsets: Vec<_> = ABOVE.flat_map(|a| IN_FRONT.map(move |f| (a, f))).collect();
    offsets.sort_by_key(|(a, f)| a * a + f * f);
    let places = offsets.into_iter().map(|(a, f)| {
        let (above, front) = (BEST[0] + STEP * f64::from(a), BEST[1] + STEP * f64::from(f));
        [-SIDE, SIDE].map(|x| [0, 1, 2].map(|k| middle[k] + [x, 0., 0.][k] + above * up[k] + front * out[k]))
    });
    // Of equal places, this takes the one closest to the best.
    places.min_by_key(|pair| pair.map(|p| visible(p, &views, &solid)).iter().sum::<usize>()).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skeleton::derive::plate_tests::{bone, car, quad, rear_plate};

    /// The lamps of a car with a plate on the boot, bodywork behind the lamps up to `top` and a lamp at `lamp`.
    fn lamps(top: f32, lamp: Option<[f32; 3]>) -> Vec<(String, Point)> {
        let mut bones = vec![bone("chassis", -1, [0.; 3]), bone("boot", 0, [0., -1.8, 0.7])];
        if let Some([x, y, z]) = lamp {
            bones.push(bone("platelight", 1, [x, y + 1.8, z - 0.7]));
            bones.push(bone("platelight_glass", 2, [0.; 3]));
        }
        let trim = quad(1, 0, [[-1., -2.36, 0.475], [1., -2.36, 0.475], [1., -2.36, top], [-1., -2.36, top]]);
        let d = car(vec![rear_plate(1), trim], bones);
        let (out, _) = super::super::derive::derive_skeleton(d.skeleton.as_ref().unwrap(), "native", Some(&d), None).unwrap();
        let worlds = worlds_any(&out.bones).unwrap();
        for (b, w) in out.bones.iter().zip(&worlds).filter(|(b, _)| b.name.starts_with("platelight")) {
            let inverse = la::try_inv4(w).unwrap().as_flattened().to_vec();
            let near = |m: &crate::value::NdArray| m.as_f64_vec().iter().zip(&inverse).all(|(a, b)| (a - b).abs() < 1e-5);
            assert!(b.inverse_bind.as_ref().is_none_or(near), "{}", b.name);
        }
        let lamps = out.bones.iter().zip(&worlds).filter(|(b, _)| b.name == LEFT || b.name == RIGHT);
        lamps.map(|(b, w)| (b.name.clone(), la::trans(w))).collect()
    }

    fn check(got: Vec<(String, Point)>, y: f64, z: f64) {
        assert_eq!(got.len(), 2);
        for ((name, at), (want, x)) in got.iter().zip([(LEFT, -SIDE), (RIGHT, SIDE)]) {
            let gap = [at[0] - x, at[1] - y, at[2] - z].map(f64::abs);
            assert!(name == want && gap.iter().all(|g| *g < 1e-4), "{got:?}");
        }
    }

    #[test]
    fn a_plate_gets_two_lamps_behind_the_trim_above_it() {
        // The plate is at y -2.302, z 0.375. Its lamp may start behind the plate, to one side or right on it.
        for lamp in [[0., -2.31, 0.46], [0.004, -2.28, 0.44], [0.03, -2.33, 0.38]] {
            check(lamps(0.9, Some(lamp)), -2.337, 0.515);
        }
    }

    #[test]
    fn low_trim_pulls_the_lamps_down() {
        let got = lamps(0.515, Some([0., -2.31, 0.46]));
        assert!(got.iter().all(|(_, p)| (0.49..0.515).contains(&p[2])), "{got:?}");
    }

    #[test]
    fn a_pair_of_lenses_on_the_boot_overrides_generic_plate_spacing() {
        let bones = vec![bone("chassis", -1, [0.; 3]), bone("boot", 0, [0., -1.8, 0.7]),
                         bone(LEFT, 1, [0., -0.51, -0.24])];
        let lens = |x: f32| quad(2, 1, [
            [x - 0.03, -2.31, 0.465], [x + 0.03, -2.31, 0.465],
            [x + 0.03, -2.28, 0.465], [x - 0.03, -2.28, 0.465],
        ]);
        let mut d = car(vec![rear_plate(1), lens(-0.144), lens(0.144)], bones);
        d.shaders.push(crate::ir::Shader { name: Some("vehicle_lightsemissive".into()), ..Default::default() });
        let mut rig = d.skeleton.clone().unwrap();
        rig.bones.push(bone("plate_r", 1, [0., -0.502, -0.325]));
        place(&mut rig, &d, true).unwrap();
        let worlds = worlds_any(&rig.bones).unwrap();
        for (name, x) in [(LEFT, -0.144), (RIGHT, 0.144)] {
            let p = la::trans(&worlds[find(&rig.bones, name).unwrap()]);
            assert!((p[0] - x).abs() < 1e-5 && (p[1] + 2.295).abs() < 1e-5 && (p[2] - 0.465).abs() < 1e-5);
        }

        let middle = [0., -2.302, 0.375];
        d.skeleton.as_mut().unwrap().bones[2].parent = 0;
        assert_eq!(lens_pair(&d, middle), None);
        d.skeleton.as_mut().unwrap().bones[2].parent = 1;
        d.lods[0].as_mut().unwrap().models[0].geometries.pop();
        assert_eq!(lens_pair(&d, middle), None);
        d.lods[0].as_mut().unwrap().models[0].geometries[1] = lens(0.);
        assert_eq!(lens_pair(&d, middle), None);
    }

    #[test]
    fn lone_chassis_dummy_follows_the_matching_lid_lenses() {
        let bones = vec![bone("chassis", -1, [0.; 3]), bone("boot", 0, [0., -1.8, 0.7]),
                         bone(LEFT, 0, [0., -2.27, 0.475]), bone("plate_r", 0, [0., -2.302, 0.375])];
        let lens = |x: f32| quad(2, 1, [
            [x - 0.02, -2.31, 0.465], [x + 0.02, -2.31, 0.465],
            [x + 0.02, -2.29, 0.465], [x - 0.02, -2.29, 0.465],
        ]);
        let mut d = car(vec![rear_plate(0), lens(-0.145), lens(0.145)], bones);
        d.shaders.push(crate::ir::Shader { name: Some("vehicle_lightsemissive".into()), ..Default::default() });
        let rig = d.skeleton.clone().unwrap();
        let mut out = rig.clone();
        place(&mut out, &d, true).unwrap();
        let worlds = worlds_any(&out.bones).unwrap();
        for (name, x) in [(LEFT, -0.145), (RIGHT, 0.145)] {
            let i = find(&out.bones, name).unwrap();
            assert_eq!(out.bones[i].parent, 1);
            assert!((worlds[i][0][3] - x).abs() < 1e-5);
        }
        let plate = [0., -2.302, 0.375];
        let lamp = [0., -2.27, 0.475];
        assert!(boot_pair(&d, &rig, 2, plate, [0.1, -2.27, 0.475]).is_none());
        let mut child = rig.clone();
        child.bones.push(bone("platelight_glass", 2, [0.; 3]));
        assert!(boot_pair(&d, &child, 2, plate, lamp).is_none());
        d.lods[0].as_mut().unwrap().models[0].geometries.push(quad(1, 2, [[0.; 3]; 4]));
        assert!(boot_pair(&d, &rig, 2, plate, lamp).is_none());
    }

    #[test]
    fn other_lamps_and_unlit_plates_stay_as_they_are() {
        assert_eq!(lamps(0.9, None), vec![]);
        let far = lamps(0.9, Some([0., -2.6, 0.46]));
        assert!(far.len() == 1 && (far[0].1[1] + 2.6).abs() < 1e-4, "{far:?}");
    }
}
