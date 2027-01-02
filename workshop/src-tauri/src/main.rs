#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Serialize;
use std::{
    fs,
    path::{Path, PathBuf},
};
use tauri::Manager;
#[path = "../../../shared/time_machine.rs"]
mod time_machine;
mod archive;
mod stock;
mod references;
#[cfg(test)]
use archive::extract;
type PendingArchive = std::sync::Mutex<Option<archive::Catalog>>;
mod jobs;
mod rebuild;
mod converter;
mod launcher;
use launcher::vehicle_limit;
#[path = "../../../shared/psin.rs"]
mod psin;
mod setup;
mod updates;
mod wheels;

type Result<T> = std::result::Result<T, String>;

const LIMIT: u64 = 1024 * 1024 * 1024;

#[derive(serde::Deserialize, Serialize, Debug)]
struct Dimensions {
    kind: String,
    metres: [f64; 3],
}

fn dimensions(folder: &Path) -> Option<Dimensions> {
    let path = folder.join("preview/dimensions.json");
    if fs::metadata(&path).ok()?.len() > 1024 {
        return None;
    }
    let dims: Dimensions = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    (matches!(dims.kind.as_str(), "aircraft" | "bike" | "boat")
        && dims.metres.iter().all(|v| v.is_finite() && *v > 0.0))
    .then_some(dims)
}

#[derive(Serialize, Debug, PartialEq)]
#[serde(tag = "status", content = "version", rename_all = "lowercase")]
enum PackageBuild {
    Unknown,
    Older(String),
    Current(String),
    Newer(String),
}

fn package_build(value: Option<&str>, current: &semver::Version) -> PackageBuild {
    let Some(version) = value.and_then(|s| semver::Version::parse(s).ok()) else {
        return PackageBuild::Unknown;
    };
    match version.cmp_precedence(current) {
        std::cmp::Ordering::Less => PackageBuild::Older(version.to_string()),
        std::cmp::Ordering::Equal => PackageBuild::Current(version.to_string()),
        std::cmp::Ordering::Greater => PackageBuild::Newer(version.to_string()),
    }
}

#[derive(Serialize, Debug)]
struct Vehicle {
    build: Option<PackageBuild>,
    dimensions: Option<Dimensions>,
    name: String,
    imported_at: u64,
    files: Vec<String>,
    missing: Vec<String>,
    image: Option<String>,
    folder: PathBuf,
    installed: bool,
    package: bool,
}
#[derive(Serialize)]
struct Dashboard {
    vehicle_limit: usize,
    current_limit: usize,
    gameconfig: vehicle_limit::Gameconfig,
    expanded_limit: usize,
    limit_warning: String,
    launcher: Option<PathBuf>,
    runner: Option<PathBuf>,
    bogdy: bool,
    vise_version: Option<String>,
    browser: setup::PluginState,
    vtol: setup::PluginState,
    manual: bool,
    packaging: bool,
    previews: bool,
    root: PathBuf,
    library: PathBuf,
    shared_textures: PathBuf,
    shared_texture_files: usize,
    proxy: updates::ProxySettings,
    online: bool,
    cars: Vec<Vehicle>,
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn project() -> PathBuf {
    if let Some(dir) = converter::portable_dir() {
        return dir;
    }
    let exe = std::env::current_exe().unwrap_or_default();
    exe.ancestors()
        .find(|p| p.join("workshop/src-tauri/Cargo.toml").is_file())
        .unwrap_or_else(|| exe.parent().unwrap_or(Path::new(".")))
        .to_owned()
}
fn safe(s: &str) -> bool {
    let stem = s.split('.').next().unwrap_or("").to_ascii_lowercase();
    !s.is_empty()
        && s.len() <= 128
        && !s.starts_with('.')
        && !s.ends_with('.')
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-+.".contains(&c))
        && !matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
        && !(stem.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && stem.as_bytes()[3].is_ascii_digit())
}
fn preview(path: &Path) -> Option<String> {
    if fs::symlink_metadata(path).ok()?.len() > 4_000_000 {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    bytes
        .starts_with(b"\x89PNG\r\n\x1a\n")
        .then(|| format!("data:image/png;base64,{}", STANDARD.encode(bytes)))
}
fn entries(folder: &Path) -> Vec<PathBuf> {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .collect()
}
// Imports are created locally during extraction. Rendering changes the folder's
// modification time, while its creation time survives the staging rename.
fn created_ms(folder: &Path) -> u64 {
    fs::metadata(folder)
        .and_then(|meta| meta.created())
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |age| age.as_millis() as u64)
}
fn installed(folder: PathBuf, thumbs: &Path, current: &semver::Version) -> Option<Vehicle> {
    let ini = fs::read_to_string(folder.join("rvr-package.ini")).ok()?;
    let mut section = "";
    let mut name = None;
    let mut version = None;
    let mut files = vec![];
    for line in ini.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line;
            continue;
        }
        if let Some((key, val)) = line.split_once('=') {
            match section {
                "[package]" if key.trim() == "name" && safe(val.trim()) => {
                    name = Some(val.trim().to_string())
                }
                "[package]" if key.trim() == "workshop_version" => version = Some(val.trim()),
                "[files]" if safe(key.trim()) => files.push(key.trim().to_string()),
                _ => {}
            }
        }
    }
    let name = name?;
    let mut missing: Vec<_> = files
        .iter()
        .filter(|f| !folder.join("addon").join(f).is_file())
        .cloned()
        .collect();
    if files.is_empty() {
        missing.push("Empty file list".into())
    }
    let image = preview(&thumbs.join(format!("{name}.png")));
    Some(Vehicle {
        build: Some(package_build(version, current)),
        imported_at: created_ms(&folder),
        name,
        folder,
        files,
        missing,
        image,
        dimensions: None,
        installed: true,
        package: true,
    })
}
fn imported(folder: PathBuf) -> Option<Vehicle> {
    let name = folder.file_name()?.to_str()?.to_string();
    if !safe(&name) {
        return None;
    }
    let mut files: Vec<_> = fs::read_dir(&folder)
        .ok()?
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|s| s.ends_with(".yft") || s.ends_with(".ytd") || s.ends_with(".ycd") || s.ends_with(".meta") || s.ends_with(".awc") || s.ends_with(".rel"))
        .collect();
    files.sort();
    if !files.iter().any(|f| f.ends_with(".yft")) {
        return None;
    }
    let mut missing = vec![];
    if !files.contains(&format!("{name}.ytd")) {
        missing.push(format!("{name}.ytd"))
    }
    let image = preview(&folder.join("preview.png"));
    Some(Vehicle {
        build: None,
        dimensions: dimensions(&folder),
        imported_at: created_ms(&folder),
        name,
        folder,
        files,
        missing,
        image,
        installed: false,
        package: false,
    })
}
fn data(app: &tauri::AppHandle) -> Result<PathBuf> {
    let p = app.path().app_local_data_dir().map_err(err)?;
    fs::create_dir_all(&p).map_err(err)?;
    Ok(p)
}
fn vehicles_root(dir: &Path) -> PathBuf {
    fs::read_to_string(dir.join("vehicles-path.txt"))
        .map(PathBuf::from)
        .unwrap_or_else(|_| setup::target(dir).unwrap_or_else(|| dir.join("unconfigured")))
}
#[tauri::command]
fn scan(app: tauri::AppHandle, view: Option<String>) -> Result<Dashboard> {
    let dir = data(&app)?;
    let root = vehicles_root(&dir);
    let library = dir.join("imports");
    let thumbs = project().join("work/showroom/vehicles");
    let current = &app.package_info().version;
    let mut cars: Vec<_> = entries(&root)
        .into_iter()
        .filter_map(|p| installed(p, &thumbs, current))
        .collect();
    if let Some(mods) = root.parent().and_then(Path::parent) {
        for mut car in entries(&mods.join(".workshop/vehicles"))
            .into_iter()
            .filter_map(|p| installed(p, &thumbs, current))
        {
            car.installed = false;
            cars.push(car);
        }
    }
    cars.extend(entries(&library).into_iter().filter_map(imported));
    if let Some(angle) = view
        .as_deref()
        .filter(|v| matches!(*v, "front" | "side" | "rear"))
    {
        for car in &mut cars {
            let base = if car.package {
                thumbs.join(&car.name)
            } else {
                car.folder.join("preview")
            };
            // Old galleries have only full-size views. Single-image vehicles keep their card.
            if let Some(image) = preview(&base.join(format!("{angle}-card.png")))
                .or_else(|| preview(&base.join(format!("{angle}.png"))))
            {
                car.image = Some(image);
            }
        }
    }
    cars.sort_by_key(|v| (v.image.is_none(), std::cmp::Reverse(v.name.clone())));
    let runner = setup::runner(&dir);
    let shared_textures = dir.join("shared_textures");
    let shared_texture_files = fs::read_dir(&shared_textures)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.path().is_file() && e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("ytd")))
                .count()
        })
        .unwrap_or(0);
    let (gameconfig, current_limit) = setup::capacity(&dir, &root);
    Ok(Dashboard {
        vehicle_limit: gameconfig.limit(),
        current_limit,
        gameconfig,
        expanded_limit: vehicle_limit::EXPANDED_LIMIT,
        limit_warning: gameconfig.warning(),
        launcher: setup::target(&dir),
        browser: setup::Plugin::Browser.state(runner.as_deref()),
        vtol: setup::Plugin::Vtol.state(runner.as_deref()),
        vise_version: runner.as_deref().and_then(setup::vise_version),
        bogdy: runner.as_ref().is_some_and(|p| p.join(launcher::BOGDY_EXE).is_file()),
        runner,
        manual: dir.join("runner-path.txt").is_file(),
        packaging: converter::binary().is_file() && references::game(&dir).is_some(),
        previews: converter::binary().is_file(),
        online: fs::read_dir(&root).is_ok() || setup::target(&dir).as_ref() == Some(&root),
        root,
        library,
        shared_textures,
        shared_texture_files,
        proxy: updates::load_proxy(&dir),
        cars,
    })
}

#[tauri::command]
fn save_proxy_settings(app: tauri::AppHandle, proxy: updates::ProxySettings) -> Result<updates::ProxySettings> {
    let dir = data(&app)?;
    updates::save_proxy(&dir, &proxy)
}

#[tauri::command]
async fn car_tuning(app: tauri::AppHandle, name: String) -> Result<serde_json::Value> {
    let dir = data(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let base = name.strip_suffix("_gta5").ok_or("Expected an imported vehicle")?;
        converter::source(&dir.join("imports"), base)?;
        command_json(converter::package(&vehicles_root(&dir), &dir, &name, "tuning", None)?)
    }).await.map_err(err)?
}

fn command_json<T: serde::de::DeserializeOwned>(mut cmd: std::process::Command) -> Result<T> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let output = cmd.output().map_err(err)?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    serde_json::from_slice(&output.stdout).map_err(err)
}

fn audio_command(dir:&Path, name:&str) -> Result<std::process::Command> {
    let base = name.strip_suffix("_gta5").ok_or("Expected an imported vehicle")?;
    let source = converter::source(&dir.join("imports"), base)?;
    let mut cmd = std::process::Command::new(converter::binary());
    cmd.current_dir(project()).args(["workshop","audio"]).arg(source);
    Ok(cmd)
}

#[tauri::command]
async fn engine_audio(app:tauri::AppHandle, name:String) -> Result<serde_json::Value> {
    let dir=data(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut result:serde_json::Value = command_json(audio_command(&dir,&name)?)?;
        if !result.is_null(){
            result["registered"] = serde_json::json!(converter::audio_available(&dir));
        }
        Ok(result)
    }).await.map_err(err)?
}

#[tauri::command]
async fn engine_clip(app:tauri::AppHandle, name:String, clip:String) -> Result<tauri::ipc::Response> {
    let dir=data(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        if clip.is_empty() || clip.len()>32 || !clip.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'){
            return Err("Invalid engine clip".into());
        }
        let mut cmd=audio_command(&dir,&name)?;
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let out=cmd.arg(clip).output().map_err(err)?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
        }
        if !out.stdout.starts_with(b"RIFF") {return Err("Invalid audio preview".into());}
        Ok(tauri::ipc::Response::new(out.stdout))
    }).await.map_err(err)?
}

#[tauri::command]
async fn car_identifier(app: tauri::AppHandle, name: String) -> Result<serde_json::Value> {
    let dir = data(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let base = name.strip_suffix("_gta5").ok_or("Expected an imported vehicle")?;
        let source = converter::source(&dir.join("imports"), base)?;
        let mut cmd = std::process::Command::new(converter::binary());
        cmd.current_dir(project()).args(["workshop", "identifier"]).arg(source);
        command_json(cmd)
    }).await.map_err(err)?
}

#[tauri::command]
async fn car_mods(app: tauri::AppHandle, name: String) -> Result<serde_json::Value> {
    let dir = data(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let base = name.strip_suffix("_gta5").ok_or("Expected an imported vehicle")?;
        let source = converter::source(&dir.join("imports"), base)?;
        let mut cmd = std::process::Command::new(converter::binary());
        cmd.current_dir(project()).args(["workshop", "mods"]).arg(source);
        command_json(cmd)
    }).await.map_err(err)?
}

#[tauri::command]
async fn car_paint(app: tauri::AppHandle, name: String) -> Result<serde_json::Value> {
    let dir = data(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let base = name.strip_suffix("_gta5").ok_or("Expected an imported vehicle")?;
        let source = converter::source(&dir.join("imports"), base)?;
        let mut cmd = std::process::Command::new(converter::binary());
        cmd.current_dir(project()).args(["workshop", "paint"]).arg(source);
        command_json(cmd)
    }).await.map_err(err)?
}

#[tauri::command]
async fn car_lights(app: tauri::AppHandle, name: String, mods: Option<serde_json::Value>) -> Result<serde_json::Value> {
    let dir = data(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let base = name.strip_suffix("_gta5").ok_or("Expected an imported vehicle")?;
        let source = converter::source(&dir.join("imports"), base)?;
        let mut cmd = std::process::Command::new(converter::binary());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        cmd.current_dir(project()).args(["workshop", "lights-inspect"]).arg(source);
        if let Some(mods) = mods {
            cmd.arg("--mods").arg(serde_json::to_string(&mods).map_err(err)?);
        }
        command_json(cmd)
    }).await.map_err(err)?
}

#[tauri::command]
async fn car_materials(app: tauri::AppHandle, name: String, mods: Option<serde_json::Value>) -> Result<serde_json::Value> {
    let dir = data(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let base = name.strip_suffix("_gta5").ok_or("Expected an imported vehicle")?;
        let source = converter::source(&dir.join("imports"), base)?;
        let mut cmd = std::process::Command::new(converter::binary());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        cmd.current_dir(project()).args(["workshop", "materials-inspect"]).arg(source);
        if let Some(mods) = mods {
            cmd.arg("--mods").arg(serde_json::to_string(&mods).map_err(err)?);
        }
        command_json(cmd)
    }).await.map_err(err)?
}

#[tauri::command]
async fn car_features(app: tauri::AppHandle, name: String, root: PathBuf, wheel_width_pct: u32) -> Result<Vec<String>> {
    let dir = data(&app)?;
    if !safe(&name) || root != vehicles_root(&dir) {
        return Err("Invalid vehicle or changed VISE folder. Refresh Workshop.".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let mut cmd = converter::features(&root, &dir, &name);
        cmd.env("RAGECONV_WHEEL_WIDTH_PCT", wheel_width_pct.to_string())
            .env("RAGECONV_WORKSHOP_VERSION", app.package_info().version.to_string());
        command_json(cmd)
    }).await.map_err(err)?
}

#[tauri::command]
async fn car_plate_support(app: tauri::AppHandle, name: String) -> Result<bool> {
    let dir = data(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let base = name.strip_suffix("_gta5").ok_or("Expected an imported vehicle")?;
        let source = converter::source(&dir.join("imports"), base)?;
        let mut cmd = std::process::Command::new(converter::binary());
        cmd.current_dir(project()).env("RAGECONV_ROOT", project())
            .args(["workshop", "plate-support"]).arg(source);
        command_json(cmd)
    }).await.map_err(err)?
}

#[tauri::command]
fn car_plate(app: tauri::AppHandle, name: String) -> Result<Option<serde_json::Value>> {
    let base = name.strip_suffix("_gta5").ok_or("Expected an imported vehicle")?;
    let path = converter::source(&data(&app)?.join("imports"), base)?.join("workshop-plate.json");
    if !path.try_exists().map_err(err)? {
        return Ok(None);
    }
    let meta = fs::symlink_metadata(&path).map_err(err)?;
    if !meta.is_file() || meta.len() > 8 * 1024 * 1024 {
        return Err("Invalid plate file".into());
    }
    let mut design: serde_json::Value = serde_json::from_slice(&fs::read(path).map_err(err)?).map_err(err)?;
    design.as_object_mut().ok_or("Invalid plate")?.remove("texture");
    Ok(Some(design))
}

#[derive(serde::Deserialize, Serialize)]
struct TuneSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    donor: Option<String>,
    #[serde(flatten)]
    values: std::collections::BTreeMap<String, f64>,
}

#[tauri::command]
async fn change_package(
    app: tauri::AppHandle,
    name: String,
    action: String,
    rebuild_id: Option<String>,
    plate: Option<serde_json::Value>,
    restore_plates: Option<bool>,
    identifier: Option<serde_json::Value>,
    mods: Option<serde_json::Value>,
    wheels: Option<String>,
    paint: Option<String>,
    lights: Option<serde_json::Value>,
    materials: Option<serde_json::Value>,
    tune: Option<TuneSettings>,
    wheel_width_pct: Option<u32>,
    progress: tauri::ipc::Channel<String>,
    root: PathBuf,
) -> Result<Option<String>> {
    let dir = data(&app)?;
    let valid_import = action == "delete" && name.strip_suffix("_gta5").is_some_and(safe);
    if !(safe(&name) || valid_import)
        || root != vehicles_root(&dir)
        || !matches!(
            action.as_str(),
            "prepare" | "reconvert" | "install" | "rebuild" | "uninstall" | "delete"
        )
    {
        return Err("Invalid vehicle or changed VISE folder. Refresh Workshop.".into());
    }
    if let Some(pct) = wheel_width_pct {
        if !(50..=150).contains(&pct) {
            return Err("Wheel width percentage must be between 50 and 150.".into());
        }
    }
    let job = if action == "prepare" {
        Some(jobs::Job::new(&name, "prepare")?)
    } else {
        None
    };
    tauri::async_runtime::spawn_blocking(move || {
        // Preparing or deleting an uninstalled import leaves the live game files alone.
        let changes_fleet = matches!(action.as_str(), "install" | "rebuild" | "uninstall")
            || (action == "delete" && root.join(&name).try_exists().map_err(err)?);
        // A bulk rebuild converts every vehicle first, so find out early that they can't be installed.
        let reconvert = action == "reconvert";
        if changes_fleet || reconvert {
            launcher::ensure_game_closed().map_err(err)?;
        }
        if matches!(action.as_str(), "install" | "delete") && setup::target(&dir).as_ref() == Some(&root) {
            launcher::initialize(&root).map_err(err)?;
        }
        if action == "install" {
            setup::prepare_pool(&dir, &root)?;
        }
        let _ = progress.send("Checking local GTA VI resources".to_owned());
        let mut cmd = converter::package(&root, &dir, &name, &action, tune.as_ref())?;
        if let Some(id) = identifier {
            if !matches!(action.as_str(), "prepare" | "rebuild") {
                return Err("Unexpected car identifier for this operation".into());
            }
            cmd.arg("--identifier").arg(serde_json::to_string(&id).map_err(err)?);
        }
        if let Some(mods) = mods {
            if !matches!(action.as_str(), "prepare" | "rebuild") {
                return Err("Unexpected mods selection for this operation".into());
            }
            cmd.arg("--mods").arg(serde_json::to_string(&mods).map_err(err)?);
        }
        if let Some(wheels) = wheels {
            if !matches!(action.as_str(), "prepare" | "rebuild") {
                return Err("Unexpected wheel choice for this operation".into());
            }
            cmd.arg("--wheels").arg(wheels);
        }
        if let Some(paint) = paint {
            if !matches!(action.as_str(), "prepare" | "rebuild") {
                return Err("Unexpected paint for this operation".into());
            }
            cmd.arg("--paint").arg(paint);
        }
        if restore_plates == Some(true) {
            if plate.is_some() || !matches!(action.as_str(), "prepare" | "rebuild") {
                return Err("Unexpected plate removal for this operation".into());
            }
            cmd.arg("--restore-plates");
        }
        // Keep image data off the Windows command line and alive through child.wait().
        let _plate_file = if let Some(plate) = plate {
            if !matches!(action.as_str(), "prepare" | "rebuild") {
                return Err("Unexpected plate for this operation".into());
            }
            let mut file = tempfile::NamedTempFile::new().map_err(err)?;
            serde_json::to_writer(file.as_file_mut(), &plate).map_err(err)?;
            cmd.arg("--plate").arg(file.path());
            Some(file)
        } else {
            None
        };
        let _lights_file = if let Some(lights) = lights {
            if !matches!(action.as_str(), "prepare" | "rebuild") {
                return Err("Unexpected lights overrides for this operation".into());
            }
            let mut file = tempfile::NamedTempFile::new().map_err(err)?;
            serde_json::to_writer(file.as_file_mut(), &lights).map_err(err)?;
            cmd.arg("--lights").arg(file.path());
            Some(file)
        } else {
            None
        };
        let _materials_file = if let Some(materials) = materials {
            if !matches!(action.as_str(), "prepare" | "rebuild") {
                return Err("Unexpected material overrides for this operation".into());
            }
            let mut file = tempfile::NamedTempFile::new().map_err(err)?;
            serde_json::to_writer(file.as_file_mut(), &materials).map_err(err)?;
            cmd.arg("--materials").arg(file.path());
            Some(file)
        } else {
            None
        };
        if let Some(tune) = tune {
            if !matches!(action.as_str(), "prepare" | "rebuild") {
                return Err("Unexpected tune for this operation".into());
            }
            cmd.arg("--tune").arg(serde_json::to_string(&tune).map_err(err)?);
        }
        if reconvert {
            let id = rebuild_id.ok_or("Missing rebuild session")?;
            app.state::<rebuild::Rebuilds>().convert(id, &root, name, |folder| {
                cmd.arg(folder);
                run_package(cmd, &app, wheel_width_pct, None, &progress)?.ok_or("Missing rebuild verification".into())
            })?;
            return Ok(None);
        }
        run_package(cmd, &app, wheel_width_pct, job.as_ref(), &progress)?;
        Ok(if matches!(action.as_str(), "install" | "rebuild") {
            let _ = progress.send("Preparing Workshop menu and arrival effects".to_owned());
            setup::vehicle_plugins(&dir, &root, Some(&name))
        } else if changes_fleet && setup::target(&dir).as_ref() == Some(&root) {
            converter::arrivals(&dir, &root, None).err()
        } else {
            None
        })
    })
    .await
    .map_err(err)?
}

/// Runs a package command, sends its progress lines and returns the result of a batch.
fn run_package(
    mut cmd: std::process::Command,
    app: &tauri::AppHandle,
    wheel_width_pct: Option<u32>,
    job: Option<&jobs::Job>,
    progress: &tauri::ipc::Channel<String>,
) -> Result<Option<String>> {
    if let Some(pct) = wheel_width_pct {
        cmd.env("RAGECONV_WHEEL_WIDTH_PCT", pct.to_string());
    }
    cmd.env("RAGECONV_WORKSHOP_VERSION", app.package_info().version.to_string());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    use std::io::{BufRead, BufReader, Read, Seek};
    use std::process::Stdio;
    let mut errors = tempfile::tempfile().map_err(err)?;
    cmd.stderr(errors.try_clone().map_err(err)?)
        .stdout(Stdio::piped());
    let mut child = match job {
        Some(job) => job.spawn(&mut cmd)?,
        None => cmd.spawn().map_err(err)?,
    };
    let mut batch = None;
    for line in BufReader::new(child.stdout.take().unwrap())
        .lines()
        .map_while(std::result::Result::ok)
    {
        if let Some(stage) = line.strip_prefix("workshop:") {
            let _ = progress.send(stage.to_owned());
        } else if let Some(result) = line.strip_prefix("batch:") {
            batch = Some(result.to_owned());
        }
    }
    if !child.wait().map_err(err)?.success() {
        errors.rewind().map_err(err)?;
        let mut bytes = Vec::new();
        errors.read_to_end(&mut bytes).map_err(err)?;
        let text = String::from_utf8_lossy(&bytes);
        let msg = text
            .lines()
            .find(|l| l.contains("panicked at"))
            .or_else(|| text.lines().rfind(|l| !l.trim().is_empty() && !l.starts_with("note: run with")))
            .unwrap_or("Package update failed");
        return Err(msg.into());
    }
    Ok(batch)
}

#[derive(serde::Deserialize, Serialize)]
struct RebuiltBatch {
    installed: Vec<String>,
    failed: Vec<(String, String)>,
    stopped: Option<String>,
    #[serde(default)]
    warning: Option<String>,
}

/// Installs the vehicles that `reconvert` prepared and registers the fleet once for all of them.
#[tauri::command]
async fn install_rebuilt(
    app: tauri::AppHandle,
    names: Vec<String>,
    rebuild_id: String,
    wheel_width_pct: Option<u32>,
    progress: tauri::ipc::Channel<String>,
    root: PathBuf,
) -> Result<RebuiltBatch> {
    let dir = data(&app)?;
    if names.is_empty() || !names.iter().all(|n| safe(n)) || root != vehicles_root(&dir) {
        return Err("Invalid vehicle or changed VISE folder. Refresh Workshop.".into());
    }
    if wheel_width_pct.is_some_and(|pct| !(50..=150).contains(&pct)) {
        return Err("Wheel width percentage must be between 50 and 150.".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        launcher::ensure_game_closed().map_err(err)?;
        let _ = progress.send("Checking local GTA VI resources".to_owned());
        let mut batch = app.state::<rebuild::Rebuilds>().install(&rebuild_id, &root, &names, |vehicles| {
            let mut list = tempfile::NamedTempFile::new().map_err(err)?;
            serde_json::to_writer(list.as_file_mut(), vehicles).map_err(err)?;
            let path = list.path().to_str().ok_or("Invalid temporary folder")?;
            let cmd = converter::package(&root, &dir, path, "rebuild-batch", None)?;
            let result = run_package(cmd, &app, wheel_width_pct, None, &progress)?.ok_or("Package update failed")?;
            serde_json::from_str(&result).map_err(err)
        })?;
        if !batch.installed.is_empty() {
            let _ = progress.send("Preparing Workshop menu and arrival effects".to_owned());
            batch.warning = setup::vehicle_plugins(&dir, &root, None);
        }
        Ok(batch)
    })
    .await
    .map_err(err)?
}

#[tauri::command]
fn use_launcher(app: tauri::AppHandle) -> Result<()> {
    launcher::detect().map_err(err)?;
    setup::clear_manual(&data(&app)?)?;
    let path = data(&app)?.join("vehicles-path.txt");
    if path.is_file() { fs::remove_file(path).map_err(err)?; }
    Ok(())
}

#[tauri::command]
async fn install_gameconfig(app: tauri::AppHandle, root: PathBuf) -> Result<bool> {
    let dir = data(&app)?;
    let Some(export) = rfd::AsyncFileDialog::new()
        .set_title("Select the GTA VI 1.0.2.1 gameconfig binary export")
        .pick_file().await else { return Ok(false) };
    tauri::async_runtime::spawn_blocking(move || {
        if vehicles_root(&dir) != root || !root.ends_with("mods/stream/vehicles") {
            return Err("Refresh Workshop after changing VISE folders.".into());
        }
        launcher::ensure_game_closed().map_err(err)?;
        let mods = root.parent().and_then(Path::parent).ok_or("Missing VISE mods folder")?;
        vehicle_limit::install(mods, export.path()).map_err(err)?;
        Ok(true)
    }).await.map_err(err)?
}

#[tauri::command]
async fn install_collection(app: tauri::AppHandle, root: PathBuf) -> Result<Option<(usize, Option<String>)>> {
    if vehicles_root(&data(&app)?) != root {
        return Err("Refresh Workshop after changing folders.".into());
    }
    let Some(source) = rfd::AsyncFileDialog::new()
        .set_title("Select the prepared collection's mods folder to install")
        .pick_folder().await else { return Ok(None) };
    tauri::async_runtime::spawn_blocking(move || {
        if setup::target(&data(&app)?).as_ref() != Some(&root) { return Err("Launcher target changed.".into()); }
        setup::prepare_pool(&data(&app)?, &root)?;
        let count = launcher::install_selected(source.path(), &root).map_err(err)?;
        Ok(Some((count, setup::vehicle_plugins(&data(&app)?, &root, None))))
    }).await.map_err(err)?
}

#[tauri::command]
async fn choose(app: tauri::AppHandle, folder: bool) -> Result<Option<PathBuf>> {
    let dialog = rfd::AsyncFileDialog::new();
    if folder {
        if let Some(f) = dialog
            .set_title("Select the VISE vehicles folder")
            .pick_folder()
            .await
        {
            fs::write(
                data(&app)?.join("vehicles-path.txt"),
                f.path().to_string_lossy().as_bytes(),
            )
            .map_err(err)?;
            return Ok(Some(f.path().into()));
        }
        Ok(None)
    } else {
        Ok(dialog
            .add_filter("Vehicle archive", &["zip", "oiv", "7z", "rar"])
            .pick_file()
            .await
            .map(|f| f.path().into()))
    }
}

#[tauri::command]
async fn choose_import_files() -> Result<Option<Vec<PathBuf>>> {
    Ok(rfd::AsyncFileDialog::new()
        .add_filter("Vehicle files", &["zip", "oiv", "7z", "rar", "rpf", "yft", "ytd", "ycd", "meta"])
        .add_filter("Vehicle archive", &["zip", "oiv", "7z", "rar"])
        .add_filter("Loose vehicle files", &["rpf", "yft", "ytd", "ycd", "meta"])
        .pick_files()
        .await
        .map(|files| files.into_iter().map(|f| f.path().into()).collect()))
}

#[tauri::command]
async fn inspect_import(app: tauri::AppHandle, paths: Vec<PathBuf>) -> Result<Vec<(String, bool)>> {
    let library = data(&app)?.join("imports");
    tauri::async_runtime::spawn_blocking(move || {
        let catalog = archive::inspect_paths(&paths)?;
        let options = catalog
            .names()
            .into_iter()
            .map(|name| {
                let exists = library.join(&name).exists();
                (name, exists)
            })
            .collect();
        *app.state::<PendingArchive>().lock().map_err(err)? = Some(catalog);
        Ok(options)
    })
    .await
    .map_err(err)?
}

#[tauri::command]
async fn inspect_archive(app: tauri::AppHandle, path: PathBuf) -> Result<Vec<(String, bool)>> {
    inspect_import(app, vec![path]).await
}

#[tauri::command]
async fn import_selected(app: tauri::AppHandle, names: Vec<String>) -> Result<Vec<String>> {
    let library = data(&app)?.join("imports");
    let catalog = app
        .state::<PendingArchive>()
        .lock()
        .map_err(err)?
        .take()
        .ok_or("Open an archive before importing.")?;
    tauri::async_runtime::spawn_blocking(move || catalog.publish(&library, names))
        .await
        .map_err(err)?
}
// Forward complete "view\n" + PNG messages to this invocation's webview.
// The worker's exit status still decides whether the gallery was published.
fn preview_frames(mut input: impl std::io::Read, mut send: impl FnMut(Vec<u8>)) {
    let mut header = [0; 4];
    while input.read_exact(&mut header).is_ok() {
        let size = u32::from_le_bytes(header) as usize;
        if !(1..=32_000_000).contains(&size) {
            // Drain unexpected output so a worker can still finish and exit.
            let _ = std::io::copy(&mut input, &mut std::io::sink());
            break;
        }
        let mut bytes = vec![0; size];
        if input.read_exact(&mut bytes).is_err() {
            break;
        }
        send(bytes);
    }
}

#[tauri::command]
async fn render_preview(
    app: tauri::AppHandle,
    name: String,
    renderer: Option<String>,
    frames: tauri::ipc::Channel<tauri::ipc::Response>,
) -> Result<()> {
    let renderer = renderer.unwrap_or_else(|| "auto".into());
    if !matches!(renderer.as_str(), "auto" | "cpu" | "rust") {
        return Err("Unknown preview renderer".into());
    }
    let dir = data(&app)?;
    let folder = converter::source(&dir.join("imports"), &name)?;
    let job = jobs::Job::new(&format!("{name}_gta5"), "preview")?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut cmd = std::process::Command::new(converter::binary());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        use std::io::{Read, Seek};
        let mut errors = tempfile::tempfile().map_err(err)?;
        cmd.current_dir(project())
            .env("RAGECONV_ROOT", project())
            .env("RAGECONV_SHARED_TEXTURES", dir.join("shared_textures"))
            .arg("gallery")
            .arg(folder)
            .env("RAGECONV_RENDERER", renderer)
            .env("RAGECONV_PREVIEW_STREAM", "1")
            .stdout(std::process::Stdio::piped())
            .stderr(errors.try_clone().map_err(err)?);
        let mut child = job.spawn(&mut cmd)?;
        preview_frames(child.stdout.take().unwrap(), |bytes| {
            let _ = frames.send(tauri::ipc::Response::new(bytes));
        });
        if !child.wait().map_err(err)?.success() {
            errors.rewind().map_err(err)?;
            let mut bytes = Vec::new();
            errors.read_to_end(&mut bytes).map_err(err)?;
            return Err(String::from_utf8_lossy(&bytes).lines().last().unwrap_or("Preview failed").to_owned());
        }
        Ok(())
    }).await.map_err(err)?
}

fn mod_thumb_hash(key: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in key.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

#[tauri::command]
async fn render_mod_previews(
    app: tauri::AppHandle,
    name: String,
    threads: Option<u32>,
) -> Result<()> {
    let base = name.strip_suffix("_gta5").unwrap_or(&name).to_owned();
    let dir = data(&app)?;
    let folder = converter::source(&dir.join("imports"), &base)?;
    tauri::async_runtime::spawn_blocking(move || {
        // Coordinate mod preview renderers: only one active at a time.
        let _ = jobs::cancel_kind("mods");
        let job = jobs::Job::new(&base, "mods")?;
        let mut cmd = std::process::Command::new(converter::binary());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let workers = threads.unwrap_or(4).clamp(1, 16);
        cmd.current_dir(project())
            .env("RAGECONV_ROOT", project())
            .env("RAGECONV_SHARED_TEXTURES", dir.join("shared_textures"))
            .env("RAGECONV_RENDER_THREADS", workers.to_string())
            .arg("gallery-mods")
            .arg(folder)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped());
        let child = job.spawn(&mut cmd)?;
        let output = child.wait_with_output().map_err(err)?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr)
                .lines()
                .last()
                .unwrap_or("Mod preview failed")
                .to_owned());
        }
        Ok(())
    })
    .await
    .map_err(err)?
}

#[tauri::command]
fn cancel_mod_previews(name: String) -> Result<()> {
    let base = name.strip_suffix("_gta5").unwrap_or(&name);
    jobs::cancel_vehicle_kind(base, "mods")
}

#[tauri::command]
async fn mod_preview_image(
    app: tauri::AppHandle,
    name: String,
    key: String,
) -> Result<tauri::ipc::Response> {
    let base = name.strip_suffix("_gta5").unwrap_or(&name);
    let folder = converter::source(&data(&app)?.join("imports"), base)?;
    let path = folder
        .join("preview")
        .join("mods")
        .join(format!("{}.png", mod_thumb_hash(&key)));
    tauri::async_runtime::spawn_blocking(move || {
        fs::read(&path).map(tauri::ipc::Response::new).map_err(err)
    })
    .await
    .map_err(err)?
}
// Return binary PNGs on demand. A dashboard refresh only reads the small cards.
#[tauri::command]
async fn gallery_image(
    app: tauri::AppHandle,
    name: String,
    installed: bool,
    view: String,
) -> Result<tauri::ipc::Response> {
    if !safe(&name) || !matches!(view.as_str(), "quarter" | "front" | "side" | "rear") {
        return Err("Invalid preview selection".into());
    }
    let base = if installed {
        project().join("work/showroom/vehicles").join(name)
    } else {
        data(&app)?.join("imports").join(name).join("preview")
    };
    let path = base.join(format!("{view}.png"));
    let info = fs::symlink_metadata(&path).map_err(err)?;
    if !info.is_file() || info.len() > 32_000_000 {
        return Err("Invalid gallery file".into());
    }
    let bytes = fs::read(path).map_err(err)?;
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("Invalid preview PNG".into());
    }
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
fn open_shared_textures(app: tauri::AppHandle) -> Result<String> {
    let folder = data(&app)?.join("shared_textures");
    fs::create_dir_all(&folder).map_err(err)?;
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use std::ptr::{null, null_mut};
        use windows_sys::{core::w, Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL}};
        let wide: Vec<u16> = folder.as_os_str().encode_wide().chain(Some(0)).collect();
        let result = unsafe {
            ShellExecuteW(
                null_mut(),
                w!("open"),
                wide.as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            )
        };
        if result as isize <= 32 {
            return Err("Could not open shared textures folder".into());
        }
    }
    Ok(folder.to_string_lossy().into_owned())
}

#[tauri::command]
fn open_repository() -> Result<()> {
    #[cfg(windows)]
    {
        use std::ptr::{null, null_mut};
        use windows_sys::{core::w, Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL}};
        // Only open the project URL. No paths or commands come from the webview.
        let result = unsafe {
            ShellExecuteW(
                null_mut(), w!("open"), w!("https://github.com/joe85/vehicle-workshop"),
                null(), null(), SW_SHOWNORMAL,
            )
        };
        if result as isize > 32 {
            return Ok(());
        }
    }
    Err("Could not open the browser. Copy the link to visit GitHub.".into())
}

fn main() {
    updates::clean_previous_exe();
    tauri::Builder::default()
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if updates::installing() {
                    api.prevent_close();
                }
            }
            if matches!(event, tauri::WindowEvent::Destroyed) && window.label() == "main" {
                window.state::<rebuild::Rebuilds>().clear();
            }
        })
        .manage(PendingArchive::default())
        .manage(rebuild::Rebuilds::default())
        .invoke_handler(tauri::generate_handler![
            scan,
            render_preview,
            render_mod_previews,
            cancel_mod_previews,
            mod_preview_image,
            use_launcher,
            setup::choose_runner,
            setup::install_vise,
            setup::check_vise_update,
            setup::install_plugin,
            open_shared_textures,
            open_repository,
            updates::check_update,
            updates::install_update,
            save_proxy_settings,
            install_collection,
            install_gameconfig,
            converter::remove_import,
            stock::stock_image,
            stock::stock_store,
            choose,
            choose_import_files,
            inspect_import,
            inspect_archive,
            import_selected,
            car_tuning,
            car_identifier,
            car_mods,
            car_paint,
            car_lights,
            car_materials,
            engine_audio,
            engine_clip,
            car_plate,
            car_plate_support,
            car_features,
            change_package,
            install_rebuilt,
            rebuild::discard_rebuilt,
            wheels::wheel_library,
            wheels::wheel_picture,
            wheels::choose_wheel_files,
            wheels::import_wheels,
            wheels::change_wheels,
            wheels::delete_wheels,
            wheels::color_wheel,
            wheels::wheel_materials,
            wheels::save_wheel_materials,
            jobs::cancel_vehicle_jobs,
            gallery_image
        ])
        .run(tauri::generate_context!())
        .expect("Vehicle Workshop failed to start");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    #[test]
    fn preview_stream_forwards_only_complete_messages_in_order() {
        let mut bytes = Vec::new();
        let messages = [b"quarter\n\x89PNG\r\n\x1a\n".as_slice(), b"reset\n", b"side\n\x89PNG\r\n\x1a\n"];
        for message in messages {
            bytes.extend_from_slice(&(message.len() as u32).to_le_bytes());
            bytes.extend_from_slice(message);
        }
        bytes.extend_from_slice(&100u32.to_le_bytes());
        bytes.extend_from_slice(b"rear\n");
        let mut received = Vec::new();
        preview_frames(bytes.as_slice(), |message| received.push(message));
        assert_eq!(received, messages);
        preview_frames(u32::MAX.to_le_bytes().as_slice(), |_| panic!("oversized frame"));
    }
    #[test]
    fn safe_accepts_plus_and_rejects_unsafe_names() {
        assert!(safe("blista2+hi.ytd"));
        assert!(safe("blista.ytd"));
        assert!(!safe("../x.ytd"));
        assert!(!safe("a/b.ytd"));
        assert!(!safe("CON"));
        assert!(!safe(".hidden"));
    }
    #[test]
    #[ignore = "requires a local vehicle archive and empty test library"]
    fn import_fixture() {
        let source = PathBuf::from(std::env::var_os("WORKSHOP_TEST_ARCHIVE").unwrap());
        let library = PathBuf::from(std::env::var_os("WORKSHOP_TEST_LIBRARY").unwrap());
        let model = extract(&source, &library).unwrap();
        let v = imported(library.join(&model)).unwrap();
        println!("{model}: {:?}", v.files);
        assert!(v.missing.is_empty());
    }
    #[test]
    #[ignore = "requires local game archives, a release CLI and a vehicle ZIP"]
    fn portable_install() {
        let src = PathBuf::from(std::env::var_os("WORKSHOP_TEST_ZIP").unwrap());
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path();
        let library = app.join("imports");
        let root = app.join("mods/stream/vehicles");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir(&library).unwrap();
        let name = extract(&src, &library).unwrap();
        let model = format!("{name}_gta5");
        let gallery = std::process::Command::new(converter::binary())
            .env("PATH", r"C:\Windows\System32").arg("gallery").arg(library.join(&name)).output().unwrap();
        assert!(gallery.status.success(), "{}", String::from_utf8_lossy(&gallery.stderr));
        for view in ["quarter", "side", "rear", "front"] {
            assert!(preview(&library.join(&name).join(format!("preview/{view}-card.png"))).is_some());
        }
        for action in ["prepare", "install", "uninstall", "install", "delete"] {
            let output = converter::package(&root, app, &model, action, None).unwrap()
                .env("PATH", r"C:\Windows\System32").output().unwrap();
            assert!(output.status.success(), "{action}: {}", String::from_utf8_lossy(&output.stderr));
            assert_eq!(root.join(&model).join("addon").join(format!("{model}.zft")).is_file(), action=="install");
            assert_eq!(root.parent().unwrap().join("rvr_generated/lights_and_vehicleinfo.zmt").is_file(), action=="install");
        }
        assert!(!library.join(&name).exists());
        assert!(!app.join("prepared").join(model).exists());
    }
    #[test]
    fn mustang() {
        let src = project().join("fixtures/incoming/mustang.zip");
        if !src.exists() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let name = extract(&src, dir.path()).unwrap();
        assert_eq!(name, "fmgt");
        let vehicle = imported(dir.path().join(&name)).unwrap();
        assert_eq!(vehicle.files.len(), 8);
        assert!(vehicle.missing.is_empty());
        assert!(extract(&src, dir.path()).is_err());
    }
    #[test]
    fn rejects_unsafe_and_ambiguous() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["../car.ytd", r"..\car.ytd", "nested/CAR.YFT", "con.meta"] {
            let path = dir.path().join("test.zip");
            let mut z = zip::ZipWriter::new(fs::File::create(&path).unwrap());
            for n in ["car.yft", name] {
                z.start_file(n, zip::write::SimpleFileOptions::default())
                    .unwrap();
                z.write_all(b"test").unwrap();
            }
            z.finish().unwrap();
            assert!(extract(&path, dir.path()).is_err());
            assert!(!dir.path().join("car").exists());
        }
    }
    #[test]
    fn disk_is_authoritative() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let current = semver::Version::new(0, 1, 10);
        let scan = || installed(root.into(), root, &current).unwrap();
        fs::write(
            root.join("rvr-package.ini"),
            "[package]\nname = car\n[files]\ncar.zft = hash",
        )
        .unwrap();
        assert_eq!(scan().missing, ["car.zft"]);
        assert_eq!(scan().build, Some(PackageBuild::Unknown));
        for (version, expected) in [
            ("0.1.9", PackageBuild::Older("0.1.9".into())),
            ("0.1.10", PackageBuild::Current("0.1.10".into())),
            ("0.2.0", PackageBuild::Newer("0.2.0".into())),
            ("broken", PackageBuild::Unknown),
        ] {
            fs::write(root.join("rvr-package.ini"),
                format!("[package]\nname = car\nworkshop_version = {version}\n[files]\ncar.zft = hash")).unwrap();
            assert_eq!(scan().build, Some(expected));
        }
        fs::create_dir(root.join("addon")).unwrap();
        fs::write(root.join("addon/car.zft"), b"test").unwrap();
        assert!(scan().missing.is_empty());
    }
}
