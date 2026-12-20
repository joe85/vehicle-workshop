//! Port of rageconv/materials/legacy_names.py (runtime lookups; `build`/`main` regenerate the JSON offline
//! from CodeWalker's ShadersGen9Conversion.xml and are not ported).
use crate::hashes::joaat;
use std::collections::HashMap;
use std::sync::OnceLock;

pub const PATH: &str = "rageconv/materials/data/v_legacy_gen9_params.json";

type Table = HashMap<u32, HashMap<u32, (String, String)>>;

fn load() -> Option<serde_json::Value> {
    let p = crate::paths::data(PATH);
    let t = std::fs::read_to_string(p).ok()?;
    serde_json::from_str(&t).ok()
}

/// joaat(shader) -> {joaat(old param): (old name, gen9 name)}
fn table() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(|| {
        let mut out = Table::new();
        if let Some(data) = load() {
            if let Some(sh) = data.get("shaders").and_then(|s| s.as_object()) {
                for (s, ren) in sh {
                    let mut m = HashMap::new();
                    for (o, n) in ren.as_object().into_iter().flatten() {
                        m.insert(joaat(o), (o.clone(), n.as_str().unwrap_or("").to_string()));
                    }
                    out.insert(joaat(s), m);
                }
            }
        }
        out
    })
}

/// (legacy name, gen9 name) for a legacy parameter of the given shader.
pub fn gen9_name(shader_hash: u32, param_hash: u32) -> Option<(String, String)> {
    table().get(&shader_hash)?.get(&param_hash).cloned()
}

fn names() -> &'static HashMap<u32, String> {
    static N: OnceLock<HashMap<u32, String>> = OnceLock::new();
    N.get_or_init(|| {
        let mut out = HashMap::new();
        if let Some(data) = load() {
            if let Some(sh) = data.get("shaders").and_then(|s| s.as_object()) {
                for (s, ren) in sh {
                    out.insert(joaat(s), s.clone());
                    for (o, n) in ren.as_object().into_iter().flatten() {
                        out.entry(joaat(o)).or_insert_with(|| o.clone());
                        let n = n.as_str().unwrap_or("").to_string();
                        out.entry(joaat(&n)).or_insert(n);
                    }
                }
            }
        }
        out
    })
}

pub fn name(h: u32) -> Option<String> {
    names().get(&h).cloned()
}

pub fn known_shader(shader_hash: u32) -> bool {
    table().contains_key(&shader_hash)
}
