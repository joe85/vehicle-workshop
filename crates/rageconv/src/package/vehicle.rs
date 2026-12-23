use super::*;
use rageconv::{container::rsc8::Rsc8, gta6::window_collision::WindowMover, hashes::bone_tag};
type Bones = HashMap<String, (u32, String)>;
pub(super) fn native(bytes: &[u8]) -> Result<Bones> {
    Ok(native_rig(bytes)?.0)
}
fn native_rig(bytes: &[u8]) -> Result<(Bones, Vec<WindowMover>)> {
    let ptr = |o: usize| -> Result<usize> {
        let v = u64::from_le_bytes(
            bytes
                .get(o..o + 8)
                .ok_or("Truncated skeleton")?
                .try_into()?,
        );
        if !(0x50000000..0x50000000 + bytes.len() as u64).contains(&v) {
            return Err("Invalid skeleton offset".into());
        }
        Ok((v - 0x50000000) as usize)
    };
    let sk = ptr(ptr(24)? + 24)?;
    let a = ptr(sk + 40)?;
    let mut names = vec![];
    for i in 0..u16at(bytes, sk + 108) {
        let at = a + 80 * i;
        let b = &bytes[ptr(at + 48)?..];
        names.push((
            String::from_utf8_lossy(&b[..b.iter().position(|&x| x == 0).ok_or("Bad bone")?])
                .to_ascii_lowercase(),
            u16at(bytes, at + 74) as u32,
            u16at(bytes, at + 70),
        ));
    }
    let mut movers = vec![];
    for (index, (name, _, parent)) in names.iter().enumerate() {
        let Some((door, _, _)) = names.get(*parent) else { continue };
        if name.starts_with("window_") && name.ends_with("_mover") && door.starts_with("door_") {
            let offset = a + 80 * index;
            let component = |k: usize| f32::from_bits(u(bytes, offset + 4 * k));
            movers.push(WindowMover {
                name: name.clone(),
                translation: [4, 5, 6].map(component),
                rotation: [0, 1, 2, 3].map(component),
            });
        }
    }
    Ok((names
        .iter()
        .map(|(k, v, i)| {
            (
                k.clone(),
                (*v, names.get(*i).map(|r| r.0.clone()).unwrap_or_default()),
            )
        })
        .collect(), movers))
}
// Donor movers are authored at the donor pane's lateral origin. A source pane
// far enough away would slide sideways at runtime instead of along the donor
// axis, so leave it bound directly to its door.
// shortcut: fixed 0.08 m lateral gate; measured Gol front 0.139 m (skip) and
// Voyage front/rear <=0.033 m (keep). Revisit when donors are matched on their
// window rig instead of body class.
fn skip_window_movers(windows: &[(String, f32, bool)], movers: &[WindowMover]) -> Vec<String> {
    windows
        .iter()
        .filter_map(|(window, x, direct_door)| {
            // A positioning joint between door and pane stores ~0 locally;
            // its lateral distance is not comparable with the mover's.
            if !direct_door {
                return None;
            }
            let mover = movers
                .iter()
                .find(|m| m.name.eq_ignore_ascii_case(&format!("{window}_mover")))?;
            ((mover.translation[0] - x).abs() > 0.08).then(|| window.clone())
        })
        .collect()
}

fn source_windows(source: &Path, base: &str) -> Vec<(String, f32, bool)> {
    let hi = source.join(format!("{base}_hi.yft"));
    let path = if hi.is_file() { hi } else { source.join(format!("{base}.yft")) };
    let Ok(g5) = rageconv::gta5::read_yft(path) else { return vec![] };
    g5.fragment
        .drawable
        .skeleton
        .map(|sk| {
            sk.bones
                .iter()
                .filter_map(|b| {
                    let name = b.name.to_ascii_lowercase();
                    (name.starts_with("window_") && !name.ends_with("_mover")).then(|| {
                        let direct_door = b.parent >= 0
                            && sk.bones.get(b.parent as usize).is_some_and(|p| {
                                p.name.to_ascii_lowercase().starts_with("door_")
                            });
                        (name, b.translation.get_f64(0) as f32, direct_door)
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn window_movers_skip_only_lateral_mismatches() {
    let mover = |name: &str, x: f32| WindowMover {
        name: name.into(),
        translation: [x, 0., 0.],
        rotation: [0., 0., 0., 1.],
    };
    let movers = [
        mover("window_lf_mover", 0.),
        mover("window_rf_mover", 0.),
        mover("window_lr_mover", 0.),
        mover("window_rr_mover", 0.),
        mover("window_locator_mover", 0.1138),
    ];
    let windows = [
        ("window_lf".to_string(), 0.139, true),
        ("window_rf".to_string(), 0.024, true),
        ("window_lr".to_string(), 0.033, true),
        ("window_rr".to_string(), 0.08, true),
        // A positioning joint between door and pane stores ~0 locally but the
        // pane is already correct; keeping its mover is the prior behavior.
        ("window_locator".to_string(), 0.0, false),
    ];
    assert_eq!(
        skip_window_movers(&windows, &movers),
        vec!["window_lf".to_string()]
    );
    assert!(skip_window_movers(&windows, &[]).is_empty());
}

#[test]
#[ignore = "set BLISTA2_DIR, VOYAGE_DIR and WORKSHOP_REFERENCE_DIR"]
fn real_imports_skip_only_the_gol_front_movers() {
    let vi = PathBuf::from(std::env::var_os("WORKSHOP_REFERENCE_DIR").unwrap());
    let (_, movers) = native_rig(&fs::read(vi.join("native/cars_sport/banshee.zft")).unwrap()).unwrap();
    let check = |env: &str, base: &str| {
        let dir = PathBuf::from(std::env::var_os(env).unwrap());
        let mut skip = skip_window_movers(&source_windows(&dir, base), &movers);
        skip.sort();
        skip
    };
    assert_eq!(check("BLISTA2_DIR", "blista2"), vec!["window_lf".to_string(), "window_rf".to_string()]);
    assert!(check("VOYAGE_DIR", "voyage").is_empty());
}
// Only override a donor's removable top when the source describes an
// enclosed car. Missing metadata and movable roofs keep donor behavior.
fn fixed_roof(row: roxmltree::Node<'_, '_>, bones: &HashSet<String>) -> bool {
    text(row, "type") == "VEHICLE_TYPE_CAR"
        && ["windscreen", "windscreen_r", "door_dside_f", "door_pside_f"]
            .iter()
            .all(|key| bones.contains(*key))
        && !text(row, "flags").split_whitespace().any(|flag| {
            matches!(
                flag,
                "FLAG_HAS_NO_ROOF" | "FLAG_EXTRAS_CONVERTIBLE" | "FLAG_ALLOW_HATS_NO_ROOF"
            )
        })
        && ["animConvRoofDictName", "animConvRoofName"].iter().all(|key| {
            let name = text(row, key);
            name.is_empty() || name.eq_ignore_ascii_case("null")
        })
        && !bones.iter().any(|b| b.starts_with("roof_") || b.starts_with("softtop"))
}

#[test]
fn fixed_roof_requires_an_enclosed_source_without_convertible_metadata() {
    let mut bones: HashSet<_> = ["door_dside_f", "door_pside_f", "windscreen", "windscreen_r"]
        .map(String::from)
        .into_iter()
        .collect();
    let classify = |extra: &str, bones: &HashSet<String>| {
        let xml = format!("<Item><type>VEHICLE_TYPE_CAR</type>{extra}</Item>");
        let doc = roxmltree::Document::parse(&xml).unwrap();
        fixed_roof(doc.root_element(), bones)
    };
    assert!(classify("<animConvRoofName>null</animConvRoofName>", &bones));
    assert!(!classify("<flags>FLAG_HAS_NO_ROOF</flags>", &bones));
    assert!(!classify("<flags>FLAG_EXTRAS_CONVERTIBLE</flags>", &bones));
    assert!(!classify("<animConvRoofName>fold</animConvRoofName>", &bones));
    bones.remove("windscreen_r");
    assert!(!classify("", &bones));
}

// A cockpit layout describes seating and entry even when the author removed
// the weapons. Keep the weapon requirement for armed jets, and only consider
// an armed donor for an unarmed plane when its declared layout matches.
fn plane_fit(layout: &str, donor_layout: u32, armed: bool, donor_armed: bool) -> Option<bool> {
    let exact = !layout.is_empty() && j(layout) == donor_layout;
    if armed != donor_armed && (armed || !exact) {
        return None;
    }
    Some(exact)
}

#[test]
fn unarmed_planes_keep_the_declared_cockpit_over_a_closer_wheel_match() {
    let cockpit = "LAYOUT_PLANE_LAZER";
    let airliner = "LAYOUT_PLANE_JUMBO";
    let fighter = plane_fit(cockpit, j(cockpit), false, true).unwrap();
    let jumbo = plane_fit(cockpit, j(airliner), false, false).unwrap();
    assert!((fighter, 0.1) > (jumbo, 0.9));
    assert_eq!(plane_fit(airliner, j(airliner), false, false), Some(true));
    assert_eq!(plane_fit(airliner, j(cockpit), false, true), None);
    assert_eq!(plane_fit("", j(cockpit), false, true), None);
    assert_eq!(plane_fit(airliner, j(airliner), true, false), None);
    assert_eq!(plane_fit(airliner, j(cockpit), true, true), Some(false));
}

pub(super) const PLANE: u32 = 1;

#[derive(Default)]
pub(super) struct Fit {
    plane: bool,
    source_layout: String,
    enclosed: bool,
    cabin: Option<rageconv::skeleton::derive::CabinLight>,
    front: lights::Positions,
}

pub(super) fn select(
    vi: &Path,
    source: &Path,
    base: &str,
    layouts: &BTreeMap<String, Layout>,
) -> Result<(String, String, Fit)> {
    let src = source.join(format!("{base}_hi.yft"));
    let input = rageconv::gta5::read_yft(if src.is_file() {
        src
    } else {
        source.join(format!("{base}.yft"))
    })?;
    let source_rig = input
        .fragment
        .drawable
        .skeleton
        .as_ref()
        .ok_or("Missing source skeleton")?;
    let bones = source_rig.bones.as_slice();
    let front = || -> Result<lights::Positions> {
        Ok(rageconv::skeleton::derive::lamp_points(&input.fragment.drawable, source_rig)?
            .into_iter().filter(|(n, _)| n.starts_with("headlight_") || n.starts_with("extralight_"))
            .map(|(n, p)| (n, p.map(|v| v as f32))).collect())
    };
    let names: HashSet<_> = bones.iter().map(|b| b.name.to_lowercase()).collect();
    let has = |k: &str| names.contains(k);
    let all = |keys: &[&str]| keys.iter().all(|k| has(k));
    let xml = fs::read_to_string(source.join("vehicles.meta")).unwrap_or_else(|_| "<root/>".into());
    // Some archives leave an empty, nameless placeholder where an optional tag was removed.
    let xml = xml.replace("< />", "");
    let xml = rageconv::gta5::meta_xml(&xml);
    let doc = roxmltree::Document::parse(&xml)?;
    let row = doc
        .descendants()
        .find(|n| n.has_tag_name("Item") && text(*n, "modelName").eq_ignore_ascii_case(base));
    let get = |key: &str| row.map(|n| text(n, key)).unwrap_or_default();
    let flags = |key: &str| get("flags").split_whitespace().any(|f| f == key);
    let source_layout = get("layout").to_owned();
    let tank = flags("FLAG_IS_TANK");
    let mut ty = get("type").trim_start_matches("VEHICLE_TYPE_");
    let class = match get("vehicleClass") {
        "VC_COMPACT" => 0,
        "VC_SEDAN" => 1,
        "VC_SUV" => 2,
        "VC_MUSCLE" => 4,
        "VC_SPORT" => 6,
        "VC_MOTORCYCLE" => 8,
        "VC_OFF_ROAD" | "VC_PICKUP" => 29,
        "VC_MILITARY" => 19,
        "VC_COMMERCIAL" => 20,
        "VC_BOAT" => 14,
        _ => 999,
    };
    if ty.is_empty() {
        ty = if class == 14
            || has("handlebars") && has("hbgrip_l") && !has("wheel_lf")
            || has("prop_1") && !has("gear_f")
        {
            "BOAT"
        } else if rageconv::preview_style::fixed_wing_bones(has) {
            "PLANE"
        } else if has("rotor_main") {
            "HELI"
        } else if has("forks_u") {
            "BIKE"
        } else {
            return Ok(("banshee".into(), get("handlingId").into(), Fit { source_layout, front: front()?, ..Fit::default() }));
        };
    }
    let amphib = ty == "AMPHIBIOUS_AUTOMOBILE" && class == 19;
    if tank || amphib {
        ty = "CAR"
    }
    let id = get("handlingId").to_string();
    if ty == "PLANE" && has("prop_2_fast") {
        if all(&[
            "prop_1_fast",
            "gear_f",
            "wheel_lf",
            "wheel_lr",
            "wheel_rr",
            "seat_dside_f",
        ]) && !has("prop_3_fast")
        {
            return Ok(("216cstreamer".into(), id, Fit { plane: true, source_layout, ..Fit::default() }));
        }
        return Err("Unsupported propeller layout".into());
    }
    let armed_jet = ty == "PLANE" && has("weapon_1a") && !has("prop_1_fast");
    let ski = has("handlebars") || flags("FLAG_IS_JETSKI") || get("layout") == "LAYOUT_BOAT_JETSKI";
    let kind = match ty {
        "CAR" => 0,
        "PLANE" => PLANE,
        "HELI" => 5,
        "BIKE" => 7,
        "BOAT" => 9,
        _ => return Ok(("banshee".into(), id, Fit { source_layout, front: front()?, ..Fit::default() })),
    };
    let stock = Doc::stock(fs::read(vi.join(MASTER))?)?;
    let enclosed = row.is_some_and(|r| fixed_roof(r, &names));
    let mut best = None;
    for (n, d) in layouts {
        if n == "216cstreamer"
            || (n == "rhino") != tank
            || (n == "apc") != (amphib && !tank)
        {
            continue;
        }
        let Some((_, r)) = stock.model(n) else {
            continue;
        };
        if u(r, 560) != kind || u(r, 172) != j(n) {
            continue;
        }
        let dir = vi.join("native").join(&d.group);
        let mut path = dir.join(format!("{n}.zft"));
        if !path.exists() {
            path = dir.join(format!("hash_{:016x}.zft", h(n)))
        }
        // Reference sets from older Workshop installs may lack a bike profile.
        // Do not let an absent optional donor block all motorcycle conversions.
        if kind == 7 && (!path.try_exists()? || !vi.join(&d.identity).try_exists()?
            || !vi.join(&d.registry).try_exists()?) {
            continue;
        }
        let other = native(&fs::read(path)?)?;
        if kind == 9 {
            let controls: &[&str] = if ski {
                &["handlebars", "hbgrip_l", "hbgrip_r", "seat_dside_f"]
            } else {
                &["steeringwheel", "seat_dside_f"]
            };
            if !all(controls)
                || !controls.iter().all(|k| other.contains_key(*k))
                || other.contains_key("handlebars") != ski
            {
                continue;
            }
        }
        if tank
            && (![
                "seat_dside_f",
                "turret_1base",
                "turret_1barrel",
                "weapon_1a",
            ]
            .iter()
            .all(|k| {
                bones
                    .iter()
                    .any(|b| b.name == *k && other.get(*k).is_some_and(|v| v.0 == b.tag as u32))
            }) || names.iter().filter(|s| s.starts_with("wheel_")).count() < 6)
        {
            continue;
        }
        let cockpit_match = if kind == 1 {
            if has("prop_1_fast") != other.contains_key("prop_1_fast") {
                continue;
            }
            let Some(exact) = plane_fit(
                get("layout"),
                u(r, 256),
                armed_jet,
                other.contains_key("weapon_1a") && !other.contains_key("prop_1_fast"),
            ) else {
                continue;
            };
            exact
        } else {
            false
        };
        let relevant = |k: &&String| {
            if kind == 9 {
                k.starts_with("seat_")
            } else {
                [
                    "seat_", "door_", "wheel_", "gear_", "prop_", "rotor_", "engine_", "forks",
                ]
                .iter()
                .any(|s| k.starts_with(s))
            }
        };
        let a: HashSet<_> = names.iter().filter(relevant).collect();
        let b: HashSet<_> = other.keys().filter(relevant).collect();
        if a.is_disjoint(&b) {
            continue;
        }
        let mut score = a.intersection(&b).count() as f64 / a.union(&b).count() as f64;
        if matches!(kind, 7 | 9) && !source_layout.is_empty() && u(r, 256) == j(&source_layout) {
            score += 1.;
        }
        if kind != 9 {
            // The current registration set has sports cars but no supercars.
            // Keep scoring compatible skeletons within the nearest class.
            if class == u(r, 568)
                || (kind == 0 && get("vehicleClass") == "VC_SUPER" && d.group == "cars_sport")
            {
                score += 0.55
            }
            if kind == 0
                && ["wheel_lm1", "wheel_rm1"]
                    .iter()
                    .all(|k| has(k) && other.contains_key(*k))
            {
                score += 0.8
            }
        }
        // Keep the proven tie-break. Preferring a separate-roof-free donor
        // selected a configuration that repeatedly trapped during spawn.
        let candidate = (cockpit_match, score, n == "banshee", n.clone());
        if best.as_ref().is_none_or(|b| candidate > *b) {
            best = Some(candidate)
        }
    }
    let template = match best {
        Some((_, _, _, t)) => t,
        None if kind == 0 && !tank => "banshee".into(),
        _ => return Err(format!("No compatible {ty} profile").into()),
    };
    // Sample the most detailed source once, even when lower levels omit the headliner.
    let cabin = if layouts[&template].group.starts_with("cars_") {
        rageconv::skeleton::derive::cabin_light(&input.fragment.drawable, enclosed)
    } else {
        None
    };
    let front = if layouts[&template].group.starts_with("cars_") { front()? } else { Default::default() };
    Ok((template, id, Fit { plane: kind == PLANE, source_layout, enclosed, cabin, front }))
}
pub fn identity(vi: &Path, d: &Layout, t: &str, name: &str) -> Result<Vec<u8>> {
    identity_with_fit(vi, d, t, name, &Default::default(), None)
}
fn identity_with_fit(
    vi: &Path,
    d: &Layout,
    t: &str,
    name: &str,
    lamps: &lights::Positions,
    axles: Option<wheels::Axles>,
) -> Result<Vec<u8>> {
    let mut cpu = fs::read(vi.join(&d.identity))?;
    if q(&cpu, d.key) != h(t) {
        return Err("Wrong stock identity".into());
    }
    set(&mut cpu, d.key, h(name));
    let mut doc = Doc::new(cpu, d.root, d.used)?;
    doc.registry(d, name, &fs::read(vi.join(&d.registry))?, lamps)?;
    if let Some(axles) = axles {
        wheels::fit_axles(&mut doc, name, axles, None)?;
    }
    doc.flush();
    identity::check(&doc, d, name)?;
    Ok(doc.data)
}
pub fn build(
    vi: &Path,
    source: &Path,
    name: &str,
    tmp: &Path,
    layouts: &BTreeMap<String, Layout>,
    tune: &handling::tuning::Tune,
) -> Result<PathBuf> {
    let base = name
        .strip_suffix("_gta5")
        .ok_or("Expected imported model")?;
    let mut args = Vec::new();
    for s in ["", "_hi", "_mid"] {
        let f = source.join(format!("{base}{s}.yft"));
        if f.is_file() {
            args.push(f.display().to_string())
        }
    }
    let mut textures: Vec<_> = fs::read_dir(source)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "ytd"))
        .collect();
    textures.sort();
    for f in &textures {
        args.push("--ytd".into());
        args.push(f.display().to_string())
    }
    args.extend(["--name", name, "--levels", "--textures", "embedded", "-o"].map(String::from));
    args.push(tmp.display().to_string());
    let (t, id, Fit { plane, source_layout, enclosed, cabin, front }) = select(vi, source, base, layouts)?;
    let d = &layouts[&t];
    if !tune.is_empty() && !d.group.starts_with("cars_") {
        return Err("Only imported cars can be tuned".into());
    }
    let dir = vi.join("native").join(&d.group);
    let (rig, movers) = [dir.join(format!("{t}.zft")), dir.join(format!("hash_{:016x}.zft", h(&t)))]
        .into_iter().find(|path| path.is_file())
        .map(|path| -> Result<_> { native_rig(&fs::read(path)?) })
        .transpose()?.unwrap_or_default();
    let skip = skip_window_movers(&source_windows(source, base), &movers);
    if !skip.is_empty() {
        println!("workshop:Skipping laterally incompatible window movers: {}", skip.join(", "));
    }
    println!("workshop:Converting all three levels");
    let mut options = rageconv::convert::pipeline::parse_convert_args(&args)?;
    // The repair pass checks the source rig and preserves authored shapes.
    // The separate hinge experiment stays opt-in.
    options.recover_physics = d.group.starts_with("cars_");
    if transport::supported(&t) {
        options.aircraft_entries = rageconv::convert::entry::aircraft_entries(source,base)
            .filter(|p| p.pilot_right || p.swap_panels);
    }
    options.high_beams = lights::high_beams(&front, |name| rig.contains_key(name));
    if rig.contains_key("interiorlight") && rig.contains_key("interiorlight_glass") {
        options.cabin_light = cabin;
    }
    let status = rageconv::convert::pipeline::convert_with_movers(&options, movers, skip)
        .map_err(|e| format!("{name}: conversion failed ({e})"))?;
    if status != 0 {
        for suffix in ["_hi", "_mid", ""] {
            if let Ok(report) = read_json(&tmp.join(format!("{name}{suffix}.report.json"))) {
                if let Some(issue) = report["validation"]["issues"]
                    .as_array()
                    .and_then(|a| a.iter().find(|i| i["severity"] == "error"))
                {
                    return Err(format!("{} {}", issue["code"], issue["message"]).into());
                }
            }
        }
        return Err(format!("{name}: conversion failed validation (status {status})").into());
    }
    println!("workshop:Using native {t} registration");
    let folder = tmp.join("vehicle");
    let addon = folder.join("addon");
    fs::create_dir_all(&addon)?;
    let mut files = BTreeMap::new();
    let mut write = |file: String, data: Vec<u8>| -> Result<()> {
        files.insert(file.clone(), digest(&data));
        fs::write(addon.join(file), data)?;
        Ok(())
    };
    let mut delta = String::from(
        "rvr-delta 1\n; identity keys only: shared-document records pending experiment E3\n",
    );
    let mut sockets = vec![];
    let mut lamps = lights::Positions::new();
    let mut axles = None;
    let mut right_hand_drive = false;
    let mut audit = json!({});
    let mut collision = json!({});
    let mut review = std::collections::BTreeSet::new();
    let mut flagged = 0;
    for s in ["", "_hi", "_mid"] {
        let stem = format!("{name}{s}");
        let stored = fs::read(tmp.join(format!("{stem}.#ft")))?;
        let data = Rsc8::parse(&stored)?;
        write(
            format!("{stem}.zft"),
            loose(98, data.virtual_(), &data.physical()),
        )?;
        delta += &format!("uniq u64 {:016x}\n", h(&stem));
        let report = read_json(&tmp.join(format!("{stem}.report.json")))?;
        if s == "_hi" {
            right_hand_drive = report["right_hand_drive"] == true;
            lamps = lights::resolve(serde_json::from_value(report["lamp_positions"].clone())?);
            if options.cabin_light.is_none() {
                lamps.remove("interiorlight");
            }
            if !wheels::CUSTOM_WHEELS && d.group.starts_with("cars_") {
                axles = wheels::dimensions(&report);
            }
        }
        collision[&stem] = report["collision_audit"].clone();
        if let Some(rows) = collision[&stem].as_array() {
            for row in rows.iter().filter(|row| row["review"] == true) {
                if let Some(name) = row["bone"].as_str() { review.insert(name.to_owned()); }
            }
        }
        let rows = report["material_audit"].as_array().ok_or("Missing material audit")?;
        flagged += rows.iter().filter(|r| r["risks"].as_array().is_some_and(|a| !a.is_empty())).count();
        let notes: Vec<_> = report["report"].as_array().into_iter().flatten()
            .filter(|r| r["subsystem"] == "materials" || r["subsystem"] == "gta6.from_v" && r["severity"] == "unsupported")
            .collect();
        audit[&stem] = json!({"materials":rows, "notes":notes});
        sockets.push(report["pilot_sockets"].clone())
    }
    fs::write(folder.join("rvr-materials.json"), serde_json::to_vec_pretty(&audit)?)?;
    fs::write(folder.join("rvr-collision.json"), serde_json::to_vec_pretty(&collision)?)?;
    if !review.is_empty() {
        println!("workshop:Review collision for {} bones in rvr-collision.json", review.len());
    }
    if flagged > 0 {
        println!("workshop:Review {flagged} material bindings across three levels in rvr-materials.json");
    }
    if t == "maverick"
        && sockets[0].is_object()
        && sockets[0] != json!({})
        && sockets.iter().all(|s| s == &sockets[0])
    {
        fs::write(
            folder.join("rvr-pilot.txt"),
            serde_json::to_vec(&sockets[0])?,
        )?
    }
    let cpu = identity_with_fit(vi, d, &t, name, &lamps, axles)?;
    write(format!("{name}_vehicleinfostr.zmt"), loose(3, cpu, &[]))?;
    let mut handling = "none";
    let marine = d.group.starts_with("boats_");
    // Plane donors span both flyers and military. Keep the selected airframe
    // and only override its handling when the import supplies both modes.
    if plane {
        handling::flight(source, &folder, &id)?;
    } else if !marine && d.group != "flyers" {
        if let Some(bytes) = handling::create(vi, source, &folder, &t, name, &id, d.group.starts_with("cars_"), tune)? {
            write(format!("{name}_handlinginfo.zmt"), bytes)?;
            handling = "private"
        }
    }
    delta += "end\n";
    fs::write(folder.join("rvr-delta.txt"), &delta)?;
    let mut ini=format!("[package]\nformat = 1\nname = {name}\nmodel_hash64 = {:016x}\ntitle_build = 1.0.2.1\ntemplate = {t}\nclass = {}\nhandling = {handling}\nconverter = rageconv\n",h(name),d.group);
    ini += &format!("workshop_version = {}\n", install::workshop_version()?);
    if let Some(axles) = axles {
        ini += &format!("wheel_axles = {}\n", serde_json::to_string(&axles)?);
    }
    if !lamps.is_empty() {
        ini += &format!("lamp_positions = {}\n", serde_json::to_string(&lamps)?);
    }
    // Keep the name for diagnostics. Only write a single layout identifier to the INI.
    if !source_layout.is_empty() && source_layout.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
        ini += &format!("source_layout = {source_layout}\n");
    }
    if right_hand_drive && d.group.starts_with("cars_") {
        ini.push_str("front_entries = right_left\n");
    }
    if options.aircraft_entries.is_some_and(|p| p.pilot_right) {
        ini.push_str("aircraft_entries = right_left\n");
    }
    if enclosed {
        ini.push_str("roof = fixed\n");
    }
    if handling == "private" {
        ini.push_str("family_handling = private\n");
    } else if plane && folder.join(handling::FLIGHT).is_file() {
        ini.push_str("family_handling = flight\n");
    }
    ini.push_str("\n[files]\n");
    for (f, hash) in files {
        ini += &format!("{f} = {hash}\n")
    }
    ini += &format!(
        "\n[delta]\nfile = rvr-delta.txt\nsha256 = {}\ntargets = none\n",
        digest(delta.as_bytes())
    );
    fs::write(folder.join("rvr-package.ini"), ini)?;
    if wheels::CUSTOM_WHEELS
        && !marine
        && !matches!(d.group.as_str(), "flyers" | "motorbikes" | "military")
    {
        assemblies::write(vi, source, name, &textures, &folder)?
    }
    Ok(folder)
}
pub fn weapon(d: &mut Doc, folder: &Path, name: &str, t: &str) -> Result<bool> {
    let pilot = folder.join("rvr-pilot.txt");
    let tank = t == "rhino";
    if !tank && !(t == "maverick" && pilot.is_file()) {
        return Ok(false);
    }
    let turret = !tank && read_json(&pilot)?.get("turret_1barrel").is_some();
    for s in ["", "_mid", "_hi"] {
        let data = fs::read(folder.join(format!("addon/{name}{s}.zft")))?;
        let b = native(&data[16..])?;
        let valid = |k: &str, parent: &str| {
            b.get(k)
                .is_some_and(|(tag, p)| *tag == bone_tag(k) && (parent.is_empty() || p == parent))
        };
        if tank {
            if ![
                ("seat_pside_f", ""),
                ("turret_2base", "turret_1base"),
                ("turret_2barrel", "turret_2base"),
                ("weapon_2a", "turret_2barrel"),
                ("mount_r", "turret_1base"),
                ("hatch_mount_rf", "turret_1base"),
                ("hatch_rf", "turret_1base"),
            ]
            .iter()
            .all(|(k, p)| valid(k, p))
            {
                return Ok(false);
            }
        } else if ![
            "seat_dside_f",
            "seat_pside_f",
            "rotor_main",
            "weapon_1a",
            "weapon_2a",
            "weapon_2b",
        ]
        .iter()
        .all(|k| valid(k, ""))
            || turret
                && !(valid("turret_1base", "chassis")
                    && valid("turret_1barrel", "turret_1base")
                    && valid("weapon_1a", "turret_1barrel"))
        {
            return Err("Incompatible pilot sockets".into());
        }
    }
    let features = if tank {
        [0x07b78e78, 0x077579bc]
    } else {
        [if turret { 0xfad8802a } else { 0x4608d68e }, 0x65c972f0]
    };
    let component = d
        .rows(0x77f2b89e, 48)
        .find(|(_, r)| q(r, 32) == h(name))
        .map(|(_, r)| u(r, 8))
        .ok_or("Missing armed body")?;
    let (i, r) = d
        .rows(0xcaef606, 72)
        .find(|(_, r)| d.ids(r, 32).contains(&component))
        .ok_or("Missing weapon part")?;
    let at = r.as_ptr() as usize - d.blocks[i].1.as_ptr() as usize;
    let mut row = r.to_vec();
    let mut ids = d.ids(&row, 48);
    for f in features {
        if !ids.contains(&f) {
            ids.push(f)
        }
    }
    d.replace(&mut row, 48, 0x4a, 4, 4, &pack(ids));
    d.blocks[i].1[at..at + 72].copy_from_slice(&row);
    Ok(true)
}
