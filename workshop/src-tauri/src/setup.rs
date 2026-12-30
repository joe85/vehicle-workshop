use super::{data, err, launcher, updates, Result};
use semver::Version;
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const VISE_API: &str = "https://api.github.com/repos/letilav0/VISE/releases/latest";
const MANIFEST: &str = ".vise-install-manifest.json";

#[derive(serde::Deserialize)]
struct Manifest {
    schema: String,
    bundle_name: String,
    trainer_menu: String,
}

fn installed(folder: &Path) -> Option<(Version, String)> {
    let text = fs::read_to_string(folder.join(MANIFEST)).ok()?;
    let record: Manifest = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    if record.schema != "vise.installer_manifest.v1"
        || !matches!(record.trainer_menu.as_str(), "vise" | "kerosene" | "kerosene-only" | "none")
    {
        return None;
    }
    let version = record.bundle_name.strip_prefix("VISE-Runner-Bundle-")?
        .strip_suffix("-windows-x64")?;
    Some((Version::parse(version).ok()?, record.trainer_menu))
}

pub(super) fn vise_version(folder: &Path) -> Option<String> {
    installed(folder).map(|(version, _)| version.to_string())
}

#[derive(serde::Serialize)]
pub(super) struct ViseRelease {
    version: String,
    digest: String,
    #[serde(skip)]
    size: u64,
}

fn bundle(version: &str) -> String {
    format!("VISE-Runner-Bundle-{version}-windows-x64")
}

fn resolve(release: updates::Release, current: Option<&Version>) -> Result<Option<ViseRelease>> {
    let version = release.version()?;
    if current.is_some_and(|v| version.cmp_precedence(v).is_le()) {
        return Ok(None);
    }
    let version = version.to_string();
    let zip = format!("{}.zip", bundle(&version));
    let (digest, size) = release.asset(&zip, 100_000_000)?;
    Ok(Some(ViseRelease { version, digest, size }))
}

#[tauri::command]
pub(super) async fn check_vise_update(current: String) -> Result<Option<ViseRelease>> {
    tauri::async_runtime::spawn_blocking(move || {
        let version = Version::parse(&current).map_err(err)?;
        resolve(updates::latest_release(VISE_API)?, Some(&version))
    }).await.map_err(err)?
}

const RUNNER_PROMPT: &str = "Choose the VODKA, Vodka Continued, VIctory Suspect or Darner runner folder, the LarpMoreBetter folder or its bin subfolder, or the Coroq folder or its VISE hook folder.";
const COROQ_PROMPT: &str = "Coroq has no VISE script hook yet. Add vise_kelvaroq_hook.dll from the VISE Kelvaroq bundle on its Mods page, then choose this folder again.";
const COROQ_VISE: &str = "Coroq loads VISE as a script hook. Install or update it with the VISE Kelvaroq bundle.";

pub fn runner(dir: &Path) -> Option<PathBuf> {
    match fs::read_to_string(dir.join("runner-path.txt")) {
        Ok(path) => launcher::runner_folder(Path::new(&path)),
        Err(_) => launcher::detect().ok(),
    }
}
pub fn target(dir: &Path) -> Option<PathBuf> {
    launcher::vehicles(&runner(dir)?).ok()
}
pub fn clear_manual(dir: &Path) -> Result<()> {
    let file = dir.join("runner-path.txt");
    if file.is_file() {
        fs::remove_file(file).map_err(err)?
    }
    Ok(())
}
#[tauri::command]
pub(super) async fn choose_runner(app: tauri::AppHandle) -> Result<()> {
    if let Some(folder) = rfd::AsyncFileDialog::new()
        .set_title(RUNNER_PROMPT)
        .pick_folder()
        .await
    {
        let runner = launcher::runner_folder(folder.path()).ok_or_else(|| {
            if launcher::coroq(folder.path()) { COROQ_PROMPT } else { RUNNER_PROMPT }
        })?;
        let dir = data(&app)?;
        fs::write(
            dir.join("runner-path.txt"),
            runner.to_str().ok_or("Invalid folder name")?,
        )
        .map_err(err)?;
        let old = dir.join("vehicles-path.txt");
        if old.is_file() {
            fs::remove_file(old).map_err(err)?
        }
    }
    Ok(())
}

#[derive(Clone, Copy, serde::Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub(super) enum Plugin {
    Browser,
    Vtol,
}

#[derive(serde::Serialize, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub(super) enum PluginState {
    Missing,
    Installed,
    Different,
}

impl Plugin {
    fn name(self) -> &'static str {
        match self {
            Self::Browser => "workshop-browser.asi",
            Self::Vtol => "workshop-vtol.asi",
        }
    }

    fn source(self) -> Result<PathBuf> {
        self.source_in(&super::project())
    }

    fn source_in(self, root: &Path) -> Result<PathBuf> {
        // A portable app always uses its own bundle, even inside a checkout.
        if root.join("rageconv.exe").is_file() {
            let file = root.join("rageconv").join(self.name());
            if file.is_file() {
                return Ok(file);
            }
        } else if root.join("workshop/src-tauri/Cargo.toml").is_file() {
            let build = match self {
                Self::Browser => "vehicle-browser",
                Self::Vtol => "workshop-vtol",
            };
            let file = root.join("target").join(build).join("Release").join(self.name());
            if file.is_file() {
                return Ok(file);
            }
            return Err(format!(
                "Missing {}. Run `npm.cmd --prefix workshop run build:menu-plugins` from the repository root.",
                self.name()
            ));
        }
        Err(format!("Missing rageconv/{}. Extract the complete Workshop ZIP.", self.name()))
    }

    pub(super) fn state(self, folder: Option<&Path>) -> PluginState {
        let Some(folder) = folder else {
            return PluginState::Missing;
        };
        let dest = folder.join("plugins").join(self.name());
        if !dest.is_file() {
            return PluginState::Missing;
        }
        if let Ok(src) = self.source() {
            if !same_file(&src, &dest) {
                return PluginState::Different;
            }
        }
        PluginState::Installed
    }
}

fn same_file(src: &Path, dest: &Path) -> bool {
    let Ok(meta) = fs::metadata(src) else {
        return false;
    };
    if !fs::metadata(dest).is_ok_and(|m| m.len() == meta.len()) {
        return false;
    }
    matches!((fs::read(src), fs::read(dest)), (Ok(a), Ok(b)) if a == b)
}

#[tauri::command]
pub(super) async fn install_plugin(
    app: tauri::AppHandle,
    folder: PathBuf,
    plugin: Plugin,
    replace: bool,
) -> Result<()> {
    let dir = data(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = updates::install_lock()?;
        install(&dir, &folder, plugin, replace)
    }).await.map_err(err)?
}

fn install(dir: &Path, folder: &Path, plugin: Plugin, replace: bool) -> Result<()> {
    if runner(dir).as_deref() != Some(folder) || !launcher::valid_runner(folder) {
        return Err("Runner folder changed. Check setup again.".into());
    }
    launcher::ensure_game_closed().map_err(err)?;
    copy_plugin(&plugin.source()?, folder, plugin, replace)?;
    if plugin == Plugin::Browser {
        super::converter::arrivals(dir, &launcher::vehicles(folder).map_err(err)?)?;
    }
    Ok(())
}

fn copy_plugin(source: &Path, folder: &Path, plugin: Plugin, replace: bool) -> Result<()> {
    launcher::vehicles(folder).map_err(err)?;
    let plugins = folder.join("plugins");
    launcher::plain(&plugins).map_err(err)?;
    if plugin == Plugin::Browser && !plugins.join("vise-menu.asi").is_file() {
        return Err("Install VISE with the VISE menu first.".into());
    }
    let dest = plugins.join(plugin.name());
    let existing = dest.try_exists().map_err(err)?;
    if existing {
        launcher::plain(&dest).map_err(err)?;
        if same_file(source, &dest) {
            return Ok(());
        }
        if !replace {
            return Err(format!("A different copy of {} is installed. Use the update button in setup to replace it.", plugin.name()));
        }
    }
    launcher::plain(source).map_err(err)?;
    let mut input = fs::File::open(source).map_err(err)?;
    let mut stage = tempfile::NamedTempFile::new_in(&plugins).map_err(err)?;
    if std::io::copy(&mut input, &mut stage).map_err(err)? == 0 {
        return Err(format!("The bundled {} is empty.", plugin.name()));
    }
    if existing {
        stage.persist(dest).map_err(err)?;
    } else {
        stage.persist_noclobber(dest).map_err(err)?;
    }
    Ok(())
}

// A runner at the stock cap needs the new menu BEFORE the converter checks
// vehicle 24. Never grant this capacity to an arbitrary export directory.
fn pool_upgrade(dir: &Path, root: &Path) -> Option<(PathBuf, PathBuf)> {
    let folder = runner(dir)?;
    if launcher::vehicles(&folder).ok()? != root || !folder.join("plugins/vise-menu.asi").is_file() {
        return None;
    }
    let source = Plugin::Browser.source().ok()?;
    launcher::vehicle_limit::expands_pool(&source).then_some((folder, source))
}

pub(super) fn capacity(dir: &Path, root: &Path) -> (launcher::vehicle_limit::Gameconfig, usize) {
    use launcher::vehicle_limit::{detect, Gameconfig};
    let current = root.parent().and_then(Path::parent).map_or(Gameconfig::Missing, detect);
    let next = if current != current.with_browser() && pool_upgrade(dir, root).is_some() {
        current.with_browser()
    } else {
        current
    };
    (next, current.limit())
}

pub(super) fn prepare_pool(dir: &Path, root: &Path) -> Result<()> {
    if let Some((folder, source)) = pool_upgrade(dir, root) {
        launcher::ensure_game_closed().map_err(err)?;
        copy_plugin(&source, &folder, Plugin::Browser, true)?;
    }
    // The standalone converter and collection publisher both recheck the
    // installed plugin on disk before accepting any extra vehicles.
    Ok(())
}

// Only the selected VISE runner can receive executable plugins. A package
// operation has already succeeded by this point, so report setup separately.
pub(super) fn vehicle_plugins(dir: &Path, root: &Path, vehicle: Option<&str>) -> Option<String> {
    let mut messages = vec![];
    if let Some(folder) = runner(dir).filter(|p| launcher::vehicles(p).ok().as_deref() == Some(root)) {
        if let Err(e) = install(dir, &folder, Plugin::Browser, true) {
            messages.push(format!("Vehicle installation succeeded. {e} Check Settings → Open setup → Workshop menu."));
        }
    }
    messages.extend(flight_plugin(dir, root, vehicle));
    (!messages.is_empty()).then(|| messages.join("\n"))
}

// Wheels need the menu but do not change the vehicles, so the arrival effects stay as they are.
pub(super) fn update_menu(dir: &Path, root: &Path) -> Result<()> {
    let Some(folder) = runner(dir).filter(|p| launcher::vehicles(p).ok().as_deref() == Some(root)) else {
        return Ok(());
    };
    launcher::ensure_game_closed().map_err(err)?;
    copy_plugin(&Plugin::Browser.source()?, &folder, Plugin::Browser, true)
}

// This marker is only emitted for packages with both flight modes. The shared
// handling catalog can also contain ordinary cars, so its presence isn't enough.
pub(super) fn flight_plugin(dir: &Path, root: &Path, vehicle: Option<&str>) -> Option<String> {
    let flight = |p: &Path| p.join("rvr-vtol.txt").is_file();
    let needed = match vehicle {
        Some(name) => flight(&root.join(name)),
        None => super::entries(root).iter().any(|p| flight(p)),
    };
    // Refresh an existing switch even when the next vehicle is a car. Only
    // introduce a missing switch when the installed package actually uses it.
    let folder = runner(dir);
    let state = Plugin::Vtol.state(folder.as_deref());
    if !needed && state != PluginState::Different { return None; }
    let attempt = || -> Result<()> {
        let folder = folder.ok_or("Choose your VISE runner.")?;
        if launcher::vehicles(&folder).map_err(err)? != root {
            if !needed { return Ok(()); }
            return Err("The active vehicles folder differs from the selected runner.".into());
        }
        match state {
            PluginState::Installed => Ok(()),
            _ => install(dir, &folder, Plugin::Vtol, true),
        }
    };
    // Vehicle publication already succeeded. Report plugin failures separately.
    attempt().err().map(|e| format!("Vehicle installation succeeded. {e} Go to Settings → Open setup to install or update the VTOL switch."))
}

fn unpack(file: &Path, out: &Path, release: &ViseRelease) -> Result<PathBuf> {
    let bytes = fs::read(file).map_err(err)?;
    if bytes.len() as u64 != release.size || Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>()
        != release.digest
    {
        return Err("VISE download failed checksum verification. Nothing was installed.".into());
    }
    zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(err)?
        .extract(out)
        .map_err(err)?;
    let root = out.join(bundle(&release.version));
    if !root.join("Install-VISE.cmd").is_file() {
        return Err("Missing VISE installer.".into());
    }
    Ok(root)
}
pub(super) fn system(program: &str) -> Result<Command> {
    let mut cmd = Command::new(
        PathBuf::from(std::env::var_os("SystemRoot").ok_or("Windows folder unavailable")?)
            .join("System32")
            .join(program),
    );
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    Ok(cmd)
}
#[derive(serde::Deserialize)]
pub(super) struct Upgrade {
    current: String,
    version: String,
    digest: String,
}

fn check_target(dir: &Path, folder: &Path, upgrade: Option<&Upgrade>) -> Result<(Option<Version>, String)> {
    if runner(dir).as_deref() != Some(folder) || !launcher::valid_runner(folder) {
        return Err("Runner folder changed. Select the runner folder again.".into());
    }
    // The runner bundle starts VISE from a proxy DLL, which Coroq never loads.
    if launcher::coroq_hook(folder) {
        return Err(COROQ_VISE.into());
    }
    if let Some(request) = upgrade {
        let (version, menu) = installed(folder)
            .ok_or("Unknown VISE installation. Use the official installer to repair it.")?;
        if version.to_string() != request.current || launcher::vehicles(folder).is_err()
            || !folder.join("xinput1_4.dll").is_file() || folder.join("xinput1_4.dll.off").exists()
        {
            return Err("VISE changed or is disabled. Refresh setup before upgrading.".into());
        }
        launcher::ensure_game_closed().map_err(err)?;
        return Ok((Some(version), menu));
    }
    if launcher::vehicles(folder).is_ok() {
        return Err("VISE is already installed. Refresh setup.".into());
    }
    if [
        "vise_core.dll",
        "plugins/vise-vfs.asi",
        MANIFEST,
        "xinput1_4.dll.off",
    ]
    .iter()
    .any(|f| folder.join(f).exists())
    {
        return Err("An incomplete or disabled VISE installation was found. Repair it with the official installer, then check again.".into());
    }
    launcher::ensure_game_closed().map_err(err)?;
    Ok((None, "vise".into()))
}

#[tauri::command]
pub(super) async fn install_vise(app: tauri::AppHandle, folder: PathBuf, upgrade: Option<Upgrade>) -> Result<()> {
    let dir = data(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = updates::install_lock()?;
        download_install(&dir, &folder, upgrade.as_ref())?;
        if upgrade.is_none() {
            install(&dir, &folder, Plugin::Vtol, false)
                .map_err(|e| format!("VISE installed, but the VTOL switch could not be installed. {e}"))?;
        }
        // Preserve the user's menu selection and any independently installed ASI on upgrade.
        if upgrade.is_none() || (folder.join("plugins/vise-menu.asi").is_file()
            && Plugin::Browser.state(Some(&folder)) != PluginState::Different) {
            install(&dir, &folder, Plugin::Browser, false)
                .map_err(|e| format!("VISE installed. Check the Workshop menu in setup. {e}"))?;
        }
        Ok(())
    })
    .await
    .map_err(err)?
}

fn download_install(dir: &Path, folder: &Path, upgrade: Option<&Upgrade>) -> Result<()> {
    let target = check_target(dir, folder, upgrade)?;
    // Resolve again at click time. Only GitHub supplies the version, URL components and digest.
    let release = resolve(updates::latest_release(VISE_API)?, target.0.as_ref())?
        .ok_or("No newer stable VISE release is available. Check again.")?;
    if upgrade.is_some_and(|u| u.version != release.version || u.digest != release.digest) {
        return Err("The VISE release changed. Check for updates again.".into());
    }
    let tmp = tempfile::tempdir().map_err(err)?;
    let zip = tmp.path().join("vise.zip");
    let url = format!("https://github.com/letilav0/VISE/releases/download/v{}/{}.zip",
        release.version, bundle(&release.version));
    updates::download(&url, &zip, release.size, 180)?;
    let bundle = unpack(&zip, tmp.path(), &release)?;
    if check_target(dir, folder, upgrade)? != target || super::jobs::busy()? {
        return Err("Setup changed or the queue is active. Try again after it finishes.".into());
    }
    run_installer(&bundle, folder, &release.version, &target.1)
}

fn run_installer(bundle: &Path, folder: &Path, version: &str, menu: &str) -> Result<()> {
    // Keep the command fixed. Expand the picker path once inside quotes, with delayed expansion off.
    let mut cmd = system("cmd.exe")?;
    cmd.current_dir(bundle).env("WORKSHOP_VODKA_DIR", folder)
        .env("WORKSHOP_VISE_MENU", menu);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.raw_arg(
            r#"/d /v:off /c .\Install-VISE.cmd /install "%WORKSHOP_VODKA_DIR%" -Menu "%WORKSHOP_VISE_MENU%""#,
        );
    }
    #[cfg(not(windows))]
    return Err("VISE setup requires Windows.".into());
    let result = cmd.output().map_err(err)?;
    if !result.status.success()
        || launcher::vehicles(folder).is_err()
        || !installed(folder).is_some_and(|(v, m)| v.to_string() == version && m == menu)
        || (matches!(menu, "vise" | "kerosene") && !folder.join("plugins/vise-menu.asi").is_file())
        || !folder.join("xinput1_4.dll").is_file()
    {
        let log = format!(
            "{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        let tail = log
            .lines()
            .rev()
            .take(4)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(" ");
        return Err(format!("VISE installation could not be verified. {tail}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn menu_plugins_use_checkout_builds_only_outside_portable_bundles() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("workshop/src-tauri")).unwrap();
        fs::write(root.join("workshop/src-tauri/Cargo.toml"), "").unwrap();
        for (plugin, build) in [
            (Plugin::Browser, "target/vehicle-browser/Release"),
            (Plugin::Vtol, "target/workshop-vtol/Release"),
        ] {
            assert!(plugin.source_in(root).unwrap_err().contains("build:menu-plugins"));
            let src = root.join(build).join(plugin.name());
            fs::create_dir_all(src.parent().unwrap()).unwrap();
            fs::write(&src, b"local").unwrap();
            assert_eq!(plugin.source_in(root).unwrap(), src);
        }

        fs::write(root.join("rageconv.exe"), b"converter").unwrap();
        fs::create_dir(root.join("rageconv")).unwrap();
        for plugin in [Plugin::Browser, Plugin::Vtol] {
            assert!(plugin.source_in(root).unwrap_err().contains("Workshop ZIP"));
            let bundled = root.join("rageconv").join(plugin.name());
            fs::write(&bundled, b"bundled").unwrap();
            assert_eq!(plugin.source_in(root).unwrap(), bundled);
        }
    }

    #[test]
    fn selected_runner_is_distinct_from_vise() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path();
        fs::write(dir.join("runner-path.txt"), dir.to_str().unwrap()).unwrap();
        assert!(runner(dir).is_none());
        fs::write(dir.join("vodka.exe"), "").unwrap();
        assert_eq!(runner(dir).as_deref(), Some(dir));
        assert!(target(dir).is_none());
        fs::create_dir(dir.join("plugins")).unwrap();
        for file in ["vise_core.dll", "plugins/vise-vfs.asi"] {
            fs::write(dir.join(file), "").unwrap()
        }
        assert_eq!(target(dir).unwrap(), dir.join("mods/stream/vehicles"));
        assert!(check_target(dir, dir, None).is_err());
    }
    #[test]
    fn browser_requires_vise_menu_and_preserves_existing_plugins() {
        let tmp = tempfile::tempdir().unwrap();
        let runner = tmp.path();
        let plugins = runner.join("plugins");
        fs::create_dir(&plugins).unwrap();
        fs::write(runner.join("vise_core.dll"), b"core").unwrap();
        fs::write(plugins.join("vise-vfs.asi"), b"vfs").unwrap();
        let source = runner.join(Plugin::Browser.name());
        fs::write(&source, b"browser").unwrap();
        let copy = || copy_plugin(&source, runner, Plugin::Browser, false);
        assert!(copy().is_err());
        let dest = plugins.join(Plugin::Browser.name());
        assert!(!dest.exists());
        fs::write(plugins.join("vise-menu.asi"), b"menu").unwrap();
        copy().unwrap();
        fs::write(&source, b"other").unwrap();
        assert!(copy().is_err());
        assert_eq!(fs::read(dest).unwrap(), b"browser");
        assert_eq!(fs::read(plugins.join("vise-menu.asi")).unwrap(), b"menu");
    }

    #[test]
    fn vtol_updates_without_a_menu_or_backup() {
        let tmp = tempfile::tempdir().unwrap();
        let runner = tmp.path();
        let plugins = runner.join("plugins");
        fs::create_dir(&plugins).unwrap();
        let src = runner.join(Plugin::Vtol.name());
        let dest = plugins.join(Plugin::Vtol.name());
        fs::write(&src, b"flight").unwrap();
        let copy = |replace| copy_plugin(&src, runner, Plugin::Vtol, replace);
        assert!(copy(false).is_err());
        fs::write(runner.join("vise_core.dll"), b"core").unwrap();
        fs::write(plugins.join("vise-vfs.asi"), b"vfs").unwrap();
        copy(false).unwrap();
        copy(false).unwrap();
        assert!(same_file(&src, &dest));
        fs::write(&src, b"second").unwrap();
        assert!(!same_file(&src, &dest));
        assert!(copy(false).is_err());
        assert_eq!(fs::read(&dest).unwrap(), b"flight");
        copy(true).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"second");
        copy(true).unwrap();
        fs::write(&src, b"").unwrap();
        assert!(copy(true).is_err());
        assert_eq!(fs::read(&dest).unwrap(), b"second");
        assert_eq!(fs::read_dir(&plugins).unwrap().count(), 2); // VFS and VTOL only
        assert!(!plugins.join(Plugin::Browser.name()).exists());
    }

    #[test]
    fn only_flight_packages_trigger_setup_and_custom_paths_do_not_redirect_it() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        fs::write(dir.join("runner-path.txt"), dir.to_str().unwrap()).unwrap();
        fs::write(dir.join("vodka.exe"), "").unwrap();
        fs::create_dir(dir.join("plugins")).unwrap();
        fs::write(dir.join("vise_core.dll"), "").unwrap();
        fs::write(dir.join("plugins/vise-vfs.asi"), "").unwrap();
        let root = dir.join("custom");
        fs::create_dir_all(root.join("jet")).unwrap();
        fs::write(root.join("jet/rvr-ground.txt"), "").unwrap();
        assert!(flight_plugin(dir, &root, None).is_none());
        fs::write(root.join("jet/rvr-vtol.txt"), "").unwrap();
        assert!(flight_plugin(dir, &root, Some("car")).is_none());
        for name in [Some("jet"), None] {
            assert!(flight_plugin(dir, &root, name).unwrap().contains("differs"));
        }
        assert!(!dir.join("plugins/workshop-vtol.asi").exists());
    }

    #[test]
    #[ignore = "requires build:menu-plugins in this checkout and the game closed"]
    fn checkout_vehicle_plugins() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let runner = dir.join("test runner");
        fs::create_dir_all(runner.join("plugins")).unwrap();
        fs::write(dir.join("runner-path.txt"), runner.to_str().unwrap()).unwrap();
        for file in ["vodka.exe", "vise_core.dll", "plugins/vise-vfs.asi", "plugins/vise-menu.asi"] {
            fs::write(runner.join(file), b"fixture").unwrap();
        }
        // Leave the vehicle directory absent so arrivals need no game assets.
        let root = target(dir).unwrap();
        assert_eq!(vehicle_plugins(dir, &root, Some("car")), None);
        assert_eq!(Plugin::Browser.state(Some(&runner)), PluginState::Installed);
        assert_eq!(Plugin::Vtol.state(Some(&runner)), PluginState::Missing);
        fs::write(runner.join("plugins/workshop-vtol.asi"), b"old").unwrap();
        assert_eq!(vehicle_plugins(dir, &root, None), None);
        for plugin in [Plugin::Browser, Plugin::Vtol] {
            let dest = runner.join("plugins").join(plugin.name());
            assert!(same_file(&plugin.source().unwrap(), &dest));
        }
    }

    #[test]
    #[ignore = "requires extracted WORKSHOP_BUILD and WORKSHOP_TEST_VEHICLE with the game closed"]
    fn portable_menu_and_arrivals() {
        const TEST: &str = "setup::tests::portable_menu_and_arrivals";
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        if let Some(build) = std::env::var_os("WORKSHOP_BUILD") {
            let build = PathBuf::from(build);
            fs::create_dir(dir.join("rageconv")).unwrap();
            for file in ["rageconv.exe", "rageconv/workshop-browser.asi", "rageconv/workshop-vtol.asi"] {
                fs::copy(build.join(file), dir.join(file)).unwrap();
            }
            let exe = dir.join("vehicle-workshop.exe");
            fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
            assert!(Command::new(exe).env_remove("WORKSHOP_BUILD")
                .args(["--ignored", "--exact", TEST, "--nocapture"]).status().unwrap().success());
            return;
        }
        let runner = dir.join("test runner");
        fs::create_dir_all(runner.join("plugins")).unwrap();
        fs::write(dir.join("runner-path.txt"), runner.to_str().unwrap()).unwrap();
        for f in ["vodka.exe", "vise_core.dll", "plugins/vise-vfs.asi", "plugins/vise-menu.asi"] {
            fs::write(runner.join(f), b"fixture").unwrap();
        }
        let root = target(dir).unwrap();
        let model = PathBuf::from(std::env::var_os("WORKSHOP_TEST_VEHICLE").unwrap());
        let name = model.file_name().unwrap().to_str().unwrap();
        fs::create_dir_all(root.join(name).join("addon")).unwrap();
        for file in ["rvr-package.ini".to_string(), format!("addon/{name}.zft")] {
            fs::copy(model.join(&file), root.join(name).join(file)).unwrap();
        }
        let dest = runner.join("plugins/workshop-browser.asi");
        let vtol = runner.join("plugins/workshop-vtol.asi");
        use launcher::vehicle_limit::{check_install, Gameconfig};
        let mods = runner.join("mods");
        assert_eq!(capacity(dir, &root), (Gameconfig::Browser, 23));
        prepare_pool(dir, &dir.join("other")).unwrap();
        assert!(vehicle_plugins(dir, &dir.join("other"), Some(name)).is_none());
        assert!(!dest.exists());
        fs::write(&dest, b"old menu").unwrap();
        assert!(check_install(&mods, 23, 1).is_err());
        prepare_pool(dir, &root).unwrap();
        assert_eq!(capacity(dir, &root), (Gameconfig::Browser, 185));
        assert!(check_install(&mods, 23, 1).is_ok());
        assert!(check_install(&mods, 185, 1).is_err());
        assert_eq!(vehicle_plugins(dir, &root, Some(name)), None);
        assert!(same_file(&Plugin::Browser.source().unwrap(), &dest));
        assert!(!vtol.exists());
        let addon = runner.join("mods/stream/workshop-arrivals/addon");
        assert_eq!(fs::read_dir(&addon).unwrap().count(), 14);
        let bolt = addon.join("vw_forked_lightning.zdr");
        fs::remove_file(&bolt).unwrap();
        assert_eq!(vehicle_plugins(dir, &root, None), None);
        assert!(bolt.is_file());
        for vehicle in [Some(name), None] {
            fs::write(&dest, b"old menu").unwrap();
            fs::write(&vtol, b"old switch").unwrap();
            assert_eq!(vehicle_plugins(dir, &dir.join("other"), vehicle), None);
            assert_eq!(fs::read(&dest).unwrap(), b"old menu");
            assert_eq!(fs::read(&vtol).unwrap(), b"old switch");
            assert_eq!(vehicle_plugins(dir, &root, vehicle), None);
            assert!(same_file(&Plugin::Browser.source().unwrap(), &dest));
            assert!(same_file(&Plugin::Vtol.source().unwrap(), &vtol));
            // Only the two VISE plugins and the two Workshop plugins remain.
            assert_eq!(fs::read_dir(runner.join("plugins")).unwrap().count(), 4);
            assert_eq!(fs::read(runner.join("plugins/vise-menu.asi")).unwrap(), b"fixture");
        }
    }

    #[test]
    #[ignore = "requires WORKSHOP_VTOL_ASI with the game closed"]
    fn portable_vtol_install() {
        // Run the test binary in an extracted layout to exercise real bundle discovery.
        const TEST: &str = "setup::tests::portable_vtol_install";
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        if let Some(src) = std::env::var_os("WORKSHOP_VTOL_ASI") {
            fs::create_dir(dir.join("rageconv")).unwrap();
            fs::copy(src, dir.join("rageconv/workshop-vtol.asi")).unwrap();
            fs::write(dir.join("rageconv.exe"), b"test").unwrap();
            let exe = dir.join("vehicle-workshop.exe");
            fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
            assert!(Command::new(exe)
                .env_remove("WORKSHOP_VTOL_ASI")
                .args(["--ignored", "--exact", TEST])
                .status()
                .unwrap()
                .success());
            return;
        }
        let src = Plugin::Vtol.source().unwrap();
        for (exe, name) in [("vodka.exe", Some("jet")), ("victory-suspect.exe", None)] {
            let runner = dir.join(exe.replace(".exe", " runner"));
            fs::create_dir_all(runner.join("plugins")).unwrap();
            fs::write(dir.join("runner-path.txt"), runner.to_str().unwrap()).unwrap();
            for f in [exe, "vise_core.dll", "plugins/vise-vfs.asi"] {
                fs::write(runner.join(f), b"fixture").unwrap();
            }
            let root = target(dir).unwrap();
            fs::create_dir_all(root.join("jet")).unwrap();
            fs::write(root.join("jet/rvr-vtol.txt"), b"fixture").unwrap();
            let dest = runner.join("plugins/workshop-vtol.asi");
            assert_eq!(flight_plugin(dir, &root, name), None);
            assert!(same_file(&src, &dest));
            assert_eq!(flight_plugin(dir, &root, name), None);
            fs::write(&dest, b"previous").unwrap();
            assert_eq!(flight_plugin(dir, &root, name), None);
            assert_eq!(fs::read_dir(runner.join("plugins")).unwrap().count(), 2);
            assert!(same_file(&src, &dest));
        }
    }

    #[test]
    fn vodka_continued_uses_the_selected_folder_and_existing_vise_installation() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path();
        let folder = dir.join("Vodka Continued");
        fs::create_dir_all(folder.join("plugins")).unwrap();
        fs::write(dir.join("runner-path.txt"), folder.to_str().unwrap()).unwrap();
        fs::write(folder.join("vodka-continued-launcher.exe"), "").unwrap();
        assert!(runner(dir).is_none());

        fs::write(folder.join("vodka-continued.exe"), "").unwrap();
        assert_eq!(launcher::runner_folder(&folder).as_ref(), Some(&folder));
        assert_eq!(runner(dir).as_ref(), Some(&folder));
        assert!(target(dir).is_none());
        fs::write(folder.join("vise_core.dll"), "").unwrap();
        fs::write(folder.join("plugins/vise-vfs.asi"), "").unwrap();
        assert_eq!(target(dir).unwrap(), folder.join("mods/stream/vehicles"));
    }

    #[test]
    fn coroq_uses_its_vise_hook_folder_and_never_the_runner_bundle() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path();
        let vise = dir.join("VISE-Hook");
        fs::create_dir_all(vise.join("plugins")).unwrap();
        fs::write(dir.join("runner-path.txt"), vise.to_str().unwrap()).unwrap();
        assert!(runner(dir).is_none());
        fs::write(vise.join("vise_kelvaroq_hook.dll"), "").unwrap();
        assert_eq!(runner(dir).as_ref(), Some(&vise));
        assert!(target(dir).is_none());
        assert_eq!(check_target(dir, &vise, None).unwrap_err(), COROQ_VISE);
        fs::write(vise.join("vise_core.dll"), "").unwrap();
        fs::write(vise.join("plugins/vise-vfs.asi"), "").unwrap();
        assert_eq!(target(dir).unwrap(), vise.join("mods/stream/vehicles"));
        assert_eq!(check_target(dir, &vise, None).unwrap_err(), COROQ_VISE);
    }

    #[test]
    fn accepts_a_manually_selected_suspect_build() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path();
        fs::write(dir.join("runner-path.txt"), dir.to_str().unwrap()).unwrap();
        fs::write(dir.join("VIctory-Suspect-Launcher.exe"), "").unwrap();
        assert!(runner(dir).is_none());
        fs::write(dir.join("victory-suspect.exe"), "").unwrap();
        assert_eq!(runner(dir).as_deref(), Some(dir));
        assert!(target(dir).is_none());
        fs::create_dir(dir.join("plugins")).unwrap();
        fs::write(dir.join("vise_core.dll"), "").unwrap();
        fs::write(dir.join("plugins/vise-vfs.asi"), "").unwrap();
        assert_eq!(target(dir).unwrap(), dir.join("mods/stream/vehicles"));
    }

    #[test]
    fn larp_more_better_uses_the_runtime_for_both_folder_choices() {
        for exe in ["larp.exe", "larp-znver5.exe"] {
            let t = tempfile::tempdir().unwrap();
            let dir = t.path();
            let root = dir.join("LarpMoreBetter");
            let bin = root.join("bin");
            fs::create_dir_all(bin.join("plugins")).unwrap();
            fs::write(root.join("larp-launcher.exe"), "").unwrap();
            let saved = dir.join("runner-path.txt");
            fs::write(&saved, root.to_str().unwrap()).unwrap();
            assert!(runner(dir).is_none());
            fs::write(bin.join(exe), "").unwrap();
            assert_eq!(runner(dir).as_ref(), Some(&bin));
            assert!(target(dir).is_none());
            fs::write(bin.join("vise_core.dll"), "").unwrap();
            fs::write(bin.join("plugins/vise-vfs.asi"), "").unwrap();
            for selected in [&root, &bin] {
                fs::write(&saved, selected.to_str().unwrap()).unwrap();
                assert_eq!(target(dir).unwrap(), bin.join("mods/stream/vehicles"));
            }
        }
    }

    #[test]
    fn rejects_corrupt_download_before_extraction() {
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join("test.zip");
        fs::write(&file, b"modified").unwrap();
        let release = ViseRelease { version: "1.0.0".into(), digest: "00".repeat(32), size: 8 };
        assert!(unpack(&file, t.path(), &release).unwrap_err().contains("checksum"));
        assert!(!t.path().join(bundle(&release.version)).exists());
    }

    #[test]
    fn only_newer_stable_windows_runner_bundles_with_digests() {
        let current = Version::new(0, 9, 9);
        let mut json = serde_json::json!({
            "tag_name":"v0.9.10", "draft":false, "prerelease":false,
            "assets":[{"name":"VISE-Runner-Bundle-0.9.10-windows-x64.zip",
                "size":42, "digest":format!("sha256:{}", "ab".repeat(32))}]
        });
        let parse = |j: &serde_json::Value| serde_json::from_value(j.clone()).unwrap();
        assert_eq!(resolve(parse(&json), None).unwrap().unwrap().version, "0.9.10");
        assert!(resolve(parse(&json), Some(&current)).unwrap().is_some());
        for v in [Version::new(0,9,10),Version::new(1,0,0)] {
            assert!(resolve(parse(&json), Some(&v)).unwrap().is_none());
        }
        for prop in ["draft","prerelease"] {
            json[prop] = true.into();
            assert!(resolve(parse(&json), None).is_err());
            json[prop] = false.into();
        }
        json["assets"][0]["digest"] = serde_json::Value::Null;
        assert!(resolve(parse(&json), None).is_err());
        json["assets"][0]["digest"] = format!("sha256:{}", "ab".repeat(32)).into();
        json["assets"][0]["name"] = "VISE-Developer-SDK-0.9.10-windows-x64.zip".into();
        assert!(resolve(parse(&json), None).is_err());
    }

    #[test]
    fn reads_installed_bundle_and_validates_menu() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join(MANIFEST);
        let mut value = serde_json::json!({"schema":"vise.installer_manifest.v1",
            "bundle_name":"VISE-Runner-Bundle-0.9.9-windows-x64","trainer_menu":"kerosene"});
        fs::write(&file, format!("\u{feff}{value}")).unwrap();
        assert_eq!(installed(tmp.path()), Some((Version::new(0,9,9),"kerosene".into())));
        value["trainer_menu"] = "unknown".into();
        fs::write(&file, value.to_string()).unwrap();
        assert!(installed(tmp.path()).is_none());
    }

    #[test]
    #[ignore = "requires WORKSHOP_VISE_ZIP matching the latest official release"]
    fn verifies_official_archive() {
        let t = tempfile::tempdir().unwrap();
        let release = resolve(updates::latest_release(VISE_API).unwrap(), None).unwrap().unwrap();
        unpack(Path::new(&std::env::var_os("WORKSHOP_VISE_ZIP").unwrap()), t.path(), &release).unwrap();
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "downloads and runs official VISE in a disposable runner directory"]
    fn install_into_disposable_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let folder = tmp.path().join("Test Runner & Mods");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("vodka.exe"), b"test").unwrap();
        fs::write(tmp.path().join("runner-path.txt"), folder.to_str().unwrap()).unwrap();
        download_install(tmp.path(), &folder, None).unwrap();
        assert!(folder.join("plugins/vise-menu.asi").is_file());
        assert!(target(tmp.path()).is_some());
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires an older official WORKSHOP_VISE_PREVIOUS_ZIP and GitHub access"]
    fn upgrade_in_disposable_folder() -> Result<()> {
        let old = PathBuf::from(std::env::var_os("WORKSHOP_VISE_PREVIOUS_ZIP").unwrap());
        let name = old.file_name().unwrap().to_str().unwrap();
        let v = name.strip_prefix("VISE-Runner-Bundle-")
            .and_then(|s| s.strip_suffix("-windows-x64.zip"))
            .and_then(|s| Version::parse(s).ok()).unwrap();
        let url = format!("https://api.github.com/repos/letilav0/VISE/releases/tags/v{v}");
        let previous = resolve(updates::latest_release(&url)?, None)?.unwrap();
        let tmp = tempfile::tempdir().map_err(err)?;
        let folder = tmp.path().join("Test Runner & Mods");
        fs::create_dir(&folder).map_err(err)?;
        fs::write(folder.join("vodka.exe"), b"test").map_err(err)?;
        fs::write(tmp.path().join("runner-path.txt"), folder.to_str().unwrap()).map_err(err)?;
        let root = unpack(&old, tmp.path(), &previous)?;
        run_installer(&root, &folder, &previous.version, "vise")?;
        let plugin = folder.join("plugins/workshop-vtol.asi");
        let vehicle = folder.join("mods/stream/vehicles/example/rvr-package.ini");
        fs::create_dir_all(vehicle.parent().unwrap()).map_err(err)?;
        fs::write(&plugin, b"test plugin").map_err(err)?;
        fs::write(&vehicle, b"test vehicle").map_err(err)?;
        let latest = resolve(updates::latest_release(VISE_API)?, Some(&v))?.unwrap();
        let request = Upgrade { current: v.to_string(), version: latest.version, digest: latest.digest };
        download_install(tmp.path(), &folder, Some(&request))?;
        assert_eq!(vise_version(&folder), Some(request.version.clone()));
        assert!(check_target(tmp.path(), &folder, Some(&request)).is_err());
        assert_eq!(fs::read(plugin).unwrap(), b"test plugin");
        assert_eq!(fs::read(vehicle).unwrap(), b"test vehicle");
        Ok(())
    }
}
