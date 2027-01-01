//! Install a complete, pre-registered collection into an empty VISE installation.
//! Registration and handling are shared across vehicles, so never merge partial sets.
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Error, ErrorKind},
    path::{Path, PathBuf},
};

#[path = "../../../shared/vehicle_limit.rs"]
pub mod vehicle_limit;
#[path = "../../../shared/lod.rs"]
pub(crate) mod lod;
use lod::LodMap;
#[path = "../../../shared/vehicle_labels.rs"]
mod vehicle_labels;
#[path = "../../../shared/vehicle_scripts.rs"]
mod vehicle_scripts;
use vehicle_scripts::popups;
use vehicle_scripts::hydraulics;

pub const SUSPECT_EXE: &str = "victory-suspect.exe";
pub const BOGDY_EXE: &str = "victory-amd.exe";
const RUNNERS: &[&str] = &["vodka.exe", "vodka-continued.exe", SUSPECT_EXE, BOGDY_EXE, "darner.exe"];
const LARP_RUNNERS: &[&str] = &["larp.exe", "larp-znver5.exe"];
// Coroq was called Kelvaroq. Both load VISE as a script hook from a folder of its own.
const COROQ_RUNNERS: &[&str] = &["coroq-engine.exe", "kelvaroq-engine.exe"];
const COROQ_HOOK: &str = "vise_kelvaroq_hook.dll";

fn has_runner(folder: &Path) -> bool {
    RUNNERS.iter().chain(LARP_RUNNERS).any(|exe| folder.join(exe).is_file())
}

pub(super) fn valid_runner(folder: &Path) -> bool {
    folder.is_absolute() && (has_runner(folder) || coroq_hook(folder))
}

/// The folder VISE runs from as a Coroq script hook. It holds no runner of its own.
pub(super) fn coroq_hook(folder: &Path) -> bool {
    !has_runner(folder) && folder.join(COROQ_HOOK).is_file()
}

/// The Coroq program folder. The engine sits in its `native` subfolder.
pub(super) fn coroq(folder: &Path) -> bool {
    COROQ_RUNNERS.iter().any(|exe| folder.join("native").join(exe).is_file())
}

// Coroq keeps the absolute path of each script hook in its settings.
fn coroq_vise(settings: &Path) -> Option<PathBuf> {
    json(settings).ok()?["scriptHooks"]
        .as_array()?
        .iter()
        .filter_map(|hook| Path::new(hook.as_str()?).parent())
        .find(|folder| folder.is_absolute() && coroq_hook(folder))
        .map(Path::to_owned)
}

// LarpMoreBetter has a separate launcher. VISE and its stream live beside the game runtime.
pub(super) fn runner_folder(folder: &Path) -> Option<PathBuf> {
    if !folder.is_absolute() {
        return None;
    }
    if folder.join("VIctory-Bogdy-Launcher.exe").is_file() && !has_runner(folder) {
        return bogdy_runner(folder).ok();
    }
    if folder.join("larp-launcher.exe").is_file() {
        let bin = folder.join("bin");
        if LARP_RUNNERS.iter().any(|exe| bin.join(exe).is_file()) {
            return Some(bin);
        }
    }
    if coroq(folder) {
        let name = if folder.join("native").join(COROQ_RUNNERS[0]).is_file() { "Coroq" } else { "Kelvaroq" };
        return coroq_vise(&PathBuf::from(std::env::var_os("APPDATA")?).join(name).join("settings"));
    }
    valid_runner(folder).then(|| folder.to_owned())
}

fn invalid(msg: &str) -> Error {
    Error::new(ErrorKind::InvalidData, msg)
}
fn json(p: &Path) -> io::Result<Value> {
    let bytes = fs::read(p)?;
    Ok(serde_json::from_slice(
        bytes.strip_prefix(&[239, 187, 191]).unwrap_or(&bytes),
    )?)
}

#[allow(dead_code)] // Used by the standalone migration example.
pub fn configured() -> io::Result<PathBuf> {
    vehicles(&detect()?)
}
pub fn detect() -> io::Result<PathBuf> {
    let config =
        PathBuf::from(std::env::var_os("APPDATA").ok_or_else(|| invalid("Missing APPDATA"))?)
            .join("app.skuza.vodka/launcher-config.json");
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    resolve(&config, local.as_deref())
}

fn victory_runner(config: &Path, versions: &Path, exe: &str) -> io::Result<PathBuf> {
    let doc = json(config)?;
    let tag = doc["selected"]
        .as_str()
        .map(str::trim)
        .filter(|s| {
            !s.is_empty()
                && (s.starts_with('v') || exe == BOGDY_EXE)
                && !s.starts_with('.')
                && !s.ends_with('.')
                && s.len() <= 64
                && !s.contains("..")
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        })
        .ok_or_else(|| invalid("Select a version in the VIctory launcher."))?;
    let runner = versions.join(tag);
    plain(versions)?;
    plain(&runner)?;
    if !runner.is_absolute() || !runner.join(exe).is_file() {
        return Err(invalid("Selected VIctory runner missing."));
    }
    Ok(runner)
}

fn bogdy_runner(launcher: &Path) -> io::Result<PathBuf> {
    plain(launcher)?;
    victory_runner(&launcher.join("config.json"), &launcher.join("versions"), BOGDY_EXE)
}

fn resolve(config: &Path, local: Option<&Path>) -> io::Result<PathBuf> {
    if config
        .with_extension("json.before-launch-vise-cars")
        .try_exists()?
    {
        return Err(invalid("Finish the temporary VISE launcher session first."));
    }
    // Never switch an existing VODKA installation to another runner on a config error.
    if !config.try_exists()? {
        let local = local.ok_or_else(|| invalid("Missing LOCALAPPDATA"))?;
        let suspect = local.join("VIctorySuspect");
        let config = suspect.join("launcher/config.json");
        if config.try_exists()? {
            return victory_runner(&config, &suspect.join("versions"), SUSPECT_EXE);
        }
        return bogdy_runner(&local.join("VIctoryBogdy/launcher"));
    }
    let doc = json(config)?;
    let exe = PathBuf::from(
        doc["paths"]["larpExe"]
            .as_str()
            .ok_or_else(|| invalid("Select a VODKA runner in the launcher."))?,
    );
    if !exe.is_absolute() || !exe.is_file() {
        return Err(invalid("VODKA runner missing."));
    }
    let runner = exe.parent().ok_or_else(|| invalid("Invalid runner path"))?;
    if exe.file_name().is_some_and(|name| name.eq_ignore_ascii_case("larp-launcher.exe")) {
        return runner_folder(runner).ok_or_else(|| invalid("LarpMoreBetter runtime missing."));
    }
    if exe.file_name().is_some_and(|name| name.eq_ignore_ascii_case("VIctory-Bogdy-Launcher.exe")) {
        if runner.join("config.json").try_exists()? {
            return bogdy_runner(runner);
        }
        let local = local.ok_or_else(|| invalid("Missing LOCALAPPDATA"))?;
        return bogdy_runner(&local.join("VIctoryBogdy/launcher"));
    }
    Ok(runner.to_owned())
}
pub fn vehicles(runner: &Path) -> io::Result<PathBuf> {
    if !runner.join("plugins/vise-vfs.asi").is_file() || !runner.join("vise_core.dll").is_file() {
        return Err(invalid(
            "Install VISE with vise-vfs beside the configured runner.",
        ));
    }
    Ok(runner.join("mods/stream/vehicles"))
}
pub(super) fn plain(p: &Path) -> io::Result<()> {
    let m = fs::symlink_metadata(p)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err(invalid("Linked paths are unsupported."));
        }
    }
    if m.is_symlink() {
        return Err(invalid("Linked paths are unsupported."));
    }
    Ok(())
}
fn mkdir(p: &Path) -> io::Result<()> {
    if !p.try_exists()? {
        fs::create_dir(p)?;
    }
    plain(p)
}
pub fn initialize(root: &Path) -> io::Result<()> {
    let stream = root
        .parent()
        .ok_or_else(|| invalid("Missing stream path"))?;
    mkdir(
        stream
            .parent()
            .ok_or_else(|| invalid("Missing mods path"))?,
    )?;
    mkdir(stream)?;
    mkdir(root)
}
fn hash(p: &Path) -> io::Result<Vec<u8>> {
    let mut h = Sha256::new();
    let mut file = fs::File::open(p)?;
    let mut buf = vec![0u8; 128 * 1024];
    loop {
        let n = io::Read::read(&mut file, &mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().to_vec())
}
fn check(p: &Path, expected: &Value) -> io::Result<()> {
    let actual: String = hash(p)?.iter().map(|b| format!("{b:02x}")).collect();
    if expected.as_str() != Some(&actual) {
        return Err(invalid(&format!("Checksum mismatch for {}", p.display())));
    }
    Ok(())
}
fn copy_file(src: &Path, dst: &Path) -> io::Result<()> {
    plain(src)?;
    if !src.is_file() || dst.try_exists()? {
        return Err(invalid("Unexpected collection file"));
    }
    fs::copy(src, dst)?;
    if hash(src)? != hash(dst)? {
        return Err(invalid("Copy verification failed"));
    }
    Ok(())
}
const MASTER: &str = "stream/rvr_generated/lights_and_vehicleinfo.zmt";
const REPORT: &str = "stream/rvr_generated/rvr-generated.txt";
const VEHICLE_LAYOUTS: &str = "stream/rvr_generated/vw_layout_tj80oia.zmt";
const VEHICLE_ENTRIES: &str = "stream/rvr_generated/vw_entry_w3imx9a.zmt";
const WINDOW_AUDIO: &str = "audio/config/game_common.dat581.rel";
const WINDOW_SETS: &str = "platform/anim/rig_sets/rig_sets.zmt";
const WINDOW_RIGS: &str = "stream/rvr_generated/addon/vw_window@custom.zrd";
const HANDLING: &str = "platform/data/vehiclehandling.zmt";
fn stage(src: &Path, tmp: &Path, mods: &Path) -> io::Result<usize> {
    for d in ["stream", "stream/vehicles", "stream/rvr_generated"] {
        plain(&src.join(d))?;
        fs::create_dir(tmp.join(d))?;
    }
    copy_file(&src.join(REPORT), &tmp.join(REPORT))?;
    let info = json(&tmp.join(REPORT))?;
    if let Some(files) = info.get("native_engine_files") {
        let key = "game_common.dat581.rel";
        if !files.as_object().is_some_and(|m| m.len()==1 && m.contains_key(key)) {
            return Err(invalid("Experimental native engine packages must be rebuilt from their original archives."));
        }
        for dir in ["audio", "audio/config"] {
            plain(&src.join(dir))?;
            fs::create_dir(tmp.join(dir))?;
        }
        copy_file(&src.join(WINDOW_AUDIO), &tmp.join(WINDOW_AUDIO))?;
        check(&tmp.join(WINDOW_AUDIO), &files[key])?;
    }
    let names = info["addons"]
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or_else(|| invalid("Missing vehicle list"))?;
    vehicle_limit::check_install(mods, 0, names.len()).map_err(|msg| invalid(&msg))?;
    copy_file(&src.join(MASTER), &tmp.join(MASTER))?;
    check(&tmp.join(MASTER), &info["sha256"])?;
    if let Some(sum) = info.get("layout_stream_sha256") {
        copy_file(&src.join(VEHICLE_LAYOUTS), &tmp.join(VEHICLE_LAYOUTS))?;
        check(&tmp.join(VEHICLE_LAYOUTS), sum)?;
        if let Some(entries) = info.get("entry_stream_sha256") {
            copy_file(&src.join(VEHICLE_ENTRIES), &tmp.join(VEHICLE_ENTRIES))?;
            check(&tmp.join(VEHICLE_ENTRIES), entries)?;
        }
    } else if info.get("transport_sha256").is_some() {
        return Err(invalid("Rebuild the aircraft in Workshop before migrating its legacy layout."));
    }
    if let Some(windows) = info.get("windows") {
        for dir in ["platform", "platform/anim", "platform/anim/rig_sets"] {
            plain(&src.join(dir))?;
        }
        fs::create_dir_all(tmp.join("platform/anim/rig_sets"))?;
        plain(&src.join("stream/rvr_generated/addon"))?;
        fs::create_dir(tmp.join("stream/rvr_generated/addon"))?;
        for (file, key) in [(WINDOW_SETS, "sets"), (WINDOW_RIGS, "rigs")] {
            copy_file(&src.join(file), &tmp.join(file))?;
            check(&tmp.join(file), &windows[key])?;
        }
    }
    if info.get("vtol").is_some() {
        plain(&src.join("platform"))?;
        plain(&src.join("platform/data"))?;
        fs::create_dir_all(tmp.join("platform/data"))?;
        copy_file(&src.join(HANDLING), &tmp.join(HANDLING))?;
        check(&tmp.join(HANDLING), &info["vtol"]["sha256"])?;
    }
    let mut popup_models = Vec::new();
    let mut hydraulics_models: Vec<String> = Vec::new();
    let mut clean_models = Vec::new();
    for id in names {
        let name = id
            .as_str()
            .filter(|n| safe_name(n))
            .ok_or_else(|| invalid("Invalid model name"))?;
        let rel = Path::new("stream/vehicles").join(name);
        let dir = src.join(&rel);
        plain(&dir)?;
        plain(&dir.join("addon"))?;
        let out = tmp.join(&rel);
        fs::create_dir(&out)?;
        fs::create_dir(out.join("addon"))?;
        for f in [
            "rvr-package.ini",
            "rvr-delta.txt",
            "rvr-ground.txt",
            "rvr-native-handling.txt",
            "rvr-pilot.txt",
            "rvr-vtol.txt",
            "rvr-weapon.txt",
            "rvr-wheels.txt",
            "rvr-identifier.json",
        ] {
            if dir.join(f).try_exists()? {
                copy_file(&dir.join(f), &out.join(f))?;
            }
        }
        if name == super::time_machine::MODEL && dir.join(super::time_machine::PACK).try_exists()? {
            let audio = super::time_machine::read_pack(&dir.join(super::time_machine::PACK))?;
            fs::write(out.join(super::time_machine::PACK), audio)?;
        }
        let ini = fs::read_to_string(out.join("rvr-package.ini"))?;
        let lods = LodMap::body(&ini).map_err(invalid)?;
        if info["records"][name]["clean_spawn"] == true {
            clean_models.push(name);
        }
        let popup = popups::enabled(&ini);
        let door = popups::door(&ini);
        let has_roof = ini.lines().take_while(|s| s.trim() != "[files]").any(|s| s.trim() == "roof = convertible");
        if popup && (door || has_roof) {
            return Err(invalid("Conflicting headlight controllers"));
        }
        if popup || door {
            if popup && !ini.lines().take_while(|s| s.trim() != "[files]").any(|s|matches!(s.trim(), "roof = fixed" | "roof = open")) {
                return Err(invalid("Pop-up headlights need an unused roof controller"));
            }
            popup_models.push((name, door));
        }
        let has_hydraulics = ini.lines().take_while(|s| s.trim() != "[files]")
            .any(|s| s.trim() == "hydraulics = true");
        if has_hydraulics {
            hydraulics_models.push(name.to_string());
        }
        let mut animation = false;
        let mut section = "";
        let mut identity = false;
        let mut supported = false;
        let mut converted = false;
        for (group, file) in [("ground", "rvr-ground.txt"), ("profiles", "rvr-vtol.txt")] {
            if let Some(expected) = info["vtol"][group].get(name) {
                check(&out.join(file), expected)?;
            }
        }
        for line in ini.lines().map(str::trim) {
            if line.starts_with('[') {
                section = line;
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let (k, v) = (k.trim(), v.trim());
            match (section, k) {
                ("[package]", "name") => identity = v == name,
                ("[package]", "title_build") => supported = v == "1.0.2.1",
                ("[package]", "converter") => converted = v == "rageconv",
                ("[files]", _) => {
                    let (stem, ext) = k
                        .rsplit_once('.')
                        .ok_or_else(|| invalid("Invalid package file"))?;
                    if (popup || (door && has_roof)) && ext == "zcd" && stem == format!("va_{name}") {
                        animation = true;
                    } else if !safe_name(stem) || !stem.starts_with(name) || !matches!(ext, "zft" | "zmt") {
                        return Err(invalid("Unexpected add-on resource"));
                    }
                    if ext == "zft" && !stem.strip_prefix(name).is_some_and(|s| lods.slots().contains(&s)) {
                        return Err(invalid("Unexpected body resource"));
                    }
                    let file = rel.join("addon").join(k);
                    if mods.join(&file).to_string_lossy().len() > 250 {
                        return Err(invalid("VISE path too long"));
                    }
                    copy_file(&src.join(&file), &tmp.join(&file))?;
                    check(&tmp.join(&file), &Value::from(v))?;
                }
                ("[delta]", "sha256") => check(&out.join("rvr-delta.txt"), &Value::from(v))?,
                _ => {}
            }
        }
        if (popup || (door && has_roof)) && !animation {
            return Err(invalid("Missing pop-up headlight animation"));
        }
        if !identity || !supported || !converted {
            return Err(invalid("Package name mismatch"));
        }
        for file in lods.physical().map(|s| format!("{name}{s}.zft"))
            .chain(std::iter::once(format!("{name}_vehicleinfostr.zmt"))) {
            if !out.join("addon").join(file).is_file() {
                return Err(invalid("Incomplete package"));
            }
        }
        // The converter's names for a car's own wheels (`stems` in its package/wheels.rs).
        let wheel_file = out.join("rvr-wheels.txt");
        let wheels = if wheel_file.is_file() { json(&wheel_file)? } else { Value::Null };
        for stem in [
            format!("rim_{name}"),
            format!("tyre_{name}"),
            format!("rim_{name}_rear"),
            format!("tyre_{name}_rear"),
        ] {
            let resource = &wheels["resources"][&stem];
            for suffix in LodMap::wheel(resource).map_err(invalid)?.physical() {
                let part = format!("{stem}{suffix}.zdr");
                let file = rel.join("addon").join(&part);
                if !resource.is_null() || src.join(&file).try_exists()? {
                    if mods.join(&file).to_string_lossy().len() > 250 {
                        return Err(invalid("VISE path too long"));
                    }
                    copy_file(&src.join(&file), &tmp.join(&file))?;
                    if !resource.is_null() {
                        check(&tmp.join(&file), &wheels["hashes"][&part])?;
                    }
                }
            }
        }
        if fs::read_dir(dir.join("addon"))?.count() != fs::read_dir(out.join("addon"))?.count() {
            return Err(invalid("Unsupported extra resources in add-on"));
        }
    }
    let count = names.len();
    let has_popups = !popup_models.is_empty();
    if has_popups != info.get("popup_script_sha256").is_some() {
        return Err(invalid("Inconsistent pop-up headlight registration"));
    }
    let has_cleanup = !clean_models.is_empty();
    if has_cleanup != info.get(vehicle_scripts::CLEAN_DIGEST).is_some() {
        return Err(invalid("Inconsistent spawn cleanup registration"));
    }
    let has_hydraulics = !hydraulics_models.is_empty();
    if has_hydraulics != info.get("hydraulics_script_sha256").is_some() {
        return Err(invalid("Inconsistent hydraulics registration"));
    }
    if has_popups || has_cleanup || has_hydraulics {
        // Never import executable scripts from a collection. Record the digest
        // of the local controller so future upgrades can check ownership.
        let clean = has_cleanup.then(|| vehicle_scripts::clean_spawn(&clean_models)).transpose()?;
        let popup = has_popups.then(|| popups::controller(&popup_models)).transpose()?;
        let names: Vec<&str> = hydraulics_models.iter().map(String::as_str).collect();
        let hydraulics = has_hydraulics.then(|| hydraulics::controller(&names)).transpose()?;
        let mut updated = info;
        for (file, key, script) in [
            (popups::SCRIPT, "popup_script_sha256", popup),
            (hydraulics::SCRIPT, "hydraulics_script_sha256", hydraulics),
            (vehicle_scripts::CLEAN_SCRIPT, vehicle_scripts::CLEAN_DIGEST, clean),
        ] {
            let Some(script) = script else { continue };
            fs::write(tmp.join(file), &script)?;
            let sum: String = Sha256::digest(script.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
            updated[key] = Value::from(sum);
        }
        fs::write(tmp.join(REPORT), serde_json::to_vec_pretty(&updated).map_err(|_| invalid("Invalid registration"))?)?;
    }
    Ok(count)
}
fn safe_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 150
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}
fn empty(stream: &Path) -> io::Result<()> {
    for entry in fs::read_dir(stream)? {
        let p = entry?.path();
        plain(&p)?;
        if p.is_file() && p.file_name().unwrap().eq_ignore_ascii_case("README.txt") {
            continue;
        }
        if p == stream.join("vehicles") && fs::read_dir(&p)?.next().is_none() {
            continue;
        }
        return Err(invalid(
            "Existing stream files found. Collection install requires an empty VISE stream folder.",
        ));
    }
    Ok(())
}
#[allow(dead_code)] // Used by the standalone migration example.
pub fn install(src: &Path, root: &Path) -> io::Result<usize> {
    if configured()? != root {
        return Err(invalid("Launcher target changed. Refresh Workshop."));
    }
    install_selected(src, root)
}
#[cfg(any(windows, test))]
fn runner_process(name: &str) -> bool {
    RUNNERS.iter().chain(LARP_RUNNERS).chain(COROQ_RUNNERS)
        .any(|exe| name.eq_ignore_ascii_case(exe))
}

pub fn ensure_game_closed() -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let list = std::process::Command::new(
            PathBuf::from(
                std::env::var_os("SystemRoot").ok_or_else(|| invalid("Missing Windows folder"))?,
            )
            .join("System32/tasklist.exe"),
        )
        .args(["/fo", "csv", "/nh"])
        .creation_flags(0x08000000)
        .output()?;
        if !list.status.success()
            || String::from_utf8_lossy(&list.stdout)
                .lines()
                .any(|l| runner_process(l.split('"').nth(1).unwrap_or("")))
        {
            return Err(invalid("Close the game before continuing."));
        }
    }
    Ok(())
}
pub fn install_selected(src: &Path, root: &Path) -> io::Result<usize> {
    ensure_game_closed()?;
    publish(src, root)
}
fn publish(src: &Path, root: &Path) -> io::Result<usize> {
    initialize(root)?;
    let stream = root.parent().unwrap();
    let mods = stream.parent().unwrap();
    empty(stream)?;
    let temp = tempfile::tempdir_in(mods)?;
    let tmp = temp.path();
    let n = stage(src, tmp, mods)?;
    let mut paths = Vec::new();
    let car = tmp.join("stream/vehicles").join(super::time_machine::MODEL);
    if car.is_dir() {
        super::time_machine::stage(mods, tmp, Some(&car), &mut paths)?;
    }
    let report = json(&tmp.join(REPORT))?;
    for file in [popups::SCRIPT, hydraulics::SCRIPT, vehicle_scripts::CLEAN_SCRIPT] {
        if !tmp.join(file).is_file() { continue; }
        let scripts = mods.parent().ok_or_else(|| invalid("Missing VISE folder"))?.join("scripts");
        mkdir(&scripts)?;
        let dest = scripts.join(file);
        if dest.try_exists()? {
            return Err(invalid("A Workshop controller already exists in VISE."));
        }
        paths.push((tmp.join(file), dest));
    }
    if let Some(labels) = report.get("vehicle_labels") {
        let labels = serde_json::from_value(labels.clone()).map_err(|_| invalid("Invalid vehicle labels"))?;
        let text = vehicle_labels::script(&labels).map_err(invalid)?;
        let scripts = mods.parent().ok_or_else(|| invalid("Missing VISE folder"))?.join("scripts");
        mkdir(&scripts)?;
        let dest = scripts.join(vehicle_labels::SCRIPT);
        if dest.try_exists()? {
            return Err(invalid("An identifier script already exists in VISE."));
        }
        // Keep the actual destination outside mods. Roll it back if the
        // subsequent stream or handling publication fails.
        fs::write(tmp.join(vehicle_labels::SCRIPT), text)?;
        paths.push((tmp.join(vehicle_labels::SCRIPT), dest));
    }
    if tmp.join(WINDOW_AUDIO).is_file() {
        mkdir(&mods.join("audio"))?;
        mkdir(&mods.join("audio/config"))?;
        if mods.join(WINDOW_AUDIO).try_exists()? {
            return Err(invalid("Existing vehicle audio configuration found."));
        }
        paths.push((tmp.join(WINDOW_AUDIO), mods.join(WINDOW_AUDIO)));
    }
    if tmp.join(WINDOW_SETS).is_file() {
        for dir in ["platform", "platform/anim", "platform/anim/rig_sets"] {
            mkdir(&mods.join(dir))?;
        }
        if mods.join(WINDOW_SETS).try_exists()? {
            return Err(invalid("Existing rig set file found."));
        }
        paths.push((tmp.join(WINDOW_SETS), mods.join(WINDOW_SETS)));
    }
    if tmp.join(HANDLING).is_file() {
        mkdir(&mods.join("platform"))?;
        mkdir(&mods.join("platform/data"))?;
        if mods.join(HANDLING).try_exists()? {
            return Err(invalid("Existing handling file found."));
        }
        paths.push((tmp.join(HANDLING), mods.join(HANDLING)));
    }
    for e in fs::read_dir(tmp.join("stream/vehicles"))? {
        let rel = Path::new("stream/vehicles").join(e?.file_name());
        paths.push((tmp.join(&rel), mods.join(rel)));
    }
    paths.push((tmp.join("stream/rvr_generated"), mods.join("stream/rvr_generated")));
    empty(stream)?;
    vehicle_limit::check_install(mods, 0, n).map_err(|msg| invalid(&msg))?;
    for (i, (src, dst)) in paths.iter().enumerate() {
        if let Err(e) = fs::rename(src, dst) {
            for (prev, published) in paths[..i].iter().rev() {
                fs::rename(published, prev)?
            }
            return Err(e);
        }
    }
    Ok(n)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detects_runner_and_refuses_temporary_override() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path();
        fs::create_dir(p.join("plugins")).unwrap();
        for f in ["vodka.exe", "vise_core.dll", "plugins/vise-vfs.asi"] {
            fs::write(p.join(f), "").unwrap()
        }
        let c = p.join("launcher-config.json");
        fs::write(
            &c,
            serde_json::json!({"paths":{"larpExe":p.join("vodka.exe")}}).to_string(),
        )
        .unwrap();
        assert_eq!(resolve(&c, None).unwrap(), p);
        fs::write(c.with_extension("json.before-launch-vise-cars"), "").unwrap();
        assert!(resolve(&c, None).is_err());
    }
    #[test]
    fn detects_only_the_selected_suspect_engine() {
        let t = tempfile::tempdir().unwrap();
        let local = t.path();
        let vodka = local.join("launcher-config.json");
        let home = local.join("VIctorySuspect");
        let selected = home.join("versions/v1.0.1-local");
        fs::create_dir_all(&selected).unwrap();
        fs::create_dir(home.join("launcher")).unwrap();
        let config = home.join("launcher/config.json");
        fs::write(&config, r#"{"selected":"v1.0.1-local"}"#).unwrap();
        fs::write(selected.join("VIctory-Suspect-Launcher.exe"), "").unwrap();
        assert!(resolve(&vodka, Some(local)).is_err());
        fs::write(selected.join("victory-suspect.exe"), "").unwrap();
        assert_eq!(resolve(&vodka, Some(local)).unwrap(), selected);
        fs::write(&vodka, "{}").unwrap();
        assert!(resolve(&vodka, Some(local)).is_err());
        fs::remove_file(&vodka).unwrap();
        fs::write(&config, r#"{"selected":"v2.0"}"#).unwrap();
        assert!(resolve(&vodka, Some(local)).is_err());
        fs::write(&config, r#"{"selected":"v1.0.1-local/../v1.0.1-local"}"#).unwrap();
        assert!(resolve(&vodka, Some(local)).is_err());
    }

    #[test]
    fn detects_only_the_selected_bogdy_engine() {
        let t = tempfile::tempdir().unwrap();
        let local = t.path();
        let vodka = local.join("launcher-config.json");
        let launcher = local.join("VIctoryBogdy/launcher");
        let selected = launcher.join("versions/v3.4.1");
        fs::create_dir_all(&selected).unwrap();
        let config = launcher.join("config.json");
        fs::write(&config, r#"{"selected":"v3.4.1"}"#).unwrap();
        fs::write(launcher.join("VIctory-Bogdy-Launcher.exe"), "").unwrap();
        assert!(resolve(&vodka, Some(local)).is_err());
        fs::write(selected.join("victory-amd.exe"), "").unwrap();
        assert_eq!(resolve(&vodka, Some(local)).unwrap(), selected);
        assert_eq!(runner_folder(&launcher).unwrap(), selected);
        fs::write(
            &vodka,
            serde_json::json!({"paths":{"larpExe":launcher.join("VIctory-Bogdy-Launcher.exe")}}).to_string(),
        ).unwrap();
        assert_eq!(resolve(&vodka, Some(local)).unwrap(), selected);
        fs::write(&config, r#"{"selected":"v3.4.1/../v3.4.1"}"#).unwrap();
        assert!(resolve(&vodka, Some(local)).is_err());
        assert!(runner_folder(&launcher).is_none());
    }

    #[test]
    fn only_game_runners_block_installation() {
        for name in [
            "vodka.exe", "VODKA.EXE", "Vodka-Continued.EXE", "VIctory-Suspect.exe", "VICTORY-AMD.EXE",
            "Darner.exe", "larp.exe", "LARP-ZNVER5.EXE", "Coroq-Engine.exe", "kelvaroq-engine.exe",
        ] {
            assert!(runner_process(name), "{name}");
        }
        for name in [
            "vodka-launcher.exe",
            "vodka-continued-launcher.exe",
            "vodka-continued-helper.exe",
            "larp-launcher.exe",
            "larp-helper.exe",
            "Coroq.exe",
            "coroq-desktop.exe",
            "coroq-watch.exe",
            "VIctory-Suspect-Launcher.exe",
            "VIctory-Bogdy-Launcher.exe",
            "victory-suspect-helper.exe",
        ] {
            assert!(!runner_process(name), "{name}");
        }
    }

    #[test]
    fn coroq_uses_the_vise_folder_from_its_script_hooks() {
        let t = tempfile::tempdir().unwrap();
        let settings = t.path().join("settings");
        let vise = t.path().join("VISE-Hook");
        let other = t.path().join("other");
        let hooks = |list: &[PathBuf]| {
            fs::write(&settings, serde_json::json!({"scriptHooks":list}).to_string()).unwrap()
        };
        assert!(coroq_vise(&settings).is_none());
        hooks(&[other.join("shvi_core.dll"), vise.join(COROQ_HOOK)]);
        assert!(coroq_vise(&settings).is_none());
        for folder in [&vise, &other] {
            fs::create_dir(folder).unwrap();
        }
        fs::write(other.join("shvi_core.dll"), "").unwrap();
        fs::write(vise.join(COROQ_HOOK), "").unwrap();
        assert_eq!(coroq_vise(&settings).as_ref(), Some(&vise));
        assert_eq!(runner_folder(&vise).as_ref(), Some(&vise));
        hooks(&[other.join("shvi_core.dll")]);
        assert!(coroq_vise(&settings).is_none());
        fs::write(&settings, r#"{"scriptHooks":null}"#).unwrap();
        assert!(coroq_vise(&settings).is_none());
        // A stray hook beside another runner does not make it a Coroq folder.
        fs::write(vise.join("vodka.exe"), "").unwrap();
        assert!(valid_runner(&vise) && !coroq_hook(&vise));
    }

    #[test]
    fn protects_existing_stream() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("mods/stream/vehicles");
        initialize(&p).unwrap();
        fs::write(p.join("keep"), "original").unwrap();
        assert!(publish(t.path(), &p)
            .unwrap_err()
            .to_string()
            .contains("Existing stream"));
        assert_eq!(fs::read(p.join("keep")).unwrap(), b"original");
    }

    #[test]
    fn collection_limit_precedes_resource_validation() {
        let temp = tempfile::tempdir().unwrap();
        let src = temp.path().join("source");
        let root = temp.path().join("runner/mods/stream/vehicles");
        fs::create_dir(temp.path().join("runner")).unwrap();
        fs::create_dir_all(src.join("stream/vehicles")).unwrap();
        fs::create_dir_all(src.join("stream/rvr_generated")).unwrap();
        let names: Vec<_> = (0..24).map(|i| format!("demo{i}")).collect();
        fs::write(src.join(REPORT), serde_json::json!({"addons":names}).to_string()).unwrap();
        let error = publish(&src, &root).unwrap_err();
        assert_eq!(error.to_string(), vehicle_limit::Gameconfig::Missing.warning());
        assert!(!root.parent().unwrap().join("rvr_generated").exists());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    }

    #[test]
    #[ignore = "requires WORKSHOP_TEST_GAMECONFIG, an original 1.0.2.1 export"]
    fn large_collection_requires_the_destination_override() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let src = temp.path().join("source/mods");
        let mods = temp.path().join("runner/mods");
        let root = mods.join("stream/vehicles");
        fs::create_dir_all(&root)?;
        fs::create_dir_all(src.join("stream/rvr_generated"))?;
        fs::write(src.join(MASTER), b"demo")?;
        let sum: String = hash(&src.join(MASTER))?.iter().map(|b| format!("{b:02x}")).collect();
        let names: Vec<_> = (0..24).map(|i| format!("demo{i}_gta5")).collect();
        for name in &names {
            let dir = src.join("stream/vehicles").join(name);
            fs::create_dir_all(dir.join("addon"))?;
            let mut ini = format!("[package]\nname={name}\nconverter=rageconv\ntitle_build=1.0.2.1\n[files]\n");
            for suffix in [".zft", "_hi.zft", "_mid.zft", "_vehicleinfostr.zmt"] {
                fs::write(dir.join(format!("addon/{name}{suffix}")), b"demo")?;
                ini.push_str(&format!("{name}{suffix}={sum}\n"));
            }
            fs::write(dir.join("rvr-package.ini"), ini)?;
        }
        fs::write(src.join(REPORT), serde_json::json!({"addons":names,"sha256":sum}).to_string())?;
        let export = PathBuf::from(std::env::var_os("WORKSHOP_TEST_GAMECONFIG").unwrap());
        vehicle_limit::install(&src, &export)?;
        assert!(publish(&src, &root).is_err());
        assert_eq!(fs::read_dir(&root)?.count(), 0);
        vehicle_limit::install(&mods, &export)?;
        assert_eq!(publish(&src, &root)?, 24);
        assert_eq!(fs::read_dir(root)?.count(), 24);
        Ok(())
    }

    #[test]
    fn imports_hydraulics_packages_but_generates_the_controller_locally() {
        let temp = tempfile::tempdir().unwrap();
        let src = temp.path().join("source");
        let runner = temp.path().join("runner");
        let root = runner.join("mods/stream/vehicles");
        let name = "low_gta5";
        let model = src.join("stream/vehicles").join(name);
        fs::create_dir(&runner).unwrap();
        fs::create_dir_all(model.join("addon")).unwrap();
        fs::create_dir_all(src.join("stream/rvr_generated")).unwrap();
        fs::write(src.join(MASTER), b"demo").unwrap();
        let sum: String = hash(&src.join(MASTER)).unwrap().iter().map(|b| format!("{b:02x}")).collect();
        fs::write(src.join(REPORT), serde_json::json!({
            "addons":[name], "sha256":sum, "hydraulics_script_sha256":"old"
        }).to_string()).unwrap();
        let mut ini = format!("[package]\nname={name}\nconverter=rageconv\ntitle_build=1.0.2.1\nhydraulics = true\n[files]\n");
        for file in [format!("{name}.zft"), format!("{name}_hi.zft"), format!("{name}_mid.zft"),
                     format!("{name}_vehicleinfostr.zmt")] {
            fs::write(model.join("addon").join(&file), b"demo").unwrap();
            ini.push_str(&format!("{file}={sum}\n"));
        }
        fs::write(model.join("rvr-package.ini"), ini).unwrap();
        fs::write(src.join(hydraulics::SCRIPT), "foreign").unwrap();
        assert_eq!(publish(&src, &root).unwrap(), 1);
        let script = runner.join("scripts").join(hydraulics::SCRIPT);
        assert_eq!(fs::read_to_string(&script).unwrap(), hydraulics::controller(&[name]).unwrap());
        let info = json(&runner.join("mods").join(REPORT)).unwrap();
        check(&script, &info["hydraulics_script_sha256"]).unwrap();
    }

    #[test]
    fn imports_popup_packages_but_generates_the_controller_locally() {
        check_popup_package("fixed", false);
        check_popup_package("open", true);
        check_popup_package("convertible", true);
    }

    fn check_popup_package(roof: &str, door: bool) {
        let temp = tempfile::tempdir().unwrap();
        let src = temp.path().join("source");
        let runner = temp.path().join("runner");
        let root = runner.join("mods/stream/vehicles");
        let name = "example_gta5";
        let model = src.join("stream/vehicles").join(name);
        fs::create_dir(&runner).unwrap();
        fs::create_dir_all(model.join("addon")).unwrap();
        fs::create_dir_all(src.join("stream/rvr_generated")).unwrap();
        fs::write(src.join(MASTER), b"demo").unwrap();
        let sum: String = hash(&src.join(MASTER)).unwrap().iter().map(|b| format!("{b:02x}")).collect();
        fs::write(src.join(REPORT), serde_json::json!({
            "addons":[name], "sha256":sum, "popup_script_sha256":"old",
            "records":{(name):{"clean_spawn":true}}, "clean_spawn_script_sha256":"old"
        }).to_string()).unwrap();
        let mode = if door { "door_dside_r" } else { "true" };
        let clip = !door || roof == "convertible";
        let mut ini = format!("[package]\nname={name}\nconverter=rageconv\ntitle_build=1.0.2.1\nroof = {roof}\npopup_headlights = {mode}\n[files]\n");
        for file in [format!("{name}.zft"), format!("{name}_hi.zft"), format!("{name}_mid.zft"),
                     format!("{name}_vehicleinfostr.zmt"), format!("va_{name}.zcd")] {
            if !clip && file.ends_with(".zcd") { continue; }
            fs::write(model.join("addon").join(&file), b"demo").unwrap();
            ini.push_str(&format!("{file}={sum}\n"));
        }
        fs::write(model.join("rvr-package.ini"), ini).unwrap();
        fs::write(src.join(popups::SCRIPT), "foreign").unwrap();
        fs::write(src.join(vehicle_scripts::CLEAN_SCRIPT), "foreign").unwrap();
        assert_eq!(publish(&src, &root).unwrap(), 1);
        assert_eq!(root.join(name).join(format!("addon/va_{name}.zcd")).is_file(), clip);
        let script = runner.join("scripts").join(popups::SCRIPT);
        assert_eq!(fs::read_to_string(&script).unwrap(), popups::controller(&[(name, door)]).unwrap());
        let info = json(&runner.join("mods").join(REPORT)).unwrap();
        check(&script, &info["popup_script_sha256"]).unwrap();
        let clean = runner.join("scripts").join(vehicle_scripts::CLEAN_SCRIPT);
        assert_eq!(fs::read_to_string(&clean).unwrap(), vehicle_scripts::clean_spawn(&[name]).unwrap());
        check(&clean, &info[vehicle_scripts::CLEAN_DIGEST]).unwrap();
    }

    #[test]
    fn collection_import_checks_shared_bodies_and_wheels_once() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let src = temp.path().join("source");
        let root = temp.path().join("runner/mods/stream/vehicles");
        fs::create_dir(temp.path().join("runner"))?;
        let model = src.join("stream/vehicles/demo");
        fs::create_dir_all(model.join("addon"))?;
        fs::create_dir_all(src.join("stream/rvr_generated"))?;
        fs::write(src.join(MASTER), b"demo")?;
        let sum: String = hash(&src.join(MASTER))?.iter().map(|b| format!("{b:02x}")).collect();
        fs::write(src.join(REPORT), serde_json::json!({"addons":["demo"],"sha256":sum}).to_string())?;
        let ini = format!("[package]\nname=demo\nconverter=rageconv\ntitle_build=1.0.2.1\n\
            body_lods=[\"hi\",\"hi\",\"hi\"]\n[files]\ndemo_hi.zft={sum}\ndemo_vehicleinfostr.zmt={sum}\n");
        fs::write(model.join("rvr-package.ini"), ini)?;
        for file in ["demo_hi.zft", "demo_vehicleinfostr.zmt"] {
            fs::write(model.join("addon").join(file), b"demo")?;
        }
        fs::write(model.join("rvr-wheels.txt"), serde_json::json!({
            "resources":{"rim_demo":{"lods":["base","base","base"]}},
            "hashes":{"rim_demo.zdr":sum}
        }).to_string())?;
        assert!(publish(&src, &root).is_err());
        fs::write(model.join("addon/rim_demo.zdr"), b"bad")?;
        assert!(publish(&src, &root).is_err());
        fs::write(model.join("addon/rim_demo.zdr"), b"demo")?;
        assert_eq!(publish(&src, &root)?, 1);
        assert_eq!(fs::read_dir(root.join("demo/addon"))?.count(), 3);
        Ok(())
    }

    #[test]
    fn stages_a_whole_collection_before_publishing() {
        let temp = tempfile::tempdir().unwrap();
        let src = temp.path().join("source");
        let root = temp.path().join("runner/mods/stream/vehicles");
        fs::create_dir(temp.path().join("runner")).unwrap();
        let model = src.join("stream/vehicles/demo");
        fs::create_dir_all(model.join("addon")).unwrap();
        fs::create_dir_all(src.join("stream/rvr_generated")).unwrap();
        fs::write(src.join(MASTER), b"demo").unwrap();
        let sum: String = hash(&src.join(MASTER))
            .unwrap()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        fs::write(src.join(VEHICLE_LAYOUTS), b"demo").unwrap();
        fs::write(src.join(VEHICLE_ENTRIES), b"demo").unwrap();
        fs::write(
            src.join(REPORT),
            serde_json::json!({"addons":["demo"],"sha256":sum,"layout_stream_sha256":sum,"entry_stream_sha256":sum}).to_string(),
        )
        .unwrap();
        let mut ini = String::from(
            "[package]\nname=demo\nconverter=rageconv\ntitle_build=1.0.2.1\n[files]\n",
        );
        for suffix in [".zft", "_hi.zft", "_mid.zft", "_vehicleinfostr.zmt"] {
            fs::write(model.join(format!("addon/demo{suffix}")), b"demo").unwrap();
            ini.push_str(&format!("demo{suffix}={sum}\n"));
        }
        fs::write(model.join("rvr-package.ini"), ini).unwrap();
        let wheels = ["rim_demo", "tyre_demo", "rim_demo_rear", "tyre_demo_rear"]
            .into_iter()
            .flat_map(|stem| ["", "_mid", "_hi"].map(|suffix| format!("addon/{stem}{suffix}.zdr")));
        for file in wheels.clone() {
            fs::write(model.join(file), b"wheel").unwrap();
        }
        fs::write(model.join("addon/demo.zft"), b"bad").unwrap();
        assert!(publish(&src, &root)
            .unwrap_err()
            .to_string()
            .contains("Checksum"));
        assert!(!root.join("demo").exists());
        fs::write(model.join("addon/demo.zft"), b"demo").unwrap();
        fs::write(src.join(VEHICLE_LAYOUTS), b"damaged").unwrap();
        assert!(publish(&src, &root).is_err());
        assert!(!root.join("demo").exists());
        fs::write(src.join(VEHICLE_LAYOUTS), b"demo").unwrap();
        assert_eq!(publish(&src, &root).unwrap(), 1);
        for file in [VEHICLE_LAYOUTS, VEHICLE_ENTRIES] {
            assert_eq!(fs::read(temp.path().join("runner/mods").join(file)).unwrap(), b"demo");
        }
        assert!(root.join("demo/addon/demo.zft").is_file());
        for file in wheels {
            assert!(root.join("demo").join(&file).is_file(), "{file}");
        }
        assert!(root
            .parent()
            .unwrap()
            .join("rvr_generated/lights_and_vehicleinfo.zmt")
            .is_file());
    }
}
