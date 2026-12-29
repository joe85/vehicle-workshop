//! Assign a private pose rig to the imported body. The shared donor and
//! its rig set stay intact, including suspension, doors and convertibles.
use super::*;
use rageconv::gta6::window_tracks::Windows;
mod rig;

const DICT: &str = "vw_window@custom";
const SETS: &str = "rig_sets.zmt";
const STREAM: &str = "vw_window@custom.zrd";
const REGISTRY: &str = "platform/anim/rig_sets/rig_sets.zmt";
const FEATURE: u32 = 0x4aa66c93;
const BODY: u32 = 0x0caef606;
const ENTRY: &[u8] = &[2, 0, 0, 0, 0, 0, 1, 0, 3, 0x60];

// RBF0 wide version 1. The name IDs are shared with earlier records in
// the pinned rig set document. Keep the donor's Entries block verbatim.
fn entries(data: &[u8]) -> Result<HashMap<u32, &[u8]>> {
    let mut starts = memchr::memmem::find_iter(data, ENTRY).collect::<Vec<_>>();
    starts.push(data.len() - 4);
    let mut result = HashMap::new();
    for pair in starts.windows(2) {
        let item = &data[pair[0]..pair[1]];
        let end = 12 + u16at(item, 10);
        let name = std::str::from_utf8(&item[12..end])?;
        if !item.ends_with(&[255; 4]) {
            return Err("Invalid rig set terminator".into());
        }
        result.insert(j(name), &item[end..item.len() - 4]);
    }
    Ok(result)
}
fn node(out: &mut Vec<u8>, id: u8, text: &str) {
    out.extend([id, 0, 0, 0, 0, 0, 0, 0, 253, 255]);
    out.extend((text.len() as u32 + 1).to_le_bytes());
    out.extend(text.as_bytes());
    out.extend([0, 255, 255]);
}
fn append_set(out: &mut Vec<u8>, set: &str, path: &str, existing: &[u8]) {
    out.extend(ENTRY);
    out.extend((set.len() as u16).to_le_bytes());
    out.extend(set.as_bytes());
    // RAGE processes pose entries before the deformation group. Keep the
    // numeric priority and the serialized order in sync.
    let mut split = 8; // Entries opening tag
    for at in memchr::memmem::find_iter(existing, &[8, 16]) {
        if existing.get(at + 10..at + 12) == Some(&[255, 255]) && q(existing, at + 2) <= 1502 {
            split = at + 12;
        }
    }
    out.extend(&existing[..split]);
    out.extend([2, 0, 0, 0, 0, 0, 0, 0]);
    node(out, 5, DICT);
    node(out, 6, path);
    node(out, 7, "pose");
    // Apply our absolute window transforms after the native LOD3 pose (1501).
    out.extend([8, 16]);
    out.extend(1502u64.to_le_bytes());
    out.extend([255; 2]);
    out.extend(&existing[split..]);
    out.extend([255; 4]);
}

// Find the private part through the published drawable, never by model class.
fn attach(d: &mut Doc, name: &str, set: u32) -> Result<Option<u32>> {
    let body = d
        .rows(0x77f2b89e, 48)
        .find(|(_, r)| q(r, 32) == h(name))
        .map(|(_, r)| u(r, 8))
        .ok_or("Missing private drawable")?;
    let (block, part) = d
        .rows(BODY, 72)
        .find(|(_, r)| d.ids(r, 32).contains(&body))
        .ok_or("Missing private body")?;
    let mut features = d.ids(part, 48);
    let id = u(part, 8);
    let mut part = part.to_vec();
    let mut existing = d
        .rows(FEATURE, 24)
        .filter(|(_, r)| features.contains(&u(r, 8)));
    let inherited = existing.next().map(|(_, r)| (u(r, 8), u(r, 16)));
    if existing.next().is_some() {
        return Err(format!("{name} has ambiguous controller links").into());
    }
    drop(existing);
    let feature = j(&format!("vw_windows_{name}"));
    if feature == 0 || d.rows(FEATURE, 24).any(|(_, r)| u(r, 8) == feature) {
        return Err("Duplicate window controller ID".into());
    }
    if let Some((old, _)) = inherited {
        features.retain(|&v| v != old);
    }
    features.push(feature);
    let index = d
        .blocks
        .iter()
        .position(|(t, _)| *t == FEATURE)
        .ok_or("Missing controller table")?;
    let mut row = [0; 24];
    put(&mut row, 8, feature);
    put(&mut row, 16, set);
    let reference = d.append(index, &row, 8);
    d.root(&[reference]);
    d.replace(&mut part, 48, 0x4a, 4, 4, &pack(features));
    let target = d.blocks[block]
        .1
        .chunks_exact_mut(72)
        .find(|r| u(r, 8) == id)
        .ok_or("Missing imported part")?;
    target.copy_from_slice(&part);
    Ok(inherited.map(|(_, set)| set))
}

pub fn generate(
    vi: &Path,
    stage: &Path,
    d: &mut Doc,
    tracks: BTreeMap<String, Windows>,
    report: &mut Value,
) -> Result<()> {
    if tracks.is_empty() {
        return Ok(());
    }
    let stock = fs::read(vi.join("window_sets.rbf"))?;
    let source = fs::read(vi.join("window_source.zrd"))?;
    if digest(&stock) != "67075c3bda23da45aa3a0d869f9dff92adf7dc15d370066fd40361b52157e44c"
        || digest(&source) != "315740f349cc3a454320c418c107e96b427b59b88e6fe7baaa9a073088c70f81"
    {
        return Err("Unsupported window reference data".into());
    }
    let sets = entries(&stock)?;
    let mut data = stock[..stock.len() - 4].to_vec();
    let mut rigs = BTreeMap::new();
    let mut ids = HashSet::new();
    for (name, windows) in tracks {
        let set = format!("anim/rigset/vehicle/workshop/{name}");
        let path = format!("anim/rig/pipelined/source/vehicle/controller/vw_{name}_lod3");
        if !ids.insert(j(&set)) || sets.contains_key(&j(&set)) || rigs.contains_key(&j(&path)) {
            return Err("Duplicate private window rig".into());
        }
        let original = attach(d, &name, j(&set))?;
        let entries = match original {
            Some(id) => sets
                .get(&id)
                .copied()
                .ok_or_else(|| format!("Missing base rig set for {name}"))?,
            None => &[4, 0, 0, 0, 0, 0, 0, 0],
        };
        append_set(&mut data, &set, &path, entries);
        rigs.insert(j(&path), rig::build(&path, &windows)?);
        report["records"][&name]["window_tracks"] = json!(windows);
    }
    data.extend([255; 4]);
    let dict = rig::dictionary(&source, rigs);
    report["windows"] = json!({"sets":digest(&data),"rigs":digest(&dict)});
    fs::write(stage.join(SETS), data)?;
    fs::write(stage.join(STREAM), dict)?;
    Ok(())
}

fn paths(mods: &Path) -> [(PathBuf, &'static str, &'static str); 2] {
    [
        (mods.join(REGISTRY), SETS, "sets"),
        (
            // VISE only registers addon/ resources before the rig set is read.
            mods.join("stream/rvr_generated/addon").join(STREAM),
            STREAM,
            "rigs",
        ),
    ]
}
const DIRECTORIES: [&str; 4] = [
    "platform",
    "platform/anim",
    "platform/anim/rig_sets",
    "stream/rvr_generated/addon",
];

pub fn verify(mods: &Path, info: &Value) -> Result<()> {
    if let Some(w) = info.get("windows") {
        for dir in DIRECTORIES {
            install::plain(&mods.join(dir))?;
        }
        for (path, _, key) in paths(mods) {
            install::plain(&path)?;
            if digest(&fs::read(&path)?) != w[key] {
                return Err(
                    format!("Window file changed outside Workshop: {}", path.display()).into(),
                );
            }
        }
    }
    Ok(())
}
pub fn stage(
    mods: &Path,
    stage: &Path,
    before: &Value,
    moves: &mut Vec<(PathBuf, PathBuf)>,
) -> Result<()> {
    if stage.join(SETS).exists() {
        for dir in DIRECTORIES {
            install::dir(&mods.join(dir))?;
        }
    }
    for (path, file, _) in paths(mods) {
        let next = stage.join(file);
        if before.get("windows").is_some() {
            moves.push((path.clone(), stage.join(format!("previous-{file}"))))
        } else if next.exists() && path.try_exists()? {
            return Err(format!("Another mod owns {}", path.display()).into());
        }
        if next.exists() {
            moves.push((next, path));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserve_both_native_groups_around_window_pose() {
        let mut original = vec![4, 0, 0, 0, 0, 0, 0, 0];
        for priority in [1501u64, 2000] {
            original.extend([8, 16]);
            original.extend(priority.to_le_bytes());
            original.extend([255, 255]);
        }
        let mut data = vec![];
        append_set(&mut data, "test", "path", &original);
        data.extend([255; 4]);
        let sets = entries(&data).unwrap();
        let group = sets[&j("test")];
        assert!(group.starts_with(&original[..20]));
        assert!(group.ends_with(&original[20..]));
        assert!(
            memchr::memmem::find(&group[20..group.len() - 12], &1502u64.to_le_bytes()).is_some()
        );
    }
    #[test]
    fn only_retire_a_verified_pair_and_never_replace_another_mod() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path();
        fs::create_dir_all(root.join("stream/rvr_generated")).unwrap();
        let tmp = root.join("staging");
        fs::create_dir(&tmp).unwrap();
        let mut moves = vec![];
        let mut report = json!({});
        for (path, file, key) in paths(root) {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, file).unwrap();
            report["windows"][key] = json!(digest(file.as_bytes()));
        }
        verify(root, &report).unwrap();
        stage(root, &tmp, &report, &mut moves).unwrap();
        assert_eq!(moves.len(), 2);
        assert!(moves[1].0.ends_with("addon/vw_window@custom.zrd"));
        fs::write(root.join(REGISTRY), b"unrelated").unwrap();
        assert!(verify(root, &report).is_err());
        fs::write(tmp.join(SETS), b"next").unwrap();
        fs::write(tmp.join(STREAM), b"dict").unwrap();
        assert!(stage(root, &tmp, &json!({}), &mut vec![]).is_err());
    }
}
