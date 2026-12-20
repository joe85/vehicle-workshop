//! Read-only studio photos from the game's Progress menu.
use super::{data, err, Result};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
};

const STORE: &str = "data/ttdb/ui/ttdb_ui.ttpf";
static OPEN: Mutex<Option<PathBuf>> = Mutex::new(None);
static KEYS: LazyLock<HashSet<u64>> = LazyLock::new(|| {
    let rows: Vec<serde_json::Value> =
        serde_json::from_str(include_str!("../../src/stock.json")).unwrap();
    rows.iter()
        .filter_map(|r| u64::from_str_radix(r["key"].as_str()?, 16).ok())
        .collect()
});

extern "C" {
    fn stock_open(path: *const u16) -> bool;
    fn stock_decode(
        key: u64,
        rgba: *mut u8,
        capacity: usize,
        width: *mut u32,
        height: *mut u32,
    ) -> bool;
}

pub(super) fn detect() -> Option<PathBuf> {
    if let Some(root) = std::env::var_os("VISE_GAME_DIR") {
        let path = PathBuf::from(root).join(STORE);
        if path.is_file() {
            return Some(path);
        }
    }
    let config =
        PathBuf::from(std::env::var_os("APPDATA")?).join("app.skuza.vodka/launcher-config.json");
    let json: serde_json::Value = serde_json::from_slice(&fs::read(config).ok()?).ok()?;
    Some(Path::new(json["paths"]["gameDir"].as_str()?).join(STORE))
}

fn open(path: &Path) -> Result<()> {
    let mut current = OPEN.lock().map_err(err)?;
    if current.as_deref() == Some(path) {
        return Ok(());
    }
    if !path.is_file() {
        return Err("Select the game folder containing data/ttdb/ui/ttdb_ui.ttpf.".into());
    }
    let wide: Vec<u16> = path
        .to_string_lossy()
        .encode_utf16()
        .chain(Some(0))
        .collect();
    *current = None;
    // The null-terminated UTF-16 buffer remains live throughout the Windows call.
    if !unsafe { stock_open(wide.as_ptr()) } {
        return Err("Unable to read this game's UI texture store.".into());
    }
    *current = Some(path.into());
    Ok(())
}

#[tauri::command]
pub async fn stock_store(app: tauri::AppHandle, choose: bool) -> Result<bool> {
    let pref = data(&app)?.join("stock-game-path.txt");
    let path = if choose {
        let Some(dir) = rfd::AsyncFileDialog::new()
            .set_title("Select GTA VI game folder")
            .pick_folder()
            .await
        else {
            return Ok(false);
        };
        dir.path().join(STORE)
    } else {
        fs::read_to_string(&pref)
            .ok()
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .or_else(detect)
            .ok_or("Choose your GTA VI folder to load stock photos.")?
    };
    open(&path)?;
    if choose {
        fs::write(pref, path.to_string_lossy().as_bytes()).map_err(err)?
    }
    Ok(true)
}

fn decode(key: u64) -> Result<Vec<u8>> {
    let mut pixels = vec![0u8; 1024 * 1024 * 4];
    let (mut w, mut h) = (0, 0);
    {
        let guard = OPEN.lock().map_err(err)?;
        // The decoder bounds-checks the buffer and retains no Rust pointers.
        if guard.is_none()
            || !unsafe { stock_decode(key, pixels.as_mut_ptr(), pixels.len(), &mut w, &mut h) }
        {
            return Err("Photo unavailable.".into());
        }
    }
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, w, h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fastest);
    encoder
        .write_header()
        .map_err(err)?
        .write_image_data(&pixels[..(w * h * 4) as usize])
        .map_err(err)?;
    Ok(bytes)
}

#[tauri::command]
pub async fn stock_image(key: String) -> Result<tauri::ipc::Response> {
    let id = u64::from_str_radix(&key, 16).map_err(err)?;
    if !KEYS.contains(&id) {
        return Err("Unknown vehicle picture.".into());
    }
    tauri::async_runtime::spawn_blocking(move || decode(id).map(tauri::ipc::Response::new))
        .await
        .map_err(err)?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog() {
        let rows: Vec<serde_json::Value> =
            serde_json::from_str(include_str!("../../src/stock.json")).unwrap();
        assert_eq!(
            rows.iter()
                .map(|r| r["model"].as_str().unwrap())
                .collect::<HashSet<_>>()
                .len(),
            327
        );
        assert_eq!(KEYS.len(), 279);
    }
    #[test]
    #[ignore = "requires the stock GTA VI 1.0.2.1 UI texture store"]
    fn local_photos() {
        open(&detect().unwrap()).unwrap();
        let mut sizes = std::collections::BTreeMap::new();
        for key in KEYS.iter() {
            let png = decode(*key).unwrap_or_else(|e| panic!("{key:X} {e}"));
            let dim = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
            *sizes.entry((dim(16), dim(20))).or_insert(0) += 1;
        }
        println!("{sizes:?}");
    }
}
