//! The Wheels page: a library of mod shop wheels. Only the installed ones are in the game.
use super::{converter, data, err, launcher, project, references, setup, vehicles_root, Result};
use std::{
    fs,
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
};

/// The files of a pack that matter: the wheels, and the two kinds of file that name them.
const WANTED: [&str; 3] = ["ydr", "meta", "lua"];
const MAX_ENTRIES: usize = 65_536;
const MAX_WHEEL: u64 = 256 * 1024 * 1024;
const MAX_TOTAL: u64 = 16 * 1024 * 1024 * 1024;

fn command(action: &str, dir: &Path) -> Command {
    let mut cmd = Command::new(converter::binary());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.current_dir(project())
        .env("RAGECONV_ROOT", project())
        .args(["workshop", "rims", action])
        .arg(dir)
        .stdin(Stdio::null());
    cmd
}
fn output(mut cmd: Command) -> Result<String> {
    let output = cmd.output().map_err(err)?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-".contains(&b))
}

#[tauri::command]
pub(super) async fn wheel_library(app: tauri::AppHandle) -> Result<serde_json::Value> {
    let dir = data(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut cmd = command("list", &dir);
        cmd.arg(vehicles_root(&dir));
        serde_json::from_str(output(cmd)?.trim()).map_err(err)
    })
    .await
    .map_err(err)?
}

#[tauri::command]
pub(super) async fn wheel_picture(app: tauri::AppHandle, id: String) -> Result<tauri::ipc::Response> {
    if !valid_id(&id) {
        return Err("Invalid wheel".into());
    }
    let path = data(&app)?.join("wheels").join(format!("{id}.png"));
    tauri::async_runtime::spawn_blocking(move || fs::read(path).map(tauri::ipc::Response::new).map_err(err))
        .await
        .map_err(err)?
}

#[tauri::command]
pub(super) async fn choose_wheel_files() -> Result<Option<Vec<PathBuf>>> {
    Ok(rfd::AsyncFileDialog::new()
        .add_filter("Wheel pack", &["zip", "7z", "rar", "ydr"])
        .pick_files()
        .await
        .map(|files| files.into_iter().map(|f| f.path().into()).collect()))
}

fn wanted(path: &Path) -> bool {
    path.extension()
        .and_then(|x| x.to_str())
        .is_some_and(|x| WANTED.iter().any(|w| x.eq_ignore_ascii_case(w)))
}

/// Unpacks into a temporary folder. File names come from the archive, so each one is rebuilt from safe letters.
struct Unpacked {
    dir: PathBuf,
    entries: usize,
    total: u64,
    wheels: usize,
}
impl Unpacked {
    /// Where an entry goes, or nothing if the pack does not need it.
    fn target(&mut self, raw: &str, size: u64) -> Result<Option<PathBuf>> {
        self.entries += 1;
        if self.entries > MAX_ENTRIES {
            return Err("This pack has too many files.".into());
        }
        let raw = raw.replace('\\', "/");
        let path = Path::new(&raw);
        if !wanted(path) {
            return Ok(None);
        }
        if path.components().any(|c| !matches!(c, Component::Normal(_) | Component::CurDir)) {
            return Err("This pack has an unsafe file path.".into());
        }
        self.total += size;
        if size > MAX_WHEEL || self.total > MAX_TOTAL {
            return Err("This pack is too large.".into());
        }
        let parts: Vec<String> = path
            .components()
            .filter_map(|c| match c {
                Component::Normal(s) => Some(s.to_string_lossy()),
                _ => None,
            })
            .map(|s| {
                let clean: String = s
                    .chars()
                    .take(80)
                    .map(|c| if c.is_ascii_alphanumeric() || " _-+.()".contains(c) { c } else { '_' })
                    .collect();
                clean.trim_matches([' ', '.']).to_owned()
            })
            .filter(|s| !s.is_empty())
            .collect();
        // The last folders are enough: they hold the name of the pack.
        let mut target = self.dir.clone();
        target.extend(&parts[parts.len().saturating_sub(4)..]);
        let ext = path.extension().and_then(|x| x.to_str()).unwrap_or_default().to_ascii_lowercase();
        target.set_extension(&ext);
        let mut n = 2;
        let stem = target.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        while target.exists() {
            target.set_file_name(format!("{stem}_{n}.{ext}"));
            n += 1;
        }
        fs::create_dir_all(target.parent().ok_or("Bad file path")?).map_err(err)?;
        self.wheels += usize::from(ext == "ydr");
        Ok(Some(target))
    }
    fn write(&mut self, raw: &str, size: u64, reader: &mut dyn Read) -> Result<()> {
        let Some(target) = self.target(raw, size)? else { return Ok(()) };
        let mut file = fs::File::create(target).map_err(err)?;
        let copied = std::io::copy(&mut reader.take(size + 1), &mut file).map_err(err)?;
        if copied != size {
            return Err("This pack is damaged.".into());
        }
        file.flush().map_err(err)
    }
    fn archive(&mut self, path: &Path) -> Result<()> {
        let kind = path.extension().and_then(|x| x.to_str()).unwrap_or_default().to_ascii_lowercase();
        match kind.as_str() {
            "zip" => {
                let mut zip = zip::ZipArchive::new(fs::File::open(path).map_err(err)?).map_err(err)?;
                for i in 0..zip.len() {
                    let mut entry = zip.by_index(i).map_err(err)?;
                    if entry.is_symlink() {
                        return Err("Archive links are unsupported.".into());
                    }
                    if !entry.is_dir() {
                        let (raw, size) = (entry.name().to_owned(), entry.size());
                        self.write(&raw, size, &mut entry)?;
                    }
                }
            }
            "7z" => {
                let mut reader = sevenz_rust2::ArchiveReader::new(
                    fs::File::open(path).map_err(err)?,
                    sevenz_rust2::Password::empty(),
                )
                .map_err(err)?;
                reader
                    .for_each_entries(|e, input| {
                        if !e.is_directory() {
                            self.write(e.name(), e.size(), input)
                                .map_err(|s| sevenz_rust2::Error::Other(s.into()))?;
                        }
                        Ok(true)
                    })
                    .map_err(err)?;
            }
            "rar" => {
                let mut reader = unrar::Archive::new(path).open_for_processing().map_err(err)?;
                if !matches!(reader.volume_info(), unrar::VolumeInfo::None) || reader.has_encrypted_headers() {
                    return Err("Split and password-protected RAR archives are unsupported.".into());
                }
                while let Some(file) = reader.read_header().map_err(err)? {
                    let header = file.entry();
                    if header.is_encrypted() || header.is_split() {
                        return Err("Split and password-protected RAR archives are unsupported.".into());
                    }
                    let (raw, size) = (header.filename.to_string_lossy().into_owned(), header.unpacked_size);
                    if header.is_directory() || !wanted(&header.filename) {
                        reader = file.skip().map_err(err)?;
                        continue;
                    }
                    // Read in memory. Never let UnRAR write archive paths.
                    let (bytes, next) = file.read().map_err(err)?;
                    self.write(&raw, size, &mut bytes.as_slice())?;
                    reader = next;
                }
            }
            _ => return Err("Choose a ZIP, 7z or RAR wheel pack, a folder, or .ydr files.".into()),
        }
        Ok(())
    }
    fn folder(&mut self, folder: &Path, name: &str, depth: usize) -> Result<()> {
        for entry in fs::read_dir(folder).map_err(err)? {
            let entry = entry.map_err(err)?;
            let kind = entry.file_type().map_err(err)?;
            let path = entry.path();
            let raw = format!("{name}/{}", entry.file_name().to_string_lossy());
            if kind.is_dir() && depth > 0 {
                self.folder(&path, &raw, depth - 1)?;
            } else if kind.is_file() && wanted(&path) {
                let size = entry.metadata().map_err(err)?.len();
                self.write(&raw, size, &mut fs::File::open(&path).map_err(err)?)?;
            }
        }
        Ok(())
    }
}

/// Copies the wheels of a pack into the library and draws their pictures. Nothing is installed.
/// Returns how many are new and how many were there before.
#[tauri::command]
pub(super) async fn import_wheels(
    app: tauri::AppHandle,
    paths: Vec<PathBuf>,
    progress: tauri::ipc::Channel<String>,
) -> Result<(usize, usize)> {
    let dir = data(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let temp = tempfile::tempdir_in(&dir).map_err(err)?;
        let mut pack = Unpacked { dir: temp.path().to_owned(), entries: 0, total: 0, wheels: 0 };
        for path in &paths {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if path.is_dir() {
                pack.folder(path, &name, 8)?;
            } else if wanted(path) {
                let size = fs::metadata(path).map_err(err)?.len();
                pack.write(&format!("Wheels/{name}"), size, &mut fs::File::open(path).map_err(err)?)?;
            } else {
                pack.archive(path)?;
            }
        }
        if pack.wheels == 0 {
            return Err("No wheels in this pack. Wheel packs have .ydr files.".into());
        }
        let _ = progress.send("pictures".into());
        let mut cmd = command("import", &dir);
        cmd.arg(temp.path());
        let text = output(cmd)?;
        let counts: Vec<usize> = text
            .lines()
            .find(|l| l.contains("Imported "))
            .into_iter()
            .flat_map(|l| l.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()))
            .collect();
        let [added, known] = counts[..] else { return Err("The wheels could not be read.".into()) };
        output(command("pictures", &dir))?;
        Ok((added, known))
    })
    .await
    .map_err(err)?
}

/// Saves the colour of a wheel. An installed wheel gets it when it is installed again.
#[tauri::command]
pub(super) async fn color_wheel(app: tauri::AppHandle, id: String, color: String) -> Result<()> {
    if !valid_id(&id) || !valid_id(&color) {
        return Err("Invalid wheel".into());
    }
    let dir = data(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut cmd = command("colour", &dir);
        cmd.args([&color, &id]);
        output(cmd).map(drop)
    })
    .await
    .map_err(err)?
}

/// Installs or uninstalls wheels. The game reads them the next time it starts.
/// Returns a message if the wheels are installed but the menu that puts them on a car is not.
#[tauri::command]
pub(super) async fn change_wheels(
    app: tauri::AppHandle,
    root: PathBuf,
    ids: Vec<String>,
    install: bool,
    progress: tauri::ipc::Channel<String>,
) -> Result<Option<String>> {
    let dir = data(&app)?;
    if ids.is_empty() || !ids.iter().all(|id| valid_id(id)) || root != vehicles_root(&dir) {
        return Err("Invalid wheel or changed VISE folder. Refresh Workshop.".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        launcher::ensure_game_closed().map_err(err)?;
        let game = references::game(&dir).ok_or("Choose the GTA VI game folder in Settings.")?;
        let vi = dir.join("references/1.0.2.1");
        references::extract(&game, &vi, None, true)?;
        let mut cmd = command(if install { "install" } else { "uninstall" }, &dir);
        cmd.env_remove("RAGECONV_AUDIO_ARCHIVE");
        if converter::audio_available(&dir) {
            cmd.env("RAGECONV_AUDIO_ARCHIVE", game.join("audio.rpf"));
        }
        // Errors go to a file, so a full pipe cannot stall the converter while its progress is read.
        let mut errors = tempfile::tempfile().map_err(err)?;
        let mut child = cmd
            .arg(&root)
            .arg(&vi)
            .args(&ids)
            .stdout(Stdio::piped())
            .stderr(errors.try_clone().map_err(err)?)
            .spawn()
            .map_err(err)?;
        let out = child.stdout.take().ok_or("Missing converter output")?;
        for line in std::io::BufRead::lines(std::io::BufReader::new(out)).map_while(std::result::Result::ok) {
            if let Some(name) = line.strip_prefix("workshop:Converted ") {
                let _ = progress.send(format!("wheel:{name}"));
            } else if line.starts_with("workshop:Registering ") {
                let _ = progress.send("register".into());
            }
        }
        if !child.wait().map_err(err)?.success() {
            use std::io::Seek;
            let mut text = String::new();
            errors.rewind().map_err(err)?;
            errors.read_to_string(&mut text).map_err(err)?;
            return Err(text.trim().to_owned());
        }
        if !install {
            return Ok(None);
        }
        Ok(setup::update_menu(&dir, &root).err().map(|e| {
            format!("The wheels are installed. {e} Check Settings → Open setup → Workshop menu.")
        }))
    })
    .await
    .map_err(err)?
}

/// Deletes wheels from the library (uninstalling from the game first if any are installed).
#[tauri::command]
pub(super) async fn delete_wheels(
    app: tauri::AppHandle,
    root: Option<PathBuf>,
    ids: Vec<String>,
    any_installed: bool,
) -> Result<()> {
    let dir = data(&app)?;
    if ids.is_empty() || !ids.iter().all(|id| valid_id(id)) {
        return Err("Invalid wheel".into());
    }
    if any_installed && root.as_ref() != Some(&vehicles_root(&dir)) {
        return Err("Invalid wheel or changed VISE folder. Refresh Workshop.".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let mut cmd = command("delete", &dir);
        if any_installed {
            launcher::ensure_game_closed().map_err(err)?;
            let root = root.ok_or("Missing VISE folder")?;
            let game = references::game(&dir).ok_or("Choose the GTA VI game folder in Settings.")?;
            let vi = dir.join("references/1.0.2.1");
            references::extract(&game, &vi, None, true)?;
            cmd.arg("--game").arg(root).arg(vi);
        }
        cmd.args(&ids);
        output(cmd).map(drop)
    })
    .await
    .map_err(err)?
}

#[tauri::command]
pub(super) async fn wheel_materials(app: tauri::AppHandle, id: String) -> Result<serde_json::Value> {
    if !valid_id(&id) {
        return Err("Invalid wheel".into());
    }
    let dir = data(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut cmd = command("materials-inspect", &dir);
        cmd.arg(&id);
        serde_json::from_str(output(cmd)?.trim()).map_err(err)
    })
    .await
    .map_err(err)?
}

#[tauri::command]
pub(super) async fn save_wheel_materials(
    app: tauri::AppHandle,
    id: String,
    materials: serde_json::Value,
) -> Result<()> {
    if !valid_id(&id) {
        return Err("Invalid wheel".into());
    }
    let dir = data(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut file = tempfile::NamedTempFile::new().map_err(err)?;
        serde_json::to_writer(file.as_file_mut(), &materials).map_err(err)?;
        let mut cmd = command("materials-save", &dir);
        cmd.arg(&id).arg(file.path());
        output(cmd).map(drop)
    })
    .await
    .map_err(err)?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn packs_unpack_only_their_wheels_and_never_outside() {
        let temp = tempfile::tempdir().unwrap();
        let mut pack = Unpacked { dir: temp.path().join("out"), entries: 0, total: 0, wheels: 0 };
        pack.write("Pack/stream/Wheel A.YDR", 1, &mut &b"a"[..]).unwrap();
        pack.write("Pack\\stream\\Wheel A.ydr", 1, &mut &b"b"[..]).unwrap();
        pack.write("Pack/sound.awc", 1, &mut &b"c"[..]).unwrap();
        assert_eq!((pack.wheels, pack.entries), (2, 3));
        assert!(temp.path().join("out/Pack/stream/Wheel A.ydr").is_file());
        assert!(temp.path().join("out/Pack/stream/Wheel A_2.ydr").is_file());
        for bad in ["../evil.ydr", "a/../../evil.ydr", "C:/evil.ydr", "/evil.ydr"] {
            assert!(pack.write(bad, 1, &mut &b"x"[..]).is_err(), "{bad}");
        }
        assert!(pack.write("cut.ydr", 5, &mut &b"x"[..]).is_err());
        assert!(valid_id("wheel_spor_bbs5") && !valid_id("../x") && !valid_id(""));
    }
}