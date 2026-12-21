use super::{data, err, launcher, Result};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const BUNDLE: &str = "VISE-Runner-Bundle-0.9.0-windows-x64";
const SHA256: &str = "267dc614118ade7307a99246eaee01c975920d6eba5134f08eb2efddff7bce6d";

fn valid(folder: &Path) -> bool {
    folder.is_absolute()
        && (folder.join("vodka.exe").is_file() || folder.join(launcher::SUSPECT_EXE).is_file())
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
        .set_title("Choose the folder containing vodka.exe or victory-suspect.exe")
        .pick_folder()
        .await
    {
        if !valid(folder.path()) {
            return Err("Choose the folder containing vodka.exe or victory-suspect.exe.".into());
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
    launcher::closed().map_err(err)
}
#[tauri::command]
pub(super) async fn install_vise(app: tauri::AppHandle, folder: PathBuf) -> Result<()> {
    let dir = data(&app)?;
    tauri::async_runtime::spawn_blocking(move || download_install(dir, folder))
        .await
        .map_err(err)?
}
fn download_install(dir: PathBuf, folder: PathBuf) -> Result<()> {
    check_target(&dir, &folder)?;
    let tmp = tempfile::tempdir().map_err(err)?;
    let zip = tmp.path().join("vise.zip");
    let url = format!("https://github.com/letilav0/VISE/releases/download/v0.9.0/{BUNDLE}.zip");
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
            "14640432",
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
    check_target(&dir, &folder)?;
    // Keep the command fixed. Expand the picker path once inside quotes, with delayed expansion off.
    let mut cmd = system("cmd.exe")?;
    cmd.current_dir(bundle).env("WORKSHOP_VODKA_DIR", &folder);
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
        || launcher::vehicles(&folder).is_err()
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
        download_install(tmp.path().to_owned(), folder.clone()).unwrap();
        assert!(folder.join("plugins/vise-menu.asi").is_file());
        assert!(target(tmp.path()).is_some());
    }
}
