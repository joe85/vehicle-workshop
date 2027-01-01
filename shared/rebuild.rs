//! Only the desktop process owns the temporary directories. The converter
//! receives their leaf names and resolves them inside the selected mods folder.
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub const PREFIX: &str = "rebuild-";

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Rebuilt {
    pub name: String,
    pub folder: String,
    pub checked: String,
}

pub fn store(root: &Path) -> io::Result<PathBuf> {
    if !root.ends_with("mods/stream/vehicles") {
        return Err(io::Error::other(
            "Choose the VISE mods/stream/vehicles directory",
        ));
    }
    let mods = root.ancestors().nth(2).unwrap();
    let store = mods.join(".workshop");
    for path in [mods, root.parent().unwrap(), root, store.as_path()] {
        if path == store {
            if let Err(e) = fs::create_dir(path) {
                if e.kind() != io::ErrorKind::AlreadyExists {
                    return Err(e);
                }
            }
        }
        let meta = fs::symlink_metadata(path)?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return Err(io::Error::other("Linked Workshop folders are unsupported"));
            }
        }
        if !meta.is_dir() {
            return Err(io::Error::other("Expected a Workshop directory"));
        }
    }
    Ok(store)
}

pub fn folder(store: &Path, id: &str) -> io::Result<PathBuf> {
    if !id
        .strip_prefix(PREFIX)
        .is_some_and(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric()))
    {
        return Err(io::Error::other("Invalid rebuild folder"));
    }
    Ok(store.join(id))
}
