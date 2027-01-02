use super::*;
use rageconv::{convert::{bodies::BodySources, pipeline, signals::Beams}, hashes::bone_tag};
type Bones = HashMap<String, (u32, String)>;
pub(super) fn native(bytes: &[u8]) -> Result<Bones> {
    let (names, _) = joints(bytes)?;
    Ok(names.iter()
        .map(|(k, v, i)| {
            (
                k.clone(),
                (*v, names.get(*i).map(|r| r.0.clone()).unwrap_or_default()),
            )
        })
        .collect())
}
/// Name, tag and parent of every joint in the virtual data of a body file, and where the table of joints starts.
fn joints(bytes: &[u8]) -> Result<(Vec<(String, u32, usize)>, usize)> {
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
    Ok((names, a))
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

/// One of the paired rear lamps. A centre brake lamp alone says nothing about them.
fn rear_lamp(bone: &str) -> bool {
    bone.starts_with("taillight_l") || bone.starts_with("brakelight_l")
}

#[test]
fn only_paired_tail_and_brake_lamps_need_a_donor_with_rear_lamps() {
    assert!(["taillight_l", "taillight_l_spare", "brakelight_l"].iter().all(|n| rear_lamp(n)));
    assert!(!["brakelight_m", "indicator_lr", "headlight_l", "reversinglight_l"].iter().any(|n| rear_lamp(n)));
}

// Retain weathered donors in the registry for existing packages only.
fn weathered(name: &str) -> bool {
    matches!(name, "blista2" | "asterope2")
}

pub(super) fn car_donor(vi: &Path, layouts: &BTreeMap<String, Layout>, name: &str) -> bool {
    !weathered(name)
        && donors::CARS.contains_key(name)
        && layouts.get(name).is_some_and(|d| d.manual_only || handling::ai_path(vi, name).is_file())
}

fn resolve_donor(
    vi: &Path, layouts: &BTreeMap<String, Layout>, recommended: String, choice: Option<&str>,
) -> Result<String> {
    let Some(name) = choice else { return Ok(recommended) };
    if !layouts.get(&recommended).is_some_and(|d| d.group.starts_with("cars_"))
        || !car_donor(vi, layouts, &recommended) || !car_donor(vi, layouts, name) {
        return Err("Unsupported car donor".into());
    }
    Ok(name.to_owned())
}

#[test]
fn only_tunable_cars_can_exchange_donors() -> Result<()> {
    let root = tempfile::tempdir()?;
    let vi = root.path();
    let layouts = donors::all();
    fs::create_dir_all(vi.join("native/metadata"))?;
    for name in ["banshee", "elegy", "blista2", "asterope2", "rhino"] {
        fs::write(handling::ai_path(vi, name), [])?;
    }
    let resolve = |from: &str, to| resolve_donor(vi, &layouts, from.into(), to);
    assert_eq!(resolve("rhino", None)?, "rhino");
    assert_eq!(resolve("banshee", Some("elegy"))?, "elegy");
    // A manual override may use any validated ground profile, even when
    // it would not qualify as the automatic recommendation.
    assert_eq!(resolve("banshee", Some("jugular"))?, "jugular");
    assert_eq!(resolve("banshee", Some("rhino"))?, "rhino");
    assert!(resolve("rhino", Some("banshee")).is_err());
    for invalid in ["blista2", "asterope2", "lazer", "unknown", "bison"] {
        assert!(resolve("banshee", Some(invalid)).is_err());
        assert!(resolve(invalid, Some("banshee")).is_err());
    }
    Ok(())
}

pub(super) const PLANE: u32 = 1;

#[derive(Default)]
pub(super) struct Fit {
    steering: Option<rageconv::convert::driver::Steering>,
    plane: bool,
    hydraulics: bool,
    source_layout: String,
    enclosed: bool,
    roof: Option<roof::Source>,
    cabin: Option<rageconv::skeleton::derive::CabinLight>,
    front: lights::Positions,
    pods: Option<rageconv::convert::popup::Pods>,
    hinge: Option<roof::popup::Shared>,
    spare_roof: bool,
    windows: rageconv::gta6::window_tracks::Windows,
}

fn vehicle_xml(source: &Path) -> String {
    let xml = fs::read_to_string(source.join("vehicles.meta")).unwrap_or_else(|_| "<root/>".into());
    // Some archives leave an empty, nameless placeholder where an optional tag was removed.
    xml.replace("< />", "")
}

fn model_row<'a, 'input>(
    doc: &'a roxmltree::Document<'input>,
    base: &str,
) -> Option<roxmltree::Node<'a, 'input>> {
    doc.descendants()
        .find(|n| n.has_tag_name("Item") && text(*n, "modelName").eq_ignore_ascii_case(base))
}

const LOWRIDER_HYDRAULICS: &str = "FLAG_HAS_LOWRIDER_HYDRAULICS";

fn has_flag(row: Option<roxmltree::Node<'_, '_>>, key: &str) -> bool {
    row.is_some_and(|n| text(n, "flags").split_whitespace().any(|f| f == key))
}

#[test]
fn hydraulics_uses_the_selected_model_after_placeholder_cleanup() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("vehicles.meta");
    let source = "<root><Item><modelName>CooperWorks</modelName>< />\
        <flags>FLAG_HAS_LOWRIDER_HYDRAULICS_EXTRA</flags></Item>\
        <Item><modelName>impalass</modelName>\
        <flags>FLAG_POOR_CAR FLAG_HAS_LOWRIDER_HYDRAULICS</flags></Item></root>";
    fs::write(&path, source)?;
    let xml = vehicle_xml(dir.path());
    let xml = rageconv::gta5::MetaXml::new(&xml);
    let doc = xml.parse()?;
    let hydraulic = |base| has_flag(model_row(&doc, base), LOWRIDER_HYDRAULICS);
    assert!(model_row(&doc, "cooperworks").is_some());
    assert!(!hydraulic("cooperworks"));
    assert!(hydraulic("IMPALASS"));
    assert!(!hydraulic("missing"));
    assert_eq!(fs::read_to_string(path)?, source);
    Ok(())
}

pub(super) fn select(
    vi: &Path,
    source: &Path,
    base: &str,
    layouts: &BTreeMap<String, Layout>,
) -> Result<(String, String, Fit)> {
    let input = rageconv::gta5::read_yft(primary_body(source, base))?;
    select_from_body(vi, source, base, layouts, input.fragment)
}

fn primary_body(source: &Path, base: &str) -> PathBuf {
    let hi = source.join(format!("{base}_hi.yft"));
    if hi.is_file() { hi } else { source.join(format!("{base}.yft")) }
}

fn select_from_body(
    vi: &Path, source: &Path, base: &str, layouts: &BTreeMap<String, Layout>,
    mut input: rageconv::ir::Fragment,
) -> Result<(String, String, Fit)> {
    let split = rageconv::convert::fixed_glass::split_windows(base, &mut input.drawable);
    let windows = || rageconv::gta6::window_tracks::Windows::measure(&input.drawable, split.front_vents);
    let source_rig = input
        .drawable
        .skeleton
        .as_ref()
        .ok_or("Missing source skeleton")?;
    let bones = source_rig.bones.as_slice();
    let front = || -> Result<lights::Positions> {
        Ok(rageconv::skeleton::derive::lamp_points(&input.drawable, source_rig)?
            .into_iter().filter(|(n, _)| n.starts_with("headlight_") || n.starts_with("extralight_"))
            .map(|(n, p)| (n, p.map(|v| v as f32))).collect())
    };
    let names: HashSet<_> = bones.iter().map(|b| b.name.to_lowercase()).collect();
    let has = |k: &str| names.contains(k);
    let all = |keys: &[&str]| keys.iter().all(|k| has(k));
    let xml = vehicle_xml(source);
    let xml = rageconv::gta5::MetaXml::new(&xml);
    let doc = xml.parse()?;
    let row = model_row(&doc, base);
    let get = |key: &str| row.map(|n| text(n, key)).unwrap_or_default();
    let flags = |key: &str| has_flag(row, key);
    let hydraulics = flags(LOWRIDER_HYDRAULICS);
    let source_layout = get("layout").to_owned();
    let roof = roof::Source::find(source, base, get("animConvRoofDictName"), get("animConvRoofName"), bones);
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
            let pods = if row.is_none() && roof.is_none()
                && all(&["wheel_lf","wheel_rf","wheel_lr","wheel_rr","door_dside_f","door_pside_f"])
                && !names.iter().any(|b| b.starts_with("roof_") || b.starts_with("softtop")) {
                rageconv::convert::model_customizations::popup_pods(base, &input.drawable)
            } else { None };
            return Ok(("banshee".into(), get("handlingId").into(), Fit { windows: windows(), source_layout, hydraulics, roof, front: front()?, pods, ..Fit::default() }));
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
        _ => return Ok(("banshee".into(), id, Fit { windows: windows(), source_layout, hydraulics, roof, front: front()?, ..Fit::default() })),
    };
    let bike = (kind == 7).then(|| rageconv::convert::rider::Bike::measure(&input.drawable)).flatten();
    let stock = Doc::stock(fs::read(vi.join(MASTER))?)?;
    let enclosed = row.is_some_and(|r| fixed_roof(r, &names));
    let rear_lamps = names.iter().any(|n| rear_lamp(n));
    let mut best = None;
    for (n, d) in layouts {
        if d.manual_only || weathered(n)
            || n == "216cstreamer"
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
        // The body part record of the donor decides which lamps the game switches.
        // The stock pickups have their rear lamps on separate parts, not on the body.
        if kind == 0 && !tank && rear_lamps && !other.keys().any(|n| rear_lamp(n)) {
            continue;
        }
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
        let layout_match = if kind == 1 {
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
        } else if kind == 0 {
            // Standard passenger layouts can score higher against heavy trucks
            // after a sedan is excluded. Prefer car donors to preserve tuning.
            (source_layout == "LAYOUT_STANDARD" || source_layout.starts_with("LAYOUT_STD_"))
                && d.group.starts_with("cars_")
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
        if let Some(fit) = bike.and_then(|b| b.score(n, &source_layout)) {
            score = fit;
        }
        // Keep the proven tie-break. Preferring a separate-roof-free donor
        // selected a configuration that repeatedly trapped during spawn.
        let candidate = (layout_match, score, n == "banshee", n.clone());
        if best.as_ref().is_none_or(|b| candidate > *b) {
            best = Some(candidate)
        }
    }
    let template = match best {
        Some((_, _, _, t)) => t,
        None if kind == 0 && !tank => "banshee".into(),
        _ => return Err(format!("No compatible {ty} profile").into()),
    };
    // A later same-type override in the installer would undo a geometry
    // match when the source is using a borrowed animation layout.
    let source_layout = if bike.is_some() { String::new() } else { source_layout };
    // Sample the most detailed source once, even when lower levels omit the headliner.
    let cabin = if layouts[&template].group.starts_with("cars_") {
        rageconv::skeleton::derive::cabin_light(&input.drawable, enclosed)
    } else {
        None
    };
    let front = if layouts[&template].group.starts_with("cars_") { front()? } else { Default::default() };
    let steering = if kind == 0 && !tank {
        rageconv::convert::driver::Steering::measure(&input.drawable)
    } else {
        None
    };
    // Some two-door cars with removable roof panels set HAS_NO_ROOF.
    // Keep their roof flags, but require an entirely unused animation slot.
    let open = flags("FLAG_HAS_NO_ROOF") && !flags("FLAG_EXTRAS_CONVERTIBLE")
        && ["animConvRoofDictName","animConvRoofName"].iter().all(|k| get(k).is_empty() || get(k).eq_ignore_ascii_case("null"))
        && !names.iter().any(|b| b.starts_with("roof_") || b.starts_with("softtop"));
    let available = (enclosed || open) && roof.is_none() && kind == 0;
    let hinge = if kind == 0 {
        roof::popup::shared(&input.drawable, roof::popup::angle(source, &id))
    } else { None };
    let hinge = hinge.filter(|m| available ||
        (m.name == "light_cover" && rageconv::gta6::popup_door::available(&input)));
    let pods = if available && hinge.is_none() {
        front.get("headlight_l").zip(front.get("headlight_r")).and_then(|(&l, &r)| {
            mods::paired_pods(source, base, &input.drawable, [l, r])
        }).or_else(|| rageconv::convert::model_customizations::popup_pods(base, &input.drawable))
    } else { None };
    Ok((template, id, Fit { windows: windows(), plane: kind == PLANE, source_layout, hydraulics, enclosed, roof, cabin, front, steering, pods, hinge, spare_roof: available }))
}
/// The file with the car's own identity.
///
/// Like the stock ones, it holds neither the model entry nor the wheel entry. The game keeps both in lists that do not
/// notice duplicates and removes entries by name when a file is unloaded. A second copy here would take away the one
/// from the shared document while body parts still point to it, and the game crashes on the next spawn.
pub fn identity(vi: &Path, d: &Layout, t: &str, name: &str) -> Result<Vec<u8>> {
    let mut cpu = fs::read(vi.join(&d.identity))?;
    if q(&cpu, d.key) != h(t) {
        return Err("Wrong stock identity".into());
    }
    set(&mut cpu, d.key, h(name));
    let mut doc = Doc::new(cpu, d.root, d.used)?;
    identity::finish(&mut doc, d, vi, t, name)?;
    Ok(doc.data)
}
pub(super) fn body_sources(source: &Path, base: &str) -> Result<Vec<String>> {
    let mut files = vec![];
    for suffix in ["", "_hi", "_mid"] {
        let path = source.join(format!("{base}{suffix}.yft"));
        if path.try_exists()? {
            install::plain(&path)?;
            files.push(path.display().to_string());
        }
    }
    Ok(files)
}

fn handling_kind(car: bool, hydraulics: bool, time_machine: bool) -> handling::Kind {
    // The BTTF source declares lowrider hydraulics, but its flight controller
    // owns the wheel stance. Keep both the suspension overrides and L3 off.
    match (car, hydraulics && !time_machine) {
        (false, _) => handling::Kind::Other,
        (true, true) => handling::Kind::HydraulicCar,
        (true, false) => handling::Kind::Car,
    }
}

#[test]
fn time_machine_keeps_normal_car_handling_despite_the_lowrider_flag() {
    use handling::Kind;
    assert!(handling_kind(true, true, true) == Kind::Car);
    assert!(handling_kind(true, true, false) == Kind::HydraulicCar);
    assert!(handling_kind(true, false, false) == Kind::Car);
    assert!(handling_kind(false, true, false) == Kind::Other);
}

pub fn build(
    vi: &Path,
    source: &Path,
    name: &str,
    tmp: &Path,
    layouts: &BTreeMap<String, Layout>,
    settings: &handling::tuning::Settings,
    plate: Option<&plate::Plate>,
    selected_mods: &mods::Selection,
    wheel_choice: wheels::Wheels,
    paint: PaintChoice,
    customized: bool,
    auto_wrap: bool,
    light_overrides: Option<&rageconv::convert::light_overrides::LightOverridesFile>,
    material_overrides: Option<&rageconv::convert::material_overrides::MaterialOverridesFile>,
) -> Result<PathBuf> {
    let base = name
        .strip_suffix("_gta5")
        .ok_or("Expected imported model")?;
    let sources = body_sources(source, base)?;
    let mut textures: Vec<_> = fs::read_dir(source)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "ytd"))
        .collect();
    textures.sort();
    let ytd = textures.iter().map(|f| f.display().to_string()).collect();
    let mut options = pipeline::ConvertArgs::workshop(name, sources, ytd)?;
    let bodies = BodySources::new(&options.sources);
    let (t, id, Fit { plane, source_layout, hydraulics, enclosed, roof, cabin, front, steering, pods, hinge, spare_roof, mut windows }) =
        select_from_body(vi, source, base, layouts, bodies.fragment(primary_body(source, base))?.clone())?;
    let t = resolve_donor(vi, layouts, t, settings.donor.as_deref())?;
    let tune = &settings.values;
    let d = &layouts[&t];
    let car = settings.donor.is_some() || d.group.starts_with("cars_");
    let police = if car || d.group == "trucks" {
        let xml = vehicle_xml(source);
        let xml = rageconv::gta5::MetaXml::new(&xml);
        let doc = xml.parse()?;
        let law = has_flag(model_row(&doc, base), "FLAG_LAW_ENFORCEMENT");
        let body = bodies.fragment(primary_body(source, base))?;
        let els = police::els(source, base);
        let bones = &body.drawable.skeleton.as_ref().ok_or("Missing vehicle rig")?.bones;
        if police::detect(base, law || els.is_some(), bones.iter().map(|b| b.name.as_str())) {
            options.emergency = rageconv::convert::emergency::Layout::measure(&body.drawable, els.as_deref());
        }
        options.emergency.joints().next().is_some()
    } else {
        false
    };
    let time_machine = name == time_machine::MODEL && source.join(time_machine::PACK).try_exists()?;
    let kind = handling_kind(car, hydraulics, time_machine);
    if settings.donor.is_some() && !handling::ai_path(vi, &t).is_file() {
        return Err(format!("Missing stock donor resources for {t}").into());
    }
    if !tune.is_empty() && !car {
        return Err("Only imported cars can be tuned".into());
    }
    let dir = vi.join("native").join(&d.group);
    let body = [dir.join(format!("{t}.zft")), dir.join(format!("hash_{:016x}.zft", h(&t)))]
        .into_iter().find(|path| path.is_file());
    let rig = match body {
        Some(path) => native(&fs::read(path)?)?,
        None if settings.donor.is_some() => return Err(format!("Missing stock rig for {t}").into()),
        None => Default::default(),
    };
    let movers = if car { windows.movers() } else { vec![] };
    println!("workshop:Converting vehicle detail levels");
    options.mods = mods::resolve(source, base, selected_mods)?;
    options.popup_pods = pods.filter(|plan| car && !options.mods.iter().any(|m|
        m.turn_off_bones.iter().any(|n| n.eq_ignore_ascii_case(&plan.bone))));
    // Require the same unoccupied door and transverse hinge in every source file.
    // The door can coexist with an actual convertible clip.
    let hinge = hinge.filter(|motion| car && !options.mods.iter().any(|m|
        m.turn_off_bones.iter().any(|n| n.eq_ignore_ascii_case(&motion.name))));
    if let Some(motion) = hinge.as_ref().filter(|m| m.name == "light_cover") {
        if options.sources.iter().all(|file| bodies.fragment(file).is_ok_and(|f|
            rageconv::gta6::popup_door::available(f)
            && roof::popup::shared(&f.drawable, Some(motion.degrees))
                .is_some_and(|m| m.name == motion.name))) {
            options.popup_door = Some(motion.degrees);
        }
    }
    options.livery = mods::resolve_livery(source, selected_mods)?;
    // Verify the artwork and private layout before removing embedded colour
    // from any panel. An incompatible Auto choice keeps the original material.
    let mode = selected_mods.get("WORKSHOP_LIVERY_MODE").map(String::as_str);
    let selectable = mode == Some("selectable");
    let mut prepared_wrap = None;
    if car && (auto_wrap || matches!(mode, Some("native" | "selectable"))) {
        let measure = |model: &str| {
            let dir = vi.join("native").join(&layouts.get(model)?.group);
            fs::read(dir.join(format!("{model}.zft")))
                .or_else(|_| fs::read(dir.join(format!("hash_{:016x}.zft", h(model)))))
                .ok()
                .and_then(|data| rageconv::gta6::from_v::NativeLivery::from_reference(&data))
        };
        if auto_wrap || selectable {
            let prepare = || -> Result<_> {
                let sign = options.livery.as_deref().filter(|s| !s.is_empty()).ok_or("Choose a source livery first")?;
                let panels = measure(&t).or_else(|| measure(livery::REFERENCE))
                    .ok_or("Missing native wrap panel reference")?;
                let cpu = identity(vi, d, &t, name)?;
                let wrap = livery::prepare(cpu, d, name, sign, &textures, || {
                    let template = layouts.get(livery::REFERENCE).ok_or("Missing full-colour wrap reference")?;
                    Doc::new(fs::read(vi.join(&template.identity))?, template.root, template.used)
                })?;
                Ok((panels.source_artwork(), wrap))
            };
            match prepare() {
                Ok((panels, wrap)) => {
                    options.native_livery = Some(panels);
                    prepared_wrap = Some(wrap);
                }
                Err(e) if auto_wrap => println!("workshop:Keeping embedded livery ({e})"),
                Err(e) => return Err(e),
            }
        } else {
            options.native_livery = measure(&t);
            if options.native_livery.is_none() {
                eprintln!("No compatible native livery layout for {t}, keeping the source finish");
            }
        }
    }
    options.livery_paintable = mods::resolve_livery_paintable(selected_mods);
    options.livery_bg = mods::resolve_livery_bg(selected_mods);
    options.hidden_extras = mods::resolve_hidden_extras(selected_mods);
    options.shells = mods::remaining_shells(source, base, selected_mods, rageconv::convert::shell::find_shells(source, base))?
        .into_iter().map(|p| p.display().to_string()).collect();
    options.light_overrides = light_overrides
        .filter(|l| !l.is_empty())
        .cloned();
    options.material_overrides = material_overrides
        .filter(|m| !m.is_empty())
        .cloned();
    // The repair pass checks the source rig and preserves authored shapes.
    // The separate hinge experiment stays opt-in.
    options.plate = plate.map(|p| p.texture(name)).transpose()?;
    options.paint = paint;
    options.recover_physics = car;
    options.driver_seat = steering.and_then(|s| s.fit(&t));
    if d.group == "motorbikes" {
        let body = bodies.fragment(primary_body(source, base))?;
        options.rider = rageconv::convert::rider::Contacts::measure(&body.drawable, &t);
    }
    if transport::supported(&t) {
        options.aircraft_entries = rageconv::convert::entry::aircraft_entries(source,base)
            .filter(|p| p.pilot_right || p.swap_panels);
    }
    options.high_beams = lights::high_beams(&front, |name| rig.contains_key(name));
    options.beams = match options.high_beams {
        // Some stock planes have the joint, but none of these has a light for it.
        _ if plane || !rig.contains_key("headlight_l") => Beams::None,
        Some(_) => Beams::LowAndHigh,
        None => Beams::Low,
    };
    if rig.contains_key("interiorlight") && rig.contains_key("interiorlight_glass") {
        options.cabin_light = cabin;
    }
    let marine = d.group.starts_with("boats_");
    let bike = d.group == "motorbikes";
    let own_wheels = wheels::CUSTOM_WHEELS
        && !marine
        && !matches!(d.group.as_str(), "flyers" | "military");
    // Only cars get new wheel collision shapes. Other vehicles keep theirs, so their wheel width stays as it is too.
    let scale = if car { wheels::nominal_scale() } else { wheels::width_scale() };
    // Only the conversion tells whether a car has usable wheels, so it also runs while the donor's are selected.
    let assembly = own_wheels
        .then(|| assemblies::Assembly::convert(vi, source, name, &textures, &bodies, bike, material_overrides))
        .flatten();
    let custom_wheels = assembly.is_some();
    let assembly = assembly.filter(|_| wheel_choice == wheels::Wheels::Own);
    if let Some(own) = &assembly {
        options.brake_inset = own.brake_inset;
    }
    if car || assembly.is_some() {
        // The vehicle's own tyres are drawn at exactly the wheel's width. Only the game's own tyre bulges past it.
        options.tyres = Some(match &assembly {
            Some(own) => rageconv::convert::wheels::TyreFit { widths: Some(own.tyre_widths), scale: wheels::width_scale() },
            None => rageconv::convert::wheels::TyreFit { widths: None, scale },
        });
    }
    let (body_lods, mut levels) = pipeline::workshop_levels(&options, movers, bodies)
        .map_err(|e| format!("{name}: conversion failed ({e})"))?;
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
    let mut rig = None;
    let mut lamps = lights::Lamps { police, ..Default::default() };
    let mut axles = None;
    let mut right_hand_drive = false;
    let mut audit = json!({});
    let mut collision = json!({});
    let mut review = std::collections::BTreeSet::new();
    let mut flagged = 0;
    let mut roof_channels = Vec::new();
    let mut popup = false;
    // Prepare the animation channels on the far resource first, even when
    // all three distances use the high model.
    let [high, _, far] = body_lods.slots();
    for s in std::iter::once(far).chain(body_lods.physical().filter(|&s| s != far)) {
        let stem = format!("{name}{s}");
        let level = levels.remove(s).ok_or_else(|| format!("Missing body {stem}"))?;
        // The game addresses the joints of every body by number and crashes when a number does not exist.
        let mut body = level.cpu;
        let (own, table) = joints(&body)?;
        for joint in options.emergency.joints() {
            if !own.iter().any(|j| j.0 == joint) {
                return Err(format!("{stem}: missing emergency joint {joint}").into());
            }
        }
        // Never bind a controller to a missing or authored nonstandard mover.
        for (pane, track) in rageconv::gta6::window_tracks::PANES.iter().zip(&mut windows.0) {
            let mover = format!("{pane}_mover");
            if !own.iter().any(|(name, _, parent)| name == pane && own.get(*parent).is_some_and(|p| p.0 == mover)) {
                *track = None;
            }
        }
        if car && s == far {
            if let Some(src) = &roof {
                let dict = format!("va_{name}");
                match src.convert(&dict, &own, &body, table) {
                    Ok(clip) => {
                        write(format!("{dict}.zcd"), clip.bytes)?;
                        roof_channels = clip.channels;
                        println!("workshop:Converted retractable roof for {name}");
                    }
                    Err(err) => {
                        let warning = format!("Skipped roof animation for {name}: {err}");
                        println!("workshop:{warning}");
                        fs::write(folder.join("rvr-roof.txt"), warning)?;
                    }
                }
            } else if let Some(plan) = options.popup_pods.as_ref().filter(|_| own.iter().any(|j| j.0 == "vw_pod_l")) {
                let dict = format!("va_{name}");
                let clip = roof::popup::paired(plan, &dict, &own, &body, table)?;
                write(format!("{dict}.zcd"), clip.bytes)?;
                roof_channels = clip.channels;
                popup = true;
                println!("workshop:Converted paired pop-up headlights for {name}");
            } else if let Some(motion) = hinge.as_ref().filter(|_| spare_roof && options.popup_door.is_none()) {
                let angle = motion.degrees;
                let dict = format!("va_{name}");
                match roof::popup::convert(&dict, motion, &own, &body, table) {
                    Ok(clip) => {
                        write(format!("{dict}.zcd"), clip.bytes)?;
                        roof_channels = clip.channels;
                        popup = true;
                        println!("workshop:Converted {angle:.2} degree pop-up headlights on {} for {name}", motion.name);
                    }
                    Err(err) => println!("workshop:Skipped pop-up headlights for {name}: {err}"),
                }
            }
        }
        if let Some(angle) = options.popup_door {
            let pivot = own.iter().position(|j| j.0 == "door_dside_r").ok_or("Missing lamp pivot")?;
            if !["headlight_l", "headlight_r"].iter().all(|k| own.iter().any(|j| j.0 == *k && j.2 == pivot)) {
                return Err(format!("Detached pop-up headlights in {stem}").into());
            }
            if s == far {
                println!("workshop:Converted {angle:.2} degree pop-up headlights on the rear-left door for {name}");
            }
        }
        if rig.get_or_insert_with(|| own.clone()) != &own {
            return Err(format!("{stem} has other joints than {name}").into());
        }
        roof::enable_channels(&mut body, table, &roof_channels)?;
        let gpu = level.gpu;
        let report = level.report;
        if plate.is_some() {
            let mounts = report["plate_mounts"].as_array().filter(|a|a.len()==2).ok_or("Missing plate joint audit")?;
            if !report["plate_triangles"].is_array() {return Err("Missing plate geometry audit".into())}
            for (native, replacement) in rageconv::convert::plates::MOUNTS.iter().zip(mounts) {
                if let Some(alias) = replacement.as_str() {
                    let bones = rig.as_ref().unwrap();
                    if bones.iter().any(|(n,t,_)| n == native || *t == bone_tag(native)) ||
                        !bones.iter().any(|(n,t,_)| n == alias && *t == bone_tag(alias)) {
                        return Err(format!("Invalid plate joint lookup in {stem}: {native}").into());
                    }
                }
            }
        }
        if report["plate_triangles"].as_array().is_some_and(|slots| slots.iter().any(|v|v.as_u64().unwrap_or(0)>0)) {
            if let Some(plate) = &options.plate {
                // Verify the serialized GPU pages as well as the converter's material binding.
                let tiled = rageconv::textures::embed::tile_texture(plate)?;
                if memchr::memmem::find(&gpu, &tiled).is_none() {
                    return Err("Converted vehicle is missing the applied plate pixels".into());
                }
            }
        }
        write(format!("{stem}.zft"), loose(98, body, &gpu))?;
        delta += &format!("uniq u64 {:016x}\n", h(&stem));
        if !report["glowing_lamps"].is_null() {
            lamps.glowing.extend(serde_json::from_value::<lights::Glowing>(report["glowing_lamps"].clone())?);
        }
        if s == high {
            right_hand_drive = report["right_hand_drive"] == true;
            lamps.positions = lights::resolve(serde_json::from_value(report["lamp_positions"].clone())?);
            for joint in options.emergency.joints() {
                if !lamps.positions.contains_key(joint) {
                    return Err(format!("{stem}: missing emergency position {joint}").into());
                }
            }
            if options.cabin_light.is_none() {
                lamps.positions.remove("interiorlight");
            }
            if !report["lamp_strips"].is_null() {
                lamps.strips = lights::resolve_strips(serde_json::from_value(report["lamp_strips"].clone())?, &lamps.positions);
            }
            if let Some(plan) = options.popup_pods.as_ref().filter(|_| popup) {
                rageconv::convert::model_customizations::lamp_samples(plan, &mut lamps.positions, &mut lamps.strips);
            }
            // Custom wheels replace this fit when they are linked. Cars and motorbikes without a usable rim keep it.
            if car || bike {
                axles = wheels::dimensions(&report, scale);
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
        if plate.is_some() {
            for key in ["plate_triangles","plate_mounts","plate_patches","embedded_textures","lods"] {
                audit[&stem][key] = report[key].clone();
            }
        }
        sockets.push(report["pilot_sockets"].clone())
    }
    fs::write(folder.join("rvr-materials.json"), serde_json::to_vec_pretty(&audit)?)?;
    fs::write(folder.join("rvr-collision.json"), serde_json::to_vec_pretty(&collision)?)?;
    if !review.is_empty() {
        println!("workshop:Review collision for {} bones in rvr-collision.json", review.len());
    }
    if flagged > 0 {
        println!("workshop:Review {flagged} material bindings in rvr-materials.json");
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
    let (cpu, wrap) = if let Some(wrap) = prepared_wrap.filter(|_| {
        audit.as_object().into_iter().flat_map(|m| m.values())
            .filter_map(|level| level["materials"].as_array()).flatten()
            .any(|row| row["source_material"]["rule"] == rageconv::gta6::from_v::NativeLivery::SOURCE_RULE)
    }) {
        println!("workshop:Using native paint and selectable livery");
        wrap.write(&folder)?
    } else if selectable {
        return Err("No compatible body panels for a native wrap. Choose Fixed for the original conversion.".into());
    } else {
        (identity(vi, d, &t, name)?, String::new())
    };
    write(format!("{name}_vehicleinfostr.zmt"), loose(3, cpu, &[]))?;
    let mut handling = "none";
    // Plane donors span both flyers and military. Keep the selected airframe
    // and only override its handling when the import supplies both modes.
    if plane {
        handling::flight(source, &folder, &id)?;
    } else if !marine && d.group != "flyers" {
        if let Some(bytes) = handling::create(vi, source, &folder, &t, name, &id, kind, tune)? {
            write(format!("{name}_handlinginfo.zmt"), bytes)?;
            handling = "private"
        }
    }
    delta += "end\n";
    fs::write(folder.join("rvr-delta.txt"), &delta)?;
    let mut ini=format!("[package]\nformat = 1\nname = {name}\nmodel_hash64 = {:016x}\ntitle_build = 1.0.2.1\ntemplate = {t}\nclass = {}\nhandling = {handling}\nconverter = rageconv\n",h(name),d.group);
    ini += &format!("workshop_version = {}\n", install::workshop_version()?);
    ini += &wrap;
    if police {
        ini.push_str("police = true\n");
    }
    if body_lods != LodMap::DISTINCT {
        ini += &format!("body_lods = {}\n", serde_json::to_string(&body_lods)?);
    }
    if d.group == "motorbikes" {
        ini += &format!("{}\n", install::RIDER);
    }
    if car && windows.0.iter().any(Option::is_some) {
        ini += &format!("window_tracks = {}\n", serde_json::to_string(&windows)?);
    }
    if let Some(axles) = axles {
        ini += &format!("wheel_axles = {}\n", serde_json::to_string(&axles)?);
    }
    lamps.glowing = lights::resolve_glowing(lamps.glowing, &lamps.positions);
    if !lamps.positions.is_empty() {
        ini += &format!("lamp_positions = {}\n", serde_json::to_string(&lamps.positions)?);
    }
    if !lamps.strips.is_empty() {
        ini += &format!("lamp_strips = {}\n", serde_json::to_string(&lamps.strips)?);
    }
    if !lamps.glowing.is_empty() {
        ini += &format!("glowing_lamps = {}\n", serde_json::to_string(&lamps.glowing)?);
    }
    if light_overrides.is_some_and(|l| l.halogen_fade) {
        ini.push_str("halogen_fade = true\n");
    }
    // Keep the name for diagnostics. Only write a single layout identifier to the INI.
    if !source_layout.is_empty() && source_layout.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
        ini += &format!("source_layout = {source_layout}\n");
    }
    if settings.donor.is_some() { ini.push_str("manual_car = true\n"); }
    ini += &format!("customized = {customized}\ncustom_wheels = {custom_wheels}\n");
    if right_hand_drive && car {
        ini.push_str("front_entries = right_left\n");
    }
    if options.aircraft_entries.is_some_and(|p| p.pilot_right) {
        ini.push_str("aircraft_entries = right_left\n");
    }
    if popup {
        ini.push_str(if enclosed { "roof = fixed\n" } else { "roof = open\n" });
        ini.push_str("popup_headlights = true\n");
    } else if !roof_channels.is_empty() {
        ini.push_str("roof = convertible\n");
    } else if enclosed {
        ini.push_str("roof = fixed\n");
    }
    if options.popup_door.is_some() {
        ini.push_str("popup_headlights = door_dside_r\n");
    }
    if kind == handling::Kind::HydraulicCar {
        ini.push_str("hydraulics = true\n");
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
    if let Some(assembly) = assembly {
        assembly.write(&folder)?
    }
    if time_machine {
        let pack = time_machine::read_pack(&source.join(time_machine::PACK))?;
        fs::write(folder.join(time_machine::PACK), pack)?;
    }
    Ok(folder)
}
/// The Lazer's own weapon parts, which converted helicopters fire.
const LAZER_GUN: u32 = 0x4608d68e; // lazer_gun_turret
pub(super) const LAZER_MISSILES: u32 = 0x65c972f0; // lazer_missiles
const VALKYRIE_GUN: u32 = 0xfad8802a; // valkyrie_front_gun_turret

/// The stock weapon parts that registration adds to this body, after checking its sockets.
pub(super) fn armament(folder: &Path, name: &str, t: &str) -> Result<Option<[u32; 2]>> {
    let pilot = folder.join("rvr-pilot.txt");
    let tank = t == "rhino";
    if !tank && !(t == "maverick" && pilot.is_file()) {
        return Ok(None);
    }
    let turret = !tank && read_json(&pilot)?.get("turret_1barrel").is_some();
    let lods = LodMap::body(&fs::read_to_string(folder.join("rvr-package.ini"))?)?;
    for s in lods.physical() {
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
                return Ok(None);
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
    Ok(Some(if tank {
        [0x07b78e78, 0x077579bc]
    } else {
        [if turret { VALKYRIE_GUN } else { LAZER_GUN }, LAZER_MISSILES]
    }))
}
pub fn weapon(d: &mut Doc, folder: &Path, name: &str, t: &str) -> Result<bool> {
    let Some(features) = armament(folder, name, t)? else {
        return Ok(false);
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
