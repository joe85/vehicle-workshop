//! Mod shop wheels that every car can share. The library keeps all imported wheels with a picture each. Only the wheels
//! that are installed get converted and registered, so only those show up in the game.
use super::*;
/// Folder of the installed rims below `mods/stream`, outside of every vehicle package.
pub(super) const FOLDER: &str = "workshop-rims";
pub(super) const MANIFEST: &str = "rvr-rims.txt";
/// Folder of the imported wheels in Workshop's own storage, and the list of them.
const LIBRARY: &str = "wheels";
const INDEX: &str = "library.json";
/// What the Workshop menu in the game reads: the installed rims, and the cars that can wear them.
/// Keep the name in sync with `plugins/vehicle_browser/src/collection.cpp`.
const MENU: &str = "rvr-rims-menu.json";
const MAX_ID: usize = 40;

fn stem(id: &str) -> String {
    format!("rim_ws_{id}")
}
fn materials_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}-materials.json"))
}
fn load_materials(dir: &Path, id: &str) -> Result<Option<rageconv::convert::material_overrides::MaterialOverridesFile>> {
    let path = materials_path(dir, id);
    if !path.is_file() {
        return Ok(None);
    }
    let parsed: rageconv::convert::material_overrides::MaterialOverridesFile =
        serde_json::from_slice(&fs::read(&path)?)?;
    Ok((!parsed.is_empty()).then_some(parsed))
}
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID
        && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-".contains(&b))
}
fn wheel_id(file: &str) -> String {
    file.chars()
        .take(MAX_ID)
        .map(|c| {
            let c = c.to_ascii_lowercase();
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }
        })
        .collect()
}
fn index(dir: &Path) -> Result<serde_json::Map<String, Value>> {
    let path = dir.join(INDEX);
    if !path.is_file() {
        return Ok(Default::default());
    }
    Ok(read_json(&path)?.as_object().cloned().ok_or("Invalid wheel library")?)
}
/// Replaces a file in one step, so a reader never sees half of it.
fn write_whole(path: &Path, data: &[u8]) -> Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    fs::write(&tmp, data)?;
    fs::rename(&tmp, path)?;
    Ok(())
}
fn files_below(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) -> Result<()> {
    install::plain(dir)?;
    for e in fs::read_dir(dir)? {
        let e = e?;
        let kind = e.file_type()?;
        if kind.is_file() {
            out.push(e.path());
        } else if kind.is_dir() && depth > 0 {
            files_below(&e.path(), depth - 1, out)?;
        }
    }
    Ok(())
}
fn has_extension(p: &Path, ext: &str) -> bool {
    p.extension().is_some_and(|x| x.eq_ignore_ascii_case(ext))
}
/// The names that a pack's scripts give its mod shop labels, by the hash of the label.
fn text_entries(lua: &str) -> HashMap<u32, String> {
    lua.split("AddTextEntry")
        .skip(1)
        .filter_map(|call| {
            let mut rest = call.trim_start().strip_prefix('(')?;
            let mut take = || {
                rest = rest.trim_start_matches([' ', '\t', ',']);
                let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
                let (text, after) = rest[1..].split_once(quote)?;
                rest = after;
                Some(text)
            };
            let (key, name) = (take()?, take()?.trim());
            let hash = match key.strip_prefix("0x").or_else(|| key.strip_prefix("0X")) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => j(key),
            };
            (!name.is_empty()).then(|| (hash, name.to_owned()))
        })
        .collect()
}
/// The wheels that a `carcols.meta` lists: file name to mod shop label.
fn labels(xml: &str) -> HashMap<String, String> {
    let Ok(doc) = roxmltree::Document::parse(xml.trim_start_matches('\u{feff}')) else {
        return HashMap::new();
    };
    doc.descendants()
        .filter(|n| n.has_tag_name("Item"))
        .map(|n| (text(n, "wheelName").to_lowercase(), text(n, "modShopLabel").to_owned()))
        .filter(|(name, label)| !name.is_empty() && !label.is_empty())
        .collect()
}
/// A readable name for a wheel whose pack has none: `wheel_spor_advangt` becomes `Advangt`.
fn plain_name(file: &str) -> String {
    const KINDS: [&str; 12] =
        ["wheel", "spor", "sport", "musc", "muscle", "off", "offr", "lowr", "tune", "tuner", "hend", "bike"];
    let mut words: Vec<String> = vec![];
    for word in file.split(['_', '-', ' ', '+']).filter(|w| !w.is_empty()) {
        let mut last = None;
        for c in word.chars() {
            let digit = c.is_ascii_digit();
            if last != Some(digit) {
                words.push(String::new());
            }
            last = Some(digit);
            words.last_mut().unwrap().push(c);
        }
    }
    let named: Vec<_> = words
        .iter()
        .enumerate()
        .skip_while(|(i, w)| *i < 2 && *i + 1 < words.len() && KINDS.contains(&w.to_ascii_lowercase().as_str()))
        .map(|(_, w)| {
            let mut c = w.chars();
            c.next().map(|f| f.to_uppercase().chain(c).collect::<String>()).unwrap_or_default()
        })
        .collect();
    named.join(" ")
}

/// Adds every wheel below a folder to the library. Nothing gets installed.
fn import(app: &Path, folder: &Path) -> Result<()> {
    let dir = app.join(LIBRARY);
    install::dir(&dir)?;
    let mut files = vec![];
    files_below(folder, 8, &mut files)?;
    files.sort();
    let mut entries = HashMap::new();
    let mut listed = HashMap::new();
    for p in &files {
        if has_extension(p, "lua") {
            entries.extend(text_entries(&String::from_utf8_lossy(&fs::read(p)?)));
        } else if has_extension(p, "meta") {
            listed.extend(labels(&String::from_utf8_lossy(&fs::read(p)?)));
        }
    }
    let wheels: Vec<_> = files.iter().filter(|p| has_extension(p, "ydr")).collect();
    if wheels.is_empty() {
        return Err("No wheels in this pack. Wheel packs have .ydr files.".into());
    }
    let mut index = index(&dir)?;
    let mut names: HashSet<String> =
        index.values().filter_map(|w| Some(w["name"].as_str()?.to_lowercase())).collect();
    let (mut added, mut known) = (0, 0);
    for p in &wheels {
        let file = p.file_stem().and_then(|s| s.to_str()).ok_or("Bad wheel file name")?;
        let bytes = fs::read(p)?;
        let sha = digest(&bytes);
        if index.values().any(|w| w["sha256"] == sha) {
            known += 1;
            continue;
        }
        let base = wheel_id(file);
        let mut id = base.clone();
        let mut n = 2;
        while index.contains_key(&id) {
            let end = format!("-{n}");
            id = format!("{}{end}", &base[..base.len().min(MAX_ID - end.len())]);
            n += 1;
        }
        let given = listed.get(&file.to_lowercase()).and_then(|label| entries.get(&j(label)));
        let title = given.cloned().unwrap_or_else(|| plain_name(file));
        let mut name = title.clone();
        let mut n = 2;
        while !names.insert(name.to_lowercase()) {
            name = format!("{title} ({n})");
            n += 1;
        }
        let pack = p
            .ancestors()
            .skip(1)
            .filter_map(|d| d.file_name()?.to_str())
            .find(|d| !d.eq_ignore_ascii_case("stream"))
            .unwrap_or("Wheels");
        write_whole(&dir.join(format!("{id}.ydr")), &bytes)?;
        index.insert(id, json!({"name":name,"pack":pack,"sha256":sha}));
        added += 1;
    }
    write_whole(&dir.join(INDEX), &serde_json::to_vec_pretty(&index)?)?;
    println!("workshop:Imported {added} wheels, {known} were already there");
    Ok(())
}

/// Draws pictures in the colour of each wheel: the missing ones, or the given wheels again.
fn pictures(app: &Path, only: &[String]) -> Result<()> {
    let dir = app.join(LIBRARY);
    let mut files = vec![];
    let mut choices = vec![];
    for (id, w) in &index(&dir)? {
        let picture = dir.join(format!("{id}.png"));
        if if only.is_empty() { !picture.is_file() } else { only.contains(id) } {
            files.push((dir.join(format!("{id}.ydr")), picture));
            choices.push(rim_paint::RimColour::parse(w["colour"].as_str().unwrap_or("original"))?);
        }
    }
    crate::preview::render_wheels(&files, |i, shaders, textures| rim_paint::painted(shaders, textures, choices[i]), rim_paint::tinted)
}

fn installed(stream: &Path) -> Result<Value> {
    let folder = stream.join(FOLDER);
    if !folder.try_exists()? {
        return Ok(json!({"resources":{},"hashes":{},"rims":{}}));
    }
    install::plain(&folder)?;
    Ok(manifest(&folder))
}
/// The list of the installed rims. One that can't be read counts as empty, so it never blocks a car.
pub(super) fn manifest(folder: &Path) -> Value {
    match read_json(&folder.join(MANIFEST)) {
        Ok(list) if ["resources", "hashes", "rims"].iter().all(|k| list[k].is_object()) => list,
        _ => {
            eprintln!("The list of installed wheels is damaged. Install the wheels again.");
            json!({"resources":{},"hashes":{},"rims":{}})
        }
    }
}
/// Whether every physical drawing of a rim is still what Workshop installed.
fn intact(folder: &Path, stem: &str, manifest: &Value) -> bool {
    let Ok(lods) = LodMap::wheel(&manifest["resources"][stem]) else { return false };
    let hashes = &manifest["hashes"];
    lods.physical().all(|end| {
        let file = format!("{stem}{end}.zdr");
        fs::read(folder.join("addon").join(&file)).is_ok_and(|data| hashes[&file] == digest(&data))
    })
}

/// Prints the library for the Workshop window.
fn list(app: &Path, root: &Path) -> Result<()> {
    let dir = app.join(LIBRARY);
    let active = root.parent().map(installed).transpose()?.unwrap_or_default();
    let rows: Vec<_> = index(&dir)?
        .into_iter()
        .map(|(id, w)| {
            let picture = dir.join(format!("{id}.png"));
            json!({
                "name": w["name"],
                "pack": w["pack"],
                "picture": picture.is_file().then_some(picture),
                "installed": active["rims"].get(stem(&id)).is_some(),
                "color": w["colour"].as_str().unwrap_or("original"),
                "id": id,
            })
        })
        .collect();
    println!("{}", Value::Array(rows));
    Ok(())
}

/// Saves what a wheel is painted with. Rims in the game change when they are installed again.
fn colour(app: &Path, choice: &str, ids: &[String]) -> Result<()> {
    rim_paint::RimColour::parse(choice)?;
    let dir = app.join(LIBRARY);
    let mut index = index(&dir)?;
    for id in ids {
        index.get_mut(id).ok_or("Unknown wheel")?["colour"] = json!(choice);
    }
    write_whole(&dir.join(INDEX), &serde_json::to_vec_pretty(&index)?)?;
    pictures(app, ids)
}

/// Puts rims into the game or takes them out, and registers all vehicles again.
fn change(root: &Path, app: &Path, vi: &Path, add: bool, ids: &[String]) -> Result<()> {
    let dir = app.join(LIBRARY);
    let index = index(&dir)?;
    if ids.is_empty() || ids.iter().any(|id| !valid_id(id) || add && !index.contains_key(id)) {
        return Err("Unknown wheel".into());
    }
    let stream = root.parent().ok_or("Missing stream folder")?;
    let mods = stream.parent().ok_or("Missing mods folder")?;
    if !root.ends_with("mods/stream/vehicles") {
        return Err("Choose the VISE mods/stream/vehicles directory".into());
    }
    for p in [mods, stream, root] {
        install::plain(p)?;
    }
    let store = mods.join(".workshop");
    install::dir(&store)?;
    let handle = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(store.join("updating.lock"))?;
    handle.try_lock().map_err(|_| "Another Workshop installation is running")?;
    let layouts = donors::all();
    let generated = stream.join("rvr_generated");
    let catalog = mods.join("platform/data").join(handling::CATALOG);
    let before = install::snapshot(root, &generated, &catalog, &layouts)?;
    if before.0.is_empty() {
        return Err("Install a car before you install wheels".into());
    }
    let tmp = tempfile::tempdir_in(&store)?;
    let stage = tmp.path();
    let live = stream.join(FOLDER);
    let mut manifest = installed(stream)?;
    let next = stage.join(FOLDER);
    let addon = next.join("addon");
    fs::create_dir_all(&addon)?;
    let mut changed: HashSet<_> = ids.iter().map(|id| stem(id)).collect();
    // A damaged rim is taken out, so the library offers to install it again.
    for (rim, entry) in manifest["rims"].as_object().ok_or("Invalid rim list")? {
        if !changed.contains(rim) && !intact(&live, rim, &manifest) {
            println!("workshop:Removing damaged wheel {}", entry["name"].as_str().unwrap_or(rim));
            changed.insert(rim.clone());
        }
    }
    for key in ["resources", "rims"] {
        manifest[key].as_object_mut().ok_or("Invalid rim list")?.retain(|k, _| !changed.contains(k));
    }
    let gone: HashSet<_> =
        changed.iter().flat_map(|s| ["", "_mid", "_hi"].map(|end| format!("{s}{end}.zdr"))).collect();
    let hashes = manifest["hashes"].as_object_mut().ok_or("Invalid rim list")?;
    hashes.retain(|k, _| !gone.contains(k));
    for file in hashes.keys() {
        let from = live.join("addon").join(file);
        // The rims that stay are large, so they are linked instead of copied.
        if fs::hard_link(&from, addon.join(file)).is_err() {
            fs::copy(&from, addon.join(file))?;
        }
    }
    if add {
        println!("workshop:Converting {} wheels", ids.len());
        let threads = std::thread::available_parallelism().map_or(1, usize::from).clamp(1, 4);
        let colours = ids
            .iter()
            .map(|id| rim_paint::RimColour::parse(index[id]["colour"].as_str().unwrap_or("original")))
            .collect::<Result<Vec<_>>>()?;
        for (batch, colours) in ids.chunks(threads).zip(colours.chunks(threads)) {
            let done: Vec<_> = std::thread::scope(|scope| {
                let jobs: Vec<_> = batch
                    .iter()
                    .zip(colours)
                    .map(|(id, colour)| {
                        let (dir, addon, live) = (&dir, &addon, &live);
                        scope.spawn(move || -> std::result::Result<Value, String> {
                            let source = dir.join(format!("{id}.ydr"));
                            let mats = load_materials(dir, id).map_err(|e| format!("{id}: {e}"))?;
                            let (files, report) = assemblies::shared_rim(vi, &source, &stem(id), *colour, mats.as_ref())
                                .map_err(|e| format!("{id}: {e}"))?;
                            for (file, data) in files {
                                if live.join("addon").join(&file).to_string_lossy().len() > 250 {
                                    return Err("VISE path too long".into());
                                }
                                fs::write(addon.join(file), data).map_err(|e| e.to_string())?;
                            }
                            Ok(report)
                        })
                    })
                    .collect();
                jobs.into_iter()
                    .map(|job| job.join().unwrap_or_else(|_| Err("Wheel conversion stopped".into())))
                    .collect()
            });
            for (id, report) in batch.iter().zip(done) {
                let report = report?;
                for key in ["resources", "hashes"] {
                    for (k, v) in report[key].as_object().into_iter().flatten() {
                        manifest[key][k] = v.clone();
                    }
                }
                manifest["rims"][stem(id)] = json!({"id":id,"name":index[id]["name"]});
                println!("workshop:Converted {}", index[id]["name"].as_str().unwrap_or(id));
            }
        }
    }
    let left = manifest["rims"].as_object().is_some_and(|r| !r.is_empty());
    fs::write(next.join(MANIFEST), serde_json::to_vec_pretty(&manifest)?)?;
    let mut moves = vec![];
    if live.try_exists()? {
        moves.push((live.clone(), stage.join("previous-rims")));
    }
    if left {
        moves.push((next.clone(), live));
    }
    let dirs = before.0.keys().map(|n| (n.clone(), root.join(n))).collect();
    let rims = left.then_some(next.as_path());
    install::commit(vi, root, stage, &layouts, &before, &before.0, &dirs, "", rims, moves)?;
    write_menu(stream, &app.join("imports"), &before.0)
}

/// Writes what the menu in the game shows. The cars are part of it, so it is written again whenever they change.
pub(super) fn write_menu(stream: &Path, imports: &Path, models: &BTreeMap<String, String>) -> Result<()> {
    let folder = stream.join(FOLDER);
    if !folder.is_dir() {
        return Ok(());
    }
    // A damaged rim is still in the list of installed ones, but the game does not know it.
    let known = read_json(&stream.join("rvr_generated").join(REPORT)).unwrap_or_default();
    let mut rims: Vec<_> = installed(stream)?["rims"]
        .as_object()
        .ok_or("Invalid rim list")?
        .iter()
        .filter(|(stem, _)| known["shared_rims"].get(stem).is_some())
        .map(|(stem, r)| json!({"name":r["name"].as_str().unwrap_or(stem),"part":stem,"id":r["id"]}))
        .collect();
    rims.sort_by_key(|r| r["name"].as_str().unwrap_or_default().to_lowercase());
    // Each car's own rims. The second one is only there if the rear wheels are different.
    let mut cars = serde_json::Map::new();
    for name in models.keys() {
        let wheels = stream.join("vehicles").join(name).join("rvr-wheels.txt");
        if !wheels.is_file() {
            continue;
        }
        let base = name.strip_suffix("_gta5").unwrap_or(name);
        match assemblies::wears_shared_rims(&imports.join(base), base) {
            Ok(true) => {}
            Ok(false) => {
                println!("workshop:{name} keeps its own rims, others would face inwards");
                continue;
            }
            Err(e) => {
                println!("workshop:{name} keeps its own rims: {e}");
                continue;
            }
        }
        let report = read_json(&wheels)?;
        let own: Vec<_> =
            wheels::rim_stems(name).into_iter().filter(|s| !report["resources"][s].is_null()).collect();
        if !own.is_empty() {
            cars.insert(name.clone(), json!(own));
        }
    }
    write_whole(&folder.join(MENU), &serde_json::to_vec_pretty(&json!({"rims":rims,"cars":cars}))?)
}

fn delete(root: Option<&Path>, app: &Path, vi: Option<&Path>, ids: &[String]) -> Result<()> {
    let dir = app.join(LIBRARY);
    if ids.is_empty() || !ids.iter().all(|id| valid_id(id)) {
        return Err("Invalid wheel".into());
    }
    if let (Some(root), Some(vi)) = (root, vi) {
        if let Some(stream) = root.parent() {
            let active = installed(stream)?;
            let installed_ids: Vec<String> = ids
                .iter()
                .filter(|id| active["rims"].get(stem(id)).is_some())
                .cloned()
                .collect();
            if !installed_ids.is_empty() {
                change(root, app, vi, false, &installed_ids)?;
            }
        }
    }
    let mut index = index(&dir)?;
    for id in ids {
        index.remove(id);
        for path in [
            dir.join(format!("{id}.ydr")),
            dir.join(format!("{id}.png")),
            materials_path(&dir, id),
        ] {
            if path.try_exists()? {
                fs::remove_file(path)?;
            }
        }
    }
    write_whole(&dir.join(INDEX), &serde_json::to_vec_pretty(&index)?)?;
    Ok(())
}

fn materials_inspect(app: &Path, id: &str) -> Result<()> {
    if !valid_id(id) {
        return Err("Invalid wheel".into());
    }
    let dir = app.join(LIBRARY);
    let source = dir.join(format!("{id}.ydr"));
    if !source.is_file() {
        return Err("Unknown wheel".into());
    }
    let saved = load_materials(&dir, id)?;
    let report = rageconv::convert::material_overrides::inspect_wheel(&source, saved.as_ref())
        .map_err(|e| format!("{id}: {e}"))?;
    println!("{}", serde_json::to_string(&report)?);
    Ok(())
}

fn materials_save(app: &Path, id: &str, path: &Path) -> Result<()> {
    if !valid_id(id) {
        return Err("Invalid wheel".into());
    }
    let dir = app.join(LIBRARY);
    let dst = materials_path(&dir, id);
    let parsed: rageconv::convert::material_overrides::MaterialOverridesFile =
        serde_json::from_slice(&fs::read(path)?)?;
    if parsed.is_empty() {
        if dst.try_exists()? {
            fs::remove_file(dst)?;
        }
    } else {
        write_whole(&dst, &serde_json::to_vec(&parsed)?)?;
    }
    Ok(())
}

/// `workshop rims import <storage> <folder>`, `pictures <storage> [id...]`, `list <storage> <vehicles>`,
/// `colour <storage> <colour> <id...>`, `delete <storage> [--game <vehicles> <reference>] <id...>`,
/// `materials-inspect <storage> <id>`, `materials-save <storage> <id> <json>`,
/// and `install` or `uninstall <storage> <vehicles> <reference> <id...>`.
pub(super) fn run(args: &[String]) -> Result<()> {
    let [action, app, rest @ ..] = args else {
        return Err("Expected a wheel action and the Workshop storage folder".into());
    };
    // The storage folder itself may be a link, for example to another drive.
    let app = Path::new(app);
    if !app.is_dir() {
        return Err("The Workshop storage folder is missing".into());
    }
    match (action.as_str(), rest) {
        ("import", [folder]) => import(app, Path::new(folder)),
        ("pictures", only) => pictures(app, only),
        ("list", [root]) => list(app, Path::new(root)),
        ("colour", [choice, ids @ ..]) => colour(app, choice, ids),
        ("delete", [flag, root, vi, ids @ ..]) if flag == "--game" => {
            delete(Some(Path::new(root)), app, Some(Path::new(vi)), ids)
        }
        ("delete", ids) => delete(None, app, None, ids),
        ("materials-inspect", [id]) => materials_inspect(app, id),
        ("materials-save", [id, path]) => materials_save(app, id, Path::new(path)),
        ("install" | "uninstall", [root, vi, ids @ ..]) => {
            change(Path::new(root), app, Path::new(vi), action == "install", ids)
        }
        _ => Err("Invalid wheel arguments".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn packs_name_their_wheels() {
        let names = text_entries("AddTextEntry(\"0x00AB9693\", \"Daytona Classic Gold\")\nAddTextEntry('AVANT1','Avant')");
        assert_eq!(names[&0x00AB9693], "Daytona Classic Gold");
        assert_eq!(names[&j("avant1")], "Avant");
        let xml = "<a><Item><!-- x --><Item><wheelName>Wheel_A</wheelName><modShopLabel>AVANT1</modShopLabel></Item></Item></a>";
        assert_eq!(labels(xml)["wheel_a"], "AVANT1");
        assert_eq!(plain_name("wheel_spor_advangt"), "Advangt");
        assert_eq!(plain_name("204Wheel35"), "204 Wheel 35");
        assert_eq!(plain_name("wheel_spec_001"), "Spec 001");
        assert!(valid_id(&wheel_id("Wheel Süd+1")));
    }
    #[test]
    fn damaged_rims_and_lists_are_noticed() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let stream = tmp.path();
        let folder = stream.join(FOLDER);
        fs::create_dir_all(folder.join("addon"))?;
        let mut hashes = json!({});
        for end in ["", "_mid", "_hi"] {
            fs::write(folder.join(format!("addon/rim_ws_a{end}.zdr")), "wheel")?;
            hashes[format!("rim_ws_a{end}.zdr")] = json!(digest(b"wheel"));
        }
        let list = json!({"resources":{},"hashes":hashes,"rims":{"rim_ws_a":{"id":"a","name":"A"}}});
        assert!(intact(&folder, "rim_ws_a", &list));
        assert!(!intact(&folder, "rim_ws_b", &list));
        fs::write(folder.join("addon/rim_ws_a_mid.zdr"), "whee")?;
        assert!(!intact(&folder, "rim_ws_a", &list));
        fs::remove_file(folder.join("addon/rim_ws_a_mid.zdr"))?;
        assert!(!intact(&folder, "rim_ws_a", &list));

        let mut shared = list.clone();
        shared["resources"]["rim_ws_a"]["lods"] = json!(["base", "base", "base"]);
        assert!(intact(&folder, "rim_ws_a", &shared));
        fs::write(folder.join(MANIFEST), serde_json::to_vec(&list)?)?;
        assert_eq!(installed(stream)?, list);
        for bad in ["", "{\"rims\":", "{}", "[]"] {
            fs::write(folder.join(MANIFEST), bad)?;
            assert_eq!(installed(stream)?["rims"], json!({}));
        }
        Ok(())
    }
    #[test]
    fn the_menu_lists_only_rims_the_game_knows() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let stream = tmp.path();
        write_menu(stream, stream, &BTreeMap::new())?;
        assert!(!stream.join(FOLDER).exists());
        fs::create_dir_all(stream.join(FOLDER))?;
        fs::create_dir_all(stream.join("rvr_generated"))?;
        let rims = json!({"rim_ws_b":{"id":"b","name":"b \"6\""},"rim_ws_a":{"id":"a","name":"A"},"rim_ws_c":{"id":"c","name":"C"}});
        let list = json!({"resources":{},"hashes":{},"rims":rims});
        fs::write(stream.join(FOLDER).join(MANIFEST), serde_json::to_vec(&list)?)?;
        let report = json!({"shared_rims":{"rim_ws_a":1,"rim_ws_b":2}});
        fs::write(stream.join("rvr_generated").join(REPORT), serde_json::to_vec(&report)?)?;
        write_menu(stream, stream, &BTreeMap::new())?;
        let menu = read_json(&stream.join(FOLDER).join(MENU))?;
        assert_eq!(menu["rims"], json!([{"name":"A","part":"rim_ws_a","id":"a"},{"name":"b \"6\"","part":"rim_ws_b","id":"b"}]));
        Ok(())
    }
    #[test]
    fn an_import_keeps_every_wheel_once() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let pack = tmp.path().join("Pack/stream");
        fs::create_dir_all(&pack)?;
        for (file, data) in [("Wheel_A.ydr", "a"), ("copy.ydr", "a"), ("wheel_b.ydr", "b"), ("notes.txt", "c")] {
            fs::write(pack.join(file), data)?;
        }
        let app = tmp.path().join("app");
        fs::create_dir(&app)?;
        for _ in 0..2 {
            import(&app, tmp.path().join("Pack").as_path())?;
            let index = index(&app.join(LIBRARY))?;
            assert_eq!(index.len(), 2);
            assert_eq!(index["wheel_b"]["pack"], "Pack");
        }
        #[cfg(windows)]
        {
            let link = tmp.path().join("link");
            let made = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(&link).arg(&app).output()?;
            assert!(made.status.success());
            let args = ["list".into(), link.display().to_string(), tmp.path().display().to_string()];
            run(&args)?;
        }
        Ok(())
    }
}
