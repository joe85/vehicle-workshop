//! Port of rageconv/materials/database.py: only what the conversion uses at runtime (`DATA` and the
//! `names.json` lookup built in gta6/from_v.py). Building the databases (`main`, `build`, `collect`, ...)
//! is offline research tooling over work/complete and is not ported.
use std::collections::HashMap;
use std::path::PathBuf;

/// Python `DATA`: rageconv/materials/data (repository-relative).
pub fn data_dir() -> PathBuf {
    crate::paths::data("rageconv/materials/data")
}

/// `{int(h, 16): v[0]["name"] for h, v in json.load(open(DATA/names.json))["hashes"].items()}`
/// (gta6/from_v.py prepare_from_gta5 and mapping.main).
pub fn load_names() -> Result<HashMap<u32, String>, String> {
    let p = data_dir().join("names.json");
    let t = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
    let j: serde_json::Value = serde_json::from_str(&t).map_err(|e| e.to_string())?;
    let mut out = HashMap::new();
    for (h, v) in j
        .get("hashes")
        .and_then(|x| x.as_object())
        .ok_or("names.json: no hashes")?
    {
        let k = u32::from_str_radix(h, 16).map_err(|e| format!("names.json: {h}: {e}"))?;
        let n = v[0]["name"]
            .as_str()
            .ok_or_else(|| format!("names.json: {h}: no name"))?;
        out.insert(k, n.to_string());
    }
    Ok(out)
}
