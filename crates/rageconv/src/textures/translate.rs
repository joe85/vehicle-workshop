//! Port of rageconv/textures/translate.py: GTA V gen9 texture -> GTA VI texture translation (payload level).
use super::formats::{by_name, info, srgb_twin};
use crate::hashes::name_hash;
use crate::ir::Texture;
use crate::pyobj;
use crate::value::Value;

pyobj! {
    pub struct TexturePlan = "TexturePlan" {
        pub name: String,
        pub source_format: String,
        pub target_format: String,
        /// copy | relabel_srgb | relabel_linear
        pub action: String,
        pub key64: u64,
        pub notes: Vec<String>,
    }
}

/// role: optional shader-slot role ('color', 'normal', ...); srgb: explicit colour-space decision for the target
/// slot (None = keep source format). Err is the Python ValueError message.
pub fn plan(tex: &Texture, role: Option<&str>, srgb: Option<bool>) -> Result<TexturePlan, String> {
    let f = info(tex.dxgi_format)?;
    let mut notes: Vec<String> = vec![];
    let (mut target, mut action) = (tex.dxgi_format, "copy");
    if let Some(s) = srgb {
        if s != f.srgb {
            target = srgb_twin(tex.dxgi_format)
                .ok_or_else(|| format!("{} has no sRGB/linear twin", f.name))?;
            action = if s { "relabel_srgb" } else { "relabel_linear" };
            notes.push(
                "payload unchanged; only DXGI number differs (decode differs by sRGB->linear conversion)".into(),
            );
        }
    }
    if srgb.is_none() && role == Some("color") && !f.srgb {
        notes.push(
            "colour role but linear source format: native VI colour textures are *_SRGB; decide via shader evidence"
                .into(),
        );
    }
    if role == Some("normal") {
        if tex.dxgi_format == 71 || tex.dxgi_format == 72 {
            notes.push(
                "BC1 RGB normal (B constant 255 in banshee_badges_normal): copy is valid if the VI slot reads .xy; \
                 VI natives also hold BC1 normal-like textures (e.g. DEAB88DCE6DB453E)"
                    .into(),
            );
        }
        notes.push("normal Y handedness V vs VI unverified (render comparison needed)".into());
    }
    let name = tex
        .name
        .clone()
        .ok_or_else(|| "texture has no verified name; cannot derive a key".to_string())?;
    let key64 = match tex.key64 {
        Some(k) if k != 0 => k,
        _ => name_hash(&name),
    };
    Ok(TexturePlan {
        name,
        source_format: f.name.into(),
        target_format: info(target)?.name.into(),
        action: action.into(),
        key64,
        notes,
    })
}

pub fn apply(tex: &Texture, p: &TexturePlan) -> Texture {
    let mut out = tex.clone();
    out.dxgi_format = by_name(&p.target_format).expect("format name").dxgi;
    out.key64 = Some(p.key64);
    out.extras.set("translation", p.action.as_str());
    out.extras.set(
        "translation_notes",
        Value::List(p.notes.iter().map(|n| Value::Str(n.clone())).collect()),
    );
    out
}
