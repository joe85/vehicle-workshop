use super::{data, err, launcher, Result};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const BUNDLE: &str = "VISE-Runner-Bundle-0.9.1-windows-x64";
const SHA256: &str = "22237d6acde43eb4e04fc2fcad8d23ce2191569620d764fead37f52ffe84a0b9";

fn valid(folder: &Path) -> bool {
    folder.is_absolute()
        && ["vodka.exe", launcher::SUSPECT_EXE, launcher::DARNER_EXE]
            .iter()
            .any(|exe| folder.join(exe).is_file())
}
pub fn runner(dir: &Path) -> Option<PathBuf> {
    match fs::read_to_string(dir.join("runner-path.txt")) {
        Ok(path) => Some(PathBuf::from(path)).filter(|p| valid(p)),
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
        .set_title("Choose the folder containing vodka.exe, victory-suspect.exe or darner.exe")
        .pick_folder()
        .await
    {
        if !valid(folder.path()) {
            return Err("Choose the folder containing vodka.exe, victory-suspect.exe or darner.exe.".into());
        }
        let dir = data(&app)?;
        fs::write(
            dir.join("runner-path.txt"),
            folder.path().to_str().ok_or("Invalid folder name")?,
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
        super::converter::portable_dir()
            .map(|p| p.join("rageconv").join(self.name()))
            .filter(|p| p.is_file())
            .ok_or_else(|| {
                format!(
                    "Missing rageconv/{}. Extract the complete Workshop ZIP.",
                    self.name()
                )
            })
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
pub(super) fn install_plugin(
    app: tauri::AppHandle,
    folder: PathBuf,
    plugin: Plugin,
    replace: bool,
) -> Result<()> {
    install(&data(&app)?, &folder, plugin, replace)
}

fn install(dir: &Path, folder: &Path, plugin: Plugin, replace: bool) -> Result<()> {
    if runner(dir).as_deref() != Some(folder) || !valid(folder) {
        return Err("Runner folder changed. Check setup again.".into());
    }
    launcher::ensure_game_closed().map_err(err)?;
    copy_plugin(&plugin.source()?, folder, plugin, replace)
}

fn copy_plugin(source: &Path, folder: &Path, plugin: Plugin, replace: bool) -> Result<()> {
    launcher::vehicles(folder).map_err(err)?;
    let plugins = folder.join("plugins");
    launcher::plain(&plugins).map_err(err)?;
    if plugin == Plugin::Browser && !plugins.join("vise-menu.asi").is_file() {
        return Err("Install VISE 0.9.1 with the VISE menu first.".into());
    }
    let dest = plugins.join(plugin.name());
    if dest.try_exists().map_err(err)? {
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
    if replace {
        stage.persist(dest).map_err(err)?;
    } else {
        stage.persist_noclobber(dest).map_err(err)?;
    }
    Ok(())
}

// This marker is only emitted for packages with both flight modes. The shared
// handling catalog can also contain ordinary cars, so its presence isn't enough.
pub(super) fn flight_plugin(dir: &Path, root: &Path, vehicle: Option<&str>) -> Option<String> {
    let flight = |p: &Path| p.join("rvr-vtol.txt").is_file();
    let needed = match vehicle {
        Some(name) => flight(&root.join(name)),
        None => super::entries(root).iter().any(|p| flight(p)),
    };
    if !needed {
        return None;
    }
    let attempt = || -> Result<()> {
        let folder = runner(dir).ok_or("Choose your VISE runner.")?;
        if launcher::vehicles(&folder).map_err(err)? != root {
            return Err("The active vehicles folder differs from the selected runner.".into());
        }
        match Plugin::Vtol.state(Some(&folder)) {
            PluginState::Missing => install(dir, &folder, Plugin::Vtol, false),
            PluginState::Installed => Ok(()),
            PluginState::Different => Err("A different VTOL switch is already installed.".into()),
        }
    };
    // Vehicle publication already succeeded. Report plugin failures separately.
    attempt().err().map(|e| format!("Vehicle installation succeeded. {e} Go to Settings → Open setup to install or update the VTOL switch."))
}

fn unpack(file: &Path, out: &Path) -> Result<PathBuf> {
    let bytes = fs::read(file).map_err(err)?;
    if Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>()
        != SHA256
    {
        return Err("VISE download failed checksum verification. Nothing was installed.".into());
    }
    zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(err)?
        .extract(out)
        .map_err(err)?;
    let root = out.join(BUNDLE);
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
fn check_target(dir: &Path, folder: &Path) -> Result<()> {
    if runner(dir).as_deref() != Some(folder) || !valid(folder) {
        return Err("Runner folder changed. Select the runner folder again.".into());
    }
    if launcher::vehicles(folder).is_ok() {
        return Err("VISE is already installed. Refresh setup.".into());
    }
    if [
        "vise_core.dll",
        "plugins/vise-vfs.asi",
        ".vise-install-manifest.json",
        "xinput1_4.dll.off",
    ]
    .iter()
    .any(|f| folder.join(f).exists())
    {
        return Err("An incomplete or disabled VISE installation was found. Repair it with the official installer, then check again.".into());
    }
    launcher::ensure_game_closed().map_err(err)
}
#[tauri::command]
pub(super) async fn install_vise(app: tauri::AppHandle, folder: PathBuf) -> Result<()> {
    let dir = data(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        download_install(&dir, &folder)?;
        install(&dir, &folder, Plugin::Vtol, false)
            .map_err(|e| format!("VISE installed, but the VTOL switch could not be installed. {e}"))
    })
    .await
    .map_err(err)?
}
fn download_install(dir: &Path, folder: &Path) -> Result<()> {
    check_target(dir, folder)?;
    let tmp = tempfile::tempdir().map_err(err)?;
    let zip = tmp.path().join("vise.zip");
    let url = format!("https://github.com/letilav0/VISE/releases/download/v0.9.1/{BUNDLE}.zip");
    let download = system("curl.exe")?
        .args([
            "-q",
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--max-time",
            "180",
            "--max-filesize",
            "100000000",
            "--output",
        ])
        .arg(&zip)
        .arg(url)
        .output()
        .map_err(err)?;
    if !download.status.success() {
        return Err(format!(
            "VISE download failed. {}",
            String::from_utf8_lossy(&download.stderr)
        ));
    }
    let bundle = unpack(&zip, tmp.path())?;
    check_target(dir, folder)?;
    // Keep the command fixed. Expand the picker path once inside quotes, with delayed expansion off.
    let mut cmd = system("cmd.exe")?;
    cmd.current_dir(bundle).env("WORKSHOP_VODKA_DIR", folder);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.raw_arg(
            r#"/d /v:off /c .\Install-VISE.cmd /install "%WORKSHOP_VODKA_DIR%" -Menu vise"#,
        );
    }
    #[cfg(not(windows))]
    return Err("VISE setup requires Windows.".into());
    let result = cmd.output().map_err(err)?;
    if !result.status.success()
        || launcher::vehicles(folder).is_err()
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
        assert!(check_target(dir, dir).is_err());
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
    fn vtol_is_independent_of_menu_and_only_updates_on_request() {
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
        fs::write(&src, b"").unwrap();
        assert!(copy(true).is_err());
        assert_eq!(fs::read(&dest).unwrap(), b"second");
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
            assert!(flight_plugin(dir, &root, name)
                .unwrap()
                .contains("different"));
            assert_eq!(fs::read(&dest).unwrap(), b"previous");
            install(dir, &runner, Plugin::Vtol, true).unwrap();
            assert!(same_file(&src, &dest));
        }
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
    fn rejects_corrupt_download_before_extraction() {
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join("test.zip");
        fs::write(&file, b"modified").unwrap();
        assert!(unpack(&file, t.path()).unwrap_err().contains("checksum"));
        assert!(!t.path().join(BUNDLE).exists());
    }
    #[test]
    #[ignore = "requires WORKSHOP_VISE_ZIP"]
    fn verifies_official_archive() {
        let t = tempfile::tempdir().unwrap();
        unpack(
            Path::new(&std::env::var_os("WORKSHOP_VISE_ZIP").unwrap()),
            t.path(),
        )
        .unwrap();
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
        download_install(tmp.path(), &folder).unwrap();
        assert!(folder.join("plugins/vise-menu.asi").is_file());
        assert!(target(tmp.path()).is_some());
    }
}
