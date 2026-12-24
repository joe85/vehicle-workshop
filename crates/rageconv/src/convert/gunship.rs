//! Port of rageconv/convert/gunship.py: translate compatible pilot-operated helicopter sockets to the VI Lazer
//! convention.
//!
//! The parity fixtures are not helicopters: `pilot_slots` returns `{}` and `fit_sockets` returns early on all of
//! them, so the socket fitting below is covered only by synthetic tests.
use std::collections::HashSet;
use std::path::Path;

use crate::convert::tank::{py_stem, strip_lod_suffix};
use crate::hashes::bone_tag;
use crate::ir::{Bone, Fragment, Skeleton};
use crate::preview_style::{model_entry, py_strip};
use crate::skeleton::derive::{apply_plan, local, m4_nd, name_index, set_local, worlds_any, DerivationPlan, DerivedBone};
use crate::skeleton::la::{self, M3, M4};

/// Python `findtext(path, default)` on a roxmltree node for a simple 'a/b' child path.
fn findtext(n: roxmltree::Node, path: &str, default: &str) -> String {
    let mut cur = vec![n];
    for part in path.split('/') {
        cur = cur.into_iter().flat_map(|e| e.children().filter(move |c| c.is_element() && c.tag_name().name() == part)).collect();
    }
    match cur.first() {
        Some(e) => elem_text(*e),
        None => default.to_string(),
    }
}

/// ElementTree `.text` ("" for None): the character data before the first child element.
fn elem_text(n: roxmltree::Node) -> String {
    let mut s = String::new();
    for c in n.children() {
        if c.is_element() {
            break;
        }
        if c.is_text() {
            s.push_str(c.text().unwrap_or(""));
        }
    }
    s
}

fn children<'a, 'i>(n: roxmltree::Node<'a, 'i>, tag: &'a str) -> impl Iterator<Item = roxmltree::Node<'a, 'i>> + 'a {
    n.children().filter(move |c| c.is_element() && c.tag_name().name() == tag)
}

/// Weapon slots (1-based handling weapon index -> "turret" | "gun" | "projectile") operated from seat 0.
pub fn pilot_slots(path: &Path) -> Vec<(usize, String)> {
    let folder = path.parent().unwrap_or(Path::new("."));
    let xml = folder.join("handling.meta");
    if !xml.is_file() {
        return vec![];
    }
    let row = match model_entry(folder, "vehicles.meta", strip_lod_suffix(&py_stem(path))) {
        Some(r) => r,
        None => return vec![],
    };
    if py_strip(&row.findtext("type", "")).to_uppercase() != "VEHICLE_TYPE_HELI" {
        return vec![];
    }
    let key = py_strip(&row.findtext("handlingId", "")).to_lowercase();
    // ET.parse: OSError propagates in Python; a read failure here is reported as no slots.
    let Ok(data) = std::fs::read(&xml) else { return vec![] };
    let data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&data);
    let Ok(text) = std::str::from_utf8(data) else { return vec![] };
    let text = crate::gta5::meta_xml(text);
    let opts = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    let Ok(doc) = roxmltree::Document::parse_with_options(&text, opts) else { return vec![] };
    let matches: Vec<roxmltree::Node> = doc
        .root_element()
        .descendants()
        .filter(|r| r.is_element() && r.tag_name().name() == "Item")
        .filter(|r| !key.is_empty() && py_strip(&findtext(*r, "handlingName", "")).to_lowercase() == key)
        .collect();
    if matches.len() != 1 {
        return vec![];
    }
    // ./SubHandlingData/Item[@type='CVehicleWeaponHandlingData']
    let Some(data) = children(matches[0], "SubHandlingData")
        .flat_map(|s| children(s, "Item"))
        .find(|i| i.attribute("type") == Some("CVehicleWeaponHandlingData"))
    else {
        return vec![];
    };
    let seats_text = findtext(data, "WeaponSeats", "");
    let seats: Vec<&str> = seats_text.split_whitespace().collect();
    let entries: Vec<roxmltree::Node> = children(data, "uWeaponHash").flat_map(|h| children(h, "Item")).collect();
    let mut slots = vec![];
    for (i, (entry, seat)) in entries.iter().zip(&seats).enumerate() {
        let weapon = py_strip(&elem_text(*entry)).to_uppercase();
        if *seat != "0" {
            continue;
        }
        let ends = |s: &[&str]| s.iter().any(|x| weapon.ends_with(x));
        let role = if weapon.contains("TURRET") {
            "turret"
        } else if ends(&["_CANNON", "_MG", "_MINIGUN"]) {
            "gun"
        } else if ends(&["_ROCKET", "_ROCKETS", "_MISSILE", "_MISSILES", "_BARRAGE"]) {
            "projectile"
        } else {
            continue;
        };
        slots.push((i + 1, role.to_string()));
    }
    slots
}

fn lookup(ids: &[(String, usize)], k: &str) -> Option<usize> {
    ids.iter().find(|(x, _)| x == k).map(|(_, i)| *i)
}

fn rot_is_identity(m: &M4) -> bool {
    (0..3).all(|r| (0..3).all(|c| la::isclose(m[r][c], if r == c { 1.0 } else { 0.0 }, 1e-4)))
}

/// `re.fullmatch(r"turret_(\d+)barrel", name)` -> the digits (ASCII digits only; Python also accepts other
/// Unicode decimal digits, which do not occur in bone names).
fn turret_barrel_digits(name: &str) -> Option<&str> {
    let d = name.strip_prefix("turret_")?.strip_suffix("barrel")?;
    (!d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())).then_some(d)
}

/// `_nose_mount`: require an unambiguous, forward-facing pilot turret ahead of both seats.
/// Returns (base, barrel, muzzle name).
fn nose_mount(sk: &Skeleton, ids: &[(String, usize)], worlds: &[M4], candidates: &[String]) -> Option<(usize, usize, String)> {
    if ["turret_1base", "turret_1barrel", "weapon_1a"].iter().any(|k| lookup(ids, k).is_some()) {
        return None;
    }
    let (d, p) = (worlds[lookup(ids, "seat_dside_f")?][1][3], worlds[lookup(ids, "seat_pside_f")?][1][3]);
    let front = if p > d { p } else { d };
    let mut mounts: Vec<((usize, usize), Vec<String>)> = vec![];
    for name in candidates {
        let ni = lookup(ids, name)?;
        let barrel = sk.bones[ni].parent;
        if barrel < 0 {
            continue;
        }
        let barrel = barrel as usize;
        let bname = sk.bones[barrel].name.to_lowercase();
        let digits = turret_barrel_digits(&bname);
        let base = sk.bones[barrel].parent;
        let Some(digits) = digits else { continue };
        if base < 0 || lookup(ids, &format!("turret_{digits}base")) != Some(base as usize) {
            continue;
        }
        let base = base as usize;
        let pivot = la::trans(&worlds[base]);
        let chassis = lookup(ids, "chassis").map(|c| c as i64);
        if Some(sk.bones[base].parent) != chassis
            || pivot[0].abs() > 0.5
            || pivot[1] <= front
            || worlds[ni][1][3] <= worlds[barrel][1][3]
            || [base, barrel, ni].iter().any(|&i| !rot_is_identity(&worlds[i]))
        {
            continue;
        }
        match mounts.iter_mut().find(|(k, _)| *k == (base, barrel)) {
            Some((_, v)) => v.push(name.clone()),
            None => mounts.push(((base, barrel), vec![name.clone()])),
        }
    }
    if mounts.len() == 1 {
        let ((base, barrel), muzzles) = mounts.remove(0);
        // The native battery has a single muzzle. Use a real barrel, not the gap.
        let first = muzzles.into_iter().min().unwrap();
        return Some((base, barrel, first));
    }
    None
}

/// `frame[:3, :3] = frame[:3, :3] @ turn` with turn = [[0,-1,0],[1,0,0],[0,0,1]].
fn turned(m: &M4) -> M4 {
    const TURN: M3 = [[0., -1., 0.], [1., 0., 0.], [0., 0., 1.]];
    let r = la::matmul3(&la::rot3(m), &TURN);
    let mut out = *m;
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] = r[i][j];
        }
    }
    out
}

/// `re.fullmatch(f"weapon_{slot}[a-z]", k)`
fn is_slot_weapon(k: &str, slot: usize) -> bool {
    match k.strip_prefix(&format!("weapon_{slot}")) {
        Some(rest) => rest.len() == 1 && rest.as_bytes()[0].is_ascii_lowercase(),
        None => false,
    }
}

/// Add VI pilot weapon sockets (and, for a nose turret, native yaw/pitch parents). Replaces
/// `frag.drawable.skeleton` and returns the `{dest: source bone}` map, or None when the layout does not qualify.
pub fn fit_sockets(frag: &mut Fragment, slots: &[(usize, String)]) -> Result<Option<Vec<(String, String)>>, String> {
    if !slots.iter().any(|(_, r)| r == "projectile") {
        return Ok(None);
    }
    let sk = frag.drawable.skeleton.as_ref().ok_or("AttributeError: 'NoneType' object has no attribute 'bones'")?;
    let ids = name_index(&sk.bones);
    if ["seat_dside_f", "seat_pside_f", "chassis", "rotor_main"].iter().any(|k| lookup(&ids, k).is_none()) {
        return Ok(None);
    }
    let id = |k: &str| lookup(&ids, k).unwrap();
    let worlds = worlds_any(&sk.bones)?;
    // Select the closest mirrored pair from one pilot slot. Some mods
    // enumerate inner-left, outer-right, outer-left, inner-right.
    let (mut guns, mut turrets, mut pairs): (Vec<String>, Vec<String>, Vec<(usize, f64, String, String)>) = (vec![], vec![], vec![]);
    for (slot, role) in slots {
        let names: Vec<String> = ids
            .iter()
            .filter(|(k, i)| is_slot_weapon(k, *slot) && worlds[*i][1][1] > 0.9)
            .map(|(k, _)| k.clone())
            .collect();
        if role == "gun" || role == "turret" {
            if role == "gun" { &mut guns } else { &mut turrets }.extend(names);
            continue;
        }
        for left in &names {
            let p = la::trans(&worlds[id(left)]);
            if p[0] >= -0.1 {
                continue;
            }
            for right in &names {
                let r = la::trans(&worlds[id(right)]);
                let m = [p[0] * -1.0, p[1], p[2]];
                let delta = la::norm3([r[0] - m[0], r[1] - m[1], r[2] - m[2]]);
                if delta < 0.1 {
                    pairs.push((*slot, delta, left.clone(), right.clone()));
                }
            }
        }
    }
    let mount = nose_mount(sk, &ids, &worlds, &turrets);
    if (mount.is_none() && guns.is_empty()) || pairs.is_empty() {
        return Ok(None);
    }
    let best = pairs
        .iter()
        .min_by(|a, b| {
            a.0.cmp(&b.0)
                .then(a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
                .then_with(|| a.2.cmp(&b.2))
                .then_with(|| a.3.cmp(&b.3))
        })
        .unwrap();
    let (left, right) = (best.2.clone(), best.3.clone());
    let gun = match &mount {
        Some(m) => m.2.clone(),
        None => {
            let mut g = &guns[0];
            for n in &guns[1..] {
                if worlds[id(n)][0][3] < worlds[id(g)][0][3] {
                    g = n;
                }
            }
            g.clone()
        }
    };
    let mut sources: Vec<(String, String)> =
        vec![("weapon_1a".into(), gun), ("weapon_2a".into(), left), ("weapon_2b".into(), right)];
    // Never move a mesh, collision or child joint to adapt a firing point.
    let existing: HashSet<usize> = sources.iter().filter_map(|(k, _)| lookup(&ids, k)).collect();
    let tags: HashSet<i64> = sk.bones.iter().map(|b| b.tag).collect();
    let existing_tags: HashSet<i64> = existing.iter().map(|&i| sk.bones[i].tag).collect();
    if sk.bones.iter().any(|b| b.parent >= 0 && existing.contains(&(b.parent as usize)))
        || frag.children.iter().any(|c| existing_tags.contains(&c.bone_tag))
    {
        return Ok(None);
    }
    for lod in frag.drawable.lods.iter().flatten() {
        for model in &lod.models {
            for g in &model.geometries {
                let palette = g.bone_palette.clone().unwrap_or_default();
                if !palette.iter().any(|&b| b >= 0 && existing.contains(&(b as usize))) {
                    continue;
                }
                let v = &g.vertices;
                let (Some(bi), Some(bw)) = (&v.blend_indices, &v.blend_weights) else { return Ok(None) };
                for k in 0..bw.size().min(bi.size()) {
                    if bw.get_f64(k) > 0.0 {
                        let idx = bi.get_int(k);
                        let n = palette.len() as i128;
                        let j = if idx < 0 { idx + n } else { idx };
                        if j < 0 || j >= n {
                            return Err("IndexError: blend index outside bone palette".into());
                        }
                        let b = palette[j as usize];
                        if b >= 0 && existing.contains(&(b as usize)) {
                            return Ok(None);
                        }
                    }
                }
            }
        }
    }
    let mut plan = DerivationPlan::new("native");
    if let Some((base, barrel, _)) = &mount {
        // Preserve original skinned joints and their collision tags. Drive
        // them through native yaw/pitch parents without moving the bind pose.
        for (dest, i, parent) in [("turret_1base", *base, "chassis"), ("turret_1barrel", *barrel, "turret_1base")] {
            if tags.contains(&(bone_tag(dest) as i64)) {
                return Ok(None);
            }
            let frame = if dest == "turret_1barrel" { turned(&worlds[i]) } else { worlds[i] };
            let original = &sk.bones[i];
            plan.bones.push(DerivedBone::new(
                dest,
                parent,
                frame,
                "panel_marker",
                "pilot turret pivot",
                vec![original.name.clone()],
                "HY Valkyrie",
                vec![],
            ));
            let n = sk.bones.len() as i64;
            let op = if original.parent < 0 { original.parent + n } else { original.parent };
            plan.reparented.push((original.name.clone(), sk.bones[op as usize].name.clone(), dest.to_string()));
        }
    }
    let mut frames: Vec<(usize, M4)> = vec![];
    for (dest, source) in &sources {
        let frame = turned(&worlds[id(source)]);
        if let Some(di) = lookup(&ids, dest) {
            if sk.bones[di].parent < 0 || sk.bones[di].tag != bone_tag(dest) as i64 {
                return Ok(None);
            }
            frames.push((di, frame));
        } else {
            if tags.contains(&(bone_tag(dest) as i64)) {
                return Ok(None);
            }
            let parent = if mount.is_some() && dest == "weapon_1a" { "turret_1barrel" } else { "chassis" };
            plan.bones.push(DerivedBone::new(
                dest,
                parent,
                frame,
                "panel_marker",
                "pilot weapon socket",
                vec![source.clone()],
                "HY Lazer axes",
                vec![],
            ));
        }
    }
    let mut result = apply_plan(sk, &plan)?;
    for (di, frame) in frames {
        let mut b: Bone = sk.bones[di].clone();
        let n = worlds.len() as i64;
        let p = if b.parent < 0 { b.parent + n } else { b.parent } as usize;
        let (t, q) = local(&worlds[p], &frame)?;
        set_local(&mut b, t, q);
        b.inverse_bind = Some(m4_nd(&la::try_inv4(&frame)?));
        result.bones[di] = b;
    }
    if let Some((base, barrel, _)) = &mount {
        let (bn, rn) = (sk.bones[*base].name.clone(), sk.bones[*barrel].name.clone());
        sources.push(("turret_1base".into(), bn));
        sources.push(("turret_1barrel".into(), rn));
    }
    frag.drawable.skeleton = Some(result);
    Ok(Some(sources))
}
