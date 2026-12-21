//! Port of rageconv/textures/embedded.py: `prepare_textures` (GTA V .ytd -> translated textures ready for
//! embedding). `embed_textures` belongs to the writer area (textures/embed.rs).
use super::translate;
use crate::gta5::read_ytd;
use crate::hashes::{joaat, name_hash};
use crate::ir::{ConversionReport, Texture};
use std::path::Path;

/// Private copy of rageconv.convert.pipeline._COLOR_USAGE (lead area).
const COLOR_USAGE: [&str; 3] = ["DIFFUSE", "EMISSIVE", "DETAIL_COLOR"];

/// Private copy of rageconv.convert.pipeline.texture_key_name (lead area): '<model>/<texture>', lower case.
fn texture_key_name(model: &str, texture: &str) -> String {
    format!("{model}/{texture}").to_lowercase()
}

/// Python `str(value)` for the texture usage extra (a name or an int).
fn usage_str(t: &Texture) -> String {
    match t.extras.get("usage") {
        None => String::new(),
        Some(crate::value::Value::Str(s)) => s.clone(),
        Some(crate::value::Value::Int(i)) => i.to_string(),
        Some(crate::value::Value::None) => "None".into(),
        Some(other) => panic!("unexpected usage {}", other.kind()),
    }
}

/// GTA V .ytd -> translated textures ready for embedding (same plan as the external pack path: colour usages
/// relabelled to the sRGB twin, payload unchanged; keys in the add-on '<model>/<texture>' namespace when `model`
/// is given). The joaat stays joaat(GTA V name).
pub fn prepare_textures<P: AsRef<Path>>(
    ytd_paths: &[P],
    model: Option<&str>,
    mut report: Option<&mut ConversionReport>,
) -> Result<Vec<Texture>, String> {
    let mut out = vec![];
    for p in ytd_paths {
        for t in read_ytd(p)?.textures {
            let t = t.ok_or(
                "ytd texture pointer is null ('NoneType' object has no attribute 'key64')",
            )?;
            if let Some(nt) = prepare_texture(t, model, report.as_deref_mut()) {
                out.push(nt);
            }
        }
    }
    Ok(out)
}

/// Apply the same key, color space and format conversion to YTD and YFT assets.
pub(crate) fn prepare_texture(
    mut t: Texture,
    model: Option<&str>,
    report: Option<&mut ConversionReport>,
) -> Option<Texture> {
    if let Some(m) = model.filter(|m| !m.is_empty()) {
        let tn = t.name.clone().unwrap_or_else(|| "None".into());
        t.key64 = Some(name_hash(&texture_key_name(m, &tn)));
    }
    let usage = usage_str(&t).to_uppercase();
    let srgb = if COLOR_USAGE.iter().any(|u| usage.contains(u)) {
        Some(true)
    } else {
        None
    };
    let pl = match translate::plan(
        &t,
        if srgb.is_some() { Some("color") } else { None },
        srgb,
    ) {
        Ok(pl) => pl,
        Err(e) => {
            if let Some(r) = report {
                r.add(
                    "unsupported",
                    "textures",
                    format!("{}: {e}", t.name.as_deref().unwrap_or("None")),
                );
            }
            return None;
        }
    };
    let mut nt = translate::apply(&t, &pl);
    nt.key64 = Some(pl.key64);
    if nt.name_hash.is_none() {
        if let Some(n) = nt.name.as_ref().filter(|n| !n.is_empty()) {
            nt.name_hash = Some(joaat(&n.to_lowercase()) as i64);
        }
    }
    Some(nt)
}
