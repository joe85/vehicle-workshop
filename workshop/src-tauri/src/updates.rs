//! Release checks and user-confirmed updates for the portable Windows distribution.
use super::{converter, err, jobs, setup, Result};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
};

const API: &str = "https://api.github.com/repos/joe85/vehicle-workshop/releases/latest";
const ZIP: &str = "Vehicle-Workshop-windows-x64.zip";
const APP: &str = "vehicle-workshop.exe";
const OLD: &str = "WORKSHOP_PREVIOUS_EXE";
const PROXY_FILE: &str = "proxy-settings.json";
const MAX_ZIP: u64 = 512 * 1024 * 1024;
static INSTALL: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProxyMode {
    #[default]
    System,
    Custom,
    None,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProxySettings {
    #[serde(default)]
    pub mode: ProxyMode,
    #[serde(default)]
    pub custom_url: String,
}

fn normalize_proxy_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Enter a proxy address (for example http://127.0.0.1:7890).".into());
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("Proxy address cannot contain spaces or control characters.".into());
    }
    if let Some((scheme, rest)) = trimmed.split_once("://") {
        let lower = scheme.to_ascii_lowercase();
        if !matches!(lower.as_str(), "http" | "https" | "socks4" | "socks4a" | "socks5" | "socks5h")
            || rest.is_empty()
        {
            return Err("Unsupported proxy URL. Use http://, https://, or socks5://.".into());
        }
        Ok(format!("{lower}://{rest}"))
    } else {
        Ok(format!("http://{trimmed}"))
    }
}

pub(super) fn parse_windows_proxy_server(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if !raw.contains('=') {
        return normalize_proxy_url(raw).ok();
    }
    let mut http = None;
    let mut https = None;
    let mut socks = None;
    let mut first = None;
    for part in raw.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        let Some((scheme, addr)) = part.split_once('=') else { continue };
        let addr = addr.trim();
        if addr.is_empty() {
            continue;
        }
        let s = scheme.trim().to_ascii_lowercase();
        let url = match s.as_str() {
            "https" => normalize_proxy_url(addr).ok(),
            "http" => normalize_proxy_url(addr).ok(),
            "socks" | "socks5" => Some(if addr.contains("://") {
                addr.to_string()
            } else {
                format!("socks5://{addr}")
            }),
            _ => normalize_proxy_url(addr).ok(),
        };
        let Some(url) = url else { continue };
        if first.is_none() {
            first = Some(url.clone());
        }
        match s.as_str() {
            "https" if https.is_none() => https = Some(url),
            "http" if http.is_none() => http = Some(url),
            "socks" | "socks5" if socks.is_none() => socks = Some(url),
            _ => {}
        }
    }
    https.or(http).or(socks).or(first)
}

#[cfg(windows)]
fn read_reg_dword(hkey: windows_sys::Win32::System::Registry::HKEY, name: &[u16]) -> Option<u32> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{RegQueryValueExW, REG_DWORD};
    let mut kind = 0u32;
    let mut value = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let rc = unsafe {
        RegQueryValueExW(
            hkey,
            name.as_ptr(),
            std::ptr::null(),
            &mut kind,
            (&mut value as *mut u32).cast::<u8>(),
            &mut size,
        )
    };
    (rc == ERROR_SUCCESS && kind == REG_DWORD && size == 4).then_some(value)
}

#[cfg(windows)]
fn read_reg_sz(hkey: windows_sys::Win32::System::Registry::HKEY, name: &[u16]) -> Option<String> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{RegQueryValueExW, REG_EXPAND_SZ, REG_SZ};
    let mut kind = 0u32;
    let mut size = 0u32;
    let rc = unsafe {
        RegQueryValueExW(
            hkey,
            name.as_ptr(),
            std::ptr::null(),
            &mut kind,
            std::ptr::null_mut(),
            &mut size,
        )
    };
    if rc != ERROR_SUCCESS || !matches!(kind, REG_SZ | REG_EXPAND_SZ) || size < 2 {
        return None;
    }
    let mut buf = vec![0u16; (size as usize).div_ceil(2)];
    let rc = unsafe {
        RegQueryValueExW(
            hkey,
            name.as_ptr(),
            std::ptr::null(),
            &mut kind,
            buf.as_mut_ptr().cast::<u8>(),
            &mut size,
        )
    };
    if rc != ERROR_SUCCESS {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end]))
}

#[cfg(windows)]
fn system_proxy() -> Option<(String, Option<String>)> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{RegCloseKey, RegOpenKeyExW, HKEY_CURRENT_USER, KEY_READ};
    let subkey: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings\0"
        .encode_utf16()
        .collect();
    let mut hkey = std::ptr::null_mut();
    let rc = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) };
    if rc != ERROR_SUCCESS {
        return None;
    }
    let enabled = read_reg_dword(hkey, &"ProxyEnable\0".encode_utf16().collect::<Vec<_>>());
    let server = read_reg_sz(hkey, &"ProxyServer\0".encode_utf16().collect::<Vec<_>>());
    let overrides = read_reg_sz(hkey, &"ProxyOverride\0".encode_utf16().collect::<Vec<_>>());
    unsafe { RegCloseKey(hkey) };
    if enabled != Some(1) {
        return None;
    }
    let url = parse_windows_proxy_server(server.as_deref()?)?;
    let noproxy = overrides.and_then(|raw| {
        let items: Vec<String> = raw
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .flat_map(|s| {
                if s.eq_ignore_ascii_case("<local>") {
                    vec!["localhost".to_string(), "127.0.0.1".to_string(), "[::1]".to_string()]
                } else {
                    vec![s.to_string()]
                }
            })
            .collect();
        (!items.is_empty()).then(|| items.join(","))
    });
    Some((url, noproxy))
}

#[cfg(not(windows))]
fn system_proxy() -> Option<(String, Option<String>)> {
    None
}

pub(super) fn load_proxy(dir: &Path) -> ProxySettings {
    fs::read(dir.join(PROXY_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub(super) fn save_proxy(dir: &Path, settings: &ProxySettings) -> Result<ProxySettings> {
    let normalized = match settings.mode {
        ProxyMode::System => ProxySettings {
            mode: ProxyMode::System,
            custom_url: settings.custom_url.trim().to_string(),
        },
        ProxyMode::None => ProxySettings {
            mode: ProxyMode::None,
            custom_url: settings.custom_url.trim().to_string(),
        },
        ProxyMode::Custom => ProxySettings {
            mode: ProxyMode::Custom,
            custom_url: normalize_proxy_url(&settings.custom_url)?,
        },
    };
    fs::create_dir_all(dir).map_err(err)?;
    fs::write(
        dir.join(PROXY_FILE),
        serde_json::to_vec_pretty(&normalized).map_err(err)?,
    )
    .map_err(err)?;
    Ok(normalized)
}

fn apply_proxy(cmd: &mut Command, proxy: &ProxySettings) -> Result<()> {
    match proxy.mode {
        ProxyMode::None => {
            cmd.args(["--noproxy", "*"]);
        }
        ProxyMode::Custom => {
            let url = normalize_proxy_url(&proxy.custom_url)?;
            cmd.arg("--proxy").arg(url);
        }
        ProxyMode::System => {
            if let Some((url, noproxy)) = system_proxy() {
                cmd.arg("--proxy").arg(url);
                if let Some(np) = noproxy {
                    cmd.arg("--noproxy").arg(np);
                }
            }
        }
    }
    Ok(())
}

#[derive(Deserialize)]
pub(super) struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    body: Option<String>,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    digest: Option<String>,
}

#[derive(Serialize, Debug)]
pub struct Update {
    version: String,
    notes: String,
    digest: String,
    size: u64,
}

pub(super) fn download(url: &str, file: &Path, limit: u64, timeout: u32, proxy: &ProxySettings) -> Result<()> {
    let mut cmd = setup::system("curl.exe")?;
    cmd.args([
        "-q",
        "--fail",
        "--silent",
        "--location",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--connect-timeout",
        "12",
        "--user-agent",
        "Vehicle-Workshop",
        "--max-time",
        &timeout.to_string(),
        "--max-filesize",
        &limit.to_string(),
        "--write-out",
        "%{http_code}",
        "--output",
    ])
    .arg(file);
    apply_proxy(&mut cmd, proxy)?;
    let output = cmd
        .arg(url)
        .output()
        .map_err(|e| format!("Could not run Windows curl. {e}"))?;
    if !output.status.success() {
        return Err(match output.stdout.as_slice() {
            b"403" | b"429" => "GitHub is limiting requests. Try again later.",
            b"404" => "The release is unavailable. Check again later.",
            _ => "Could not download from GitHub. Check your connection and try again.",
        }
        .into());
    }
    if fs::metadata(file).map_err(err)?.len() > limit {
        return Err("The update exceeded the download limit.".into());
    }
    Ok(())
}

impl Release {
    pub(super) fn version(&self) -> Result<Version> {
        let version = self.tag_name.strip_prefix('v')
            .and_then(|s| Version::parse(s).ok())
            .ok_or("Invalid release version.")?;
        if self.draft || self.prerelease || !version.pre.is_empty() || !version.build.is_empty() {
            return Err("Expected a stable release.".into());
        }
        Ok(version)
    }

    pub(super) fn asset(&self, name: &str, limit: u64) -> Result<(String, u64)> {
        let asset = self.assets.iter()
            .find(|a| a.name == name && (1..=limit).contains(&a.size))
            .ok_or("This release has no compatible Windows ZIP. Try again later.")?;
        let digest = asset.digest.as_deref()
            .and_then(|s| s.strip_prefix("sha256:"))
            .filter(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
            .ok_or("GitHub did not supply a SHA-256 digest for this release.")?;
        Ok((digest.to_ascii_lowercase(), asset.size))
    }
}

fn newer(release: Release, installed: &Version) -> Result<Option<Update>> {
    let version = release.version()?;
    if version.cmp_precedence(installed).is_le() {
        return Ok(None);
    }
    let (digest, size) = release.asset(ZIP, MAX_ZIP)?;
    Ok(Some(Update {
        version: version.to_string(),
        notes: release.body.unwrap_or_default(),
        digest,
        size,
    }))
}

pub(super) fn latest_release(api: &str, proxy: &ProxySettings) -> Result<Release> {
    let tmp = tempfile::tempdir().map_err(err)?;
    let json = tmp.path().join("release.json");
    download(api, &json, 2 * 1024 * 1024, 25, proxy)?;
    serde_json::from_slice(&fs::read(json).map_err(err)?)
        .map_err(|_| "GitHub returned invalid release information.".into())
}

fn latest(installed: &Version, proxy: &ProxySettings) -> Result<Option<Update>> {
    newer(latest_release(API, proxy)?, installed)
}

#[tauri::command]
pub async fn check_update(app: tauri::AppHandle) -> Result<Option<Update>> {
    let dir = super::data(&app)?;
    let proxy = load_proxy(&dir);
    tauri::async_runtime::spawn_blocking(move || latest(&app.package_info().version, &proxy))
        .await
        .map_err(err)?
}

pub(super) fn install_lock() -> Result<std::sync::MutexGuard<'static, ()>> {
    let guard = INSTALL.try_lock().map_err(|_| "An update is already running.")?;
    if jobs::busy()? {
        return Err("Wait for the queue to finish before updating.".into());
    }
    Ok(guard)
}

pub fn installing() -> bool {
    INSTALL.try_lock().is_err()
}

#[tauri::command]
pub async fn install_update(app: tauri::AppHandle, version: String, digest: String) -> Result<()> {
    let dir = super::data(&app)?;
    let proxy = load_proxy(&dir);
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = install_lock()?;
        let root = converter::portable_dir()
            .filter(|dir| std::env::current_exe().ok() == Some(dir.join(APP)))
            .ok_or("Use the complete extracted Windows release to install updates.")?;
        let stage = tempfile::Builder::new().prefix(".workshop-update-").tempdir_in(&root)
            .map_err(|_| "Workshop needs write access to its folder. Move it to a writable folder and try again.")?;
        // Never take a URL, path or trust decision from the webview or its saved state.
        let update = latest(&app.package_info().version, &proxy)?
            .filter(|u| u.version == version && u.digest == digest)
            .ok_or("The release changed. Cancel and check for updates again.")?;
        let zip = stage.path().join(ZIP);
        let url = format!("https://github.com/joe85/vehicle-workshop/releases/download/v{}/{ZIP}",update.version);
        download(&url, &zip, update.size, 300, &proxy)?;
        let files = unpack(&zip, stage.path(), &update)?;
        if jobs::busy()? {
            return Err("The queue is active. Try again after it finishes.".into());
        }
        replace(&root, stage, files, |backup| {
            Command::new(root.join(APP)).current_dir(&root)
                .env(OLD, backup.file_name().unwrap()).spawn().map(|_| ()).map_err(err)
        })?;
        app.exit(0);
        Ok(())
    }).await.map_err(err)?
}

fn package_path(name: &str) -> Result<PathBuf> {
    let rel = name
        .strip_prefix("Vehicle Workshop/")
        .ok_or("Unexpected ZIP layout.")?;
    if !rel.split('/').all(super::safe)
        || !(rel.starts_with("cycles/")
            || rel.starts_with("rageconv/")
            || matches!(
                rel,
                APP | "rageconv.exe"
                    | "LICENSE"
                    | "MESHOPTIMIZER-LICENSE.md"
                    | "PREVIEW_NOTICES.md"
            ))
    {
        return Err("Unexpected file in Workshop update.".into());
    }
    Ok(PathBuf::from(rel))
}

fn unpack(zip: &Path, stage: &Path, update: &Update) -> Result<Vec<PathBuf>> {
    let mut file = File::open(zip).map_err(err)?;
    let mut hash = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = file.read(&mut buf).map_err(err)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    let digest: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if file.metadata().map_err(err)?.len() != update.size || digest != update.digest {
        return Err("The update failed SHA-256 verification. Nothing was installed.".into());
    }
    let mut archive = zip::ZipArchive::new(file).map_err(err)?;
    let mut remaining = 2_u64 * 1024 * 1024 * 1024;
    let mut files = Vec::new();
    let fresh = stage.join("new");
    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(err)?;
        if entry.is_dir() {
            continue;
        }
        let rel = package_path(entry.name())?;
        let size = entry.size();
        if entry.is_symlink() || size > remaining || files.len() >= 4096 {
            return Err("Unsupported Workshop update archive.".into());
        }
        let dest = fresh.join(&rel);
        fs::create_dir_all(dest.parent().unwrap()).map_err(err)?;
        let mut output = File::create_new(dest).map_err(err)?;
        if io::copy(&mut entry.take(size + 1), &mut output).map_err(err)? != size {
            return Err("Incomplete file in update.".into());
        }
        remaining -= size;
        files.push(rel);
    }
    for required in [
        APP,
        "rageconv.exe",
        "cycles/cycles.exe",
        "cycles/color/config.ocio",
        "rageconv/materials/data/gta6_materials.json",
        "rageconv/gta6/data/vertex_requirements.json",
        "rageconv/validate/data/native_shader_registry.json",
    ] {
        if !fs::metadata(fresh.join(required)).is_ok_and(|m| m.is_file() && m.len() > 0) {
            return Err(format!("The update is missing {required}."));
        }
    }
    // Leave the running executable in place until every other file has been installed.
    files.sort_by_key(|rel| rel == Path::new(APP));
    Ok(files)
}

// Check existing destination components before any renames. A Windows junction
// can redirect writes outside the installation even when the ZIP path is safe.
fn preflight(root: &Path, rel: &Path) -> Result<()> {
    let mut path = root.to_owned();
    for part in rel {
        path.push(part);
        let meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => break,
            Err(e) => return Err(err(e)),
        };
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return Err("Cannot update through a Windows reparse point.".into());
            }
        }
        if meta.is_symlink() || (path == root.join(rel)) != meta.is_file() {
            return Err(format!(
                "Unexpected file or directory at {}.",
                path.display()
            ));
        }
    }
    Ok(())
}

fn replace(
    root: &Path,
    stage: tempfile::TempDir,
    files: Vec<PathBuf>,
    restart: impl FnOnce(&Path) -> Result<()>,
) -> Result<()> {
    let old_exe = stage.path().with_extension("exe");
    if fs::symlink_metadata(&old_exe).is_ok() {
        return Err("Update backup path is already occupied.".into());
    }
    for rel in &files {
        preflight(root, rel)?;
    }
    // A portable installation may share a folder with unrelated user files.
    // Only replace individual files shipped in the new ZIP.
    let mut changed = Vec::new();
    let apply = || -> Result<()> {
        for rel in files {
            let dest = root.join(&rel);
            let backup = if rel == Path::new(APP) {
                old_exe.clone()
            } else {
                stage.path().join("old").join(&rel)
            };
            fs::create_dir_all(dest.parent().unwrap()).map_err(err)?;
            let existed = dest.try_exists().map_err(err)?;
            if existed {
                fs::create_dir_all(backup.parent().unwrap()).map_err(err)?;
                fs::rename(&dest, &backup).map_err(|e| {
                    format!(
                        "Could not replace {}. Close other copies of Workshop and retry. {e}",
                        rel.display()
                    )
                })?;
            }
            changed.push((dest.clone(), existed.then_some(backup)));
            fs::rename(stage.path().join("new").join(&rel), &dest).map_err(err)?;
        }
        restart(&old_exe)
    };
    if let Err(reason) = apply() {
        let mut restored = true;
        for (dest, backup) in changed.into_iter().rev() {
            if let Some(saved) = backup {
                if fs::rename(saved, dest).is_err() {
                    restored = false
                }
            } else if let Err(e) = fs::remove_file(dest) {
                if e.kind() != io::ErrorKind::NotFound {
                    restored = false
                }
            }
        }
        if !restored {
            return Err(format!("Update failed. Some files could not be restored. Backups kept at {} and {}. {reason}",stage.keep().display(),old_exe.display()));
        }
        return Err(format!(
            "Update cancelled. Your previous version was restored. {reason}"
        ));
    }
    Ok(())
}

// Windows permits moving a running executable but can keep it locked until
// exit. The new process only removes its predecessor's reserved filename.
pub fn clean_previous_exe() {
    let Some(name) = std::env::var_os(OLD).and_then(|n| n.into_string().ok()) else {
        return;
    };
    let Some(id) = name
        .strip_prefix(".workshop-update-")
        .and_then(|s| s.strip_suffix(".exe"))
    else {
        return;
    };
    if id.len() != 6 || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return;
    }
    let Some(root) = converter::portable_dir() else {
        return;
    };
    let old = root.join(name);
    std::thread::spawn(move || {
        for _ in 0..100 {
            match fs::remove_file(&old) {
                Ok(()) => break,
                Err(e) if e.kind() == io::ErrorKind::NotFound => break,
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(100)),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str) -> Release {
        Release {
            tag_name: tag.into(),
            draft: false,
            prerelease: false,
            body: Some("- Change".into()),
            assets: vec![Asset {
                name: ZIP.into(),
                size: 20,
                digest: Some(format!("sha256:{}", "ab".repeat(32))),
            }],
        }
    }

    #[test]
    fn only_newer_stable_windows_builds_with_a_digest_are_offered() {
        let installed = Version::new(0, 1, 9);
        for tag in ["v0.1.9", "v0.1.8"] {
            assert!(newer(release(tag), &installed).unwrap().is_none());
        }
        assert_eq!(
            newer(release("v0.1.10"), &installed)
                .unwrap()
                .unwrap()
                .notes,
            "- Change"
        );
        for tag in ["v1.0.0-beta", "v1.0.0+other", "v0.1.11/other", "invalid"] {
            assert!(newer(release(tag), &installed).is_err());
        }
        let mut r = release("v0.2.0");
        r.assets[0].digest = None;
        assert!(newer(r, &installed).is_err());
        let mut r = release("v0.2.0");
        r.assets.clear();
        assert!(newer(r, &installed).is_err());
    }

    #[test]
    fn restricts_zip_to_known_workshop_files() {
        for rel in [
            "../vehicle-workshop.exe",
            "cycles/../escape.exe",
            "cycles/CON",
            "rageconv/data:stream",
            "unrelated.exe",
            r"cycles\evil",
            "cycles//evil",
            "C:/oops",
        ] {
            assert!(
                package_path(&format!("Vehicle Workshop/{rel}")).is_err(),
                "{rel}"
            );
        }
        assert!(package_path("Other/vehicle-workshop.exe").is_err());
        assert!(package_path("Vehicle Workshop/cycles/color/config.ocio").is_ok());
    }

    #[test]
    fn corrupt_package_does_not_extract() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join(ZIP);
        fs::write(&path, b"wrong bytes").unwrap();
        let u = newer(release("v2.0.0"), &Version::new(1, 0, 0))
            .unwrap()
            .unwrap();
        assert!(unpack(&path, tmp.path(), &u)
            .unwrap_err()
            .contains("SHA-256"));
        assert!(!tmp.path().join("new").exists());
    }

    #[test]
    fn rollback_restores_files_and_preserves_unrelated_content() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir(root.join("cycles")).unwrap();
        fs::write(root.join(APP), "old").unwrap();
        fs::write(root.join("cycles/user.txt"), "user").unwrap();
        let stage = tempfile::tempdir_in(root).unwrap();
        fs::create_dir_all(stage.path().join("new/cycles")).unwrap();
        fs::write(stage.path().join("new/cycles/new.dll"), "new").unwrap();
        fs::write(stage.path().join("new").join(APP), "updated").unwrap();
        let result = replace(
            root,
            stage,
            vec!["cycles/new.dll".into(), APP.into()],
            |_| {
                assert_eq!(fs::read_to_string(root.join(APP)).unwrap(), "updated");
                Err("simulated restart failure".into())
            },
        );
        assert!(result.unwrap_err().contains("restored"));
        assert_eq!(fs::read_to_string(root.join(APP)).unwrap(), "old");
        assert!(!root.join("cycles/new.dll").exists());
        assert_eq!(
            fs::read_to_string(root.join("cycles/user.txt")).unwrap(),
            "user"
        );
    }

    #[test]
    #[cfg(windows)]
    fn windows_executable_handoff() {
        // Launch copies of the test binary instead of touching a real installation.
        const CHILD: &str = "WORKSHOP_TEST_HANDOFF";
        const TEST: &str = "updates::tests::windows_executable_handoff";
        if let Ok(mode) = std::env::var(CHILD) {
            if mode == "old" {
                let mut input = String::new();
                std::io::stdin().read_line(&mut input).unwrap();
            } else {
                clean_previous_exe();
                let old = converter::portable_dir()
                    .unwrap()
                    .join(std::env::var_os(OLD).unwrap());
                for _ in 0..100 {
                    if !old.exists() {
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                panic!("Previous executable was not cleaned up");
            }
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let exe = root.join(APP);
        fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        fs::write(root.join("rageconv.exe"), "test").unwrap();
        let stage = tempfile::Builder::new()
            .prefix(".workshop-update-")
            .tempdir_in(root)
            .unwrap();
        fs::create_dir(stage.path().join("new")).unwrap();
        fs::copy(&exe, stage.path().join("new").join(APP)).unwrap();
        let mut old = Command::new(&exe)
            .args(["--exact", TEST])
            .env(CHILD, "old")
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut restarted = None;
        replace(root, stage, vec![APP.into()], |backup| {
            assert!(backup.is_file());
            assert!(old.try_wait().unwrap().is_none());
            restarted = Some(
                Command::new(&exe)
                    .args(["--exact", TEST])
                    .env(CHILD, "new")
                    .env(OLD, backup.file_name().unwrap())
                    .spawn()
                    .map_err(err)?,
            );
            Ok(())
        })
        .unwrap();
        // Closing stdin lets the old process exit.
        assert!(old.wait().unwrap().success());
        assert!(restarted.unwrap().wait().unwrap().success());
        assert_eq!(fs::read_dir(root).unwrap().count(), 2);
    }

    #[test]
    #[ignore = "downloads the current official Windows ZIP to an isolated directory"]
    fn published_release() {
        let proxy = ProxySettings::default();
        let update = latest(&Version::new(0, 0, 0), &proxy).unwrap().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let stage = tempfile::Builder::new()
            .prefix(".workshop-update-")
            .tempdir_in(root)
            .unwrap();
        let path = stage.path().join(ZIP);
        download(
            &format!(
                "https://github.com/joe85/vehicle-workshop/releases/download/v{}/{ZIP}",
                update.version
            ),
            &path,
            update.size,
            300,
            &proxy,
        )
        .unwrap();
        let files = unpack(&path, stage.path(), &update).unwrap();
        assert_eq!(files.last().unwrap(), Path::new(APP));
        fs::write(root.join(APP), "old application").unwrap();
        replace(root, stage, files, |old| {
            assert_eq!(fs::read_to_string(old).unwrap(), "old application");
            assert!(root.join("rageconv.exe").is_file());
            assert!(root.join("cycles/cycles.exe").is_file());
            assert!(fs::metadata(root.join(APP)).unwrap().len() > 1000000);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn proxy_parsing_and_persistence_work() {
        assert_eq!(normalize_proxy_url("127.0.0.1:7890").unwrap(), "http://127.0.0.1:7890");
        assert_eq!(normalize_proxy_url("SOCKS5://127.0.0.1:1080").unwrap(), "socks5://127.0.0.1:1080");
        assert!(normalize_proxy_url("").is_err());
        assert!(normalize_proxy_url("http://127.0.0.1:7890 bad").is_err());

        assert_eq!(parse_windows_proxy_server("127.0.0.1:7890").as_deref(), Some("http://127.0.0.1:7890"));
        assert_eq!(
            parse_windows_proxy_server("http=127.0.0.1:8080;https=127.0.0.1:8443;socks=127.0.0.1:1080").as_deref(),
            Some("http://127.0.0.1:8443")
        );
        assert_eq!(
            parse_windows_proxy_server("socks=127.0.0.1:1080").as_deref(),
            Some("socks5://127.0.0.1:1080")
        );

        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load_proxy(dir.path()), ProxySettings::default());
        let saved = save_proxy(
            dir.path(),
            &ProxySettings { mode: ProxyMode::Custom, custom_url: "127.0.0.1:7890".into() },
        )
        .unwrap();
        assert_eq!(saved.custom_url, "http://127.0.0.1:7890");
        assert_eq!(load_proxy(dir.path()), saved);
    }
}
