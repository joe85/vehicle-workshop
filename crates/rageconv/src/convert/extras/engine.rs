//! Correct a reversed engine pivot on the opposite end of the vehicle.
use super::owners;
use crate::ir::Fragment;
use crate::skeleton::{derive::worlds_any, translate::reparent};

pub fn align_engine_frame(fragment: &mut Fragment) -> Option<()> {
    let d = &mut fragment.drawable;
    let bones = &mut d.skeleton.as_mut()?.bones;
    let find = |name: &str| bones.iter().position(|b| b.name.eq_ignore_ascii_case(name));
    let engine = find("engineblock")?;
    let bay = find("enginebay")?;
    if bones[engine].parent != 0 || bones[bay].parent != 0 {
        return None;
    }
    let world = worlds_any(bones).ok()?;
    let target = &world[bay];
    let old = &world[engine];
    if old[1][3] * target[1][3] >= 0. || old[1][1] * target[1][1] > -0.99 {
        return None;
    }

    // Require the existing bay marker inside the block mesh, with the old
    // pivot entirely across the vehicle origin. Keep legitimate rear engines.
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    let lod = d.lods.iter().flatten().find(|l| !l.models.is_empty())?;
    for g in lod.models.iter().flat_map(|m| &m.geometries) {
        if !g
            .bone_palette
            .as_ref()
            .is_some_and(|p| p.contains(&(engine as i64)))
        {
            continue;
        }
        for (i, id) in owners(g)?.into_iter().enumerate() {
            if id != engine as i64 {
                continue;
            }
            for j in 0..3 {
                let p = g.vertices.positions.get_f64(3 * i + j);
                lo[j] = lo[j].min(p);
                hi[j] = hi[j].max(p);
            }
        }
    }
    if lo[1] * hi[1] <= 0. || !(0..3).all(|i| (lo[i]..=hi[i]).contains(&target[i][3])) {
        return None;
    }

    // Rebase direct children before changing the frame. Descendant world
    // transforms and inverse binds stay valid, even for animated accessories.
    let mut frame = bones[engine].clone();
    reparent(&mut frame, &world[0], target).ok()?;
    let mut changes = vec![(engine, frame)];
    for (i, bone) in bones.iter().enumerate() {
        if bone.parent == engine as i64 {
            let mut child = bone.clone();
            reparent(&mut child, target, &world[i]).ok()?;
            changes.push((i, child));
        }
    }
    for (i, bone) in changes {
        bones[i] = bone;
    }
    bones[engine].inverse_bind = None;
    Some(())
}
