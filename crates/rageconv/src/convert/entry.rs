//! Translate the front entry links of a V vehicle layout to a VI car rig.
//! The stock layout still supplies the entry animations. Only the imported
//! skeleton gets new door roles, never a shared transport record.
use crate::preview_style::{meta_root, model_entry, Element};
use crate::skeleton::{
    translate::{JointLimit, TranslatedSkeleton},
    vi_skeleton::{
        bind_worlds, build_name_trie, build_tag_map, signatures, FLAG_LIMIT_ROTATION,
        FLAG_VI_DRIVEN,
    },
};
use std::path::Path;

fn named<'a>(items: &[&'a Element], name: &str) -> Option<&'a Element> {
    let mut found = items
        .iter()
        .copied()
        .filter(|e| e.findtext("Name", "").trim().eq_ignore_ascii_case(name));
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

fn links(root: &Element, layout: &Element) -> Option<bool> {
    let seats = layout.findall("Seats/Item/SeatInfo");
    let defs = root.findall("VehicleEntryPointInfos/Item");
    let entries = layout.findall("EntryPoints/Item/EntryPointInfo");
    let door_for = |slot: usize| -> Option<bool> {
        let seat = seats.get(slot)?.get("ref")?.trim();
        if seat.is_empty() || seat.eq_ignore_ascii_case("NULL") {
            return None;
        }
        let mut result = None;
        for entry in &entries {
            let Some(point) = named(&defs, entry.get("ref")?.trim()) else {
                continue;
            };
            // AccessableSeats is the spelling in the original vehicle files.
            let access = point.findall("AccessableSeats/Item");
            if !access.iter().any(|a| {
                a.get("ref")
                    .is_some_and(|s| s.trim().eq_ignore_ascii_case(seat))
            }) {
                continue;
            }
            if result.is_some() || access.len() != 1 {
                return None;
            }
            let matches = |field, expected: &str| {
                point
                    .findtext(field, "")
                    .trim()
                    .eq_ignore_ascii_case(expected)
            };
            result = Some(
                if matches("DoorBoneName", "door_pside_f")
                    && matches("DoorHandleBoneName", "handle_pside_f")
                {
                    true
                } else if matches("DoorBoneName", "door_dside_f")
                    && matches("DoorHandleBoneName", "handle_dside_f")
                {
                    false
                } else {
                    return None;
                },
            );
        }
        result
    };
    match (door_for(0)?, door_for(1)?) {
        (true, false) => Some(true),
        (false, true) => Some(false),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FrontEntries {
    #[default]
    Standard,
    Reversed,
    InferFromRig,
}

pub(crate) fn front_entries(folder: &Path, model: &str) -> FrontEntries {
    use FrontEntries::*;
    let Some(row) = model_entry(folder, "vehicles.meta", model) else {
        return Standard;
    };
    if !row.findtext("type", "").trim().eq_ignore_ascii_case("VEHICLE_TYPE_CAR") {
        return Standard;
    }
    let Some(root) = meta_root(folder, "vehiclelayouts.meta") else {
        return InferFromRig;
    };
    let layouts = root.findall("VehicleLayoutInfos/Item");
    let requested = row.findtext("layout", "");
    if let Some(layout) = named(&layouts, requested.trim()) {
        return match links(&root, layout) {
            Some(true) => Reversed,
            Some(false) => Standard,
            None => InferFromRig,
        };
    }

    // A stale layout name is common in repackaged mods. Check the actual
    // front seat -> entry -> door/handle pairs. Never pick a layout by name
    // similarity or file order. Conflicting layouts cannot identify the car.
    let mut pairs = layouts.iter().filter_map(|layout| links(&root, layout));
    if pairs.next() == Some(true) && pairs.all(|reversed| reversed) {
        Reversed
    } else {
        InferFromRig
    }
}

// The source order lists seats, not necessarily the corresponding entries.
// Only opt in for a complete pair of independently accessible canopies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AircraftEntries {
    pub pilot_right: bool,
    pub swap_panels: bool,
}

fn aircraft_links(root: &Element, key: &str) -> Option<AircraftEntries> {
    let layout = named(&root.findall("VehicleLayoutInfos/Item"), key)?;
    let seats = layout.findall("Seats/Item/SeatInfo");
    let points = layout.findall("EntryPoints/Item");
    let defs = root.findall("VehicleEntryPointInfos/Item");
    if seats.len() != 2 || points.len() != 2 {
        return None;
    }
    let mut assigned = [None; 2];
    for point in points {
        let info = named(&defs, point.find("EntryPointInfo")?.get("ref")?.trim())?;
        let anim = point
            .find("EntryPointAnimInfo")?
            .get("ref")?
            .trim()
            .to_ascii_uppercase();
        if anim.is_empty() || anim == "NULL" {
            return None;
        }
        let access = &info.find("AccessableSeats")?.children;
        if access.len() != 1 || !matches!(access[0].tag.as_str(), "Seat" | "Item") {
            return None;
        }
        let seat = access[0].get("ref")?.trim();
        if seat.is_empty() || seat.eq_ignore_ascii_case("NULL") {
            return None;
        }
        let slot = seats.iter().position(|s| {
            s.get("ref")
                .is_some_and(|r| r.trim().eq_ignore_ascii_case(seat))
        })?;
        let right = match info
            .findtext("VehicleSide", "")
            .trim()
            .to_ascii_uppercase()
            .as_str()
        {
            "SIDE_LEFT" => false,
            "SIDE_RIGHT" => true,
            _ => return None,
        };
        // Resolve the source animation to the native donor's animation for that
        // side. A name without a side suffix relies on VehicleSide.
        if anim.ends_with(if right { "_LEFT" } else { "_RIGHT" }) {
            return None;
        }
        let pside = match info
            .findtext("DoorBoneName", "")
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "door_dside_f" => false,
            "door_pside_f" => true,
            _ => return None,
        };
        if assigned[slot].replace((right, pside)).is_some() {
            return None;
        }
    }
    let (right, p) = assigned[0]?;
    if assigned[1]? != (!right, !p) {
        return None;
    }
    Some(AircraftEntries {
        pilot_right: right,
        swap_panels: p,
    })
}

pub fn aircraft_entries(folder: &Path, model: &str) -> Option<AircraftEntries> {
    let row = model_entry(folder, "vehicles.meta", model)?;
    if !matches!(
        row.findtext("type", "")
            .trim()
            .to_ascii_uppercase()
            .as_str(),
        "VEHICLE_TYPE_HELI" | "VEHICLE_TYPE_PLANE"
    ) {
        return None;
    }
    let key = row.findtext("layout", "");
    let key = key.trim();
    if key.is_empty() || key.eq_ignore_ascii_case("NULL") {
        return None;
    }
    let mut result = None;
    for f in std::fs::read_dir(folder).ok()? {
        let f = f.ok()?;
        let file = f.file_name();
        let Some(name) = file.to_str() else { continue };
        let lc = name.to_ascii_lowercase();
        if !lc.ends_with(".meta") || !lc.contains("layout") || !f.file_type().ok()?.is_file() {
            continue;
        }
        let Some(root) = meta_root(folder, name) else {
            continue;
        };
        if !root
            .findall("VehicleLayoutInfos/Item")
            .iter()
            .any(|l| l.findtext("Name", "").trim().eq_ignore_ascii_case(key))
        {
            continue;
        }
        if result.is_some() {
            return None;
        }
        result = Some(aircraft_links(&root, key)?);
    }
    result
}

pub(crate) fn bind_aircraft_entries(
    rig: &mut TranslatedSkeleton,
    plan: AircraftEntries,
) -> Result<(), String> {
    let bones = &rig.skeleton.bones;
    let id = |name: &str| bones.iter().position(|b| b.name.eq_ignore_ascii_case(name));
    let worlds = bind_worlds(bones)?;
    let mut pairs = Vec::new();
    for (a, b) in [
        ("door_dside_f", "door_pside_f"),
        ("handle_dside_f", "handle_pside_f"),
        ("door_droop_dside_f", "door_droop_pside_f"),
        ("window_lf", "window_rf"),
        ("window_lf_mover", "window_rf_mover"),
    ] {
        match (id(a), id(b)) {
            (Some(l), Some(r)) => pairs.push((l, r)),
            (None, None) if a != "door_dside_f" => (),
            _ => return Err(format!("Incomplete aircraft entry pair {a}/{b}")),
        }
    }
    let (d, p) = pairs[0];
    // Door names describe seat roles. A pilot entering from the right can
    // still use door_dside_f: the seat record always references that door.
    let (l, r) = if plan.pilot_right != plan.swap_panels {
        (p, d)
    } else {
        (d, p)
    };
    if id("seat_dside_f").is_none()
        || id("seat_pside_f").is_none()
        || !(worlds[l][0][3] < 0. && worlds[r][0][3] > 0.)
    {
        return Err("Aircraft entry metadata disagrees with the canopy pivots".into());
    }
    if plan.swap_panels {
        swap_roles(rig, pairs)?;
    }
    Ok(())
}

fn role_pairs(rig: &TranslatedSkeleton, driver_right: bool) -> Option<Vec<(usize, usize)>> {
    let bones = &rig.skeleton.bones;
    let id = |name: &str| bones.iter().position(|b| b.name.eq_ignore_ascii_case(name));
    let worlds = bind_worlds(bones).ok()?;
    let x = |i: usize| worlds[i][0][3];
    let sides = |d, p| if driver_right { (p, d) } else { (d, p) };
    let (left, right) = sides(id("door_dside_f")?, id("door_pside_f")?);
    let (lh, rh) = sides(id("handle_dside_f")?, id("handle_pside_f")?);
    // Do not double-swap already adapted doors or partially alter a rig.
    if !(x(left) < 0.
        && x(right) > 0.
        && x(lh) < 0.
        && x(rh) > 0.
        && x(id("seat_dside_f")?) > 0.
        && x(id("seat_pside_f")?) < 0.
        && x(id("steeringwheel")?) > 0.
        && bones[lh].parent == left as i64
        && bones[rh].parent == right as i64)
    {
        return None;
    }
    let mut pairs = vec![(left, right), (lh, rh)];
    let droops = (id("door_droop_dside_f"), id("door_droop_pside_f"));
    match if driver_right { (droops.1, droops.0) } else { droops } {
        (Some(l), Some(r)) if bones[left].parent == l as i64 && bones[right].parent == r as i64 => {
            pairs.push((l, r))
        }
        (None, None) => (),
        _ => return None,
    }
    Some(pairs)
}

pub(crate) fn driver_on_right(rig: &TranslatedSkeleton) -> bool {
    role_pairs(rig, true).is_some()
}

pub(crate) fn bind_front_entries(rig: &mut TranslatedSkeleton) -> Result<bool, String> {
    let Some(pairs) = role_pairs(rig, false) else {
        return Ok(false);
    };
    // The driver role is about to switch sides. Missing limits would leave
    // the game free to swing the right door like a left door. Use the compact
    // donor's 72 degree arc only for upright hinges with rearward handles.
    let worlds = bind_worlds(&rig.skeleton.bones)?;
    let (left, right) = pairs[0];
    let (lh, rh) = pairs[1];
    let mut added = false;
    for (door, handle, sign) in [(left, lh, -1.0), (right, rh, 1.0)] {
        let bone = &mut rig.skeleton.bones[door];
        if rig
            .joint_limits
            .iter()
            .any(|j| j.bone_hash == bone.name_hash)
            || worlds[door][2][2] < 0.99
            || worlds[handle][1][3] >= worlds[door][1][3] - 0.2
        {
            continue;
        }
        let angle = sign * 72f32.to_radians();
        rig.joint_limits.push(JointLimit {
            bone_hash: bone.name_hash,
            min: [0., 0., angle.min(0.)],
            max: [0., 0., angle.max(0.)],
            source_tag: Some(bone.tag),
            ..Default::default()
        });
        // Native front doors permit rotation and translation on all axes.
        bone.flags |= FLAG_LIMIT_ROTATION | FLAG_VI_DRIVEN | 0x77;
        added = true;
    }
    if added {
        let bones = &rig.skeleton.bones;
        rig.joint_limits.sort_by_key(|j| {
            bones
                .iter()
                .position(|b| b.name_hash == j.bone_hash)
                .unwrap_or(usize::MAX)
        });
    }
    // After window/hinge derivation, before physics and LOD remapping.
    // Keep the actual pivots, skin indices, window sides and limit angles.
    swap_roles(rig, pairs)?;
    Ok(true)
}

fn swap_roles(rig: &mut TranslatedSkeleton, pairs: Vec<(usize, usize)>) -> Result<(), String> {
    let sk = &mut rig.skeleton;
    for (a, b) in pairs {
        let (i, j) = (a.min(b), a.max(b));
        let (before, after) = sk.bones.split_at_mut(j);
        let (l, r) = (&mut before[i], &mut after[0]);
        for limit in &mut rig.joint_limits {
            if limit.bone_hash == l.name_hash {
                limit.bone_hash = r.name_hash;
            } else if limit.bone_hash == r.name_hash {
                limit.bone_hash = l.name_hash;
            }
        }
        std::mem::swap(&mut l.name, &mut r.name);
        std::mem::swap(&mut l.name_hash, &mut r.name_hash);
        std::mem::swap(&mut l.tag, &mut r.tag);
    }
    let (a, _, c) = signatures(&sk.bones);
    sk.signatures = (a, sk.signatures.1, c);
    sk.tag_map = build_tag_map(&sk.bones, sk.tag_capacity)?;
    sk.name_trie = build_name_trie(&sk.bones.iter().map(|b| b.name.clone()).collect::<Vec<_>>())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hashes::{bone_tag, joaat};
    use crate::skeleton::vi_skeleton::ViBone;

    #[test]
    fn tandem_resolves_seats_instead_of_entry_order() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        std::fs::write(dir.join("vehicles.meta"),r#"<Root><Item><modelName>fly</modelName><type>VEHICLE_TYPE_HELI</type><layout>dual</layout></Item></Root>"#).unwrap();
        let xml = r#"<Root><VehicleLayoutInfos><Item><Name>DUAL</Name>
        <Seats><Item><SeatInfo ref="pilot"/></Item><Item><SeatInfo ref="gunner"/></Item></Seats>
        <EntryPoints>
        <Item><EntryPointInfo ref="nose"/><EntryPointAnimInfo ref="nose_anim"/></Item>
        <Item><EntryPointInfo ref="rear"/><EntryPointAnimInfo ref="rear_right"/></Item>
        </EntryPoints></Item></VehicleLayoutInfos>
        <VehicleEntryPointInfos>
        <Item><Name>rear</Name><VehicleSide>SIDE_RIGHT</VehicleSide><DoorBoneName>door_dside_f</DoorBoneName><AccessableSeats><Seat ref="pilot"/></AccessableSeats></Item>
        <Item><Name>nose</Name><VehicleSide>SIDE_LEFT</VehicleSide><DoorBoneName>door_pside_f</DoorBoneName><AccessableSeats><Item ref="gunner"/></AccessableSeats></Item>
        </VehicleEntryPointInfos></Root>"#;
        let read = |s: &str| {
            std::fs::write(dir.join("fly_layouts.meta"), s).unwrap();
            aircraft_entries(dir, "fly")
        };
        assert_eq!(
            read(xml),
            Some(AircraftEntries {
                pilot_right: true,
                swap_panels: false
            })
        );
        assert_eq!(front_entries(dir, "fly"), FrontEntries::Standard);
        assert_eq!(read(&xml.replace("rear_right", "rear_left")), None);
        assert_eq!(read(&xml.replace("SIDE_LEFT", "SIDE_RIGHT")), None);
        assert_eq!(
            read(&xml.replace("ref=\"pilot\"/>", "ref=\"gunner\"/>")),
            None
        );
        std::fs::write(dir.join("vehiclelayouts.meta"), xml).unwrap();
        assert_eq!(read(xml), None);
    }

    #[test]
    fn layout_follows_seat_references_independent_of_entry_order() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        std::fs::write(
            dir.join("vehicles.meta"),
            r#"<Root><Item>
            <modelName>sample</modelName><type>VEHICLE_TYPE_CAR</type>
            <layout>LAYOUT_LOW_RHD</layout></Item></Root>"#,
        )
        .unwrap();
        let path = dir.join("vehiclelayouts.meta");
        let check = |xml: &str| {
            std::fs::write(&path, xml).unwrap();
            front_entries(dir, "sample")
        };
        let source = r#"<Root><VehicleLayoutInfos><Item>
          <Name>LAYOUT_LOW_sample</Name>
          <Seats><Item><SeatInfo ref="driver"/></Item><Item><SeatInfo ref="passenger"/></Item></Seats>
          <EntryPoints><Item><EntryPointInfo ref="left"/></Item><Item><EntryPointInfo ref="right"/></Item></EntryPoints>
        </Item></VehicleLayoutInfos>
        <VehicleEntryPointInfos>
          <Item><Name>right</Name><DoorBoneName>door_pside_f</DoorBoneName><DoorHandleBoneName>handle_pside_f</DoorHandleBoneName>
            <AccessableSeats><Item ref="driver"/></AccessableSeats></Item>
          <Item><Name>left</Name><DoorBoneName>door_dside_f</DoorBoneName><DoorHandleBoneName>handle_dside_f</DoorHandleBoneName>
            <AccessableSeats><Item ref="passenger"/></AccessableSeats></Item>
        </VehicleEntryPointInfos></Root>"#;
        use FrontEntries::*;
        assert_eq!(front_entries(dir, "sample"), InferFromRig);
        assert_eq!(check(source), Reversed);
        assert_eq!(check(&source.replace("LOW_sample", "LOW_RHD")), Reversed);
        assert_eq!(check(&source.replace("LAYOUT_LOW_sample", "UNRELATED")), Reversed);
        assert_eq!(check(&source.replace("handle_dside_f", "handle_pside_f")), InferFromRig);
        assert_eq!(check(&source.replace("ref=\"driver\"", "ref=\"passenger\"")), InferFromRig);
        let normal = source
            .replace("SeatInfo ref=\"driver\"", "SeatInfo ref=\"tmp\"")
            .replace("SeatInfo ref=\"passenger\"", "SeatInfo ref=\"driver\"")
            .replace("SeatInfo ref=\"tmp\"", "SeatInfo ref=\"passenger\"");
        let extra = normal.split_once("<VehicleLayoutInfos>").unwrap().1
            .split_once("</VehicleLayoutInfos>").unwrap().0.replace("LOW_sample", "other");
        let shared = source.replace("</VehicleLayoutInfos>", &format!("{extra}</VehicleLayoutInfos>"));
        assert_eq!(check(&shared), InferFromRig);
        assert_eq!(check(&shared.replace("LAYOUT_other", "LAYOUT_LOW_RHD")), Standard);
        assert_eq!(check("<malformed>"), InferFromRig);
    }

    #[test]
    fn roles_follow_hinges_without_moving_physical_parts() {
        let mut rig = TranslatedSkeleton::default();
        rig.skeleton.tag_capacity = 32;
        for (name, parent, x) in [
            ("chassis", -1, 0.),
            ("seat_dside_f", 0, 0.3),
            ("seat_pside_f", 0, -0.3),
            ("steeringwheel", 0, -0.3),
            ("door_dside_f", 0, -0.8),
            ("handle_dside_f", 4, -0.04),
            ("window_lf", 4, 0.1),
            ("door_pside_f", 0, 0.8),
            ("handle_pside_f", 7, 0.04),
            ("window_rf", 7, -0.1),
        ] {
            rig.skeleton.bones.push(ViBone::new(
                name,
                joaat(name) as i64,
                bone_tag(name) as i64,
                parent,
                [0., 0., 0., 1.],
                [x, 0., 0.],
                [1.; 3],
                0,
            ));
        }
        rig.joint_limits.push(JointLimit {
            bone_hash: joaat("door_pside_f") as i64,
            max: [0., 0., 1.1],
            ..Default::default()
        });
        let old = rig.clone();
        assert!(!bind_front_entries(&mut rig).unwrap());
        assert_eq!(rig, old);
        rig.skeleton.bones[3].translation[0] = 0.3;
        rig.skeleton.bones[5].translation[1] = -1.;
        rig.skeleton.bones[8].translation[1] = -1.;
        let mut missing = rig.clone();
        missing.joint_limits.clear();
        let mut unusual = missing.clone();
        unusual.skeleton.bones[5].translation[1] = 1.;
        unusual.skeleton.bones[7].rotation = [1., 0., 0., 0.];
        assert!(bind_front_entries(&mut unusual).unwrap());
        assert!(unusual.joint_limits.is_empty());

        assert!(bind_front_entries(&mut missing).unwrap());
        assert_eq!(missing.joint_limits.len(), 2);
        for (limit, index, sign) in [
            (&missing.joint_limits[0], 4, -1.),
            (&missing.joint_limits[1], 7, 1.),
        ] {
            let panel = &missing.skeleton.bones[index];
            assert_eq!(limit.bone_hash, panel.name_hash);
            assert_ne!(panel.flags & FLAG_LIMIT_ROTATION, 0);
            assert_ne!(panel.flags & FLAG_VI_DRIVEN, 0);
            let sweep = sign * 72f32.to_radians();
            assert_eq!(limit.min, [0., 0., sweep.min(0.)]);
            assert_eq!(limit.max, [0., 0., sweep.max(0.)]);
        }
        let poses = bind_worlds(&rig.skeleton.bones).unwrap();
        assert!(!driver_on_right(&rig));
        assert!(bind_front_entries(&mut rig).unwrap());
        assert!(driver_on_right(&rig));
        let b = &rig.skeleton.bones;
        assert_eq!(poses, bind_worlds(b).unwrap());
        assert_eq!(b[7].name, "door_dside_f");
        assert_eq!(b[8].name, "handle_dside_f");
        assert_eq!(b[9].name, "window_rf");
        assert_eq!(b[7].tag, bone_tag("door_dside_f") as i64);
        assert_eq!(rig.joint_limits.len(), 2);
        assert_eq!(rig.joint_limits[1].bone_hash, joaat("door_dside_f") as i64);
        assert_eq!(rig.joint_limits[1].max[2], 1.1);
        assert!(!bind_front_entries(&mut rig).unwrap());
    }
}
