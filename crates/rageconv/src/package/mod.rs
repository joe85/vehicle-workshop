mod document;
mod handling;
mod transport;
mod identity;
mod install;
mod lights;
mod vehicle;
mod wheels;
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
#[derive(serde::Deserialize)]
struct Layout {
    root: usize,
    used: usize,
    types: Vec<u32>,
    local: Vec<Schema>,
    #[cfg(test)]
    expected: String,
    group: String,
    registry: String,
    identity: String,
    key: usize,
    blocks: Vec<(u32, usize, usize, Vec<(usize, String)>)>,
    refs: [usize; 2],
    structs: Vec<Schema>,
}
fn layouts() -> BTreeMap<String, Layout> {
    serde_json::from_str(include_str!("registry.json")).unwrap()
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
    lamps: &lights::Positions,
) -> Result<()> {
    doc.insert(t, name, private)?;
    family::clone(doc, t, name, private_family)?;
    doc.registry(d, name, &fs::read(vi.join(&d.registry))?, lamps)
}
pub fn run(args: &[String]) -> Result<()> {
    if args.first().is_some_and(|s| s == "isolate-identity") {
        return identity::run(&args[1..]);
    }
    let [root, lib, name, action, vi, extra @ ..] = args else {
        return Err("Expected root, library, name, action and reference folder".into());
    };
    let vi = Path::new(vi);
    let layouts = layouts();
    let tune = match extra {
        [] => None,
        [flag, values] if flag == "--tune" && matches!(action.as_str(), "prepare" | "rebuild") => {
            let tune = serde_json::from_str(values)?;
            handling::tuning::validate(&tune)?;
            Some(tune)
        }
        _ => return Err("Invalid tuning arguments".into()),
    };
    install::change(Path::new(root), Path::new(lib), name, action, vi, &layouts, tune.as_ref())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires WORKSHOP_REFERENCE_DIR"]
    fn registry_parity() -> Result<()> {
        let vi = PathBuf::from(std::env::var_os("WORKSHOP_REFERENCE_DIR").unwrap());
        let layouts = layouts();
        for (t, l) in &layouts {
            assert_eq!(
                digest(&vehicle::identity(&vi, l, t, "layout_fixture")?),
                l.expected,
                "{t}"
            );
        }
        let mut doc = Doc::stock(fs::read(vi.join(MASTER))?)?;
        let mut incremental = Doc::stock(fs::read(vi.join(MASTER))?)?;
        for (name, t, hash) in [
            (
                "wv_sample_gta5",
                "banshee",
                "A26E4B50A8F20A16A0F27EE6AFCF85467996E245F99A9887919D4A91D10955C8",
            ),
            (
                "zzsample_gta5",
                "asterope2",
                "788D5D98A03605C049A461B2037482353A51BA56EA01C92EBBD37FDEA9E8A0EB",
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
            family::clone(&mut incremental, t, name, false)?;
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
}
mod assemblies;
