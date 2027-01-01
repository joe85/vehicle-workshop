//! Build the menu's world-space effects for an installed VISE fleet.
//! Derived resources are disposable and separate from vehicle manifests.
use super::*;
mod props;
mod shapes;
mod surface;
use install::{dir, plain};
use props::Templates;
use shapes::*;

const VERSION: &str = "arrivals-1";
const SHARED: [&str; 4] = [
    "vw_forked_lightning",
    "vw_strike_embers",
    "vw_sparkshaft0",
    "vw_sparkshaft1",
];
const INDEX: &str = "workshop-arrivals.json";
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Index {
    version: String,
    models: BTreeMap<String, String>,
    files: BTreeMap<String, String>,
    // A generic beam uses the shared shafts and has no per-vehicle files.
    // Its validity follows the same version and body/class stamp as a mesh.
    #[serde(default)]
    fallbacks: BTreeMap<String, String>,
}
fn names(key: &str) -> Vec<String> {
    if key == "shared" {
        SHARED.map(String::from).to_vec()
    } else {
        (0..3).map(|i| format!("vw_{key}_{i}")).collect()
    }
}
fn files(key: &str) -> Vec<String> {
    names(key)
        .iter()
        .flat_map(|n| [format!("{n}.zdr"), format!("{n}.ztyp")])
        .collect()
}
fn previous(folder: &Path) -> Result<Index> {
    let index = folder.join(INDEX);
    if !index.try_exists()? {
        return Ok(Index::default());
    }
    plain(&index)?;
    let old: Index = serde_json::from_slice(&fs::read(index)?)?;
    if old.fallbacks.keys().any(|key| key == "shared" || !old.models.contains_key(key)) {
        return Err("Invalid fallback model ID".into());
    }
    let mut known = HashSet::new();
    for key in old.models.keys() {
        if key != "shared" && !(key.len() == 16 && key.bytes().all(|c| c.is_ascii_hexdigit())) {
            return Err("Invalid effect model ID".into());
        }
        if !old.fallbacks.contains_key(key) {
            known.extend(files(key));
        }
    }
    if old.files.keys().any(|file| !known.contains(file)) {
        return Err("Invalid effect manifest".into());
    }
    Ok(old)
}

impl Index {
    fn warning(&self, vehicle: Option<&str>) -> Option<String> {
        let name = vehicle?;
        let reason = self.fallbacks.get(&format!("{:016x}", h(name)))?;
        Some(format!("{name} uses the generic transporter beam ({reason})."))
    }
}

pub(super) fn sync(root: &Path, archive: &Path, vehicle: Option<&str>) -> Result<Option<String>> {
    if root.file_name().is_none_or(|n| n != "vehicles") {
        return Err("Expected a VISE vehicles directory".into());
    }
    let stream = root.parent().ok_or("Missing stream folder")?;
    let mods = stream.parent().ok_or("Missing mods folder")?;
    if stream.file_name().is_none_or(|n| n != "stream")
        || mods.file_name().is_none_or(|n| n != "mods")
    {
        return Err("Invalid VISE stream path".into());
    }
    plain(mods)?;
    dir(stream)?;
    dir(root)?;
    let store = mods.join(".workshop");
    dir(&store)?;
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(store.join("updating.lock"))?;
    lock.try_lock()
        .map_err(|_| "Another Workshop installation is running")?;
    let temp = tempfile::tempdir_in(store)?;
    let stage = temp.path();
    let folder = stream.join("workshop-arrivals");
    let addon = folder.join("addon");
    dir(&folder)?;
    dir(&addon)?;
    let old = previous(&folder)?;
    let mut next = Index {
        version: VERSION.into(),
        ..Default::default()
    };
    let mut sources = BTreeMap::new();
    for entry in fs::read_dir(root)? {
        let folder = entry?.path();
        let manifest = folder.join("rvr-package.ini");
        if !manifest.is_file() {
            continue;
        }
        plain(&folder)?;
        plain(&manifest)?;
        let name = folder
            .file_name()
            .unwrap()
            .to_str()
            .ok_or("Invalid model")?;
        let key = format!("{:016x}", h(name));
        let ini = fs::read_to_string(manifest)?;
        let field = |k: &str| {
            ini.lines()
                .filter_map(|s| s.split_once('='))
                .find(|(a, _)| a.trim() == k)
                .map(|(_, b)| b.trim())
        };
        let far = LodMap::body(&ini)?.slots()[2];
        let body = format!("{name}{far}.zft");
        let Some(hash) = field(&body) else { continue };
        let aircraft = field("class") == Some("flyers");
        let input = folder.join("addon").join(&body);
        sources.insert(key.clone(), (input, aircraft, hash.to_string()));
        next.models.insert(key, format!("{hash}-{aircraft}"));
    }
    if !sources.is_empty() {
        next.models.insert("shared".into(), VERSION.into());
    }
    let mut todo = vec![];
    for (key, hash) in &next.models {
        let unchanged = old.version == VERSION && old.models.get(key) == Some(hash);
        if unchanged {
            if let Some(reason) = old.fallbacks.get(key) {
                next.fallbacks.insert(key.clone(), reason.clone());
                continue;
            }
        }
        let list = files(key);
        if unchanged && list
                .iter()
                .all(|f| old.files.contains_key(f) && addon.join(f).is_file())
        {
            for f in list {
                next.files.insert(f.clone(), old.files[&f].clone());
            }
        } else {
            todo.push(key.clone())
        }
    }
    if todo.is_empty() && next.models == old.models {
        return Ok(next.warning(vehicle));
    }
    if !todo.is_empty() {
        let templates = Templates::load(archive)?;
        for key in todo {
            let meshes = if key == "shared" {
                vec![lightning(), embers(), shaft(0), shaft(1)]
            } else {
                let (input, aircraft, hash) = &sources[&key];
                plain(input.parent().unwrap())?;
                plain(input)?;
                let data = fs::read(input)?;
                if digest(&data) != *hash {
                    return Err(format!("Modified vehicle {}", input.display()).into());
                }
                match surface::layers(&data, *aircraft) {
                    Ok(m) => m.into_iter().collect(),
                    Err(e) => {
                        // Generic shafts still work for nonstandard or older vehicle formats.
                        next.fallbacks.insert(key, e.to_string());
                        continue;
                    }
                }
            };
            for (name, m) in names(&key).iter().zip(meshes) {
                let pair = templates.encode(name, &m)?;
                for (ext, data) in ["zdr", "ztyp"].into_iter().zip(pair) {
                    let f = format!("{name}.{ext}");
                    next.files.insert(f.clone(), digest(&data));
                    fs::write(stage.join(f), data)?;
                }
            }
        }
    }
    let mut moves = vec![];
    for (f, sha) in &old.files {
        let path = addon.join(f);
        if (stage.join(f).exists() || !next.files.contains_key(f)) && path.try_exists()? {
            plain(&path)?;
            if digest(&fs::read(&path)?) != *sha {
                return Err(format!("Preserved modified effect {f}").into());
            }
            moves.push((path, stage.join(format!("old-{f}"))));
        }
    }
    for f in next.files.keys() {
        if stage.join(f).exists() {
            moves.push((stage.join(f), addon.join(f)))
        }
    }
    let index = folder.join(INDEX);
    if index.exists() {
        moves.push((index.clone(), stage.join("previous.json")))
    }
    fs::write(stage.join(INDEX), serde_json::to_vec_pretty(&next)?)?;
    moves.push((stage.join(INDEX), index));
    install::publish(&moves)?;
    Ok(next.warning(vehicle))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_shapes_are_drawable_and_fit_stream_limits() {
        for mesh in [lightning(), embers(), shaft(0), shaft(1)] {
            assert!(!mesh.tris.is_empty() && mesh.tris.len() <= 65535);
            assert_eq!(mesh.pos.len(), mesh.normals.len());
            assert_eq!(mesh.pos.len(), mesh.uv.len());
            assert!(mesh.tris.iter().flatten().all(|&x| x < mesh.pos.len()));
            assert!(mesh.pos.iter().flatten().all(|v| v.is_finite()));
        }
        assert_ne!(shaft(0).pos, shaft(1).pos);
        assert_eq!(h("c8c_gta5"), 0xcc7de7216ef2d4b8);
    }

    #[test]
    fn removal_only_retires_managed_unmodified_resources() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let stream = temp.path().join("mods/stream");
        let root = stream.join("vehicles");
        let folder = stream.join("workshop-arrivals");
        let addon = folder.join("addon");
        fs::create_dir_all(&root)?;
        fs::create_dir_all(&addon)?;
        let file = files("shared").remove(0);
        let mut index = Index::default();
        index.models.insert("shared".into(), VERSION.into());
        index.files.insert(file.clone(), digest(b"original"));
        fs::write(folder.join(INDEX), serde_json::to_vec(&index)?)?;
        fs::write(addon.join("other.zdr"), b"unrelated")?;
        fs::write(addon.join(&file), b"edited")?;
        assert!(sync(&root, Path::new("missing"), None).is_err());
        assert_eq!(fs::read(addon.join(&file))?, b"edited");
        fs::write(addon.join(&file), b"original")?;
        sync(&root, Path::new("missing"), None)?;
        assert!(!addon.join(file).exists());
        assert_eq!(fs::read(addon.join("other.zdr"))?, b"unrelated");
        Ok(())
    }

    #[test]
    fn fallback_is_scoped_cached_and_invalidated() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let stream = temp.path().join("mods/stream");
        let root = stream.join("vehicles");
        let folder = stream.join("workshop-arrivals");
        let addon = folder.join("addon");
        let model = root.join("example");
        fs::create_dir_all(&model)?;
        fs::create_dir_all(&addon)?;
        let manifest = model.join("rvr-package.ini");
        fs::write(&manifest, "example.zft=hash")?;
        let key = format!("{:016x}", h("example"));
        let mut index = Index { version: VERSION.into(), ..Default::default() };
        index.models.insert("shared".into(), VERSION.into());
        index.models.insert(key.clone(), "hash-false".into());
        index.fallbacks.insert(key.clone(), "Insufficient vehicle surface".into());
        for file in files("shared") {
            fs::write(addon.join(&file), b"beam")?;
            index.files.insert(file, digest(b"beam"));
        }
        let cache = folder.join(INDEX);
        fs::write(&cache, serde_json::to_vec(&index)?)?;
        // No archive is available. Any attempt to regenerate would fail.
        let run = |vehicle| sync(&root, Path::new("missing"), vehicle);
        assert_eq!(run(None)?, None);
        assert_eq!(run(Some("other"))?, None);
        assert_eq!(run(Some("example"))?.as_deref(),
            Some("example uses the generic transporter beam (Insufficient vehicle surface)."));
        fs::write(&manifest, "example.zft=changed")?;
        assert!(run(None).is_err());
        fs::write(&manifest, "example.zft=hash\nclass=flyers")?;
        assert!(run(None).is_err());
        fs::write(&manifest, "example.zft=hash")?;
        index.version = "older".into();
        fs::write(&cache, serde_json::to_vec(&index)?)?;
        assert!(run(None).is_err());
        fs::remove_file(manifest)?;
        assert_eq!(run(Some("example"))?, None);
        assert!(previous(&folder)?.fallbacks.is_empty());
        Ok(())
    }

    #[test]
    fn corrupt_vehicle_and_manifest_fail_closed() -> Result<()> {
        for data in [vec![], b"RSC8".to_vec(), vec![0; 256]] {
            assert!(surface::layers(&data, false).is_err());
        }
        let temp = tempfile::tempdir()?;
        let mut index = Index::default();
        index.files.insert("../outside.zdr".into(), String::new());
        fs::write(temp.path().join(INDEX), serde_json::to_vec(&index)?)?;
        assert!(previous(temp.path()).is_err());
        Ok(())
    }
}
