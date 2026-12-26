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
#[path = "../../../shared/vehicle_labels.rs"]
mod vehicle_labels;

pub const SUSPECT_EXE: &str = "victory-suspect.exe";
const RUNNERS: &[&str] = &["vodka.exe", SUSPECT_EXE, "darner.exe"];
const LARP_RUNNERS: &[&str] = &["larp.exe", "larp-znver5.exe"];

pub(super) fn valid_runner(folder: &Path) -> bool {
    folder.is_absolute()
        && RUNNERS.iter().chain(LARP_RUNNERS).any(|exe| folder.join(exe).is_file())
}

// LarpMoreBetter has a separate launcher. VISE and its stream live beside the game runtime.
pub(super) fn runner_folder(folder: &Path) -> Option<PathBuf> {
    if !folder.is_absolute() {
        return None;
    }
    if folder.join("larp-launcher.exe").is_file() {
        let bin = folder.join("bin");
        if LARP_RUNNERS.iter().any(|exe| bin.join(exe).is_file()) {
            return Some(bin);
        }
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

fn suspect_runner(home: &Path) -> io::Result<PathBuf> {
    let doc = json(&home.join("launcher/config.json"))?;
    let tag = doc["selected"]
        .as_str()
        .filter(|s| {
            s.starts_with('v')
                && s.len() <= 64
                && !s.contains("..")
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        })
        .ok_or_else(|| invalid("Select a version in the VIctory Suspect launcher."))?;
    let runner = home.join("versions").join(tag);
    if !runner.is_absolute() || !runner.join(SUSPECT_EXE).is_file() {
        return Err(invalid("VIctory Suspect runner missing."));
    }
    Ok(runner)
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
        return suspect_runner(&local.join("VIctorySuspect"));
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
const HANDLING: &str = "platform/data/vehiclehandling.zmt";
fn stage(src: &Path, tmp: &Path, mods: &Path) -> io::Result<usize> {
    for d in ["stream", "stream/vehicles", "stream/rvr_generated"] {
        plain(&src.join(d))?;
        fs::create_dir(tmp.join(d))?;
    }
    copy_file(&src.join(REPORT), &tmp.join(REPORT))?;
    let info = json(&tmp.join(REPORT))?;
    if info.get("native_engine_files").is_some() {
        return Err(invalid("Experimental native engine packages must be rebuilt from their original archives."));
    }
    let names = info["addons"]
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or_else(|| invalid("Missing vehicle list"))?;
    vehicle_limit::check_install(0, names.len()).map_err(|msg| invalid(&msg))?;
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
    if info.get("vtol").is_some() {
        plain(&src.join("platform"))?;
        plain(&src.join("platform/data"))?;
        fs::create_dir_all(tmp.join("platform/data"))?;
        copy_file(&src.join(HANDLING), &tmp.join(HANDLING))?;
        check(&tmp.join(HANDLING), &info["vtol"]["sha256"])?;
    }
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
        let ini = fs::read_to_string(out.join("rvr-package.ini"))?;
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
                    if !safe_name(stem) || !stem.starts_with(name) || !matches!(ext, "zft" | "zmt")
                    {
                        return Err(invalid("Unexpected add-on resource"));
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
        if !identity || !supported || !converted {
            return Err(invalid("Package name mismatch"));
        }
        for suffix in [".zft", "_hi.zft", "_mid.zft", "_vehicleinfostr.zmt"] {
            if !out.join("addon").join(format!("{name}{suffix}")).is_file() {
                return Err(invalid("Incomplete package"));
            }
        }
        // The converter's names for a car's own wheels (`stems` in its package/wheels.rs).
        for stem in [
            format!("rim_{name}"),
            format!("tyre_{name}"),
            format!("rim_{name}_rear"),
            format!("tyre_{name}_rear"),
        ] {
            for suffix in ["", "_mid", "_hi"] {
                let file = rel.join("addon").join(format!("{stem}{suffix}.zdr"));
                if src.join(&file).try_exists()? {
                    if mods.join(&file).to_string_lossy().len() > 250 {
                        return Err(invalid("VISE path too long"));
                    }
                    copy_file(&src.join(&file), &tmp.join(&file))?;
                }
            }
        }
        if fs::read_dir(dir.join("addon"))?.count() != fs::read_dir(out.join("addon"))?.count() {
            return Err(invalid("Unsupported extra resources in add-on"));
        }
    }
    Ok(names.len())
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
    RUNNERS.iter().chain(LARP_RUNNERS)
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
    if let Some(labels) = json(&tmp.join(REPORT))?.get("vehicle_labels") {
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
    fn only_game_runners_block_installation() {
        for name in ["vodka.exe", "VODKA.EXE", "VIctory-Suspect.exe", "Darner.exe", "larp.exe", "LARP-ZNVER5.EXE"] {
            assert!(runner_process(name), "{name}");
        }
        for name in [
            "vodka-launcher.exe",
            "larp-launcher.exe",
            "larp-helper.exe",
            "VIctory-Suspect-Launcher.exe",
            "victory-suspect-helper.exe",
        ] {
            assert!(!runner_process(name), "{name}");
        }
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
    fn rejects_oversized_collection_before_copying_resources() {
        let temp = tempfile::tempdir().unwrap();
        let src = temp.path().join("source");
        let root = temp.path().join("runner/mods/stream/vehicles");
        fs::create_dir(temp.path().join("runner")).unwrap();
        fs::create_dir_all(src.join("stream/vehicles")).unwrap();
        fs::create_dir_all(src.join("stream/rvr_generated")).unwrap();
        let names: Vec<_> = (0..24).map(|i| format!("demo{i}")).collect();
        fs::write(src.join(REPORT), serde_json::json!({"addons":names}).to_string()).unwrap();
        assert_eq!(publish(&src, &root).unwrap_err().to_string(), vehicle_limit::warning());
        assert!(!root.parent().unwrap().join("rvr_generated").exists());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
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
