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
const REIMPORT: &str = "Re-import the original vehicle archive before rebuilding.";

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
    // Concurrent vehicle conversions may create the shared prepared folder together.
    if let Err(e) = fs::create_dir(p) {
        if e.kind() != std::io::ErrorKind::AlreadyExists || !p.is_dir() {
            return Err(e.into());
        }
    }
    plain(p)
}
fn model_files(name: &str, lods: LodMap) -> Vec<String> {
    lods.physical().map(|s| format!("{name}{s}.zft"))
        .chain(std::iter::once(format!("{name}_vehicleinfostr.zmt"))).collect()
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
    for f in model_files(name, LodMap::body(&raw)?) {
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
    let mut expected = model_files(name, LodMap::body(&raw)?);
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
    let mut wraps = livery::Wraps::default();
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
        let mut layout = layouts[t].clone();
        layout.body_lods(LodMap::body(&ini)?)?;
        register(
            &mut d,
            vi,
            n,
            t,
            &layout,
            ground.contains_key(n) || flights.contains_key(n),
            private_family || flight_family,
            &lamps,
        )?;
        if let Some(id) = Identifier::load(&p.join(identifier::PACKAGE))? {
            id.register(&mut d, n, &mut labels)?;
        }
        report["records"][n] = json!({"template":t});
        wraps.register(&mut d, n, p, &ini, stage, &mut report)?;
        if lamps.police {
            report["records"][n]["police"] = json!(true);
        }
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
        }
        if car || layouts[t].group == "motorbikes" {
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
    wraps.controller(stage, &mut report)?;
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
    // Both parked and active vehicles are two levels below the mods folder.
    let key = stamp_for(src, old.parent().ok_or("Missing vehicles folder")?)?;
    Ok(fs::read_to_string(old.join("rvr-source.txt")).is_ok_and(|s| s == key))
}

#[cfg(test)]
pub(super) fn stamp(src: &Path) -> Result<String> {
    stamp_for(src, Path::new(""))
}

fn stamp_for(src: &Path, root: &Path) -> Result<String> {
    let selected = mods::load_selection(&src.join(mods::FILE))?;
    let saved_lights = rageconv::convert::light_overrides::LightOverridesFile::load(src)?;
    let saved_materials = rageconv::convert::material_overrides::MaterialOverridesFile::load(src)?;
    stamp_with(
        src,
        &tuning::load(src)?,
        plate::load(&src.join(plate::FILE))?.as_ref(),
        &Identifier::current(src)?,
        &selected,
        wheels::choice(src)?,
        saved_paint(src)?,
        livery::automatic(root, &selected),
        saved_lights.as_ref(),
        saved_materials.as_ref(),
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
    auto_wrap: bool,
    lights: Option<&rageconv::convert::light_overrides::LightOverridesFile>,
    materials: Option<&rageconv::convert::material_overrides::MaterialOverridesFile>,
) -> Result<String> {
    let mut files = vec![std::env::current_exe()?];
    for f in fs::read_dir(src)? {
        let p = f?.path();
        if matches!(
            p.extension().and_then(|s| s.to_str()),
            Some("yft" | "ytd" | "ycd" | "meta" | "xml" | "awc" | "rel")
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
    hash.update(b"shared-lods-2");
    if auto_wrap {
        hash.update(b"automatic-native-wrap-1");
    }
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
    if let Some(l) = lights.filter(|l| l.halogen_fade) {
        hash.update(b"halogen_fade");
        hash.update([u8::from(l.halogen_fade)]);
    }
    if let Some(mats) = materials.filter(|m| !m.is_empty()) {
        hash.update(rageconv::convert::material_overrides::FILE.as_bytes());
        hash.update(serde_json::to_vec(mats)?);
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
        (livery::SCRIPT, livery::SCRIPT_HASH),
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

fn stage_lights(
    src: &Path,
    temp: &Path,
    lights: &rageconv::convert::light_overrides::LightOverridesFile,
    moves: &mut Vec<(PathBuf, PathBuf)>,
) -> Result<()> {
    let file = src.join(rageconv::convert::light_overrides::FILE);
    if file.try_exists()? {
        plain(&file)?;
        moves.push((file.clone(), temp.join("prior-lights")));
    }
    if !lights.is_empty() {
        let staged = temp.join("new-lights");
        fs::write(&staged, serde_json::to_vec(lights)?)?;
        moves.push((staged, file));
    }
    Ok(())
}

fn stage_materials(
    src: &Path,
    temp: &Path,
    materials: &rageconv::convert::material_overrides::MaterialOverridesFile,
    moves: &mut Vec<(PathBuf, PathBuf)>,
) -> Result<()> {
    let file = src.join(rageconv::convert::material_overrides::FILE);
    if file.try_exists()? {
        plain(&file)?;
        moves.push((file.clone(), temp.join("prior-materials")));
    }
    if !materials.is_empty() {
        let staged = temp.join("new-materials");
        fs::write(&staged, serde_json::to_vec(materials)?)?;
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
    Ok(prepared(&ready, &stamp_for(&src, root)?, name, layouts)?.map(|template| (ready, template)))
}

enum Output<'a> {
    Cache { path: &'a Path, force: bool },
    // An empty per-worker directory already owned by the desktop on the game drive.
    Rebuild(&'a Path),
}

fn prepare(
    root: &Path,
    vi: &Path,
    src: &Path,
    name: &str,
    output: Output<'_>,
    layouts: &BTreeMap<String, Layout>,
    edits: Option<&Settings>,
    design: Option<&plate::Change>,
    identifier: Option<&Identifier>,
    mod_edits: Option<&mods::Selection>,
    wheel_edit: Option<wheels::Wheels>,
    paint: Option<PaintChoice>,
    lights_edit: Option<&rageconv::convert::light_overrides::LightOverridesFile>,
    materials_edit: Option<&rageconv::convert::material_overrides::MaterialOverridesFile>,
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
    let saved_lights = rageconv::convert::light_overrides::LightOverridesFile::load(src)
        .map_err(|e| format!("{name}: {e}"))?;
    let active_lights = lights_edit.or(saved_lights.as_ref());
    let saved_materials = rageconv::convert::material_overrides::MaterialOverridesFile::load(src)
        .map_err(|e| format!("{name}: {e}"))?;
    let active_materials = materials_edit.or(saved_materials.as_ref());
    let auto_wrap = livery::automatic(root, selected_mods);
    let key = stamp_with(src, tune, active, id, selected_mods, active_wheels, colours, auto_wrap, active_lights, active_materials)?;
    let temp;
    let (work, cache) = match output {
        Output::Rebuild(work) => (work, None),
        Output::Cache { path, force } => {
            let ready = path.join(READY);
            if !force && prepared(&ready, &key, name, layouts)?.is_some() {
                return Ok(ready);
            }
            temp = tempfile::tempdir_in(path)?;
            (temp.path(), Some(ready))
        }
    };
    let customized = customized(src, tune, active, id, selected_mods, active_wheels, colours)
        || active_lights.is_some_and(|l| !l.is_empty())
        || active_materials.is_some_and(|m| !m.is_empty());
    let folder = vehicle::build(vi, src, name, work, layouts, tune, active, selected_mods, active_wheels, colours, customized, auto_wrap, active_lights, active_materials)?;
    if name == time_machine::MODEL && src.join(time_machine::PACK).try_exists()? {
        fs::write(folder.join(time_machine::PACK), time_machine::read_pack(&src.join(time_machine::PACK))?)?;
    }
    native_audio::prepare(src, &folder)?;
    if *id != Identifier::default() {
        fs::write(folder.join(identifier::PACKAGE), serde_json::to_vec(id)?)?;
    }
    if stamp_with(src, tune, active, id, selected_mods, active_wheels, colours, livery::automatic(root, selected_mods), active_lights, active_materials)? != key || tuning::load(src)? != saved
        || saved_paint(src)? != prior_paint
        || Identifier::current(src)? != saved_id
        || plate::load(&src.join(plate::FILE))? != saved_plate
        || mods::load_selection(&src.join(mods::FILE))? != saved_mods
        || wheels::choice(src)? != saved_wheels {
        return Err("Source changed during conversion".into());
    }
    fs::write(folder.join("rvr-source.txt"), key)?;
    let Some(ready) = cache else {
        // The rebuild worker verifies the new and installed packages together.
        return Ok(folder);
    };
    verified(&folder, name, layouts)?;
    let mut moves = vec![];
    if ready.exists() {
        plain(&ready)?;
        moves.push((ready.clone(), work.join("old")))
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

/// Checks the VISE folders and holds the installation lock until the returned file is dropped.
fn lock_mods(root: &Path) -> Result<(&Path, &Path, PathBuf, fs::File)> {
    let store = rebuild::store(root)?;
    let stream = root.parent().ok_or("Missing stream folder")?;
    let mods = stream.parent().ok_or("Missing mods folder")?;
    let handle = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(store.join("updating.lock"))?;
    handle
        .try_lock()
        .map_err(|_| "Another Workshop installation is running")?;
    Ok((stream, mods, store, handle))
}

/// Copies a converted package to the game's drive. `old` is the package it replaces.
fn stage_package(ready: &Path, old: Option<&Path>, active: &Path, dst: &Path) -> Result<()> {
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
    if let Some(old) = old.filter(|_| wheels::CUSTOM_WHEELS) {
        preserve_wheel_selection(old, dst)?;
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
    lights_edit: Option<&rageconv::convert::light_overrides::LightOverridesFile>,
    materials_edit: Option<&rageconv::convert::material_overrides::MaterialOverridesFile>,
    force: bool,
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
        if force {
            let active = root.join(name);
            if active.try_exists()? {
                reuse_package(&active, &src, base, true)?;
            }
            if !has_source(&src, base) {
                return Err(REIMPORT.into());
            }
        }
        dir(&cache)?;
        let changed = edits.is_some() || design.is_some() || identifier.is_some() || mod_edits.is_some() || wheel_edit.is_some() || paint.is_some() || lights_edit.is_some() || materials_edit.is_some();
        prepare(root, vi, &src, name, Output::Cache { path: &cache, force: changed || force }, layouts, edits, design, identifier, mod_edits, wheel_edit, paint, lights_edit, materials_edit)?;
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
            if let Some(lights) = lights_edit {
                stage_lights(&src, temp.path(), lights, &mut moves)?;
            }
            if let Some(materials) = materials_edit {
                stage_materials(&src, temp.path(), materials, &mut moves)?;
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
    let (stream, mods, store, _lock) = lock_mods(root)?;
    let parked = store.join("vehicles");
    dir(&parked)?;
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
                return Err(REIMPORT.into());
            }
            if replacing {
                verified(old, name, layouts)?;
                moves.push((old.clone(), stage.join("previous-vehicle")));
            }
            plain(library)?;
            dir(&cache)?;
            let ready = prepare(root, vi, &src, name, Output::Cache { path: &cache, force: rebuild }, layouts, edits, design, identifier, mod_edits, wheel_edit, paint, lights_edit, materials_edit)?;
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
            if let Some(lights) = lights_edit {
                stage_lights(&src, trash.path(), lights, &mut moves)?;
            }
            if let Some(materials) = materials_edit {
                stage_materials(&src, trash.path(), materials, &mut moves)?;
            }
            let dst = stage.join("vehicle");
            stage_package(&ready, replacing.then_some(old.as_path()), &active, &dst)?;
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

#[derive(Default, Debug, serde::Serialize)]
pub struct Batch {
    installed: Vec<String>,
    failed: Vec<(String, String)>,
    /// Why the remaining vehicles were not tried.
    stopped: Option<String>,
}

enum Problem {
    /// No vehicle can be installed until this is fixed.
    Fleet(String),
    /// At least one of the vehicles in this attempt caused it, or they don't all fit on the drive.
    Vehicles(String),
}

/// Installs all the vehicles in one attempt. If that fails, tries smaller groups
/// so that one bad vehicle doesn't keep the others out. An attempt returns the
/// vehicles it left out, and must change nothing when it fails.
fn install_groups(
    names: &[String],
    attempt: &mut dyn FnMut(&[String]) -> std::result::Result<Vec<(String, String)>, Problem>,
) -> Batch {
    let mut batch = Batch::default();
    let mut fleet_checked = false;
    let mut groups = vec![names];
    while let Some(group) = groups.pop() {
        match attempt(group) {
            Ok(failed) => {
                let left_out = |name: &String| failed.iter().any(|(n, _)| n == name);
                batch.installed.extend(group.iter().filter(|n| !left_out(n)).cloned());
                batch.failed.extend(failed);
            }
            Err(Problem::Vehicles(e)) if group.len() == 1 => batch.failed.push((group[0].clone(), e)),
            Err(Problem::Vehicles(_)) => {
                // Registering the fleet as it is shows whether the new packages are to blame.
                if !fleet_checked {
                    fleet_checked = true;
                    if let Err(Problem::Fleet(e) | Problem::Vehicles(e)) = attempt(&[]) {
                        batch.stopped = Some(e);
                        break;
                    }
                }
                let (first, second) = group.split_at(group.len() / 2);
                groups.extend([second, first]);
            }
            Err(Problem::Fleet(e)) => {
                batch.stopped = Some(e);
                break;
            }
        }
    }
    batch
}

fn disk_full(e: &(dyn std::error::Error + 'static)) -> bool {
    e.downcast_ref::<std::io::Error>()
        .is_some_and(|e| e.kind() == std::io::ErrorKind::StorageFull)
}

/// Detect edits between the worker's integrity checks and the locked batch.
/// The desktop holds this fingerprint separately from the staged package.
fn package_state(path: &Path, destination: &Path) -> Result<String> {
    let mut files = BTreeMap::new();
    for sub in ["", "addon"] {
        let folder = path.join(sub);
        plain(&folder)?;
        for entry in fs::read_dir(&folder)? {
            let entry = entry?;
            let name = entry.file_name().into_string().map_err(|_| "Invalid package filename")?;
            let file = entry.path();
            plain(&file)?;
            let meta = entry.metadata()?;
            if sub.is_empty() && name == "addon" && meta.is_dir() {
                continue;
            }
            if !meta.is_file() {
                return Err("Unexpected directory in vehicle package".into());
            }
            if destination.join(sub).join(&name).to_string_lossy().len() > 250 {
                return Err("VISE path too long".into());
            }
            let modified = meta.modified()?.duration_since(std::time::UNIX_EPOCH)?.as_nanos();
            files.insert(format!("{sub}/{name}"), (meta.len(), modified));
        }
    }
    Ok(digest(&serde_json::to_vec(&files)?))
}

/// Each worker has its own fresh directory on the installation volume. The
/// normal preparation code writes and verifies the package there exactly once.
pub fn reconvert(
    root: &Path,
    library: &Path,
    name: &str,
    vi: &Path,
    layouts: &BTreeMap<String, Layout>,
    folder: &str,
) -> Result<String> {
    let base = imported_base(name)?;
    let store = rebuild::store(root)?;
    let work = rebuild::folder(&store, folder)?;
    plain(&work)?;
    if fs::read_dir(&work)?.next().is_some() {
        return Err("Rebuild folder already in use".into());
    }
    let src = library.join(base);
    plain(library)?;
    let active = root.join(name);
    reuse_package(&active, &src, base, true)?;
    if !has_source(&src, base) {
        return Err(REIMPORT.into());
    }
    let incoming = prepare(root, vi, &src, name, Output::Rebuild(&work), layouts, None, None, None, None, None, None, None, None)?;
    verify_rebuilt(&active, &incoming, name, layouts)
}

fn rebuild_state(active: &Path, incoming: &Path) -> Result<String> {
    let state = format!("{}{}", package_state(active, active)?, package_state(incoming, active)?);
    Ok(digest(state.as_bytes()))
}

fn verify_rebuilt(active: &Path, incoming: &Path, name: &str, layouts: &BTreeMap<String, Layout>) -> Result<String> {
    println!("workshop:Verifying rebuilt vehicle");
    if wheels::CUSTOM_WHEELS {
        preserve_wheel_selection(active, incoming)?;
    }
    let before = rebuild_state(active, incoming)?;
    verified(active, name, layouts)?;
    verified(incoming, name, layouts)?;
    if !current_rider(incoming) {
        return Err("Outdated motorcycle package. Rebuild this vehicle.".into());
    }
    if rebuild_state(active, incoming)? != before {
        return Err("Vehicle files changed during verification".into());
    }
    Ok(before)
}

/// Register the fleet once. Failed groups can retry the very same folders
/// because only publication moves them, and unsuccessful moves are undone.
pub fn rebuild_batch(
    root: &Path,
    library: &Path,
    vehicles: &[rebuild::Rebuilt],
    vi: &Path,
    layouts: &BTreeMap<String, Layout>,
) -> Result<Batch> {
    let mut by_name = HashMap::new();
    let mut folders = HashSet::new();
    let mut seen = HashSet::new();
    let mut names = Vec::new();
    for item in vehicles {
        imported_base(&item.name)?;
        if !seen.insert(item.name.to_ascii_lowercase()) || !folders.insert(item.folder.to_ascii_lowercase()) {
            return Err("Duplicate vehicle or folder in rebuild batch".into());
        }
        names.push(item.name.clone());
        by_name.insert(&item.name, item);
    }
    plain(library)?;
    let (stream, mods, store, _lock) = lock_mods(root)?;
    let generated = stream.join("rvr_generated");
    let catalog = mods.join("platform/data").join(CATALOG);
    Ok(install_groups(&names, &mut |group| {
        let fleet = |e: Box<dyn std::error::Error>| Problem::Fleet(e.to_string());
        let vehicles = |e: Box<dyn std::error::Error>| Problem::Vehicles(e.to_string());
        let before = snapshot(root, &generated, &catalog, layouts).map_err(fleet)?;
        vehicle_limit::check_install(mods, before.0.len(), 0).map_err(|e| fleet(e.into()))?;
        let tmp = tempfile::tempdir_in(&store).map_err(|e| fleet(e.into()))?;
        let mut models = before.0.clone();
        let mut dirs: BTreeMap<_, _> = models.keys().map(|n| (n.clone(), root.join(n))).collect();
        let mut moves = vec![];
        let mut failed = vec![];
        for (i, name) in group.iter().enumerate() {
            println!("workshop:Checking vehicle {} of {}", i + 1, group.len());
            let stage = tmp.path().join(i.to_string());
            match stage_rebuilt(root, library, &store, by_name[name], &stage, layouts, &before.0) {
                Ok((template, incoming, steps)) => {
                    models.insert(name.clone(), template);
                    dirs.insert(name.clone(), incoming);
                    moves.extend(steps);
                }
                Err(e) if disk_full(&*e) => return Err(vehicles(e)),
                Err(e) => failed.push((name.clone(), e.to_string())),
            }
        }
        if !group.is_empty() && failed.len() == group.len() {
            return Ok(failed);
        }
        let changed = |name: &str| group.iter().any(|n| n == name) && !failed.iter().any(|(n, _)| n == name);
        let special = if changed(time_machine::MODEL) { time_machine::MODEL } else { "" };
        let shared = stream.join(rims::FOLDER);
        let shared = shared.is_dir().then_some(shared.as_path());
        commit(vi, root, tmp.path(), layouts, &before, &models, &dirs, special, shared, moves).map_err(vehicles)?;
        if let Err(e) = rims::write_menu(stream, library, &models) {
            println!("workshop:The rims menu was not updated: {e}");
        }
        Ok(failed)
    }))
}

type Staged = (String, PathBuf, Vec<(PathBuf, PathBuf)>);

fn stage_rebuilt(
    root: &Path,
    library: &Path,
    store: &Path,
    item: &rebuild::Rebuilt,
    stage: &Path,
    layouts: &BTreeMap<String, Layout>,
    installed: &Fleet,
) -> Result<Staged> {
    let name = item.name.as_str();
    let base = imported_base(name)?;
    let src = library.join(base);
    let active = root.join(name);
    if !installed.contains_key(name) {
        return Err("Vehicle state changed. Refresh Workshop.".into());
    }
    if store.join("vehicles").join(name).try_exists()? {
        return Err("Vehicle is both installed and parked".into());
    }
    reuse_package(&active, &src, base, true)?;
    if !has_source(&src, base) {
        return Err(REIMPORT.into());
    }
    plain(&src)?;
    let work = rebuild::folder(store, &item.folder)?;
    plain(&work)?;
    let incoming = work.join("vehicle");
    if rebuild_state(&active, &incoming)? != item.checked {
        return Err("Vehicle files changed after verification. Rebuild this vehicle.".into());
    }
    if fs::read_to_string(incoming.join("rvr-source.txt"))? != stamp_for(&src, root)? {
        return Err("Source changed during conversion".into());
    }
    if !current_rider(&incoming) {
        return Err("Outdated motorcycle package. Rebuild this vehicle.".into());
    }
    let template = template(&incoming, name, layouts)?;
    fs::create_dir(stage)?;
    let mut moves = vec![(active.clone(), stage.join("previous-vehicle"))];
    if !wheels::CUSTOM_WHEELS {
        stage_donor_wheels(&incoming, name, stage, &mut moves)?;
    }
    stage_install_time(&incoming, Some(&active), stage, &mut moves)?;
    moves.push((incoming.clone(), active));
    Ok((template, incoming, moves))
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
    livery::stage_textures(mods, stage, &before.1, &mut moves)?;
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
    fn groups(names: &[&str], attempt: &mut dyn FnMut(&[String]) -> std::result::Result<Vec<(String, String)>, Problem>) -> Batch {
        install_groups(&names.iter().map(|s| s.to_string()).collect::<Vec<_>>(), attempt)
    }

    #[test]
    fn a_good_batch_registers_once() {
        let mut calls = 0;
        let batch = groups(&["a", "b", "c"], &mut |_| {
            calls += 1;
            Ok(vec![("b".into(), "changed".into())])
        });
        assert_eq!(calls, 1);
        assert_eq!(batch.installed, ["a", "c"]);
        assert_eq!(batch.failed, [("b".to_string(), "changed".to_string())]);
        assert!(batch.stopped.is_none());
    }

    #[test]
    fn a_bad_vehicle_does_not_keep_the_others_out() {
        let names: Vec<_> = (0..100).map(|i| format!("car{i}")).collect();
        let mut calls = 0;
        let mut live = vec![];
        let batch = install_groups(&names, &mut |group| {
            calls += 1;
            if group.iter().any(|n| n == "car37") {
                return Err(Problem::Vehicles("bad".into()));
            }
            live.extend(group.iter().cloned());
            Ok(vec![])
        });
        assert_eq!(batch.failed, [("car37".to_string(), "bad".to_string())]);
        assert_eq!(batch.installed, live);
        assert_eq!(live.len(), 99);
        assert!(calls < 20, "{calls}");
    }

    #[test]
    fn a_problem_with_the_fleet_stops_the_batch() {
        let mut calls = 0;
        let batch = groups(&["a", "b", "c", "d"], &mut |_| {
            calls += 1;
            Err(Problem::Vehicles("fleet".into()))
        });
        assert_eq!((calls, batch.stopped.as_deref()), (2, Some("fleet")));
        assert!(batch.installed.is_empty() && batch.failed.is_empty());

        let mut calls = 0;
        let batch = groups(&["a", "b", "c", "d"], &mut |group| {
            calls += 1;
            match group.len() {
                4 => Err(Problem::Vehicles("too many".into())),
                0 => Ok(vec![]),
                _ if group[0] == "a" => Ok(vec![]),
                _ => Err(Problem::Fleet("locked".into())),
            }
        });
        assert_eq!(calls, 4);
        assert_eq!(batch.installed, ["a", "b"]);
        assert_eq!(batch.stopped.as_deref(), Some("locked"));
    }

    /// A package that passes the checks. The resources only have to match their hashes.
    fn write_package(path: &Path, name: &str, body: &str, source: &str) -> Result<()> {
        let layouts = layouts();
        fs::create_dir_all(path.join("addon"))?;
        let mut files = String::new();
        for suffix in [".zft", "_hi.zft", "_mid.zft", "_vehicleinfostr.zmt"] {
            fs::write(path.join("addon").join(format!("{name}{suffix}")), body)?;
            files += &format!("{name}{suffix} = {}\n", digest(body.as_bytes()));
        }
        fs::write(path.join("rvr-package.ini"), format!(
            "[package]\nname = {name}\ntitle_build = 1.0.2.1\nconverter = rageconv\ntemplate = banshee\nclass = {}\nworkshop_version = {}\n[files]\n{files}",
            layouts["banshee"].group, workshop_version()?))?;
        fs::write(path.join("rvr-source.txt"), source)?;
        Ok(())
    }

    #[test]
    fn shared_bodies_require_exactly_the_declared_physical_files() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path();
        let name = "single_gta5";
        let layouts = layouts();
        write_package(path, name, "body", "source")?;
        let ini = path.join("rvr-package.ini");
        let legacy = fs::read_to_string(&ini)?;
        let compact = legacy.lines().filter(|l| !l.starts_with("single_gta5.zft")
            && !l.starts_with("single_gta5_mid.zft")).collect::<Vec<_>>().join("\n")
            .replace("[files]", "body_lods = [\"hi\",\"hi\",\"hi\"]\n[files]");
        for file in ["single_gta5.zft", "single_gta5_mid.zft"] {
            fs::remove_file(path.join("addon").join(file))?;
        }
        assert!(verified(path, name, &layouts).is_err());
        fs::write(&ini, &compact)?;
        assert_eq!(verified(path, name, &layouts)?, "banshee");
        let compact = compact.replace(r#"["hi","hi","hi"]"#, r#"["base","base","base"]"#)
            .replace("single_gta5_hi.zft", "single_gta5.zft");
        fs::write(&ini, &compact)?;
        assert!(verified(path, name, &layouts).is_err());
        fs::rename(path.join("addon/single_gta5_hi.zft"), path.join("addon/single_gta5.zft"))?;
        assert_eq!(verified(path, name, &layouts)?, "banshee");
        fs::write(&ini, format!("{compact}\nsingle_gta5_hi.zft = {}\n", digest(b"body")))?;
        assert!(verified(path, name, &layouts).is_err());
        fs::write(&ini, &compact)?;
        fs::write(path.join("addon/single_gta5.zft"), "bad")?;
        assert!(verified(path, name, &layouts).is_err());
        Ok(())
    }

    #[test]
    fn remapping_the_three_slots_preserves_vehicle_identity_for_every_donor() -> Result<()> {
        let map = LodMap::body(r#"body_lods = ["base","base","base"]"#)?;
        for (name, mut layout) in donors::all() {
            let original = layout.blocks.clone();
            layout.body_lods(map)?;
            let mut changed = 0;
            for (before, after) in original.iter().zip(&layout.blocks) {
                if before != after {
                    assert_eq!(after.2, 24);
                    assert!(after.3.iter().all(|(_, op)| op == "name"));
                    changed += 1;
                }
            }
            assert_eq!(changed, 1, "{name}");
        }
        Ok(())
    }

    struct Fixture {
        temp: tempfile::TempDir,
        root: PathBuf,
        library: PathBuf,
        store: PathBuf,
    }

    impl Fixture {
        fn folder(&self, name: &str) -> String {
            format!("rebuild-{}", imported_base(name).unwrap())
        }

        fn incoming(&self, name: &str) -> PathBuf {
            self.store.join(self.folder(name)).join("vehicle")
        }

        fn checked(&self, name: &str) -> Result<rebuild::Rebuilt> {
            let checked = verify_rebuilt(&self.root.join(name), &self.incoming(name), name, &layouts())?;
            Ok(rebuild::Rebuilt { name: name.to_owned(), folder: self.folder(name), checked })
        }
    }

    /// Installed vehicles that were converted again but are not replaced yet.
    fn converted_fleet(names: &[&str]) -> Result<Fixture> {
        let temp = tempfile::tempdir()?;
        let stream = temp.path().join("game/mods/stream");
        let root = stream.join("vehicles");
        let library = temp.path().join("app/imports");
        fs::create_dir_all(stream.join("rvr_generated"))?;
        fs::create_dir_all(&root)?;
        let store = rebuild::store(&root)?;
        let fleet = Fixture { temp, root, library, store };
        let mut templates = Fleet::new();
        for name in names {
            let base = imported_base(name)?;
            let src = fleet.library.join(base);
            fs::create_dir_all(&src)?;
            fs::write(src.join(format!("{base}.ytd")), "textures")?;
            fs::write(src.join(format!("{base}.yft")), "model")?;
            write_package(&fleet.root.join(name), name, "old", "")?;
            fs::write(fleet.root.join(name).join(INSTALLED), "12345")?;
            write_package(&fleet.incoming(name), name, "new", &stamp(&src)?)?;
            templates.insert(name.to_string(), "banshee".into());
        }
        fs::write(stream.join("rvr_generated").join(MASTER), "catalog")?;
        fs::write(stream.join("rvr_generated").join(REPORT), serde_json::to_vec(&json!({
            "templates": templates, "addons": templates.keys().collect::<Vec<_>>(), "sha256": digest(b"catalog"),
        }))?)?;
        Ok(fleet)
    }

    fn body(root: &Path, name: &str) -> String {
        fs::read_to_string(root.join(name).join("addon").join(format!("{name}.zft"))).unwrap()
    }

    #[test]
    fn workers_can_share_a_new_prepared_directory() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let prepared = temp.path().join("prepared");
        let start = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    start.wait();
                    dir(&prepared).unwrap();
                });
            }
        });
        assert!(prepared.is_dir());
        let file = prepared.join("file");
        fs::write(&file, "existing")?;
        assert!(dir(&file).is_err());
        Ok(())
    }

    #[test]
    fn batch_rebuild_requires_current_motorcycle_bounds() -> Result<()> {
        let name = "bike_gta5";
        let fleet = converted_fleet(&[name])?;
        let layouts = layouts();
        let store = &fleet.store;
        let manifest = fleet.incoming(name).join("rvr-package.ini");
        let bike = fs::read_to_string(&manifest)?
            .replace("template = banshee", "template = sfb1000")
            .replace(&format!("class = {}", layouts["banshee"].group), "class = motorbikes");
        let installed = Fleet::from([(name.to_string(), "banshee".into())]);
        let stage = || stage_rebuilt(&fleet.root, &fleet.library, store, &fleet.checked(name)?,
            &store.join("stage"), &layouts, &installed);
        fs::write(&manifest, &bike)?;
        assert!(stage().unwrap_err().to_string().contains("Outdated motorcycle"));
        fs::write(&manifest, bike.replace("[files]", &format!("{RIDER}\n[files]")))?;
        assert_eq!(stage()?.0, "sfb1000");
        assert_eq!(body(&fleet.root, name), "old");
        Ok(())
    }

    #[test]
    fn converted_vehicles_are_staged_and_swapped_together() -> Result<()> {
        let names = ["one_gta5", "two_gta5"];
        let fleet = converted_fleet(&names)?;
        let (root, layouts) = (&fleet.root, layouts());
        let store = &fleet.store;
        let installed: Fleet = names.iter().map(|n| (n.to_string(), "banshee".into())).collect();
        let stage = |name: &str, folder: &str| {
            stage_rebuilt(root, &fleet.library, store, &fleet.checked(name)?, &store.join(folder), &layouts, &installed)
        };
        let mut moves = vec![];
        for (i, name) in names.iter().enumerate() {
            let (template, incoming, steps) = stage(name, &i.to_string())?;
            assert_eq!(template, "banshee");
            assert_eq!(incoming, fleet.incoming(name));
            assert!(!fleet.temp.path().join("app/prepared").exists());
            assert_eq!(body(root, name), "old");
            moves.extend(steps);
        }
        moves.push((store.join("missing"), store.join("target")));
        assert!(publish(&moves).is_err());
        assert!(names.iter().all(|n| body(root, n) == "old"));
        assert!(names.iter().all(|n| fleet.incoming(n).is_dir()));
        fs::write(fleet.library.join("one/one.yft"), "edited")?;
        assert_eq!(stage("one_gta5", "2").unwrap_err().to_string(), "Source changed during conversion");
        fs::write(fleet.library.join("one/one.yft"), "model")?;
        moves.pop();
        publish(&moves)?;
        for name in names {
            assert_eq!(body(root, name), "new");
            assert!(!fleet.incoming(name).exists());
            assert_eq!(fs::read_to_string(root.join(name).join(INSTALLED))?, "12345");
        }
        assert!(stage("other_gta5", "3").is_err());
        Ok(())
    }

    #[test]
    fn a_batch_that_cannot_register_leaves_the_vehicles_alone() -> Result<()> {
        let names = ["one_gta5".to_string(), "two_gta5".to_string()];
        let fleet = converted_fleet(&["one_gta5", "two_gta5"])?;
        let missing = fleet.temp.path().join("references");
        let items = [fleet.checked(&names[0])?, fleet.checked(&names[1])?];
        let batch = rebuild_batch(&fleet.root, &fleet.library, &items, &missing, &layouts())?;
        assert!(batch.stopped.is_some());
        assert!(batch.installed.is_empty() && batch.failed.is_empty());
        assert!(names.iter().all(|n| body(&fleet.root, n) == "old"));
        let store = fleet.root.ancestors().nth(2).unwrap().join(".workshop");
        assert_eq!(fs::read_dir(store)?.count(), 3); // Lock and two retryable packages.
        assert!(names.iter().all(|n| fleet.incoming(n).is_dir()));
        let twice = [fleet.checked(&names[0])?, fleet.checked(&names[0])?];
        assert!(rebuild_batch(&fleet.root, &fleet.library, &twice, &missing, &layouts()).is_err());
        Ok(())
    }

    #[test]
    fn rebuilt_files_must_pass_worker_checks_and_remain_unchanged() -> Result<()> {
        let name = "check_gta5";
        let fleet = converted_fleet(&[name])?;
        let active = fleet.root.join(name);
        let incoming = fleet.incoming(name);
        fs::write(active.join("rvr-wheels.txt"), r#"{"use_reference_drawables":true}"#)?;
        fs::write(incoming.join("rvr-wheels.txt"), "{}")?;
        let installed = Fleet::from([(name.to_string(), "banshee".into())]);
        let layouts = layouts();
        let stage = |item| stage_rebuilt(&fleet.root, &fleet.library, &fleet.store, item,
            &fleet.store.join("publish"), &layouts, &installed);
        let mut invalid = fleet.checked(name)?;
        invalid.folder = "rebuild-../escape".into();
        assert!(stage(&invalid).is_err());
        let item = fleet.checked(name)?;
        assert_eq!(read_json(&incoming.join("rvr-wheels.txt"))?["use_reference_drawables"], true);
        let addon = incoming.join("addon/check_gta5.zft");
        fs::write(&addon, "changed after verification")?;
        assert!(stage(&item).unwrap_err().to_string().contains("changed after verification"));
        assert!(fleet.checked(name).err().unwrap().to_string().contains("checksum mismatch"));
        fs::write(&addon, "new")?;
        let item = fleet.checked(name)?;
        fs::write(active.join("addon/check_gta5.zft"), "changed installed model")?;
        assert!(stage(&item).unwrap_err().to_string().contains("changed after verification"));
        assert!(fleet.checked(name).err().unwrap().to_string().contains("checksum mismatch"));
        assert!(!fleet.store.join("publish").exists());
        Ok(())
    }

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
    fn auto_wrap_cache_tracks_runner_and_respects_explicit_modes() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let src = tmp.path().join("source");
        let root = tmp.path().join("mods/stream/vehicles");
        fs::create_dir(&src)?;
        let file = src.join(mods::FILE);
        fs::write(&file, br#"{"WORKSHOP_LIVERY":"body_sign_9"}"#)?;
        let original = stamp_for(&src, &root)?;
        for path in ["plugins/vise-textures.asi", "plugins/vise-luau.asi",
            "data/ttdb/vehicles/ttdb_vehicles_loose_0_1.ttpf"] {
            let file = tmp.path().join(path);
            fs::create_dir_all(file.parent().unwrap())?;
            fs::write(file, [])?;
        }
        assert_ne!(original, stamp_for(&src, &root)?);
        let mut selection = mods::load_selection(&file)?;
        assert!(livery::automatic(&root, &selection));
        for mode in ["fixed", "paintable", "selectable"] {
            selection.insert("WORKSHOP_LIVERY_MODE".into(), mode.into());
            assert!(!livery::automatic(&root, &selection));
        }
        selection.clear();
        assert!(!livery::automatic(&root, &selection));
        selection.insert("WORKSHOP_LIVERY".into(), String::new());
        assert!(!livery::automatic(&root, &selection));
        fs::remove_file(tmp.path().join("plugins/vise-luau.asi"))?;
        assert_eq!(original, stamp_for(&src, &root)?);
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
        assert_eq!(applied, stamp_with(&src, &Settings::default(), Some(&first), &Identifier::default(), &mods::Selection::new(), wheels::Wheels::Own, PaintChoice::Original, false, None, None)?);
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
        assert_eq!(stamp(&src)?, stamp_with(&src, &first, None, &Identifier::default(), &mods::Selection::new(), wheels::Wheels::Own, PaintChoice::Original, false, None, None)?);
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
