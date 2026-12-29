//! GTA VI 1.0.2.1 vehicle pool in the destination VISE installation.
//! Read custom overrides, but only patch the exact supported stock export.
use crate::psin::finish_psin;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

const STOCK_POOL: usize = 350;
const PATCHED_POOL: usize = 512;
pub const STOCK_LIMIT: usize = 23;
const RESERVED: usize = STOCK_POOL - STOCK_LIMIT;
pub const EXPANDED_LIMIT: usize = PATCHED_POOL - RESERVED;
const FILE: &str = "platform/data/gameconfig.zmt";
const STOCK: &str = "faa598ed0258f1e3e1dc05dd60286b921d79994578916ffedfac813ab9f6e000";
const PATCHED: &str = "b6b26e13024e9534eb9fb0b5c4477d1c038e75de8ea983660b78ce123e862f27";

fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn read(path: &Path) -> io::Result<Vec<u8>> {
    super::plain(path).map_err(|e| io::Error::other(e.to_string()))?;
    let meta = fs::metadata(path)?;
    if !meta.is_file() || meta.len() > 4 * 1024 * 1024 {
        return Err(io::Error::other(
            "Expected a binary GTA VI 1.0.2.1 gameconfig export.",
        ));
    }
    fs::read(path)
}

#[derive(Debug, PartialEq, Eq, Clone, Copy, serde::Serialize)]
#[serde(tag = "status", content = "pool", rename_all = "lowercase")]
pub enum Gameconfig {
    Missing,
    Unreadable,
    Override(usize),
    Browser,
}

impl Gameconfig {
    pub fn limit(self) -> usize {
        match self {
            Self::Browser => EXPANDED_LIMIT,
            Self::Override(pool) => pool.saturating_sub(RESERVED),
            Self::Missing | Self::Unreadable => STOCK_LIMIT,
        }
    }

    pub fn with_browser(self) -> Self {
        match self {
            Self::Missing => Self::Browser,
            Self::Override(pool) if (2..PATCHED_POOL).contains(&pool) => Self::Browser,
            _ => self,
        }
    }

    pub fn warning(self) -> String {
        let limit = self.limit();
        match self {
            Self::Browser => format!("The Workshop menu raises the pool to {PATCHED_POOL} slots on startup. Workshop allows {limit} vehicles."),
            Self::Missing => format!("The stock vehicle pool supports {limit} Workshop vehicles. Install the updated Workshop menu for up to {EXPANDED_LIMIT}."),
            Self::Unreadable => format!("Workshop could not verify the installed gameconfig. Using the stock limit of {limit} vehicles."),
            Self::Override(pool) => format!("The installed gameconfig has a pool of {pool} slots. Workshop allows {limit} vehicles."),
        }
    }
}

fn word(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

// PSO section sizes are big-endian. The PSIN directory and records are
// little-endian. Custom configs can move or resize blocks and reorder pools.
fn vehicle_pool(mut bytes: Vec<u8>) -> Option<usize> {
    const ROOT: u32 = 0x9c4b0290;
    const POOL_BLOCK: u32 = 0x239608bb;
    const VEHICLE: u32 = 0xcc6d84e1;
    let n = bytes.len();
    if !bytes.starts_with(b"PSIN") || n < 20 || &bytes[n - 20..n - 12] != b"CHKS\0\0\0\x14" {
        return None;
    }
    // Verify the size and checksum in memory. Never update the installed file.
    let original: [u8; 8] = bytes[n - 12..n - 4].try_into().ok()?;
    finish_psin(&mut bytes);
    if original != bytes[n - 12..n - 4] {
        return None;
    }
    let psin_len = word(&bytes, 4)?.swap_bytes() as usize;
    let psin = bytes.get(..psin_len)?;
    let mut tail = bytes.get(psin_len..n - 20)?;
    let mut resource = None;
    while !tail.is_empty() {
        let len = word(tail, 4)?.swap_bytes() as usize;
        if len < 8 {
            return None;
        }
        let section = tail.get(..len)?;
        if section.starts_with(b"LRSC") && resource.replace(section).is_some() {
            return None;
        }
        tail = &tail[len..];
    }
    let header = resource?;
    let root = word(header, 24)? as usize;
    let count = word(header, 68)? as usize;
    if header.get(8..12)? != b"0DRP" || !(1..=count).contains(&root) {
        return None;
    }
    let directory = psin.get(8..8 + 16 * count)?;
    if word(directory, 16 * (root - 1))? != ROOT {
        return None;
    }
    let mut start = 16 * (count + 1);
    let mut pool = None;
    for entry in directory.chunks_exact(16) {
        let end = start + word(entry, 4)? as usize;
        let block = psin.get(start..end)?;
        start = end.next_multiple_of(16);
        if word(entry, 0)? != POOL_BLOCK {
            continue;
        }
        if block.len() % 8 != 0 {
            return None;
        }
        for row in block.chunks_exact(8) {
            if word(row, 0)? == VEHICLE {
                let size = i32::try_from(word(row, 4)?).ok()? as usize;
                if pool.replace(size).is_some() {
                    return None;
                }
            }
        }
    }
    if start != psin_len {
        return None;
    }
    pool
}

// Check the capability of the actual destination plugin without executing it.
// Old menus share the same filename. Never infer support from the name alone.
pub fn expands_pool(plugin: &Path) -> bool {
    const TOKEN: &[u8] = b"WORKSHOP_POOL_512_V1\0";
    super::plain(plugin).is_ok()
        && fs::metadata(plugin).is_ok_and(|m| m.is_file() && m.len() <= 16 * 1024 * 1024)
        && fs::read(plugin).is_ok_and(|bytes| {
            bytes.starts_with(b"MZ") && bytes.windows(TOKEN.len()).any(|w| w == TOKEN)
        })
}

pub fn detect(mods: &Path) -> Gameconfig {
    let config = file_config(mods);
    let Some(runner) = mods.parent().filter(|_| mods.ends_with("mods")) else {
        return config;
    };
    let plugins = runner.join("plugins");
    if runner.join("vise_core.dll").is_file()
        && super::plain(&plugins).is_ok()
        && expands_pool(&plugins.join("workshop-browser.asi"))
    {
        config.with_browser()
    } else {
        config
    }
}

fn file_config(mods: &Path) -> Gameconfig {
    for path in [
        mods.to_owned(),
        mods.join("platform"),
        mods.join("platform/data"),
        mods.join(FILE),
    ] {
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Gameconfig::Missing,
            Ok(_) if super::plain(&path).is_ok() => (),
            _ => return Gameconfig::Unreadable,
        }
    }
    read(&mods.join(FILE))
        .ok()
        .and_then(vehicle_pool)
        .map_or(Gameconfig::Unreadable, Gameconfig::Override)
}

pub fn check_install(mods: &Path, installed: usize, additional: usize) -> Result<(), String> {
    if additional == 0 {
        return Ok(());
    }
    let config = detect(mods);
    if installed.saturating_add(additional) > config.limit() {
        return Err(config.warning());
    }
    Ok(())
}

fn patch(mut bytes: Vec<u8>) -> io::Result<Vec<u8>> {
    match digest(&bytes).as_str() {
        PATCHED => return Ok(bytes),
        STOCK => (),
        _ => {
            return Err(io::Error::other(
                "Unrecognized gameconfig. Choose the original GTA VI 1.0.2.1 binary export.",
            ))
        }
    }
    // Only the pinned stock export has this known vehicle pool offset.
    bytes[0xad84..0xad88].copy_from_slice(&(PATCHED_POOL as u32).to_le_bytes());
    finish_psin(&mut bytes);
    if digest(&bytes) != PATCHED {
        return Err(io::Error::other("Gameconfig patch verification failed."));
    }
    Ok(bytes)
}

/// Explicit one-time install, separate from the lifetime of any one vehicle.
pub fn install(mods: &Path, export: &Path) -> io::Result<()> {
    let bytes = patch(read(export)?)?;
    if mods.file_name().is_none_or(|name| name != "mods") {
        return Err(io::Error::other("Choose the VISE mods directory."));
    }
    for dir in [
        mods.to_owned(),
        mods.join("platform"),
        mods.join("platform/data"),
    ] {
        if !dir.try_exists()? {
            fs::create_dir(&dir)?;
        }
        super::plain(&dir).map_err(|e| io::Error::other(e.to_string()))?;
    }
    let dest = mods.join(FILE);
    if dest.try_exists()? {
        if read(&dest).is_ok_and(|existing| existing == bytes) {
            return Ok(());
        }
        return Err(io::Error::other(format!(
            "Another gameconfig already exists at {}. Workshop left it unchanged.",
            dest.display()
        )));
    }
    let mut tmp = tempfile::NamedTempFile::new_in(mods.join("platform/data"))?;
    tmp.write_all(&bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(dest)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Small PSIN with a pool block, a root block, LRSC and CHKS. The pool
    // deliberately isn't at the offset used to patch the pinned stock file.
    fn custom(pool: u32) -> Vec<u8> {
        let mut bytes = vec![0; 80 + 88 + 20];
        bytes[..8].copy_from_slice(b"PSIN\x00\x00\x00\x50");
        for (at, value) in [
            (8, 0x239608bb),
            (12, 16),
            (24, 0x9c4b0290),
            (28, 16),
            (48, 0x12345678),
            (52, 512),
            (56, 0xcc6d84e1),
            (60, pool),
            (104, 2),
            (148, 2),
        ] {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        bytes[80..92].copy_from_slice(b"LRSC\x00\x00\x00\x580DRP");
        bytes[168..176].copy_from_slice(b"CHKS\x00\x00\x00\x14");
        finish_psin(&mut bytes);
        bytes
    }

    #[test]
    fn installed_browser_expands_only_its_own_runner() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let runner = temp.path();
        let mods = runner.join("mods");
        let plugin = runner.join("plugins/workshop-browser.asi");
        fs::create_dir_all(plugin.parent().unwrap())?;
        fs::write(runner.join("vise_core.dll"), b"fixture")?;
        fs::write(&plugin, b"MZold menu")?;
        assert!(check_install(&mods, 23, 1).is_err());
        fs::write(&plugin, b"MZ...WORKSHOP_POOL_512_V1\0")?;
        assert_eq!(detect(&mods), Gameconfig::Browser);
        assert!(check_install(&mods, 23, 162).is_ok());
        assert!(check_install(&mods, 185, 1).is_err());
        assert!(check_install(&mods, 186, 0).is_ok());
        assert!(check_install(&runner.join("other/mods"), 23, 1).is_err());
        let file = mods.join(FILE);
        fs::create_dir_all(file.parent().unwrap())?;
        for (pool, limit) in [(400, 185), (512, 185), (600, 273)] {
            fs::write(&file, custom(pool))?;
            assert_eq!(detect(&mods).limit(), limit);
        }
        fs::write(&file, b"unknown config")?;
        assert_eq!(detect(&mods), Gameconfig::Unreadable);
        fs::remove_file(file)?;
        fs::remove_file(plugin)?;
        assert_eq!(detect(&mods).limit(), 23);
        Ok(())
    }

    #[test]
    fn custom_capacity_tracks_the_active_file() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let mods = temp.path().join("mods");
        let file = mods.join(FILE);
        assert_eq!(detect(&mods), Gameconfig::Missing);
        fs::create_dir_all(file.parent().unwrap())?;
        for (pool, limit) in [
            (350, 23),
            (400, 73),
            (512, 185),
            (600, 273),
            (340, 13),
            (320, 0),
        ] {
            let bytes = custom(pool);
            fs::write(&file, &bytes)?;
            assert_eq!(detect(&mods), Gameconfig::Override(pool as usize));
            assert_eq!(detect(&mods).limit(), limit);
            assert!(check_install(&mods, 0, limit).is_ok());
            assert!(check_install(&mods, limit, 1).is_err());
            assert!(check_install(&mods, limit + 1, 0).is_ok());
            assert_eq!(fs::read(&file)?, bytes);
        }
        fs::remove_file(file)?;
        assert_eq!(detect(&mods).limit(), 23);
        Ok(())
    }

    #[test]
    fn invalid_or_ambiguous_pool_is_ignored() {
        let mut invalid = custom(512);
        invalid[60] ^= 1;
        assert_eq!(vehicle_pool(invalid), None);
        for (offset, value) in [
            (4, u32::MAX),
            (8, 0),
            (12, u32::MAX),
            (24, 0),
            (48, 0xcc6d84e1),
            (56, 0),
            (60, u32::MAX),
            (84, 0),
            (148, 0),
        ] {
            let mut bytes = custom(512);
            bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            finish_psin(&mut bytes);
            assert_eq!(vehicle_pool(bytes), None, "offset {offset}");
        }
    }

    #[test]
    fn limit_applies_only_to_new_installations() {
        let temp = tempfile::tempdir().unwrap();
        let mods = temp.path();
        assert!(check_install(mods, 22, 1).is_ok());
        assert!(check_install(mods, 23, 1).is_err());
        assert!(check_install(mods, 24, 1).is_err());
        assert!(check_install(mods, 24, 0).is_ok());
        assert!(check_install(mods, 0, 23).is_ok());
        assert!(check_install(mods, 0, 24).is_err());
    }

    #[test]
    fn size_and_pool_alone_are_not_proof_of_compatibility() {
        let temp = tempfile::tempdir().unwrap();
        let mods = temp.path().join("mods");
        let file = mods.join(FILE);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let mut bytes = vec![0; 96088];
        bytes[0xad84..0xad88].copy_from_slice(&512u32.to_le_bytes());
        fs::write(&file, &bytes).unwrap();
        assert!(install(&mods, &file).is_err());
        assert_eq!(detect(&mods), Gameconfig::Unreadable);
        assert_eq!(fs::read(file).unwrap(), bytes);
    }

    #[test]
    #[ignore = "requires WORKSHOP_TEST_GAMECONFIG, an original 1.0.2.1 export"]
    fn local_export() -> io::Result<()> {
        let export = std::env::var_os("WORKSHOP_TEST_GAMECONFIG").unwrap();
        let export = Path::new(&export);
        let temp = tempfile::tempdir()?;
        let mods = temp.path().join("mods");
        let file = mods.join(FILE);
        let mut edited = read(export)?;
        assert_eq!(vehicle_pool(edited.clone()), Some(350));
        edited[0xad84..0xad88].copy_from_slice(&400u32.to_le_bytes());
        edited[0x8bb4] ^= 1;
        finish_psin(&mut edited);
        assert_eq!(vehicle_pool(edited), Some(400));
        install(&mods, export)?;
        install(&mods, export)?;
        assert_eq!(digest(&read(export)?), STOCK);
        assert_eq!(digest(&read(&file)?), PATCHED);
        assert!(check_install(&mods, 23, 1).is_ok());
        assert!(check_install(&mods, 0, 185).is_ok());
        assert!(check_install(&mods, 185, 1).is_err());
        fs::write(&file, "another mod")?;
        assert!(install(&mods, export).is_err());
        assert_eq!(fs::read(&file)?, b"another mod");
        assert!(check_install(&mods, 23, 1).is_err());
        Ok(())
    }
}
