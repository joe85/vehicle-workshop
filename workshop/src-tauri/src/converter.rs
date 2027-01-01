//! Run the CLI in a child process so a failed conversion cannot crash Workshop.
use super::{data, err, imported, project, safe, Result};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

pub(super) fn portable_dir() -> Option<PathBuf> {
    let dir = std::env::current_exe().ok()?.parent()?.to_owned();
    dir.join("rageconv.exe").is_file().then_some(dir)
}

pub(super) fn binary() -> PathBuf {
    match portable_dir() {
        Some(dir) => dir.join("rageconv.exe"),
        None => project().join("target/release/rageconv.exe"),
    }
}

/// The converter derives the shared props and cached vehicle silhouettes
/// from local game files. No game assets are shipped in the portable build.
pub(super) fn arrivals(dir: &Path, root: &Path, vehicle: Option<&str>) -> Result<Option<String>> {
    if !root.is_dir() { return Ok(None); }
    let game = super::references::game(dir).ok_or("Choose the GTA VI game folder to build arrival effects.")?;
    let mut cmd = Command::new(binary());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let output = cmd.args(["workshop", "arrivals"]).arg(root).arg(game.join("levels.rpf"))
        .args(vehicle).output().map_err(err)?;
    if !output.status.success() {
        return Err(format!("Workshop arrival effects could not be prepared. {}", String::from_utf8_lossy(&output.stderr).trim()));
    }
    let message = String::from_utf8_lossy(&output.stdout);
    Ok(vehicle.filter(|_| !message.trim().is_empty()).map(|_| message.trim().to_owned()))
}

pub(super) fn audio_available(dir: &Path) -> bool {
    dir.join("references/1.0.2.1/engine-bank.dat").is_file()
        && super::references::game(dir).is_some_and(|g| g.join("audio.rpf").is_file())
}

pub(super) fn package(root: &Path, dir: &Path, name: &str, action: &str, tune: Option<&super::TuneSettings>) -> Result<Command> {
    let game = super::references::game(dir).ok_or("Choose the GTA VI game folder in Settings.")?;
    let vi = dir.join("references/1.0.2.1");
    let donor = if !matches!(action, "prepare" | "reconvert" | "rebuild" | "install") {
        None
    } else if let Some(edit) = tune {
        edit.donor.clone()
    } else {
        // Plate-only edits and plain rebuilds reuse the persisted donor.
        name.strip_suffix("_gta5").filter(|n| safe(n))
            .and_then(|base| source(&dir.join("imports"), base).ok())
            .map(|folder| folder.join("workshop-tune.json"))
            .filter(|p| p.symlink_metadata().is_ok_and(|m| m.is_file() && m.len() < 65536))
            .and_then(|p| serde_json::from_slice::<super::TuneSettings>(&fs::read(p).ok()?).ok())
            .and_then(|saved| saved.donor)
    };
    super::references::extract(&game, &vi, donor.as_deref(), !matches!(action,"tuning"|"prepare"|"reconvert"))?;
    let mut cmd = package_command(dir, Some(&game));
    cmd.env("RAGECONV_SHARED_TEXTURES", dir.join("shared_textures"))
        .arg(root)
        .arg(dir.join("imports"))
        .arg(name)
        .arg(action)
        .arg(vi);
    Ok(cmd)
}

/// The converter compares saved packages with these settings, so every command that reads or builds one needs them.
fn package_command(dir: &Path, game: Option<&Path>) -> Command {
    let mut cmd = Command::new(binary());
    cmd.env_remove("RAGECONV_AUDIO_ARCHIVE");
    if let Some(game) = game.filter(|_| audio_available(dir)) {
        cmd.env("RAGECONV_AUDIO_ARCHIVE", game.join("audio.rpf"));
    }
    cmd.current_dir(project()).env("RAGECONV_ROOT", project()).arg("workshop");
    cmd
}

/// Lists what a vehicle can do in the game, from the package that is installed or would be installed next.
pub(super) fn features(root: &Path, dir: &Path, name: &str) -> Command {
    let mut cmd = package_command(dir, super::references::game(dir).as_deref());
    cmd.arg("features").arg(root).arg(dir.join("imports")).arg(name);
    cmd
}

pub(super) fn source(library: &Path, name: &str) -> Result<PathBuf> {
    if !safe(name) || name.starts_with('-') {
        return Err("Invalid import name".into());
    }
    let folder = library.join(name);
    if fs::symlink_metadata(&folder)
        .map_err(err)?
        .file_type()
        .is_symlink()
        || folder.canonicalize().map_err(err)?.parent()
            != Some(&library.canonicalize().map_err(err)?)
        || imported(folder.clone()).is_none()
    {
        return Err("Expected a local vehicle import".into());
    }
    Ok(folder)
}

#[tauri::command]
pub(super) fn remove_import(app: tauri::AppHandle, name: String) -> Result<()> {
    let dir = data(&app)?;
    let model = format!("{name}_gta5");
    let root = super::vehicles_root(&dir);
    if root.join(&model).exists()
        || root
            .parent()
            .and_then(Path::parent)
            .is_some_and(|m| m.join(".workshop/vehicles").join(&model).exists())
        || dir.join("prepared").join(&model).exists()
    {
        return Err("Connect the game and VISE in Settings to remove a prepared vehicle.".into());
    }
    fs::remove_dir_all(source(&dir.join("imports"), &name)?).map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deletion_requires_a_direct_vehicle_import() {
        let tmp = tempfile::tempdir().unwrap();
        let folder = tmp.path().join("demo");
        fs::create_dir(&folder).unwrap();
        assert!(source(tmp.path(), "demo").is_err());
        fs::write(folder.join("demo.yft"), b"fixture").unwrap();
        assert_eq!(source(tmp.path(), "demo").unwrap(), folder);
        for name in ["..", "../demo", "-o", "demo/.."] {
            assert!(source(tmp.path(), name).is_err());
        }
    }
}
