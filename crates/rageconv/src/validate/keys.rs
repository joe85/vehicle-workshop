//! Port of rageconv/validate/keys.py: texture key sets used to resolve shader texture references.
use std::collections::HashSet;
use std::path::Path;

/// givemechecker (engine built-in).
pub const BUILTIN: [u64; 1] = [0x5D7A_3A87_CC19_967D];
pub const SHIPPED: &str = "rageconv/validate/data/native_texture_keys.txt";

/// Python `int(s, 16)` for the key strings used here (optional 0x prefix, underscores, surrounding spaces).
fn parse_hex(s: &str) -> Option<u64> {
    let t = s.trim();
    let (neg, t) = match t.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    let t = t
        .strip_prefix("0x")
        .or_else(|| t.strip_prefix("0X"))
        .unwrap_or(t);
    if neg || t.is_empty() || t.starts_with('_') || t.ends_with('_') || t.contains("__") {
        return None;
    }
    u64::from_str_radix(&t.replace('_', ""), 16).ok()
}

/// `from_manifest(path)`.
pub fn from_manifest(path: &Path) -> Result<HashSet<u64>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let m: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let mut keys: HashSet<u64> = BUILTIN.into_iter().collect();
    let list = |name: &str| {
        m.get(name)
            .and_then(|x| x.as_array())
            .cloned()
            .unwrap_or_default()
    };
    for r in list("texture_references")
        .iter()
        .chain(list("native_texture_entries").iter())
    {
        for f in ["hash", "stored_hash", "alias"] {
            if let Some(v) = r.get(f).and_then(|x| x.as_str()) {
                if !v.is_empty() {
                    if let Some(k) = parse_hex(v) {
                        keys.insert(k);
                    }
                }
            }
        }
    }
    if let Some(hs) = m
        .get("summary")
        .and_then(|s| s.get("engine_placeholder_hashes"))
        .and_then(|x| x.as_array())
    {
        for h in hs {
            let s = h
                .as_str()
                .ok_or("engine placeholder hash is not a string")?;
            keys.insert(
                parse_hex(s)
                    .ok_or_else(|| format!("invalid literal for int() with base 16: {s:?}"))?,
            );
        }
    }
    Ok(keys)
}

/// `from_file(path)`: plain text (one hex key per line, `#` comments) or a manifest.json.
pub fn from_file(path: &Path) -> Result<HashSet<u64>, String> {
    if path.to_string_lossy().ends_with(".json") {
        return from_manifest(path);
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut out: HashSet<u64> = BUILTIN.into_iter().collect();
    for line in text.lines() {
        let line = line.trim().split('#').next().unwrap_or("");
        if !line.is_empty() {
            out.insert(
                parse_hex(line)
                    .ok_or_else(|| format!("invalid literal for int() with base 16: {line:?}"))?,
            );
        }
    }
    Ok(out)
}

/// `default_keyset(root)`: the local fixture manifest (work/complete/manifest.json) when extracted, else the
/// key list shipped with the code; None when neither exists.
pub fn default_keyset(root: &Path) -> Option<HashSet<u64>> {
    let p = root.join("work").join("complete").join("manifest.json");
    if p.exists() {
        return Some(from_manifest(&p).unwrap_or_else(|e| panic!("{e}")));
    }
    let s = root.join(SHIPPED);
    if s.exists() {
        return Some(from_file(&s).unwrap_or_else(|e| panic!("{e}")));
    }
    None
}
