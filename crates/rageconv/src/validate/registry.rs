//! Port of rageconv/validate/registry.py (`load` only): native shader registry for validation, derived from
//! native GTA VI fixtures (data/native_shader_registry.json). `build` (registry regeneration) is not ported.
use std::collections::HashMap;

pub const DEFAULT: &str = "rageconv/validate/data/native_shader_registry.json";

/// One registry entry (per shader hash, key = lower-case 8-digit hex).
#[derive(Clone, Debug, PartialEq)]
pub struct ShaderRef {
    pub descriptor: String,
    pub cbuffer_size: Option<i64>,
    pub block_size: Option<i64>,
    pub required_slots: Vec<i64>,
    pub seen_slots: Vec<i64>,
}

pub type Registry = HashMap<String, ShaderRef>;

fn ints(v: Option<&serde_json::Value>) -> Vec<i64> {
    v.and_then(|x| x.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_i64()).collect())
        .unwrap_or_default()
}

/// Parse a registry JSON document (`json.load(...)["shaders"]`).
pub fn parse(text: &str) -> Result<Registry, String> {
    let j: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let shaders = j
        .get("shaders")
        .and_then(|s| s.as_object())
        .ok_or("registry has no 'shaders' object")?;
    let mut out = Registry::new();
    for (k, e) in shaders {
        out.insert(
            k.clone(),
            ShaderRef {
                descriptor: e
                    .get("descriptor")
                    .and_then(|d| d.as_str())
                    .unwrap_or_default()
                    .to_string(),
                cbuffer_size: e.get("cbuffer_size").and_then(|x| x.as_i64()),
                block_size: e.get("block_size").and_then(|x| x.as_i64()),
                required_slots: ints(e.get("required_slots")),
                seen_slots: ints(e.get("seen_slots")),
            },
        );
    }
    Ok(out)
}

/// `registry.load(path)`: None when the file does not exist.
pub fn load_from(path: &std::path::Path) -> Option<Registry> {
    let text = std::fs::read_to_string(path).ok()?;
    Some(parse(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display())))
}

/// `registry.load()` with the default (shipped) registry.
pub fn load() -> Option<Registry> {
    load_from(&crate::paths::data(DEFAULT))
}
