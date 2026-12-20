//! Publish a complete fleet and its catalog together. Stage each rename on
//! the destination volume and undo completed moves on any publication error.
use super::*;
use handling::{CATALOG, FLIGHT, GROUND};
type Fleet = BTreeMap<String, String>;
fn plain(p: &Path) -> Result<()> {
    let m = fs::symlink_metadata(p)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err(format!("Linked folder {}", p.display()).into());
        }
    }
    if m.is_symlink() {
        return Err("Linked paths are unsupported".into());
    }
    Ok(())
}
fn dir(p: &Path) -> Result<()> {
    if !p.try_exists()? {
        fs::create_dir(p)?
    }
    plain(p)
}
fn template(path: &Path, name: &str, layouts: &BTreeMap<String, Layout>) -> Result<String> {
    plain(path)?;
    let raw = fs::read_to_string(path.join("rvr-package.ini"))?;
    let get = |key: &str| {
        raw.lines()
            .filter_map(|l| l.split_once('='))
            .find(|(k, _)| k.trim() == key)
            .map(|(_, v)| v.trim())
            .unwrap_or("")
    };
    let t = get("template");
    if get("name") != name
        || get("title_build") != "1.0.2.1"
        || get("converter") != "rageconv"
        || !layouts.contains_key(t)
        || layouts[t].group != get("class")
        || path.join(GROUND).exists() != (get("handling") == "private")
    {
        return Err(format!("Invalid Workshop package {name}").into());
    }
    plain(&path.join("addon"))?;
    for suf in [".zft", "_hi.zft", "_mid.zft", "_vehicleinfostr.zmt"] {
        let f = format!("{name}{suf}");
        if !path.join("addon").join(&f).is_file() || get(&f).len() != 64 {
            return Err(format!("Incomplete package {name}").into());
        }
    }
    Ok(t.to_string())
}
fn verified(path: &Path, name: &str, layouts: &BTreeMap<String, Layout>) -> Result<String> {
    let t = template(path, name, layouts)?;
    let raw = fs::read_to_string(path.join("rvr-package.ini"))?;
    let mut checked = 0;
    for line in raw
        .lines()
        .skip_while(|l| l.trim() != "[files]")
        .skip(1)
        .take_while(|l| !l.starts_with('['))
    {
        if line.trim().is_empty() {
            continue;
        }
        let (file, hash) = line.split_once('=').ok_or("Malformed package manifest")?;
        let file = file.trim();
        if ![
            ".zft",
            "_hi.zft",
            "_mid.zft",
            "_vehicleinfostr.zmt",
            "_handlinginfo.zmt",
        ]
        .iter()
        .any(|suffix| file == format!("{name}{suffix}"))
        {
            return Err("Invalid package filename".into());
        }
        let entry = path.join("addon").join(file);
        plain(&entry)?;
        if digest(&fs::read(entry)?) != hash.trim() {
            return Err(format!("Package checksum mismatch for {file}").into());
        }
        checked += 1;
    }
    if checked != 4 + path.join(GROUND).is_file() as usize {
        return Err("Incomplete file manifest".into());
    }
    Ok(t)
}
fn snapshot(
    root: &Path,
    generated: &Path,
    catalog: &Path,
    layouts: &BTreeMap<String, Layout>,
) -> Result<(Fleet, Value)> {
    let mut names = Fleet::new();
    for e in fs::read_dir(root)? {
        let p = e?.path();
        if p.join("rvr-package.ini").is_file() {
            let n = p.file_name().unwrap().to_str().ok_or("Bad model name")?;
            names.insert(n.into(), template(&p, n, layouts)?);
        }
    }
    if generated.try_exists()? {
        plain(generated)?
    }
    let master = generated.join(MASTER);
    if names.is_empty() && !generated.join(REPORT).exists() && !master.exists() {
        return Ok((names, Value::Null));
    }
    let info = read_json(&generated.join(REPORT))?;
    if info["templates"] != json!(names)
        || info["addons"] != json!(names.keys().collect::<Vec<_>>())
        || info["sha256"] != digest(&fs::read(master)?)
    {
        return Err("VISE registration changed outside Workshop. No packages changed.".into());
    }
    if let Some(v) = info.get("vtol") {
        if v["sha256"] != digest(&fs::read(catalog)?) {
            return Err("Handling catalog was modified".into());
        }
        for (key, file) in [("ground", GROUND), ("profiles", FLIGHT)] {
            if let Some(items) = v[key].as_object() {
                for (n, hash) in items {
                    if !names.contains_key(n)
                        || *hash != digest(&fs::read(root.join(n).join(file))?)
                    {
                        return Err("Handling profile changed".into());
                    }
                }
            }
        }
    }
    Ok((names, info))
}
fn generate(
    vi: &Path,
    stage: &Path,
    models: &Fleet,
    dirs: &BTreeMap<String, PathBuf>,
    layouts: &BTreeMap<String, Layout>,
) -> Result<()> {
    println!("workshop:Registering {} vehicles", models.len());
    let mut d = Doc::stock(fs::read(vi.join(MASTER))?)?;
    let mut ground = BTreeMap::new();
    let mut flights = BTreeMap::new();
    let mut private_families = Vec::new();
    let mut report =
        json!({"templates":models,"records":{},"addons":models.keys().collect::<Vec<_>>()});
    let mut hashes = json!({"ground":{},"profiles":{}});
    for (n, t) in models {
        let p = &dirs[n];
        for (file, key, values) in [
            (GROUND, "ground", &mut ground),
            (FLIGHT, "profiles", &mut flights),
        ] {
            if p.join(file).is_file() {
                let bytes = fs::read(p.join(file))?;
                let sha = digest(&bytes);
                if file == FLIGHT
                    && fs::read_to_string(p.join("rvr-native-handling.txt"))
                        .is_ok_and(|x| x.trim() == sha)
                {
                    continue;
                }
                hashes[key][n] = json!(sha);
                values.insert(n.clone(), serde_json::from_slice(&bytes)?);
            }
        }
        // Old packages keep their original registration when another car
        // is installed. Only newly prepared ground packages opt in.
        let private_family = fs::read_to_string(p.join("rvr-package.ini"))?
            .lines()
            .filter_map(|l| l.split_once('='))
            .any(|(k, v)| k.trim() == "family_handling" && v.trim() == "private");
        if private_family {
            let ai = fs::read(p.join(format!("addon/{n}_handlinginfo.zmt")))?;
            if !ground.contains_key(n) || !ai.starts_with(b"RSC8\x03") {
                return Err(format!("Missing private handling resources for {n}").into());
            }
            handling::verify_ai(ai.get(16..).ok_or("Missing AI payload")?, n)?;
            private_families.push((n, t));
        }
        register(
            &mut d,
            vi,
            n,
            t,
            &layouts[t],
            ground.contains_key(n) || flights.contains_key(n),
            private_family,
        )?;
        report["records"][n] = json!({"template":t});
    }
    report["private"] = json!(ground.keys().collect::<Vec<_>>());
    for (n, p) in dirs {
        if p.join("rvr-wheels.txt").exists() {
            report["records"][n]["custom_wheels"] = wheels::link(&mut d, vi, p, n)?;
        }
    }
    d.flush();
    for class in ["rhino", "maverick"] {
        for (n, t) in models {
            if t == class && vehicle::weapon(&mut d, &dirs[n], n, t)? {
                report["records"][n][if class == "rhino" { "gunner" } else { "pilot" }] =
                    json!(true);
            }
        }
    }
    if !ground.is_empty() || !flights.is_empty() {
        let catalog = handling::extend(vi, models, &ground, &flights)?;
        hashes["sha256"] = json!(digest(&catalog));
        report["vtol"] = hashes;
        fs::write(stage.join(CATALOG), catalog)?;
    }
    d.flush();
    if !private_families.is_empty() {
        let serialized = Doc::new(std::mem::take(&mut d.data), 68, 0)?;
        for (name, template) in private_families {
            family::verify_private(&serialized, template, name)?;
        }
        d.data = serialized.data;
    }
    let master = loose(3, d.data, &[]);
    report["sha256"] = json!(digest(&master));
    fs::write(stage.join(MASTER), master)?;
    fs::write(stage.join(REPORT), serde_json::to_vec_pretty(&report)?)?;
    Ok(())
}
fn publish(moves: &[(PathBuf, PathBuf)]) -> Result<()> {
    for (i, (from, to)) in moves.iter().enumerate() {
        let op = || -> Result<()> {
            if to.try_exists()? {
                return Err(format!("Destination already exists: {}", to.display()).into());
            }
            fs::rename(from, to)?;
            Ok(())
        };
        if let Err(e) = op() {
            for (src, dst) in moves[..i].iter().rev() {
                fs::rename(dst, src)?
            }
            return Err(e);
        }
    }
    Ok(())
}
fn stamp(src: &Path) -> Result<String> {
    let mut files = vec![std::env::current_exe()?];
    for f in fs::read_dir(src)? {
        let p = f?.path();
        if matches!(
            p.extension().and_then(|s| s.to_str()),
            Some("yft" | "ytd" | "meta")
        ) {
            plain(&p)?;
            files.push(p)
        }
    }
    files.sort();
    let mut hash = Sha256::new();
    for p in files {
        hash.update(p.file_name().unwrap().as_encoded_bytes());
        hash.update(Sha256::digest(fs::read(p)?))
    }
    Ok(digest(&hash.finalize()))
}
fn prepare(
    vi: &Path,
    src: &Path,
    name: &str,
    cache: &Path,
    layouts: &BTreeMap<String, Layout>,
) -> Result<PathBuf> {
    plain(src)?;
    let key = stamp(src)?;
    let ready = cache.join("rust-ready");
    if fs::read_to_string(ready.join("rvr-source.txt")).is_ok_and(|s| s == key)
        && verified(&ready, name, layouts).is_ok()
    {
        return Ok(ready);
    }
    let temp = tempfile::tempdir_in(cache)?;
    let folder = vehicle::build(vi, src, name, temp.path(), layouts)?;
    if stamp(src)? != key {
        return Err("Source changed during conversion".into());
    }
    fs::write(folder.join("rvr-source.txt"), key)?;
    let mut moves = vec![];
    if ready.exists() {
        plain(&ready)?;
        moves.push((ready.clone(), temp.path().join("old")))
    }
    moves.push((folder, ready.clone()));
    publish(&moves)?;
    Ok(ready)
}

pub fn change(
    root: &Path,
    library: &Path,
    name: &str,
    action: &str,
    vi: &Path,
    layouts: &BTreeMap<String, Layout>,
) -> Result<()> {
    let base = name
        .strip_suffix("_gta5")
        .ok_or("Expected imported model name")?;
    if base.is_empty()
        || base.len() > 128
        || !base
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
    {
        return Err("Invalid vehicle name".into());
    }
    let src = library.join(base);
    let app = library.parent().ok_or("Invalid library")?;
    let prepared = app.join("prepared");
    dir(&prepared)?;
    let cache = prepared.join(name);
    if action == "prepare" {
        if std::env::var_os("RAGECONV_CANCEL_PIPE").is_some() {
            std::thread::spawn(|| {
                use std::io::Read;
                if std::io::stdin().read(&mut [0]).unwrap_or(0) > 0 {
                    std::process::exit(1)
                }
            });
        }
        dir(&cache)?;
        prepare(vi, &src, name, &cache, layouts)?;
        println!("workshop:Ready to install");
        return Ok(());
    }
    if !matches!(action, "install" | "uninstall" | "delete") {
        return Err("Invalid action".into());
    }
    let delete = action == "delete";
    let install = action == "install";
    if delete
        && !root.exists()
        && !root
            .parent()
            .and_then(Path::parent)
            .is_some_and(|p| p.join(".workshop/vehicles").join(name).exists())
    {
        plain(library)?;
        plain(&src)?;
        if !src.join(format!("{base}.yft")).is_file() {
            return Err("Unrecognized import".into());
        }
        let trash = tempfile::tempdir_in(app)?;
        let mut moves = vec![(src, trash.path().join("source"))];
        if cache.exists() {
            plain(&cache)?;
            moves.push((cache, trash.path().join("cache")))
        }
        return publish(&moves);
    }
    let stream = root.parent().ok_or("Missing stream folder")?;
    let mods = stream.parent().ok_or("Missing mods folder")?;
    if root.file_name().unwrap() != "vehicles"
        || stream.file_name().unwrap() != "stream"
        || mods.file_name().unwrap() != "mods"
    {
        return Err("Choose the VISE mods/stream/vehicles directory".into());
    }
    plain(mods)?;
    plain(stream)?;
    plain(root)?;
    let store = mods.join(".workshop");
    dir(&store)?;
    let parked = store.join("vehicles");
    dir(&parked)?;
    let lock = store.join("updating.lock");
    let handle = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock)?;
    handle
        .try_lock()
        .map_err(|_| "Another Workshop installation is running")?;
    let active = root.join(name);
    let saved = parked.join(name);
    let generated = stream.join("rvr_generated");
    let catalog = mods.join("platform/data").join(CATALOG);
    let tmp = tempfile::tempdir_in(&store)?;
    let stage = tmp.path();
    let trash = tempfile::tempdir_in(app)?;
    let mut moves = vec![];
    if delete {
        if src.exists() {
            plain(library)?;
            plain(&src)?;
            if !["", "_hi", "_mid"]
                .iter()
                .any(|s| src.join(format!("{base}{s}.yft")).is_file())
            {
                return Err("Unrecognized import".into());
            }
            moves.push((src.clone(), trash.path().join("source")));
        }
        if cache.exists() {
            plain(&cache)?;
            moves.push((cache.clone(), trash.path().join("cache")))
        }
        if !active.exists() {
            if saved.exists() {
                template(&saved, name, layouts)?;
                moves.push((saved, stage.join("deleted")))
            }
            return publish(&moves);
        }
    }
    if active.exists() && saved.exists() {
        return Err("Vehicle is both installed and parked".into());
    }
    let before = snapshot(root, &generated, &catalog, layouts)?;
    if install == before.0.contains_key(name) {
        return Err("Vehicle state changed. Refresh Workshop.".into());
    }
    let mut models = before.0.clone();
    let mut dirs: BTreeMap<_, _> = models.keys().map(|n| (n.clone(), root.join(n))).collect();
    if install {
        let incoming = if saved.exists() {
            saved
        } else {
            dir(&cache)?;
            let ready = prepare(vi, &src, name, &cache, layouts)?;
            let dst = stage.join("vehicle");
            fs::create_dir_all(dst.join("addon"))?;
            for dir in ["", "addon"] {
                for f in fs::read_dir(ready.join(dir))? {
                    let path = f?.path();
                    if !path.is_file() {
                        continue;
                    }
                    plain(&path)?;
                    let file = path.file_name().unwrap();
                    if active.join(dir).join(file).to_string_lossy().len() > 250 {
                        return Err("VISE path too long".into());
                    }
                    fs::copy(&path, dst.join(dir).join(file))?;
                }
            }
            dst
        };
        models.insert(name.into(), verified(&incoming, name, layouts)?);
        dirs.insert(name.into(), incoming.clone());
        moves.push((incoming, active));
    } else {
        models.remove(name);
        dirs.remove(name);
        moves.push((active, if delete { stage.join("deleted") } else { saved }))
    }
    if before.1.get("vtol").is_none()
        && catalog.exists()
        && models
            .keys()
            .any(|n| dirs[n].join(GROUND).exists() || dirs[n].join(FLIGHT).exists())
    {
        return Err("An existing handling catalog is not managed by Workshop".into());
    }
    if !models.is_empty() {
        generate(vi, stage, &models, &dirs, layouts)?;
    }
    if snapshot(root, &generated, &catalog, layouts)? != before {
        return Err("VISE files changed during conversion".into());
    }
    dir(&generated)?;
    if before.1.get("vtol").is_some() || stage.join(CATALOG).exists() {
        dir(&mods.join("platform"))?;
        dir(&mods.join("platform/data"))?;
        if before.1.get("vtol").is_some() {
            moves.push((catalog.clone(), stage.join("previous-handling")))
        }
        if stage.join(CATALOG).exists() {
            moves.push((stage.join(CATALOG), catalog))
        }
    }
    for file in [MASTER, REPORT] {
        if !before.1.is_null() {
            moves.push((generated.join(file), stage.join(format!("old-{file}"))))
        }
        if !models.is_empty() {
            moves.push((stage.join(file), generated.join(file)))
        }
    }
    println!("workshop:Publishing verified files");
    publish(&moves)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "read-only parity check against a local Workshop collection"]
    fn existing_fleet() -> Result<()> {
        let vi = PathBuf::from(std::env::var_os("WORKSHOP_REFERENCE_DIR").unwrap());
        let mods = PathBuf::from(std::env::var_os("WORKSHOP_TEST_MODS").unwrap());
        let root = mods.join("stream/vehicles");
        let old = mods.join("stream/rvr_generated");
        let catalog = mods.join("platform/data").join(CATALOG);
        let layouts = layouts();
        let (names, info) = snapshot(&root, &old, &catalog, &layouts)?;
        let dirs = names.keys().map(|n| (n.clone(), root.join(n))).collect();
        let tmp = tempfile::tempdir()?;
        generate(&vi, tmp.path(), &names, &dirs, &layouts)?;
        let rebuilt = read_json(&tmp.path().join(REPORT))?;
        assert_eq!(rebuilt["vtol"]["sha256"], info["vtol"]["sha256"]);
        assert_eq!(rebuilt["sha256"], info["sha256"]);
        Ok(())
    }
    #[test]
    fn publication_rolls_back() {
        let t = tempfile::tempdir().unwrap();
        let a = t.path().join("a");
        let b = t.path().join("b");
        let c = t.path().join("c");
        fs::write(&a, b"original").unwrap();
        fs::write(&c, b"existing").unwrap();
        assert!(publish(&[(a.clone(), b.clone()), (b.clone(), c.clone())]).is_err());
        assert_eq!(fs::read(a).unwrap(), b"original");
        assert_eq!(fs::read(c).unwrap(), b"existing");
    }
}
