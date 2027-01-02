#[path = "../../../../shared/time_machine.rs"]
mod time_machine;
mod arrivals;
mod document;
mod donors;
mod handling;
mod transport;
mod id_snapshot;
mod identity;
mod identifier;
#[path = "../../../../shared/vehicle_labels.rs"]
mod vehicle_labels;
#[path = "../../../../shared/vehicle_scripts.rs"]
mod vehicle_scripts;
use vehicle_scripts::popups;
use vehicle_scripts::hydraulics as hydraulics_script;
mod install;
#[path = "../../../../shared/rebuild.rs"]
mod rebuild;
mod features;
pub(crate) mod mods;
mod native_audio;
pub(crate) mod plate;
mod lights;
mod livery;
mod police;
mod clip;
mod roof;
mod vehicle;
mod wheels;
mod windows;
fn text<'a>(n: roxmltree::Node<'a, '_>, tag: &str) -> &'a str {
    n.children()
        .find(|c| c.has_tag_name(tag))
        .and_then(|n| n.text())
        .unwrap_or_default()
        .trim()
}
fn read_json(p: &Path) -> Result<Value> {
    Ok(serde_json::from_slice(&fs::read(p)?)?)
}
mod family;
mod family_graph;
use document::*;
use rageconv::hashes::{joaat as j, name_hash as h};
use rageconv::lod::LodMap;
use rageconv::paint_choice::{self, PaintChoice};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const MASTER: &str = "lights_and_vehicleinfo.zmt";
const REPORT: &str = "rvr-generated.txt";
#[derive(Clone, serde::Deserialize)]
struct Layout {
    #[serde(skip)]
    manual_only: bool,
    root: usize,
    used: usize,
    group: String,
    registry: String,
    identity: String,
    key: usize,
    blocks: Vec<(u32, usize, usize, Vec<(usize, String)>)>,
    refs: [usize; 2],
    structs: Vec<Schema>,
}
fn layouts() -> BTreeMap<String, Layout> {
    let mut all: BTreeMap<String, Layout> = serde_json::from_str(include_str!("registry.json")).unwrap();
    // These entries share the Double's class registry, schema and relocation
    // graph. Each vehicle owns a different slice of every block in that file.
    #[derive(serde::Deserialize)]
    struct Motorcycle {
        root: usize,
        used: usize,
        key: usize,
        offsets: [usize; 13],
        parts: usize,
    }
    let bikes: BTreeMap<String, Motorcycle> =
        serde_json::from_str(include_str!("motorbikes.json")).unwrap();
    for (name, bike) in bikes {
        let mut d = all["double"].clone();
        d.root = bike.root;
        d.used = bike.used;
        d.key = bike.key;
        d.identity = format!("native/metadata/hash_{:016x}.zmt", h(&format!("{name}/vehicleinfostr")));
        assert_eq!(d.blocks.len(), bike.offsets.len());
        for (block, offset) in d.blocks.iter_mut().zip(bike.offsets) {
            block.1 = offset;
        }
        d.blocks[10].2 = bike.parts;
        assert!(all.insert(name, d).is_none());
    }
    all
}
fn digest(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn loose(version: u8, mut cpu: Vec<u8>, gpu: &[u8]) -> Vec<u8> {
    cpu.resize(cpu.len().next_multiple_of(16), 0);
    let mut bytes = b"RSC8".to_vec();
    bytes.extend([version, 31, 0, 0]);
    bytes.extend((cpu.len() as u32 | (version >> 4) as u32).to_le_bytes());
    bytes.extend((gpu.len() as u32 | (version & 15) as u32).to_le_bytes());
    bytes.extend(cpu);
    bytes.extend(gpu);
    bytes
}
fn register(
    doc: &mut Doc,
    vi: &Path,
    name: &str,
    t: &str,
    d: &Layout,
    private: bool,
    private_family: bool,
    lamps: &lights::Lamps,
) -> Result<()> {
    doc.insert(t, name, private)?;
    family::clone(doc, t, name, private_family, lamps)?;
    doc.registry(d, name, &fs::read(vi.join(&d.registry))?, lamps)
}
pub fn run(args: &[String]) -> Result<()> {
    if let [action, root, archive] = args {
        if action == "gameconfig" {
            install::vehicle_limit::install(Path::new(root), Path::new(archive))?;
            return Ok(());
        }
    }
    if let [action, root, archive, rest @ ..] = args {
        if action == "arrivals" && rest.len() <= 1 {
            let vehicle = rest.first().map(String::as_str);
            if let Some(warning) = arrivals::sync(Path::new(root), Path::new(archive), vehicle)? {
                println!("{warning}");
            }
            return Ok(());
        }
    }
    if let [action, root, library, name] = args {
        if action == "features" {
            println!("{}", json!(features::find(Path::new(root), Path::new(library), name, &donors::all())?));
            return Ok(());
        }
    }
    if let [action, path, rest @ ..] = args {
        if action == "audio" && rest.len() <= 1 {
            return native_audio::preview(Path::new(path), rest.first().map(String::as_str));
        }
        if action == "lights-inspect" {
            let source = Path::new(path);
            install::plain(source)?;
            let base = source.file_name().and_then(|s| s.to_str()).ok_or("Invalid vehicle folder")?;
            let selected_mods = match rest {
                [] => mods::load_selection(&source.join(mods::FILE))?,
                [flag, raw] if flag == "--mods" => mods::parse_selection(raw.as_bytes())?,
                _ => return Err("Invalid lights-inspect arguments".into()),
            };
            let mod_atts = mods::resolve(source, base, &selected_mods)?;
            let hidden = mods::resolve_hidden_extras(&selected_mods);
            let shells = mods::remaining_shells(source, base, &selected_mods, rageconv::convert::shell::find_shells(source, base))?;
            let report = rageconv::convert::light_overrides::inspect_vehicle(source, &mod_atts, &hidden, &shells)?;
            println!("{}", serde_json::to_string(&report)?);
            return Ok(());
        }
        if action == "materials-inspect" {
            let source = Path::new(path);
            install::plain(source)?;
            let base = source.file_name().and_then(|s| s.to_str()).ok_or("Invalid vehicle folder")?;
            let selected_mods = match rest {
                [] => mods::load_selection(&source.join(mods::FILE))?,
                [flag, raw] if flag == "--mods" => mods::parse_selection(raw.as_bytes())?,
                _ => return Err("Invalid materials-inspect arguments".into()),
            };
            let mod_atts = mods::resolve(source, base, &selected_mods)?;
            let hidden = mods::resolve_hidden_extras(&selected_mods);
            let shells = mods::remaining_shells(source, base, &selected_mods, rageconv::convert::shell::find_shells(source, base))?;
            let report = rageconv::convert::material_overrides::inspect_vehicle(source, &mod_atts, &hidden, &shells)?;
            println!("{}", serde_json::to_string(&report)?);
            return Ok(());
        }
    }
    if let [action, path] = args {
        if action == "mods" {
            let src = Path::new(path);
            install::plain(src)?;
            println!("{}", mods::catalog_json(src)?);
            return Ok(());
        }
        if action == "identifier" {
            let src = Path::new(path);
            install::plain(src)?;
            let original = identifier::Identifier::original(src);
            let saved = identifier::Identifier::load(&src.join(identifier::FILE))?;
            println!("{}", json!({"original":original,"saved":saved.as_ref().unwrap_or(&original)}));
            return Ok(());
        }
        if action == "paint" {
            use rageconv::preview_style as style;
            let src = Path::new(path);
            install::plain(src)?;
            let base = src.file_name().and_then(|s| s.to_str()).ok_or("Invalid vehicle folder")?;
            let palette = style::factory_palette(src, base);
            let automatic = palette.automatic(src, base);
            let factory = automatic.map(|r| PaintChoice::Colour(r.primary.rgb).text());
            println!("{}", json!({"saved":PaintChoice::load(src)?.text(),"factory":factory,
                "automaticRow":automatic.map(|r| r.row), "fixed":!palette.rows.is_empty(),
                "variations":palette.rows,"unsupported":palette.unsupported}));
            return Ok(());
        }
        if action == "plate-support" {
            let source = Path::new(path);
            install::plain(source)?;
            let base = source.file_name().and_then(|s| s.to_str()).ok_or("Invalid vehicle folder")?;
            let files = vehicle::body_sources(source, base)?;
            println!("{}", rageconv::convert::pipeline::supports_plate(&files)?);
            return Ok(());
        }
    }
    if args.first().is_some_and(|s| s == "rims") {
        return rims::run(&args[1..]);
    }
    if args.first().is_some_and(|s| s == "isolate-identity") {
        return identity::run(&args[1..]);
    }
    let [root, lib, name, action, vi, extra @ ..] = args else {
        return Err("Expected root, library, name, action and reference folder".into());
    };
    let vi = Path::new(vi);
    let layouts = donors::all();
    if action == "reconvert" {
        let [folder] = extra else { return Err("Expected a rebuild folder".into()) };
        let checked = install::reconvert(Path::new(root), Path::new(lib), name, vi, &layouts, folder)?;
        println!("batch:{checked}");
        return Ok(());
    }
    if action == "rebuild-batch" {
        if !extra.is_empty() {
            return Err("Unexpected customization for this operation".into());
        }
        // A large fleet doesn't fit on a Windows command line.
        let vehicles: Vec<rebuild::Rebuilt> = serde_json::from_slice(&fs::read(name)?)?;
        let batch = install::rebuild_batch(Path::new(root), Path::new(lib), &vehicles, vi, &layouts)?;
        println!("batch:{}", serde_json::to_string(&batch)?);
        return Ok(());
    }
    let mut force = false;
    let mut identifier = None;
    let mut paint = None;
    let mut plate = None;
    let mut tune = None;
    let mut mod_selection = None;
    let mut wheel_choice = None;
    let mut light_overrides = None;
    let mut material_overrides = None;
    let mut args = extra.iter();
    while let Some(flag) = args.next() {
        if !matches!(action.as_str(), "prepare" | "rebuild") {
            return Err("Unexpected customization for this operation".into());
        }
        match flag.as_str() {
            "--force" if action == "prepare" && !force => force = true,
            "--tune" if tune.is_none() => {
                let values: handling::tuning::Settings = serde_json::from_str(args.next().ok_or("Missing tune")?)?;
                handling::tuning::validate(&values.values)?;
                tune = Some(values);
            }
            "--identifier" if identifier.is_none() => {
                let raw = args.next().ok_or("Missing car identifier")?;
                identifier = Some(identifier::Identifier::parse(raw.as_bytes())?);
            }
            "--paint" if paint.is_none() => {
                paint = Some(PaintChoice::parse(args.next().ok_or("Missing paint choice")?)?);
            }
            "--plate" if plate.is_none() => {
                let path = args.next().ok_or("Missing plate path")?;
                let design = plate::load(Path::new(path))?.ok_or("Missing plate design")?;
                plate = Some(plate::Change::Apply(design));
            }
            "--restore-plates" if plate.is_none() => plate = Some(plate::Change::Restore),
            "--mods" if mod_selection.is_none() => {
                let raw = args.next().ok_or("Missing mods selection")?;
                mod_selection = Some(mods::parse_selection(raw.as_bytes())?);
            }
            "--wheels" if wheel_choice.is_none() => {
                let raw = args.next().ok_or("Missing wheel choice")?;
                wheel_choice = Some(wheels::parse_choice(raw)?);
            }
            "--lights" if light_overrides.is_none() => {
                let path = args.next().ok_or("Missing lights path")?;
                let bytes = fs::read(path)?;
                let parsed: rageconv::convert::light_overrides::LightOverridesFile = serde_json::from_slice(&bytes)?;
                light_overrides = Some(parsed);
            }
            "--materials" if material_overrides.is_none() => {
                let path = args.next().ok_or("Missing materials path")?;
                let bytes = fs::read(path)?;
                let parsed: rageconv::convert::material_overrides::MaterialOverridesFile = serde_json::from_slice(&bytes)?;
                material_overrides = Some(parsed);
            }
            _ => return Err("Invalid customization arguments".into()),
        }
    }
    install::change(Path::new(root), Path::new(lib), name, action, vi, &layouts, tune.as_ref(), plate.as_ref(), identifier.as_ref(), mod_selection.as_ref(), wheel_choice, paint, light_overrides.as_ref(), material_overrides.as_ref(), force)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires WORKSHOP_REFERENCE_DIR"]
    fn registry_parity() -> Result<()> {
        let vi = PathBuf::from(std::env::var_os("WORKSHOP_REFERENCE_DIR").unwrap());
        let layouts = layouts();
        let mut doc = Doc::stock(fs::read(vi.join(MASTER))?)?;
        let mut incremental = Doc::stock(fs::read(vi.join(MASTER))?)?;
        for (name, t, hash) in [
            (
                "wv_sample_gta5",
                "banshee",
                "5008212A7609903B52E3B7719B931BEC3499EE86517330C7BF5F6943BB306242",
            ),
            (
                "zzsample_gta5",
                "asterope2",
                "29DECC15C18E8B0BB3B867EAA9F5559D540CF5FA0B42D76D72C36DBAB115C2D7",
            ),
        ] {
            register(&mut doc, &vi, name, t, &layouts[t], false, false, &Default::default())?;
            let report = family_graph::Graph::new(&doc)?.check(name, t)?;
            assert_eq!(report["components"], 1);
            // Reproduce the original serialization schedule for the pinned
            // hashes. The compact image must publish exactly the same blocks.
            let layout = &layouts[t];
            incremental.insert(t, name, false)?;
            incremental.flush();
            family::clone(&mut incremental, t, name, false, &Default::default())?;
            incremental.registry(
                layout,
                name,
                &fs::read(vi.join(&layout.registry))?,
                &Default::default(),
            )?;
            incremental.flush();
            assert_eq!(
                digest(&loose(3, incremental.data.clone(), &[])),
                hash.to_lowercase()
            );
        }
        doc.flush();
        assert!(doc.data.len() < incremental.data.len());
        let compact = Doc::new(doc.data, 68, 0)?;
        let original = Doc::new(incremental.data, 68, 0)?;
        assert!(compact.blocks == original.blocks);
        Ok(())
    }
    /// The game removes these entries by name, so a second copy in another file breaks the first one.
    #[test]
    #[ignore = "requires WORKSHOP_REFERENCE_DIR"]
    fn model_and_wheel_entries_are_published_once() -> Result<()> {
        const ENTRIES: [u32; 2] = [0x35113883, 0x06b510a2];
        const SHARED_ROOT: usize = 68;
        let vi = PathBuf::from(std::env::var_os("WORKSHOP_REFERENCE_DIR").unwrap());
        let name = "published_once_gta5";
        let published = |doc: &Doc, root: usize| -> Vec<u32> {
            doc.array(&doc.blocks[root].1, 40, 8)
                .chunks_exact(8)
                .map(|p| &doc.blocks[loc(q(p, 0)).0])
                .filter(|(t, row)| ENTRIES.contains(t) && q(row, 8) == h(name))
                .map(|(t, _)| *t)
                .collect()
        };
        for (t, l) in &layouts() {
            let stock = fs::read(vi.join(&l.identity))?;
            let own = vehicle::identity(&vi, l, t, name)?;
            let changed = (0..stock.len()).filter(|&i| stock[i] != own[i]);
            assert_eq!(stock.len(), own.len(), "{t}");
            if matches!(t.as_str(), "sanchez" | "ragno" | "avarus" | "enduro") {
                let before = Doc::new(stock.clone(), l.root, l.used)?;
                let after = Doc::new(own.clone(), l.root, l.used)?;
                let list = |d: &Doc| d.array(&d.blocks[l.root].1, 40, 8).to_vec();
                let mut expected = list(&before);
                let second = expected.chunks_exact(8).position(|ptr| {
                    let (i, at) = loc(q(ptr, 0));
                    let (tag, bytes) = &before.blocks[i];
                    *tag == 0xf14244fd && q(bytes, at + 8) != h(t)
                }).unwrap();
                expected.drain(second * 8..second * 8 + 8);
                assert_eq!(list(&after), expected);
                assert_eq!(q(&own, l.key), h(name));
            } else {
                assert!(changed.into_iter().all(|i| (l.key..l.key + 8).contains(&i)), "{t}");
            }
            assert!(published(&Doc::new(own, l.root, l.used)?, l.root).is_empty(), "{t}");
        }
        let layout = &layouts()["banshee"];
        let mut shared = Doc::stock(fs::read(vi.join(MASTER))?)?;
        register(&mut shared, &vi, name, "banshee", layout, false, false, &Default::default())?;
        assert_eq!(published(&shared, SHARED_ROOT), ENTRIES);
        Ok(())
    }
}
mod assemblies;
mod rim_paint;
mod rims;
mod whole_wheel;
