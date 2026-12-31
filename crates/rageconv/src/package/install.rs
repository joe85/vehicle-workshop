//! Publish a complete fleet and its catalog together. Stage each rename on
//! the destination volume and undo completed moves on any publication error.
use super::*;
use handling::tuning::{self, Settings};
use handling::{CATALOG, FLIGHT, GROUND};
use semver::Version;
use identifier::Identifier;
#[path = "../../../../shared/vehicle_limit.rs"]
pub(super) mod vehicle_limit;

pub(super) type Fleet = BTreeMap<String, String>;
const INSTALLED: &str = "rvr-installed.txt";
/// Uninstalled packages, inside of the mods folder.
const PARKED: &str = ".workshop/vehicles";

// A parked package keeps its old directory creation time on reinstall. Publish
// a fresh Unix millisecond timestamp with the package, preserving it on rebuild.
fn stage_install_time(
    incoming: &Path,
    rebuild_from: Option<&Path>,
    stage: &Path,
    moves: &mut Vec<(PathBuf, PathBuf)>,
) -> Result<()> {
    use std::time::{SystemTime, UNIX_EPOCH};
    let millis = |t: SystemTime| t.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
    let now = millis(SystemTime::now());
    let installed = if let Some(active) = rebuild_from {
        let file = active.join(INSTALLED);
        let saved = fs::symlink_metadata(&file).ok()
            .filter(|m| m.is_file() && m.len() <= 32 && plain(&file).is_ok())
            .and_then(|_| fs::read_to_string(file).ok())
            .and_then(|s| s.trim().parse::<u64>().ok())
            .filter(|&n| n > 0 && n <= now);
        saved.or_else(|| fs::metadata(active).ok()?.created().ok().map(millis)).unwrap_or(now)
    } else {
        now
    };
    let target = incoming.join(INSTALLED);
    if target.try_exists()? {
        plain(&target)?;
        if !target.is_file() {
            return Err("Unexpected install timestamp directory".into());
        }
        moves.push((target.clone(), stage.join("previous-install-time")));
    }
    let stamp = stage.join(INSTALLED);
    fs::write(&stamp, installed.to_string())?;
    moves.push((stamp, target));
    Ok(())
}

pub(super) fn plain(p: &Path) -> Result<()> {
    let m = fs::symlink_metadata(p)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err(format!("Linked folder {}", p.display()).into());
        }
    }
    if m.is_symlink() {
        return Err("Linked paths are unsupported".into());
    }
    Ok(())
}
pub(super) fn dir(p: &Path) -> Result<()> {
    if !p.try_exists()? {
        fs::create_dir(p)?
    }
    plain(p)
}
fn template(path: &Path, name: &str, layouts: &BTreeMap<String, Layout>) -> Result<String> {
    plain(path)?;
    let raw = fs::read_to_string(path.join("rvr-package.ini"))?;
    let get = |key: &str| {
        raw.lines()
            .filter_map(|l| l.split_once('='))
            .find(|(k, _)| k.trim() == key)
            .map(|(_, v)| v.trim())
            .unwrap_or("")
    };
    let t = get("template");
    if get("name") != name
        || get("title_build") != "1.0.2.1"
        || get("converter") != "rageconv"
        || !layouts.contains_key(t)
        || layouts[t].group != get("class")
        || path.join(GROUND).exists() != (get("handling") == "private")
    {
        return Err(format!("Invalid Workshop package {name}").into());
    }
    plain(&path.join("addon"))?;
    for suf in [".zft", "_hi.zft", "_mid.zft", "_vehicleinfostr.zmt"] {
        let f = format!("{name}{suf}");
        if !path.join("addon").join(&f).is_file() || get(&f).len() != 64 {
            return Err(format!("Incomplete package {name}").into());
        }
    }
    Ok(t.to_string())
}
fn verified(path: &Path, name: &str, layouts: &BTreeMap<String, Layout>) -> Result<String> {
    let t = template(path, name, layouts)?;
    let raw = fs::read_to_string(path.join("rvr-package.ini"))?;
    let convertible = has_convertible_roof(&raw);
    let mut expected = vec![
        format!("{name}.zft"),
        format!("{name}_hi.zft"),
        format!("{name}_mid.zft"),
        format!("{name}_vehicleinfostr.zmt"),
    ];
    if path.join(GROUND).is_file() {
        expected.push(format!("{name}_handlinginfo.zmt"));
    }
    if convertible || popups::enabled(&raw) {
        if !layouts[&t].group.starts_with("cars_") {
            return Err("Vehicle animation requires a car".into());
        }
        expected.push(format!("va_{name}.zcd"));
    }
    for line in raw
        .lines()
        .skip_while(|l| l.trim() != "[files]")
        .skip(1)
        .take_while(|l| !l.starts_with('['))
    {
        if line.trim().is_empty() {
            continue;
        }
        let (file, hash) = line.split_once('=').ok_or("Malformed package manifest")?;
        let file = file.trim();
        let index = expected
            .iter()
            .position(|s| s == file)
            .ok_or("Invalid package filename")?;
        expected.swap_remove(index);
        let entry = path.join("addon").join(file);
        plain(&entry)?;
        let data = fs::read(entry)?;
        if digest(&data) != hash.trim() {
            return Err(format!("Package checksum mismatch for {file}").into());
        }
        if let Some(dict) = file.strip_suffix(".zcd") {
            verify_roof_dictionary(&data, dict)?;
        }
    }
    if !expected.is_empty() {
        return Err("Incomplete file manifest".into());
    }
    Ok(t)
}
// RAGE indexes clips by both the dictionary and clip hashes. Renaming a
// streamed file alone can leave the controller waiting forever in state 1.
fn verify_roof_dictionary(data: &[u8], dict: &str) -> Result<()> {
    const DICT_HASH: usize = 16 + 0x68; // RSC8 header + crClipDictionary
    if !data.starts_with(b"RSC8") || data.len() < DICT_HASH + 4 || u(data, DICT_HASH) != j(dict) {
        return Err(format!("Expected an animation compiled for {dict}.zcd").into());
    }
    Ok(())
}
/// Whether a manifest line sets `key` to `value`.
pub(super) fn option(ini: &str, key: &str, value: &str) -> bool {
    ini.lines()
        .filter_map(|l| l.split_once('='))
        .any(|(k, v)| k.trim() == key && v.trim() == value)
}
/// Moving parts that registration connects to a controller in the game.
pub(super) struct Controllers {
    fixed: bool,
    pub convertible: bool,
    popup: bool,
    door: bool,
    pub hydraulics: bool,
}
impl Controllers {
    /// `None` for vehicles that do not register as a car. Their controllers are never connected.
    pub fn read(ini: &str, template: &str, layout: &Layout) -> Result<Option<Self>> {
        if !(layout.group.starts_with("cars_")
            || (option(ini, "manual_car", "true") && donors::CARS.contains_key(template)))
        {
            return Ok(None);
        }
        let own = Self {
            fixed: option(ini, "roof", "fixed"),
            convertible: has_convertible_roof(ini),
            popup: popups::enabled(ini),
            door: popups::door(ini),
            hydraulics: option(ini, "hydraulics", "true"),
        };
        if own.popup && (!(own.fixed || option(ini, "roof", "open")) || own.convertible) {
            return Err("Pop-up headlights need an unused roof controller".into());
        }
        if own.popup && own.door {
            return Err("Conflicting headlight controllers".into());
        }
        Ok(Some(own))
    }
    /// The headlights use either the roof controller or a door.
    pub fn popup_headlights(&self) -> bool {
        self.popup || self.door
    }
}
/// The handling file that a package adds to the shared catalog. A profile equal to its donor's adds nothing.
pub(super) fn handling_profile(package: &Path, file: &str) -> Result<Option<(String, Value)>> {
    let path = package.join(file);
    if !path.is_file() {
        return Ok(None);
    }
    let bytes = fs::read(path)?;
    let sha = digest(&bytes);
    if file == FLIGHT
        && fs::read_to_string(package.join("rvr-native-handling.txt")).is_ok_and(|x| x.trim() == sha)
    {
        return Ok(None);
    }
    Ok(Some((sha, serde_json::from_slice(&bytes)?)))
}
fn has_convertible_roof(ini: &str) -> bool {
    ini.lines()
        .take_while(|l| l.trim() != "[files]")
        .filter_map(|l| l.split_once('='))
        .any(|(k, v)| k.trim() == "roof" && v.trim() == "convertible")
}
pub(super) fn snapshot(
    root: &Path,
    generated: &Path,
    catalog: &Path,
    layouts: &BTreeMap<String, Layout>,
) -> Result<(Fleet, Value)> {
    let mut names = Fleet::new();
    for e in fs::read_dir(root)? {
        let p = e?.path();
        if p.join("rvr-package.ini").is_file() {
            let n = p.file_name().unwrap().to_str().ok_or("Bad model name")?;
            names.insert(n.into(), template(&p, n, layouts)?);
        }
    }
    if generated.try_exists()? {
        plain(generated)?
    }
    let master = generated.join(MASTER);
    if names.is_empty() && !generated.join(REPORT).exists() && !master.exists() {
        return Ok((names, Value::Null));
    }
    let info = read_json(&generated.join(REPORT))?;
    if info["templates"] != json!(names)
        || info["addons"] != json!(names.keys().collect::<Vec<_>>())
        || info["sha256"] != digest(&fs::read(master)?)
    {
        return Err("VISE registration changed outside Workshop. No packages changed.".into());
    }
    if let Some(v) = info.get("vtol") {
        if v["sha256"] != digest(&fs::read(catalog)?) {
            return Err("Handling catalog was modified".into());
        }
        for (key, file) in [("ground", GROUND), ("profiles", FLIGHT)] {
            if let Some(items) = v[key].as_object() {
                for (n, hash) in items {
                    if !names.contains_key(n)
                        || *hash != digest(&fs::read(root.join(n).join(file))?)
                    {
                        return Err("Handling profile changed".into());
                    }
                }
            }
        }
    }
    if let Some(hash)=info.get("transport_sha256") {
        let path=root.parent().and_then(Path::parent).ok_or("Invalid mod directory")?.join(transport::LEGACY_PATH);
        plain(&path)?;
        if *hash!=digest(&fs::read(path)?){return Err("Transport override was modified".into());}
    }
    for (file, key) in transport::STREAMS {
        if let Some(hash) = info.get(key) {
            let path = generated.join(file);
            plain(&path)?;
            if *hash != digest(&fs::read(path)?) {
                return Err(format!("Aircraft metadata changed outside Workshop: {file}").into());
            }
        }
    }
    windows::verify(root.parent().and_then(Path::parent).ok_or("Invalid mod directory")?, &info)?;
    Ok((names, info))
}
fn generate(
    vi: &Path,
    stage: &Path,
    models: &Fleet,
    dirs: &BTreeMap<String, PathBuf>,
    layouts: &BTreeMap<String, Layout>,
    rims: Option<&Path>,
) -> Result<()> {
    println!("workshop:Registering {} vehicles", models.len());
    let mut d = Doc::stock(fs::read(vi.join(MASTER))?)?;
    let native_layouts = d.model_layouts();
    let mut ground = BTreeMap::new();
    let mut flights = BTreeMap::new();
    let mut private_families = Vec::new();
    let mut aircraft = false;
    let mut rhd = std::collections::BTreeSet::new();
    let mut tracks = BTreeMap::new();
    let mut popup_models = Vec::new();
    let mut hydraulics_models = Vec::new();
    let mut clean_models = Vec::new();
    let mut report =
        json!({"templates":models,"records":{},"addons":models.keys().collect::<Vec<_>>()});
    let mut labels = vehicle_labels::Labels::new();
    let mut hashes = json!({"ground":{},"profiles":{}});
    for (n, t) in models {
        let p = &dirs[n];
        for (file, key, values) in [
            (GROUND, "ground", &mut ground),
            (FLIGHT, "profiles", &mut flights),
        ] {
            if let Some((sha, profile)) = handling_profile(p, file)? {
                hashes[key][n] = json!(sha);
                values.insert(n.clone(), profile);
            }
        }
        // Only rebuilt packages opt into rekeying their configuration and
        // profile records. Aircraft use the handling catalog without a private AI file.
        let ini = fs::read_to_string(p.join("rvr-package.ini"))?;
        if let Some(value) = ini.lines().take_while(|line| *line != "[files]")
            .find_map(|line| line.strip_prefix("window_tracks = ")) {
            tracks.insert(n.clone(), serde_json::from_str(value)?);
        }
        let option = |key: &str, value: &str| option(&ini, key, value);
        let private_family = option("family_handling", "private");
        if private_family {
            let ai = fs::read(p.join(format!("addon/{n}_handlinginfo.zmt")))?;
            if !ground.contains_key(n) || !ai.starts_with(b"RSC8\x03") {
                return Err(format!("Missing private handling resources for {n}").into());
            }
            handling::verify_ai(ai.get(16..).ok_or("Missing AI payload")?, n)?;
            private_families.push((n, t));
        }
        let flight_family = option("family_handling", "flight") && flights.contains_key(n);
        if flights.contains_key(n)
            && (ground.contains_key(n)
                || !d.model(t).is_some_and(|(_, row)| u(row, 560) == vehicle::PLANE))
        {
            return Err(format!("Unexpected flight handling family for {n}").into());
        }
        let lamps = lights::Lamps::from_manifest(&ini)?;
        register(
            &mut d,
            vi,
            n,
            t,
            &layouts[t],
            ground.contains_key(n) || flights.contains_key(n),
            private_family || flight_family,
            &lamps,
        )?;
        if let Some(id) = Identifier::load(&p.join(identifier::PACKAGE))? {
            id.register(&mut d, n, &mut labels)?;
        }
        report["records"][n] = json!({"template":t});
        if flight_family {
            report["records"][n]["family_handling"] = json!("flight");
        }
        // Mirrored entries require their paired layout and animation overrides.
        let controllers = Controllers::read(&ini, t, &layouts[t])?;
        let car = controllers.is_some();
        let mut custom_layout = false;
        if option("aircraft_entries", "right_left") {
            let key = transport::register_layout(&mut d, n, t)?;
            report["records"][n]["aircraft_layout"] = json!(key);
            aircraft = true;
            custom_layout = true;
        } else if car && option("front_entries", "right_left") {
            let key = transport::register_rhd(&mut d, n, &mut rhd)?;
            report["records"][n]["rhd_layout"] = json!(key);
            custom_layout = true;
        }
        if !custom_layout {
            // Older scooter packages stored the same name under bike_layout.
            let requested = ini.lines().filter_map(|l| l.split_once('=')).find_map(|(k, v)| {
                match k.trim() {
                    "source_layout" => Some(v.trim()),
                    "bike_layout" if layouts[t].group == "motorbikes" => Some(v.trim()),
                    _ => None,
                }
            });
            if let Some(layout) = requested {
                let key = transport::register_source(&mut d, n, &native_layouts, layout)?;
                report["records"][n]["source_layout"] = json!({"name": layout, "applied": key});
            }
        }
        if let Some(controllers) = controllers {
            report["records"][n]["clean_spawn"] = json!(true);
            clean_models.push(n.as_str());
            let Controllers { fixed, convertible, popup, door, hydraulics } = controllers;
            d.set_car_flags(n, fixed || convertible)?;
            if convertible || popup {
                let dictionary = format!("va_{n}");
                d.set_convertible(n, &dictionary)?;
            }
            if popup || door {
                report["records"][n]["popup_headlights"] = json!(true);
                popup_models.push((n.as_str(), door));
            }
            if hydraulics {
                report["records"][n]["hydraulics"] = json!(true);
                hydraulics_models.push(n.as_str());
            }
            if convertible {
                report["records"][n]["roof"] = json!("convertible");
            } else if fixed {
                report["records"][n]["roof"] = json!("fixed");
            }
            if let Some(axles) = wheels::from_manifest(&ini)? {
                wheels::fit_axles(&mut d, n, axles, None)?;
                report["records"][n]["wheel_axles"] = json!(axles);
            }
        }
        if !lamps.positions.is_empty() {
            report["records"][n]["lamp_positions"] = json!(lamps.positions);
        }
    }
    if !clean_models.is_empty() {
        let script = vehicle_scripts::clean_spawn(&clean_models)?;
        report[vehicle_scripts::CLEAN_DIGEST] = json!(digest(script.as_bytes()));
        fs::write(stage.join(vehicle_scripts::CLEAN_SCRIPT), script)?;
    }
    if !popup_models.is_empty() {
        let script = popups::controller(&popup_models)?;
        report["popup_script_sha256"] = json!(digest(script.as_bytes()));
        fs::write(stage.join(popups::SCRIPT), script)?;
    }
    if !hydraulics_models.is_empty() {
        let script = hydraulics_script::controller(&hydraulics_models)?;
        report["hydraulics_script_sha256"] = json!(digest(script.as_bytes()));
        fs::write(stage.join(hydraulics_script::SCRIPT), script)?;
    }
    if aircraft || !rhd.is_empty() {
        let streams = transport::overlays(vi, aircraft, &rhd)?;
        for ((file, key), data) in transport::STREAMS.into_iter().zip(streams) {
            report[key] = json!(digest(&data));
            fs::write(stage.join(file), data)?;
        }
    }
    report["private"] = json!(ground.keys().collect::<Vec<_>>());
    for (n, p) in dirs {
        if wheels::CUSTOM_WHEELS && p.join("rvr-wheels.txt").exists() {
            report["records"][n]["custom_wheels"] = wheels::link(&mut d, vi, p, n)?;
        }
    }
    if let Some(rims) = rims {
        report["shared_rims"] = wheels::link_shared(&mut d, vi, rims)?;
    }
    for class in ["rhino", "maverick"] {
        for (n, t) in models {
            if t == class && vehicle::weapon(&mut d, &dirs[n], n, t)? {
                report["records"][n][if class == "rhino" { "gunner" } else { "pilot" }] =
                    json!(true);
            }
        }
    }
    if !ground.is_empty() || !flights.is_empty() {
        let catalog = handling::extend(vi, models, &ground, &flights)?;
        hashes["sha256"] = json!(digest(&catalog));
        report["vtol"] = hashes;
        fs::write(stage.join(CATALOG), catalog)?;
    }
    // Each flush relocates growing tables and leaves their old space in
    // the image. Serialize once, after every vehicle has updated the blocks.
    windows::generate(vi, stage, &mut d, tracks, &mut report)?;
    native_audio::generate(vi, stage, &mut d, models, dirs, &mut report)?;
    d.flush();
    if !models.is_empty() {
        let serialized = Doc::new(std::mem::take(&mut d.data), 68, 0)?;
        let graph = family_graph::Graph::new(&serialized)?;
        for (name, template) in models {
            report["records"][name]["configuration"] = graph.check(name, template)?;
            if report["records"][name]["family_handling"] == "flight" {
                family::verify_links(&serialized, template, name)?;
            }
        }
        for (name, template) in private_families {
            family::verify_private(&serialized, template, name)?;
        }
        d.data = serialized.data;
    }
    if !labels.is_empty() {
        fs::write(stage.join(vehicle_labels::SCRIPT), vehicle_labels::script(&labels)?)?;
        report["vehicle_labels"] = json!(labels);
    }
    let master = loose(3, d.data, &[]);
    report["sha256"] = json!(digest(&master));
    fs::write(stage.join(MASTER), master)?;
    fs::write(stage.join(REPORT), serde_json::to_vec_pretty(&report)?)?;
    Ok(())
}
// Parked imports without local sources can bypass conversion entirely.
// Move only Workshop's wheel files into the transaction scratch directory.
// Schedule these before the directory rename so publish can undo both.
fn stage_donor_wheels(
    package: &Path,
    name: &str,
    stage: &Path,
    moves: &mut Vec<(PathBuf, PathBuf)>,
) -> Result<()> {
    let mut files = vec![package.join("rvr-wheels.txt")];
    for stem in wheels::stems(name) {
        for suffix in ["", "_mid", "_hi"] {
            files.push(package.join("addon").join(format!("{stem}{suffix}.zdr")));
        }
    }
    for file in files {
        if file.try_exists()? {
            plain(&file)?;
            if !file.is_file() {
                return Err("Unexpected wheel resource directory".into());
            }
            let target = stage.join(file.file_name().unwrap());
            moves.push((file, target));
        }
    }
    Ok(())
}

pub(super) fn publish(moves: &[(PathBuf, PathBuf)]) -> Result<()> {
    for (i, (from, to)) in moves.iter().enumerate() {
        let op = || -> Result<()> {
            if to.try_exists()? {
                return Err(format!("Destination already exists: {}", to.display()).into());
            }
            fs::rename(from, to)?;
            Ok(())
        };
        if let Err(e) = op() {
            for (src, dst) in moves[..i].iter().rev() {
                fs::rename(dst, src)?
            }
            return Err(e);
        }
    }
    Ok(())
}
// The desktop release version can advance independently of the CLI crate.
pub(super) fn workshop_version() -> Result<Version> {
    let version = std::env::var("RAGECONV_WORKSHOP_VERSION")
        .unwrap_or_else(|_| env!("CARGO_PKG_VERSION").to_owned());
    Ok(Version::parse(&version)?)
}

fn built_with(package: &Path) -> Result<Option<Version>> {
    let ini = fs::read_to_string(package.join("rvr-package.ini"))?;
    Ok(ini
        .lines()
        .map(str::trim)
        .skip_while(|line| *line != "[package]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .filter_map(|line| line.split_once('='))
        .find(|(key, _)| key.trim() == "workshop_version")
        .and_then(|(_, value)| Version::parse(value.trim()).ok()))
}

// A development build may have the same version as one that still emitted
// bare motorcycle rigs. Only invalidate these when source files are available.
pub(super) const RIDER: &str = "rider_bounds_version = 1";

fn current_rider(path: &Path) -> bool {
    fs::read_to_string(path.join("rvr-package.ini")).is_ok_and(|ini| {
        !ini.lines().any(|line| line.trim() == "class = motorbikes")
            || ini.lines().any(|line| line.trim() == RIDER)
    })
}

fn has_source(src: &Path, base: &str) -> bool {
    src.join(format!("{base}.ytd")).is_file()
        && ["", "_hi", "_mid"]
            .iter()
            .any(|suffix| src.join(format!("{base}{suffix}.yft")).is_file())
}

fn reuse_package(old: &Path, src: &Path, base: &str, rebuild: bool) -> Result<bool> {
    plain(old)?;
    let current = workshop_version()?;
    let previous = built_with(old)?;
    let newer = previous
        .as_ref()
        .is_some_and(|v| v.cmp_precedence(&current).is_gt());
    if rebuild {
        if newer {
            return Err("Update Workshop before rebuilding this vehicle.".into());
        }
        return Ok(false);
    }
    // An imported collection may have no local source. Keep the original
    // version label when reinstalling it, and never silently downgrade it.
    if newer || !has_source(src, base) {
        return Ok(true);
    }
    if previous.as_ref() != Some(&current) || !current_rider(old) {
        return Ok(false);
    }
    plain(src)?;
    let key = stamp(src)?;
    Ok(fs::read_to_string(old.join("rvr-source.txt")).is_ok_and(|s| s == key))
}

pub(super) fn stamp(src: &Path) -> Result<String> {
    stamp_with(
        src,
        &tuning::load(src)?,
        plate::load(&src.join(plate::FILE))?.as_ref(),
        &Identifier::current(src)?,
        &mods::load_selection(&src.join(mods::FILE))?,
        wheels::choice(src)?,
        saved_paint(src)?,
    )
}

fn saved_paint(src: &Path) -> Result<PaintChoice> {
    let file = src.join(paint_choice::FILE);
    if file.try_exists()? {
        plain(&file)?;
    }
    Ok(PaintChoice::load(src)?)
}

fn stamp_with(
    src: &Path,
    tune: &Settings,
    design: Option<&plate::Plate>,
    id: &Identifier,
    selected_mods: &mods::Selection,
    wheel_choice: wheels::Wheels,
    paint: PaintChoice,
) -> Result<String> {
    let mut files = vec![std::env::current_exe()?];
    for f in fs::read_dir(src)? {
        let p = f?.path();
        if matches!(
            p.extension().and_then(|s| s.to_str()),
            Some("yft" | "ytd" | "ycd" | "meta" | "awc" | "rel")
        ) {
            plain(&p)?;
            files.push(p)
        }
    }
    let addon_wheel = src.join(wheels::ADDON);
    if addon_wheel.try_exists()? {
        plain(&addon_wheel)?;
        files.push(addon_wheel);
    }
    if src.file_name().is_some_and(|s| s.eq_ignore_ascii_case("dmc12")) {
        let kit = src.join("bttf-kit");
        let pack = src.join(time_machine::PACK);
        if kit.try_exists()? || pack.try_exists()? {
            plain(&kit)?;
            if pack.try_exists()? {
                plain(&pack)?;
                files.push(pack);
                for part in time_machine::PARTS {
                    plain(&kit.join(part))?;
                }
            }
            for part in fs::read_dir(&kit)? {
                let path = part?.path();
                if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("yft")) {
                    plain(&path)?;
                    files.push(path);
                }
            }
        }
    }
    files.sort();
    let mut hash = Sha256::new();
    if native_audio::enabled() && files.iter().any(|p| p.extension().is_some_and(|s| s == "awc")) {
        hash.update(b"native-engine-v2");
    }
    hash.update(b"native-windows-2");
    hash.update(workshop_version()?.to_string().as_bytes());
    hash.update([0]);
    for p in files {
        hash.update(p.file_name().unwrap().as_encoded_bytes());
        hash.update(Sha256::digest(fs::read(p)?))
    }
    if !tune.is_empty() {
        hash.update(tuning::FILE.as_bytes());
        hash.update(serde_json::to_vec(tune)?);
    }
    if let Some(design) = design {
        hash.update(plate::FILE.as_bytes());
        hash.update(serde_json::to_vec(design)?);
    }
    if *id != Identifier::default() {
        hash.update(identifier::FILE.as_bytes());
        hash.update(serde_json::to_vec(id)?);
    }
    if !selected_mods.is_empty() {
        hash.update(mods::FILE.as_bytes());
        hash.update(serde_json::to_vec(selected_mods)?);
    }
    if paint != PaintChoice::Original {
        hash.update(paint_choice::FILE.as_bytes());
        hash.update(paint.text().as_bytes());
    }
    let width_scale = wheels::width_scale();
    if (width_scale - 1.0).abs() > f64::EPSILON {
        hash.update(b"wheel_width_scale");
        hash.update(width_scale.to_bits().to_le_bytes());
    }
    if wheel_choice == wheels::Wheels::Stock {
        hash.update(wheels::CHOICE.as_bytes());
    }
    Ok(digest(&hash.finalize()))
}
// Publish settings on the import volume with the same rollback as the package.
// A failed conversion can leave a prepared cache, but its stamp won't match.
fn stage_tune(src: &Path, temp: &Path, tune: &Settings, moves: &mut Vec<(PathBuf, PathBuf)>) -> Result<()> {
    let file = src.join(tuning::FILE);
    if file.try_exists()? {
        plain(&file)?;
        moves.push((file.clone(),temp.join("prior-tune")));
    }
    if !tune.is_empty() {
        let staged=temp.join("new-tune");
        fs::write(&staged,serde_json::to_vec_pretty(tune)?)?;
        moves.push((staged,file));
    }
    Ok(())
}

fn stage_plate(src: &Path, temp: &Path, plate: Option<&plate::Plate>, moves: &mut Vec<(PathBuf, PathBuf)>) -> Result<()> {
    let file = src.join(plate::FILE);
    if file.try_exists()? {
        plain(&file)?;
        moves.push((file.clone(), temp.join("prior-plate")));
    }
    let Some(plate) = plate else { return Ok(()) };
    let staged = temp.join("new-plate");
    fs::write(&staged, serde_json::to_vec(plate)?)?;
    moves.push((staged, file));
    Ok(())
}

// Include the script in the same rollback as the vehicle registration.
// Refuse to overwrite a foreign script even if it has the same filename.
fn stage_controllers(mods: &Path, stage: &Path, before: &Value, moves: &mut Vec<(PathBuf, PathBuf)>) -> Result<()> {
    for (file, key) in [
        (popups::SCRIPT, "popup_script_sha256"),
        (hydraulics_script::SCRIPT, "hydraulics_script_sha256"),
        (vehicle_scripts::CLEAN_SCRIPT, vehicle_scripts::CLEAN_DIGEST),
    ] {
        stage_controller(mods, stage, file, before.get(key), moves)?;
    }
    Ok(())
}

fn stage_controller(mods: &Path, stage: &Path, file: &str, previous: Option<&Value>, moves: &mut Vec<(PathBuf, PathBuf)>) -> Result<()> {
    let next = stage.join(file);
    if previous.is_none() && !next.exists() {
        return Ok(());
    }
    let scripts = mods.parent().ok_or("Missing VISE folder")?.join("scripts");
    dir(&scripts)?;
    let live = scripts.join(file);
    if live.try_exists()? {
        plain(&live)?;
        if previous.and_then(Value::as_str) != Some(digest(&fs::read(&live)?).as_str()) {
            return Err(format!("{file} changed outside Workshop").into());
        }
        moves.push((live.clone(), stage.join(format!("previous-{file}"))));
    }
    if next.exists() {
        moves.push((next, live));
    }
    Ok(())
}

fn stage_labels(mods: &Path, stage: &Path, before: &Value, moves: &mut Vec<(PathBuf, PathBuf)>) -> Result<()> {
    let next = stage.join(vehicle_labels::SCRIPT);
    let previous = before.get("vehicle_labels");
    if previous.is_none() && !next.exists() {
        return Ok(());
    }
    let scripts = mods.parent().ok_or("Missing VISE folder")?.join("scripts");
    dir(&scripts)?;
    let live = scripts.join(vehicle_labels::SCRIPT);
    if live.try_exists()? {
        plain(&live)?;
        let data = previous.ok_or("Another script owns the Workshop vehicle identifier path")?;
        let labels = serde_json::from_value(data.clone())?;
        if fs::read_to_string(&live)? != vehicle_labels::script(&labels)? {
            return Err("Vehicle identifier script changed outside Workshop".into());
        }
        moves.push((live.clone(), stage.join("previous-identifiers")));
    }
    if next.exists() {
        moves.push((next, live));
    }
    Ok(())
}

fn stage_identifier(src: &Path, temp: &Path, id: &Identifier, moves: &mut Vec<(PathBuf, PathBuf)>) -> Result<()> {
    let file = src.join(identifier::FILE);
    if file.try_exists()? {
        plain(&file)?;
        moves.push((file.clone(), temp.join("prior-identifier")));
    }
    if *id != Identifier::original(src) {
        let staged = temp.join("new-identifier");
        fs::write(&staged, serde_json::to_vec(id)?)?;
        moves.push((staged, file));
    }
    Ok(())
}

fn stage_mods(src: &Path, temp: &Path, selected: &mods::Selection, moves: &mut Vec<(PathBuf, PathBuf)>) -> Result<()> {
    let file = src.join(mods::FILE);
    if file.exists() {
        plain(&file)?;
        moves.push((file.clone(), temp.join("prior-mods")));
    }
    if !selected.is_empty() {
        let staged = temp.join("new-mods");
        fs::write(&staged, serde_json::to_vec(selected)?)?;
        moves.push((staged, file));
    }
    Ok(())
}

fn stage_wheels(src: &Path, temp: &Path, choice: wheels::Wheels, moves: &mut Vec<(PathBuf, PathBuf)>) -> Result<()> {
    let file = src.join(wheels::CHOICE);
    if file.exists() {
        plain(&file)?;
        moves.push((file.clone(), temp.join("prior-wheels")));
    }
    if choice == wheels::Wheels::Stock {
        let staged = temp.join("new-wheels");
        fs::write(&staged, br#"{"wheels":"stock"}"#)?;
        moves.push((staged, file));
    }
    Ok(())
}

fn stage_paint(src: &Path, temp: &Path, paint: PaintChoice, moves: &mut Vec<(PathBuf, PathBuf)>) -> Result<()> {
    let file = src.join(paint_choice::FILE);
    if file.try_exists()? {
        plain(&file)?;
        moves.push((file.clone(), temp.join("prior-paint")));
    }
    if paint != PaintChoice::Original {
        let staged = temp.join("new-paint");
        fs::write(&staged, paint.json())?;
        moves.push((staged, file));
    }
    Ok(())
}

/// Conversion that is ready to install, inside of a vehicle's cache folder.
const READY: &str = "rust-ready";

/// The template of a conversion that still matches its source and this Workshop.
fn prepared(ready: &Path, key: &str, name: &str, layouts: &BTreeMap<String, Layout>) -> Result<Option<String>> {
    let current = fs::read_to_string(ready.join("rvr-source.txt")).is_ok_and(|s| s == key)
        && built_with(ready).ok().flatten() == Some(workshop_version()?)
        && current_rider(ready);
    Ok(if current { verified(ready, name, layouts).ok() } else { None })
}

/// Whether the user changed anything about the imported car.
fn customized(
    src: &Path,
    tune: &Settings,
    design: Option<&plate::Plate>,
    id: &Identifier,
    selected_mods: &mods::Selection,
    wheel_choice: wheels::Wheels,
    paint: PaintChoice,
) -> bool {
    !tune.is_empty()
        || design.is_some()
        || *id != Identifier::original(src)
        || !selected_mods.is_empty()
        || wheel_choice != wheels::Wheels::Own
        || src.join(wheels::ADDON).is_file()
        || paint != PaintChoice::Original
}

/// The same for the settings saved beside the import. They are only ever published together with a package.
pub(super) fn saved_customization(src: &Path) -> Result<bool> {
    Ok(customized(
        src,
        &tuning::load(src)?,
        plate::load(&src.join(plate::FILE))?.as_ref(),
        &Identifier::current(src)?,
        &mods::load_selection(&src.join(mods::FILE))?,
        wheels::choice(src)?,
        saved_paint(src)?,
    ))
}

fn imported_base(name: &str) -> Result<&str> {
    let base = name
        .strip_suffix("_gta5")
        .ok_or("Expected imported model name")?;
    if base.is_empty()
        || base.len() > 128
        || !base
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
    {
        return Err("Invalid vehicle name".into());
    }
    Ok(base)
}

/// The package a vehicle uses in the game, or the one that installing it would publish without another conversion.
/// Returns its folder and template.
pub(super) fn current_package(
    root: &Path,
    library: &Path,
    name: &str,
    layouts: &BTreeMap<String, Layout>,
) -> Result<Option<(PathBuf, String)>> {
    let base = imported_base(name)?;
    let src = library.join(base);
    let active = root.join(name);
    let saved = root.parent().and_then(Path::parent).ok_or("Missing mods folder")?.join(PARKED).join(name);
    let parked = saved.try_exists()?;
    if active.try_exists()? {
        if parked {
            return Err("Vehicle is both installed and parked".into());
        }
        let template = verified(&active, name, layouts)?;
        return Ok(Some((active, template)));
    }
    if parked && reuse_package(&saved, &src, base, false)? {
        let template = verified(&saved, name, layouts)?;
        return Ok(Some((saved, template)));
    }
    let ready = library.parent().ok_or("Invalid library")?.join("prepared").join(name).join(READY);
    if !has_source(&src, base) || !ready.try_exists()? {
        return Ok(None);
    }
    plain(&src)?;
    Ok(prepared(&ready, &stamp(&src)?, name, layouts)?.map(|template| (ready, template)))
}

fn prepare(
    vi: &Path,
    src: &Path,
    name: &str,
    cache: &Path,
    layouts: &BTreeMap<String, Layout>,
    force: bool,
    edits: Option<&Settings>,
    design: Option<&plate::Change>,
    identifier: Option<&Identifier>,
    mod_edits: Option<&mods::Selection>,
    wheel_edit: Option<wheels::Wheels>,
    paint: Option<PaintChoice>,
) -> Result<PathBuf> {
    plain(src)?;
    let saved = tuning::load(src)?;
    let tune = edits.unwrap_or(&saved);
    let saved_plate = plate::load(&src.join(plate::FILE))?;
    let active = design.map_or(saved_plate.as_ref(), plate::Change::design);
    let saved_id = Identifier::current(src)?;
    let id = identifier.unwrap_or(&saved_id);
    let saved_mods = mods::load_selection(&src.join(mods::FILE))?;
    let selected_mods = mod_edits.unwrap_or(&saved_mods);
    let saved_wheels = wheels::choice(src)?;
    let active_wheels = wheel_edit.unwrap_or(saved_wheels);
    let prior_paint = saved_paint(src)?;
    let colours = paint.unwrap_or(prior_paint);
    let key = stamp_with(src, tune, active, id, selected_mods, active_wheels, colours)?;
    let ready = cache.join(READY);
    if !force && prepared(&ready, &key, name, layouts)?.is_some() {
        return Ok(ready);
    }
    let temp = tempfile::tempdir_in(cache)?;
    let customized = customized(src, tune, active, id, selected_mods, active_wheels, colours);
    let folder = vehicle::build(vi, src, name, temp.path(), layouts, tune, active, selected_mods, active_wheels, colours, customized)?;
    native_audio::prepare(src, &folder)?;
    if *id != Identifier::default() {
        fs::write(folder.join(identifier::PACKAGE), serde_json::to_vec(id)?)?;
    }
    if stamp_with(src, tune, active, id, selected_mods, active_wheels, colours)? != key || tuning::load(src)? != saved
        || saved_paint(src)? != prior_paint
        || Identifier::current(src)? != saved_id
        || plate::load(&src.join(plate::FILE))? != saved_plate
        || mods::load_selection(&src.join(mods::FILE))? != saved_mods
        || wheels::choice(src)? != saved_wheels {
        return Err("Source changed during conversion".into());
    }
    fs::write(folder.join("rvr-source.txt"), key)?;
    verified(&folder, name, layouts)?;
    let mut moves = vec![];
    if ready.exists() {
        plain(&ready)?;
        moves.push((ready.clone(), temp.path().join("old")))
    }
    moves.push((folder, ready.clone()));
    publish(&moves)?;
    Ok(ready)
}

// A package can deliberately keep the donor wheel models while using
// private dimensions. Preserve that choice on the staged install only.
fn preserve_wheel_selection(old: &Path, staged: &Path) -> Result<()> {
    let prior = old.join("rvr-wheels.txt");
    let next = staged.join("rvr-wheels.txt");
    if !prior.try_exists()? || !next.try_exists()? {
        return Ok(());
    }
    plain(&prior)?;
    if read_json(&prior)?["use_reference_drawables"] == true {
        let mut wheels = read_json(&next)?;
        wheels["use_reference_drawables"] = json!(true);
        fs::write(next, serde_json::to_vec(&wheels)?)?;
        println!("workshop:Keeping native wheel models from previous installation");
    }
    Ok(())
}

pub fn change(
    root: &Path,
    library: &Path,
    name: &str,
    action: &str,
    vi: &Path,
    layouts: &BTreeMap<String, Layout>,
    edits: Option<&Settings>,
    design: Option<&plate::Change>,
    identifier: Option<&Identifier>,
    mod_edits: Option<&mods::Selection>,
    wheel_edit: Option<wheels::Wheels>,
    paint: Option<PaintChoice>,
) -> Result<()> {
    let base = imported_base(name)?;
    let src = library.join(base);
    let app = library.parent().ok_or("Invalid library")?;
    if action == "tuning" {
        plain(library)?;
        plain(&src)?;
        println!("{}", tuning::describe(vi, &src, base, layouts)?);
        return Ok(());
    }
    let prepared = app.join("prepared");
    dir(&prepared)?;
    let cache = prepared.join(name);
    if action == "prepare" {
        if std::env::var_os("RAGECONV_CANCEL_PIPE").is_some() {
            std::thread::spawn(|| {
                use std::io::Read;
                if std::io::stdin().read(&mut [0]).unwrap_or(0) > 0 {
                    std::process::exit(1)
                }
            });
        }
        dir(&cache)?;
        let changed = edits.is_some() || design.is_some() || identifier.is_some() || mod_edits.is_some() || wheel_edit.is_some() || paint.is_some();
        prepare(vi, &src, name, &cache, layouts, changed, edits, design, identifier, mod_edits, wheel_edit, paint)?;
        if changed {
            let temp = tempfile::tempdir_in(app)?;
            let mut moves = vec![];
            if let Some(tune) = edits {
                stage_tune(&src, temp.path(), tune, &mut moves)?;
            }
            if let Some(plate) = design {
                stage_plate(&src, temp.path(), plate.design(), &mut moves)?;
            }
            if let Some(id) = identifier {
                stage_identifier(&src, temp.path(), id, &mut moves)?;
            }
            if let Some(selected) = mod_edits {
                stage_mods(&src, temp.path(), selected, &mut moves)?;
            }
            if let Some(choice) = wheel_edit {
                stage_wheels(&src, temp.path(), choice, &mut moves)?;
            }
            if let Some(paint) = paint {
                stage_paint(&src, temp.path(), paint, &mut moves)?;
            }
            publish(&moves)?;
        }
        println!("workshop:Ready to install");
        return Ok(());
    }
    if !matches!(action, "install" | "rebuild" | "uninstall" | "delete") {
        return Err("Invalid action".into());
    }
    let delete = action == "delete";
    let install = action == "install";
    let rebuild = action == "rebuild";
    if delete
        && !root.exists()
        && !root
            .parent()
            .and_then(Path::parent)
            .is_some_and(|p| p.join(PARKED).join(name).exists())
    {
        plain(library)?;
        plain(&src)?;
        if !src.join(format!("{base}.yft")).is_file() {
            return Err("Unrecognized import".into());
        }
        let trash = tempfile::tempdir_in(app)?;
        let mut moves = vec![(src, trash.path().join("source"))];
        if cache.exists() {
            plain(&cache)?;
            moves.push((cache, trash.path().join("cache")))
        }
        return publish(&moves);
    }
    let stream = root.parent().ok_or("Missing stream folder")?;
    let mods = stream.parent().ok_or("Missing mods folder")?;
    if root.file_name().unwrap() != "vehicles"
        || stream.file_name().unwrap() != "stream"
        || mods.file_name().unwrap() != "mods"
    {
        return Err("Choose the VISE mods/stream/vehicles directory".into());
    }
    plain(mods)?;
    plain(stream)?;
    plain(root)?;
    let store = mods.join(".workshop");
    dir(&store)?;
    let parked = store.join("vehicles");
    dir(&parked)?;
    let lock = store.join("updating.lock");
    let handle = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock)?;
    handle
        .try_lock()
        .map_err(|_| "Another Workshop installation is running")?;
    let active = root.join(name);
    let saved = parked.join(name);
    let generated = stream.join("rvr_generated");
    let catalog = mods.join("platform/data").join(CATALOG);
    let tmp = tempfile::tempdir_in(&store)?;
    let stage = tmp.path();
    let trash = tempfile::tempdir_in(app)?;
    let mut moves = vec![];
    if delete {
        if src.exists() {
            plain(library)?;
            plain(&src)?;
            if !["", "_hi", "_mid"]
                .iter()
                .any(|s| src.join(format!("{base}{s}.yft")).is_file())
            {
                return Err("Unrecognized import".into());
            }
            moves.push((src.clone(), trash.path().join("source")));
        }
        if cache.exists() {
            plain(&cache)?;
            moves.push((cache.clone(), trash.path().join("cache")))
        }
        if !active.exists() {
            if saved.exists() {
                template(&saved, name, layouts)?;
                moves.push((saved, stage.join("deleted")))
            }
            return publish(&moves);
        }
    }
    if active.exists() && saved.exists() {
        return Err("Vehicle is both installed and parked".into());
    }
    let before = snapshot(root, &generated, &catalog, layouts)?;
    if install == before.0.contains_key(name) {
        return Err("Vehicle state changed. Refresh Workshop.".into());
    }
    // Recheck under the installation lock before conversion or moving any files.
    // A rebuild replaces one active package, including on older oversized fleets.
    vehicle_limit::check_install(mods, before.0.len(), usize::from(install))?;
    let mut models = before.0.clone();
    let mut dirs: BTreeMap<_, _> = models.keys().map(|n| (n.clone(), root.join(n))).collect();
    if install || rebuild {
        let old = if rebuild { &active } else { &saved };
        let replacing = old.try_exists()?;
        let incoming = if replacing && reuse_package(old, &src, base, rebuild)? {
            saved
        } else {
            if !has_source(&src, base) {
                return Err("Re-import the original vehicle archive before rebuilding.".into());
            }
            if replacing {
                verified(old, name, layouts)?;
                moves.push((old.clone(), stage.join("previous-vehicle")));
            }
            plain(library)?;
            dir(&cache)?;
            let ready = prepare(vi, &src, name, &cache, layouts, rebuild, edits, design, identifier, mod_edits, wheel_edit, paint)?;
            if let Some(tune) = edits {
                stage_tune(&src, trash.path(), tune, &mut moves)?;
            }
            if let Some(plate) = design {
                stage_plate(&src, trash.path(), plate.design(), &mut moves)?;
            }
            if let Some(id) = identifier {
                stage_identifier(&src, trash.path(), id, &mut moves)?;
            }
            if let Some(selected) = mod_edits {
                stage_mods(&src, trash.path(), selected, &mut moves)?;
            }
            if let Some(choice) = wheel_edit {
                stage_wheels(&src, trash.path(), choice, &mut moves)?;
            }
            if let Some(paint) = paint {
                stage_paint(&src, trash.path(), paint, &mut moves)?;
            }
            let dst = stage.join("vehicle");
            fs::create_dir_all(dst.join("addon"))?;
            for dir in ["", "addon"] {
                for f in fs::read_dir(ready.join(dir))? {
                    let path = f?.path();
                    if !path.is_file() {
                        continue;
                    }
                    plain(&path)?;
                    let file = path.file_name().unwrap();
                    if active.join(dir).join(file).to_string_lossy().len() > 250 {
                        return Err("VISE path too long".into());
                    }
                    fs::copy(&path, dst.join(dir).join(file))?;
                }
            }
            if wheels::CUSTOM_WHEELS && replacing {
                preserve_wheel_selection(old, &dst)?;
            }
            dst
        };
        models.insert(name.into(), verified(&incoming, name, layouts)?);
        dirs.insert(name.into(), incoming.clone());
        if !wheels::CUSTOM_WHEELS {
            stage_donor_wheels(&incoming, name, stage, &mut moves)?;
        }
        stage_install_time(&incoming, rebuild.then_some(active.as_path()), stage, &mut moves)?;
        moves.push((incoming, active));
    } else {
        models.remove(name);
        dirs.remove(name);
        moves.push((active, if delete { stage.join("deleted") } else { saved }))
    }
    let shared = stream.join(rims::FOLDER);
    let shared = shared.is_dir().then_some(shared.as_path());
    commit(vi, root, stage, layouts, &before, &models, &dirs, name, shared, moves)?;
    // The car is installed at this point, so a problem with the rims list must not report a failure.
    if let Err(e) = rims::write_menu(stream, library, &models) {
        println!("workshop:The rims menu was not updated: {e}");
    }
    Ok(())
}

/// Registers the vehicles and rims again and publishes that together with the moves of a change.
pub(super) fn commit(
    vi: &Path,
    root: &Path,
    stage: &Path,
    layouts: &BTreeMap<String, Layout>,
    before: &(Fleet, Value),
    models: &Fleet,
    dirs: &BTreeMap<String, PathBuf>,
    name: &str,
    rims: Option<&Path>,
    mut moves: Vec<(PathBuf, PathBuf)>,
) -> Result<()> {
    let stream = root.parent().ok_or("Missing stream folder")?;
    let mods = stream.parent().ok_or("Missing mods folder")?;
    let generated = stream.join("rvr_generated");
    let catalog = mods.join("platform/data").join(CATALOG);
    if before.1.get("vtol").is_none()
        && catalog.exists()
        && models
            .keys()
            .any(|n| dirs[n].join(GROUND).exists() || dirs[n].join(FLIGHT).exists())
    {
        return Err("An existing handling catalog is not managed by Workshop".into());
    }
    if !models.is_empty() {
        generate(vi, stage, models, dirs, layouts, rims)?;
    }
    if snapshot(root, &generated, &catalog, layouts)? != *before {
        return Err("VISE files changed during conversion".into());
    }
    dir(&generated)?;
    if before.1.get("vtol").is_some() || stage.join(CATALOG).exists() {
        dir(&mods.join("platform"))?;
        dir(&mods.join("platform/data"))?;
        if before.1.get("vtol").is_some() {
            moves.push((catalog.clone(), stage.join("previous-handling")))
        }
        if stage.join(CATALOG).exists() {
            moves.push((stage.join(CATALOG), catalog))
        }
    }
    // Migrate only Workshop-owned overrides already verified by snapshot.
    if before.1.get("transport_sha256").is_some() {
        moves.push((mods.join(transport::LEGACY_PATH), stage.join("previous-transport")));
    }
    for (file, key) in transport::STREAMS {
        let next = stage.join(file);
        let path = generated.join(file);
        if before.1.get(key).is_some() {
            moves.push((path.clone(), stage.join(format!("previous-{file}"))));
        } else if next.exists() && path.try_exists()? {
            return Err(format!("Another mod owns {file}").into());
        }
        if next.exists() {
            moves.push((next, path));
        }
    }
    windows::stage(mods, stage, &before.1, &mut moves)?;
    native_audio::stage(mods, stage, &before.1, &mut moves)?;
    stage_labels(mods, stage, &before.1, &mut moves)?;
    if name == time_machine::MODEL {
        time_machine::stage(mods, stage, dirs.get(name).map(PathBuf::as_path), &mut moves)?;
    }
    stage_controllers(mods, stage, &before.1, &mut moves)?;
    for file in [MASTER, REPORT] {
        if !before.1.is_null() {
            moves.push((generated.join(file), stage.join(format!("old-{file}"))))
        }
        if !models.is_empty() {
            moves.push((stage.join(file), generated.join(file)))
        }
    }
    println!("workshop:Publishing verified files");
    vehicle_limit::check_install(mods, before.0.len(), models.len().saturating_sub(before.0.len()))?;
    publish(&moves)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn install_time_survives_rebuild_and_refreshes_on_reinstall() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let active = temp.path().join("active");
        let incoming = temp.path().join("incoming");
        fs::create_dir(&active)?;
        fs::create_dir(&incoming)?;
        fs::write(active.join(INSTALLED), "12345")?;
        let stage = tempfile::tempdir_in(temp.path())?;
        let mut moves = Vec::new();
        stage_install_time(&incoming, Some(&active), stage.path(), &mut moves)?;
        publish(&moves)?;
        let stamp = incoming.join(INSTALLED);
        assert_eq!(fs::read_to_string(&stamp)?, "12345");

        moves.clear();
        stage_install_time(&incoming, None, stage.path(), &mut moves)?;
        assert_eq!(fs::read_to_string(&stamp)?, "12345");
        moves.push((incoming.clone(), active)); // Fail publication after replacing the stamp.
        assert!(publish(&moves).is_err());
        assert_eq!(fs::read_to_string(&stamp)?, "12345");
        moves.pop();
        publish(&moves)?;
        assert!(fs::read_to_string(stamp)?.parse::<u64>()? > 12345);
        Ok(())
    }

    #[test]
    fn popups_publish_and_retire_only_owned_scripts() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let mods = temp.path().join("mods");
        let stage = temp.path().join("stage");
        let live = temp.path().join("scripts").join(popups::SCRIPT);
        fs::create_dir(&mods)?;
        fs::create_dir(&stage)?;
        fs::write(stage.join(popups::SCRIPT), popups::SOURCE)?;
        let mut moves = Vec::new();
        stage_controllers(&mods, &stage, &Value::Null, &mut moves)?;
        publish(&moves)?;
        assert_eq!(fs::read_to_string(&live)?, popups::SOURCE);
        let report = json!({"popup_script_sha256": digest(popups::SOURCE.as_bytes())});
        moves.clear();
        assert!(stage_controllers(&mods, &stage, &Value::Null, &mut moves).is_ok());
        assert!(moves.is_empty());
        fs::write(&live, "custom")?;
        assert!(stage_controllers(&mods, &stage, &report, &mut moves).is_err());
        assert!(moves.is_empty());
        fs::write(&live, popups::SOURCE)?;
        stage_controllers(&mods, &stage, &report, &mut moves)?;
        publish(&moves)?;
        assert!(!live.exists());
        Ok(())
    }
    #[test]
    fn hydraulics_script_publishes_and_retires_only_when_owned() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let mods = temp.path().join("mods");
        let stage = temp.path().join("stage");
        let live = temp.path().join("scripts").join(hydraulics_script::SCRIPT);
        fs::create_dir(&mods)?;
        fs::create_dir(&stage)?;
        fs::write(stage.join(hydraulics_script::SCRIPT), hydraulics_script::SOURCE)?;
        let mut moves = Vec::new();
        stage_controllers(&mods, &stage, &Value::Null, &mut moves)?;
        publish(&moves)?;
        assert_eq!(fs::read_to_string(&live)?, hydraulics_script::SOURCE);
        let report = json!({"hydraulics_script_sha256": digest(hydraulics_script::SOURCE.as_bytes())});
        moves.clear();
        assert!(stage_controllers(&mods, &stage, &Value::Null, &mut moves).is_ok());
        assert!(moves.is_empty());
        fs::write(&live, "custom")?;
        assert!(stage_controllers(&mods, &stage, &report, &mut moves).is_err());
        assert!(moves.is_empty());
        fs::write(&live, hydraulics_script::SOURCE)?;
        stage_controllers(&mods, &stage, &report, &mut moves)?;
        publish(&moves)?;
        assert!(!live.exists());
        Ok(())
    }
    #[test]
    fn roof_dictionary_must_match_the_streamed_name() {
        let mut header = [0u8; 124];
        header[..4].copy_from_slice(b"RSC8");
        header[120..].copy_from_slice(&j("va_c8c").to_le_bytes());
        assert!(verify_roof_dictionary(&header, "va_c8c").is_ok());
        assert!(verify_roof_dictionary(&header, "va_c8c_gta5").is_err());
        assert!(verify_roof_dictionary(&header[..123], "va_c8c").is_err());
    }
    #[test]
    fn replacement_preserves_only_explicit_native_wheel_choice() -> Result<()> {
        let old = tempfile::tempdir()?;
        let staged = tempfile::tempdir()?;
        let prior = old.path().join("rvr-wheels.txt");
        let next = staged.path().join("rvr-wheels.txt");
        fs::write(&prior, r#"{"use_reference_drawables":true,"hashes":{"old":1}}"#)?;
        preserve_wheel_selection(old.path(), staged.path())?;
        assert!(!next.exists());
        fs::write(&next, r#"{"hashes":{"new":2}}"#)?;
        preserve_wheel_selection(old.path(), staged.path())?;
        assert_eq!(read_json(&next)?, json!({"use_reference_drawables":true,"hashes":{"new":2}}));
        fs::write(&prior, "{}")?;
        fs::write(&next, "{}")?;
        preserve_wheel_selection(old.path(), staged.path())?;
        assert_eq!(read_json(&next)?, json!({}));
        Ok(())
    }
    #[test]
    fn roof_dictionary_invalidates_the_prepared_package() -> Result<()> {
        let src = tempfile::tempdir()?;
        let path = src.path().join("va_example.ycd");
        let original = stamp(src.path())?;
        fs::write(&path, b"fold")?;
        let first = stamp(src.path())?;
        assert_ne!(original, first);
        fs::write(&path, b"modified")?;
        assert_ne!(first, stamp(src.path())?);
        Ok(())
    }
    #[test]
    fn plate_changes_are_transactional_and_scoped_to_the_import() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let src = tmp.path().join("first");
        let other = tmp.path().join("second");
        fs::create_dir(&src)?;
        fs::create_dir(&other)?;
        let original = stamp(&src)?;
        let design = |text| serde_json::from_value::<plate::Plate>(json!({
            "name":"Texas", "background":"texas", "text":text, "texture":"test"
        }));
        let first = design("ABC")?;
        let mut moves = vec![];
        stage_plate(&src, tmp.path(), Some(&first), &mut moves)?;
        publish(&moves)?;
        let applied = stamp(&src)?;
        assert_ne!(applied, original);
        assert_eq!(applied, stamp_with(&src, &Settings::default(), Some(&first), &Identifier::default(), &mods::Selection::new(), wheels::Wheels::Own, PaintChoice::Original)?);
        assert_eq!(stamp(&other)?, original);
        let second = design("XYZ")?;
        let mut other_moves = vec![];
        stage_plate(&other, tmp.path(), Some(&second), &mut other_moves)?;
        publish(&other_moves)?;
        let other_key = stamp(&other)?;
        assert_ne!(other_key, applied);
        assert_eq!(stamp(&src)?, applied);
        let mut moves = vec![];
        let tune = Settings { donor: Some("elegy".into()), values: BTreeMap::from([("fDriveBiasFront".into(), 0.7)]) };
        stage_tune(&src, tmp.path(), &tune, &mut moves)?;
        stage_plate(&src, tmp.path(), Some(&design("XYZ")?), &mut moves)?;
        moves.push((src.join("missing"), src.join("target")));
        assert!(publish(&moves).is_err());
        assert_eq!(stamp(&src)?, applied);
        let mut moves = vec![];
        stage_plate(&src, tmp.path(), plate::Change::Restore.design(), &mut moves)?;
        publish(&moves)?;
        assert_eq!(stamp(&src)?, original);
        assert!(!src.join(plate::FILE).exists());
        assert_eq!(stamp(&other)?, other_key);
        Ok(())
    }

    #[test]
    fn paint_is_saved_with_the_import_and_original_removes_it() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let src = tmp.path().join("source");
        fs::create_dir(&src)?;
        let original = stamp(&src)?;
        let mut keys = HashSet::from([original.clone()]);
        for paint in [PaintChoice::Factory(2), PaintChoice::Factory(3), PaintChoice::Unlocked, PaintChoice::Colour([1, 2, 3]), PaintChoice::Colour([1, 2, 4])] {
            let temp = tempfile::tempdir_in(tmp.path())?;
            let mut moves = vec![];
            stage_paint(&src, temp.path(), paint, &mut moves)?;
            publish(&moves)?;
            assert_eq!(saved_paint(&src)?, paint);
            assert!(keys.insert(stamp(&src)?));
        }
        let mut moves = vec![];
        stage_paint(&src, tmp.path(), PaintChoice::Original, &mut moves)?;
        publish(&moves)?;
        assert!(!src.join(paint_choice::FILE).exists());
        assert_eq!(stamp(&src)?, original);
        Ok(())
    }

    #[test]
    fn donor_only_edit_survives_reload_and_reset_restores_automatic_selection() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let src = tmp.path().join("source");
        fs::create_dir(&src)?;
        let automatic = stamp(&src)?;
        let choice = Settings { donor: Some("banshee".into()), ..Default::default() };
        let mut moves = vec![];
        stage_tune(&src, tmp.path(), &choice, &mut moves)?;
        publish(&moves)?;
        assert_eq!(tuning::load(&src)?, choice);
        assert_ne!(stamp(&src)?, automatic);
        let mut moves = vec![];
        stage_tune(&src, tmp.path(), &Settings::default(), &mut moves)?;
        publish(&moves)?;
        assert_eq!(stamp(&src)?, automatic);
        assert!(!src.join(tuning::FILE).exists());
        Ok(())
    }

    #[test]
    fn tuning_invalidates_cache_and_rolls_back_with_failed_publish() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let src = tmp.path().join("source");
        fs::create_dir(&src)?;
        let original = stamp(&src)?;
        let first = Settings { donor: Some("elegy".into()), values: BTreeMap::from([("fDriveBiasFront".into(), 0.7)]) };
        let mut moves = vec![];
        stage_tune(&src, tmp.path(), &first, &mut moves)?;
        publish(&moves)?;
        assert_ne!(stamp(&src)?, original);
        assert_eq!(stamp(&src)?, stamp_with(&src, &first, None, &Identifier::default(), &mods::Selection::new(), wheels::Wheels::Own, PaintChoice::Original)?);
        let mut moves = vec![];
        stage_tune(&src, tmp.path(), &Settings::default(), &mut moves)?;
        moves.push((src.join("missing"), src.join("target")));
        assert!(publish(&moves).is_err());
        assert_eq!(tuning::load(&src)?, first);
        publish(&moves[..1])?;
        assert_eq!(stamp(&src)?, original);
        Ok(())
    }
    #[test]
    fn saved_conversions_need_matching_version_and_source() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let old = tmp.path();
        let src = old.join("import");
        let ini = old.join("rvr-package.ini");
        fs::write(&ini, "[package]\nname = demo_gta5\n")?;
        assert!(reuse_package(old, &src, "demo", false)?);
        fs::create_dir(&src)?;
        fs::write(src.join("demo.ytd"), "textures")?;
        fs::write(src.join("demo_hi.yft"), "model")?;
        let cached = stamp(&src)?;
        fs::write(old.join("rvr-source.txt"), &cached)?;
        assert!(!reuse_package(old, &src, "demo", false)?);
        let version = workshop_version()?;
        fs::write(&ini, format!("[package]\nworkshop_version = {version}\n"))?;
        assert!(reuse_package(old, &src, "demo", false)?);
        assert!(!reuse_package(old, &src, "demo", true)?);
        let bike = format!("[package]\nworkshop_version = {version}\nclass = motorbikes\n");
        fs::write(&ini, &bike)?;
        assert!(!reuse_package(old, &src, "demo", false)?);
        fs::write(&ini, format!("{bike}{RIDER}\n"))?;
        assert!(reuse_package(old, &src, "demo", false)?);
        fs::write(src.join("demo_hi.yft"), "changed")?;
        assert!(!reuse_package(old, &src, "demo", false)?);
        fs::write(&ini, "[package]\nworkshop_version = 99.0.0\n")?;
        assert!(reuse_package(old, &src, "demo", false)?);
        assert!(reuse_package(old, &src, "demo", true).is_err());
        Ok(())
    }

    #[test]
    #[ignore = "read-only parity check against a local Workshop collection"]
    fn existing_fleet() -> Result<()> {
        let vi = PathBuf::from(std::env::var_os("WORKSHOP_REFERENCE_DIR").unwrap());
        let mods = PathBuf::from(std::env::var_os("WORKSHOP_TEST_MODS").unwrap());
        let root = mods.join("stream/vehicles");
        let old = mods.join("stream/rvr_generated");
        let catalog = mods.join("platform/data").join(CATALOG);
        let layouts = layouts();
        let (names, info) = snapshot(&root, &old, &catalog, &layouts)?;
        let dirs = names.keys().map(|n| (n.clone(), root.join(n))).collect();
        let tmp = tempfile::tempdir()?;
        generate(&vi, tmp.path(), &names, &dirs, &layouts, None)?;
        let rebuilt = read_json(&tmp.path().join(REPORT))?;
        assert_eq!(rebuilt["vtol"]["sha256"], info["vtol"]["sha256"]);
        assert_eq!(rebuilt["sha256"], info["sha256"]);
        for (_, key) in transport::STREAMS {
            assert_eq!(rebuilt[key], info[key]);
        }
        Ok(())
    }
    #[test]
    fn donor_wheels_strip_only_owned_files_and_roll_back() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let parked = tmp.path().join("parked");
        let active = tmp.path().join("active");
        let stage = tmp.path().join("stage");
        fs::create_dir_all(parked.join("addon"))?;
        fs::create_dir(&stage)?;
        fs::write(parked.join("rvr-wheels.txt"), b"legacy")?;
        for file in [
            "rim_demo.zdr",
            "rim_demo_rear_mid.zdr",
            "tyre_demo_hi.zdr",
            "rim_other.zdr",
            "demo.zft",
        ] {
            fs::write(parked.join("addon").join(file), b"test")?;
        }
        let mut moves = Vec::new();
        stage_donor_wheels(&parked, "demo", &stage, &mut moves)?;
        assert_eq!(moves.len(), 4);
        moves.push((parked.clone(), active.clone()));
        moves.push((tmp.path().join("missing"), tmp.path().join("unused")));
        assert!(publish(&moves).is_err());
        assert!(parked.join("rvr-wheels.txt").is_file());
        assert_eq!(fs::read_dir(parked.join("addon"))?.count(), 5);
        moves.pop();
        publish(&moves)?;
        assert!(!active.join("rvr-wheels.txt").exists());
        assert_eq!(fs::read_dir(active.join("addon"))?.count(), 2);
        assert!(active.join("addon/rim_other.zdr").is_file());
        assert!(active.join("addon/demo.zft").is_file());
        Ok(())
    }
    #[test]
    fn publication_rolls_back() {
        let t = tempfile::tempdir().unwrap();
        let a = t.path().join("a");
        let b = t.path().join("b");
        let c = t.path().join("c");
        fs::write(&a, b"original").unwrap();
        fs::write(&c, b"existing").unwrap();
        assert!(publish(&[(a.clone(), b.clone()), (b.clone(), c.clone())]).is_err());
        assert_eq!(fs::read(a).unwrap(), b"original");
        assert_eq!(fs::read(c).unwrap(), b"existing");
    }
}
