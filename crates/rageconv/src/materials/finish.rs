//! Resolve source highlights after shader selection. The same paint can end
//! up on a palette shader or on a fixed-colour, single-layer shader.
use super::{mapping::MaterialPlan, registry::MaterialInstance};
use crate::{
    hashes::{joaat, name_hash},
    ir::Texture,
    textures::{decode::DecodeError, mips::Mips},
    value::{Dict, Value},
};
use std::collections::HashMap;

mod atlas;

const SPEC: u32 = 0xc6f46e79;
// Both layers of the native panel template use the same linear BC1 fallback
// as SpecularTex. These bindings are inferred, including on the LOD variant.
const PANEL: [u32; 2] = [0x4d56d7fe, 0x2bb2ede8];

fn input<'a>(plan: &'a MaterialPlan, name: &str) -> Option<&'a Value> {
    plan.actions
        .iter()
        .find(|a| a.source.eq_ignore_ascii_case(name))
        .map(|a| &a.source_value)
}

fn scalar(plan: &MaterialPlan, name: &str) -> Option<f64> {
    input(plan, name)?
        .as_seq()?
        .first()?
        .as_f64()
        .filter(|v| v.is_finite() && *v >= 0.)
}

// Approximate the Blinn highlight width by alpha = sqrt(2/(n+2)).
// Pack intensity and smoothness in R/G as in the Workshop material preview.
// This is a linear data texture, unlike the sRGB base colour.
fn endpoint(strength: f64, falloff: f64) -> u16 {
    let smoothness = 1. - (2. / (falloff + 2.)).sqrt();
    ((strength.min(1.) * 31.).round() as u16) << 11 | ((smoothness * 63.).round() as u16) << 5
}

fn swatch(
    namespace: &str,
    code: u16,
    assets: &HashMap<String, Texture>,
    generated: &mut Vec<Texture>,
) -> Result<String, String> {
    solid_bc1(namespace, format!("rvc_finish_{code:04x}"), code, 71, assets, generated)
}

fn solid_bc1(
    namespace: &str,
    name: String,
    code: u16,
    format: i64,
    assets: &HashMap<String, Texture>,
    generated: &mut Vec<Texture>,
) -> Result<String, String> {
    let mut block = vec![0; 8];
    block[..2].copy_from_slice(&code.to_le_bytes());
    solid(namespace, name, block, format, assets, generated)
}

fn solid(
    namespace: &str,
    name: String,
    block: Vec<u8>,
    format: i64,
    assets: &HashMap<String, Texture>,
    generated: &mut Vec<Texture>,
) -> Result<String, String> {
    if generated.iter().any(|t| t.name.as_ref() == Some(&name)) {
        return Ok(name);
    }
    let hash = joaat(&name) as i64;
    let key = name_hash(&format!("{namespace}/{name}").to_lowercase());
    if assets.contains_key(&name)
        || assets
            .values()
            .chain(generated.iter())
            .any(|t| t.name_hash == Some(hash) || t.key64 == Some(key))
    {
        return Err(format!("Generated finish texture conflicts with {name}"));
    }
    generated.push(Texture {
        name: Some(name.clone()),
        width: 4,
        height: 4,
        mip_count: 1,
        dxgi_format: format,
        depth: 1,
        dimension: 2,
        mips: vec![block].into(),
        key64: Some(key),
        name_hash: Some(hash),
        extras: Dict::new(),
    });
    Ok(name)
}

pub(crate) fn bind_factory_finish(
    mat: &mut MaterialInstance, namespace: &str, assets: &HashMap<String, Texture>,
    generated: &mut Vec<Texture>, paint: crate::preview_style::Paint, extras: &mut Dict,
) -> Result<(), String> {
    let [metal, rough] = paint.finish.response();
    bind_custom_finish(mat, namespace, assets, generated, metal, rough, &format!("estimated factory {:?}", paint.finish), extras)
}

pub(crate) fn bind_custom_finish(
    mat: &mut MaterialInstance, namespace: &str, assets: &HashMap<String, Texture>,
    generated: &mut Vec<Texture>, metal: u8, rough: u8, method: &str, extras: &mut Dict,
) -> Result<(), String> {
    let pixel = [metal, rough, 255, 255];
    let name = format!("rvc_paint_finish_{metal:02x}{rough:02x}");
    let name = solid(namespace, name, pixel.repeat(16), 28, assets, generated)?;
    let key = name_hash(&format!("{namespace}/{name}").to_lowercase());
    mat.set_texture(SPEC, Some(&format!("{key:016X}")), "factory finish", Some(joaat(&name) as i64))?;
    let slot = mat.schema.param(SPEC)?.slot.ok_or("Missing paint finish slot")? as usize;
    mat.textures[slot].as_mut().ok_or("Missing paint finish")?.set("source_texture", name.as_str());
    let mut details = Dict::new();
    details.set("method", method);
    details.set("binding", name);
    extras.set("finish", Value::Dict(details));
    Ok(())
}

/// The opaque artwork supplies the entire colour, including black. Use
/// the linear finish packing from bind_factory_finish, with full coverage
/// and no metallic contribution from the underlying paint.
pub(crate) fn bind_wrap(
    mat: &mut MaterialInstance,
    plan: &MaterialPlan,
    namespace: &str,
    assets: &HashMap<String, Texture>,
    generated: &mut Vec<Texture>,
    factory: Option<crate::preview_style::Paint>,
    extras: &mut Dict,
) -> Result<(), String> {
    let roughness = wrap_roughness(factory, scalar(plan, "Specular"));
    let name = solid(
        namespace,
        format!("rvc_wrap_finish_{roughness:02x}"),
        [0, roughness, 255, 255].repeat(16),
        28,
        assets,
        generated,
    )?;
    let key = name_hash(&format!("{namespace}/{name}").to_lowercase());
    for param in PANEL {
        mat.set_texture(param, Some(&format!("{key:016X}")), "opaque wrap finish", Some(joaat(&name) as i64))?;
        let slot = mat.schema.param(param)?.slot.ok_or("Missing wrap finish slot")? as usize;
        mat.textures[slot].as_mut().ok_or("Missing wrap finish")?.set("source_texture", name.as_str());
    }
    let mut details = Dict::new();
    details.set("method", "two-layer exterior with opaque artwork");
    details.set("roughness", f64::from(roughness) / 255.);
    details.set("binding", name);
    extras.set("finish", Value::Dict(details));
    Ok(())
}

fn wrap_roughness(factory: Option<crate::preview_style::Paint>, falloff: Option<f64>) -> u8 {
    use crate::preview_style::PaintFinish;
    if let Some(paint) = factory {
        return paint.finish.response()[1];
    }
    // Same Blinn highlight conversion as endpoint(), in linear UNORM8.
    falloff.map(|power| (255. * (2. / (power + 2.)).sqrt()).round() as u8)
        .unwrap_or_else(|| PaintFinish::Standard.response()[1])
}

/// Bind the measured pair together. In particular the finish is already
/// linear roughness, so it must bypass the ordinary V gloss inversion.
pub(crate) fn bind_calibrated(
    mat: &mut MaterialInstance,
    plan: &mut MaterialPlan,
    namespace: &str,
    assets: &HashMap<String, Texture>,
    generated: &mut Vec<Texture>,
    swatch: super::trim::TrimSwatch,
    extras: &mut Dict,
) -> Result<(), String> {
    let [r, g, b] = swatch.diffuse;
    let mut details = Dict::new();
    details.set("method", "calibrated flat trim");
    for (param, role, pixel, format) in [
        (mat.schema.param("DiffuseTex")?.hash as u32, "base", [r, g, b, 255], 29),
        (SPEC, "finish", swatch.finish, 28),
    ] {
        let i = mat.schema.param(param)?.slot.ok_or("Missing calibrated trim slot")? as usize;
        let name = format!("rvc_trim_{role}_{:08x}", u32::from_be_bytes(pixel));
        let name = solid(namespace, name, pixel.repeat(16), format, assets, generated)?;
        let key = name_hash(&format!("{namespace}/{name}").to_lowercase());
        mat.set_texture(param, Some(&format!("{key:016X}")), "calibrated trim", Some(joaat(&name) as i64))?;
        mat.textures[i].as_mut().ok_or("Missing trim binding")?.set("source_texture", name.as_str());
        details.set(if param == SPEC { "binding" } else { "diffuse" }, name);
    }
    mat.set_texture("BumpTex", Some("AD54F974B44DD962"), "flat normal", Some(0x89AE2DD8))?;
    let used = |n: &str| ["DiffuseTex", "SpecularTex", "BumpTex"].iter().any(|k| n.eq_ignore_ascii_case(k));
    plan.unsupported.retain(|n| !used(n));
    for a in &mut plan.actions {
        if used(&a.source) { a.action = "finish".into(); }
    }
    plan.approximations.push(format!("Calibrated flat trim: sRGB {:?}, linear finish {:?}", swatch.diffuse, swatch.finish));
    extras.set("finish", Value::Dict(details));
    Ok(())
}

// TintOverride can leave a native white base visibly white. Put the same
// shared-black approximation used by the preview into the diffuse map.
pub(crate) fn bind_black_trim(
    mat: &mut MaterialInstance,
    namespace: &str,
    assets: &HashMap<String, Texture>,
    generated: &mut Vec<Texture>,
) -> Result<(), String> {
    bind_colour(mat, namespace, assets, generated, super::mapping::TRIM_BLACK, "trim")
}

pub(crate) fn bind_colour(
    mat: &mut MaterialInstance,
    namespace: &str,
    assets: &HashMap<String, Texture>,
    generated: &mut Vec<Texture>,
    rgb: [u8; 3],
    role: &str,
) -> Result<(), String> {
    let [r, g, b] = rgb.map(u16::from);
    let code = ((r * 31 + 127) / 255) << 11
        | ((g * 63 + 127) / 255) << 5 | ((b * 31 + 127) / 255);
    let name = solid_bc1(namespace, format!("rvc_{role}_{code:04x}"), code, 72, assets, generated)?;
    let key = name_hash(&format!("{namespace}/{name}").to_lowercase());
    mat.set_texture("DiffuseTex", Some(&format!("{key:016X}")), role, Some(joaat(&name) as i64))?;
    let slot = mat.schema.param("DiffuseTex")?.slot.ok_or("Missing diffuse slot")? as usize;
    mat.textures[slot].as_mut().ok_or("Missing trim binding")?.set("source_texture", name);
    Ok(())
}

// Single-layer vehicle materials need the paint underneath the artwork
// baked into RGB. Leave the original texture intact for other samplers.
pub(crate) fn linear(x: u8) -> f32 {
    let v = x as f32 / 255.;
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

pub(crate) fn srgb(v: f32) -> u8 {
    let s = if v <= 0.0031308 { 12.92 * v } else { 1.055 * v.powf(1. / 2.4) - 0.055 };
    (s * 255.).round() as u8
}

// The single-layer VI shader has no verified independent pearl colour.
// Approximate only its chromatic reflection, preserving neutral pearls.
fn pearl_swatch(base: [u8; 3], colour: [u8; 3], power: f32) -> [u8; 3] {
    let tint = colour.map(linear);
    let neutral = tint.into_iter().fold(1., f32::min);
    std::array::from_fn(|i| {
        let b = linear(base[i]);
        srgb(b + (1. - b) * (tint[i] - neutral) * power.powi(2))
    })
}

#[test]
fn pearl_reflection_preserves_neutral_and_zero_power_paints() {
    let black = [13, 17, 22];
    let red = [192, 14, 26];
    assert_eq!(pearl_swatch(black, [255; 3], 0.45), black);
    assert_eq!(pearl_swatch(black, red, 0.), black);
    let c = pearl_swatch(black, red, 0.45);
    assert!(c[0] > black[0] && c[0] < red[0]);
    assert_eq!(c[1], black[1]);
}

// Use the same pigment under transparent livery pixels as on solid panels.
pub(crate) fn pearl_base(
    plan: &mut MaterialPlan,
    assets: &HashMap<String, Texture>,
    base: [u8; 3],
    pearl: crate::preview_style::PearlFinish,
    extras: &mut Dict,
) -> [u8; 3] {
    if input(plan, "SpecularTex").and_then(Value::as_str)
        .is_some_and(|n| assets.contains_key(&n.to_lowercase())) {
        return base;
    }
    let colour = pearl_swatch(base, pearl.colour, pearl.reflectivity);
    if colour != base {
        plan.approximations.push(format!("Fixed paint {base:?} with pearl {:?} approximated as static {colour:?}", pearl.colour));
    }
    extras.set("fixed_pearl", true);
    colour
}

pub(crate) fn bind_pearl(
    mat: &mut MaterialInstance,
    plan: &mut MaterialPlan,
    namespace: &str,
    assets: &HashMap<String, Texture>,
    generated: &mut Vec<Texture>,
    base: [u8; 3],
    pearl: crate::preview_style::PearlFinish,
    extras: &mut Dict,
) -> Result<(), String> {
    let colour = pearl_base(plan, assets, base, pearl, extras);
    if colour != base {
        bind_colour(mat, namespace, assets, generated, colour, "pearl")?;
    }
    Ok(())
}

fn composite(rgba: &mut [u8], paint: [u8; 3]) {
    let base = paint.map(linear);
    for p in rgba.chunks_exact_mut(4) {
        let a = p[3] as f32 / 255.;
        if p[3] == 255 { continue; }
        for i in 0..3 {
            let v = linear(p[i]) * a + base[i] * (1. - a);
            p[i] = srgb(v);
        }
        p[3] = 255;
    }
}

#[test]
fn paint_layer_keeps_the_base_under_transparent_pixels() {
    let mut rgba = [255, 0, 0, 0, 255, 0, 0, 128, 255, 0, 0, 255];
    composite(&mut rgba, [0, 0, 255]);
    assert_eq!(rgba, [0, 0, 255, 255, 188, 0, 187, 255, 255, 0, 0, 255]);
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum ColourOp { Overlay, OverlayPaint4, Tint, Panel }

/// Width, height and RGBA mips of a texture with the paint in it.
fn bake(tex: &Texture, paint: [u8; 3], op: ColourOp) -> Result<(i64, i64, Mips), DecodeError> {
    let mut mips = Vec::new();
    let (mut w, mut h) = (tex.width as usize, tex.height as usize);
    // Baking a compressed paint4 mask as RGBA can add 85 MiB per
    // level at 4K. Use the authored 2K mip when available, as in preview.
    let mut levels = tex.mips.as_slice();
    if matches!(op, ColourOp::OverlayPaint4) && w.max(h) > 2048 && levels.len() > 1 {
        levels = &levels[1..];
        w = (w / 2).max(1);
        h = (h / 2).max(1);
    }
    let (width, height) = (w as i64, h as i64);
    for mip in levels {
        let mut rgba = crate::textures::decode::decode_rgba(mip, w, h, tex.dxgi_format)?.data;
        match op {
            ColourOp::Overlay | ColourOp::OverlayPaint4 => composite(&mut rgba, paint),
            ColourOp::Tint => crate::preview_style::tint_secondary(&mut rgba, paint),
            ColourOp::Panel => {
                crate::preview_style::tint_secondary(&mut rgba, paint);
                rgba.chunks_exact_mut(4).for_each(|p| p[3] = 255); // Body panels are solid.
            }
        }
        mips.push(rgba);
        w = (w / 2).max(1);
        h = (h / 2).max(1);
    }
    Ok((width, height, mips.into()))
}

pub(crate) fn bind_colour_texture(
    mat: &mut MaterialInstance,
    namespace: &str,
    assets: &HashMap<String, Texture>,
    generated: &mut Vec<Texture>,
    source: &str,
    paint: [u8; 3],
    op: ColourOp,
) -> Result<(), String> {
    let (name, label) = match op {
        ColourOp::Overlay | ColourOp::OverlayPaint4 => (format!("rvc_layer_{:08x}", joaat(source)), "paint with livery"),
        ColourOp::Tint => (format!("rvc_tint_{:08x}_{:02x}{:02x}{:02x}", joaat(source), paint[0], paint[1], paint[2]), "palette trim"),
        ColourOp::Panel => (format!("rvc_panel_{:08x}_{:02x}{:02x}{:02x}", joaat(source), paint[0], paint[1], paint[2]), "picked paint"),
    };
    let hash = joaat(&name) as i64;
    let key = name_hash(&format!("{namespace}/{name}").to_lowercase());
    if !generated.iter().any(|t| t.name.as_ref() == Some(&name)) {
        if assets.contains_key(&name) || assets.values().chain(generated.iter())
            .any(|t| t.name_hash == Some(hash) || t.key64 == Some(key)) {
            return Err(format!("Generated paint layer conflicts with {name}"));
        }
        let tex = assets.get(source).ok_or("Missing paint layer")?;
        let (width, height, mips) = tex.cached(format!("bake {op:?} {paint:?}"), || bake(tex, paint, op))
            .map_err(|e| format!("Paint layer {source}: {e:?}"))?;
        generated.push(Texture {
            name: Some(name.clone()), width, height,
            mip_count: mips.len() as i64, dxgi_format: 29, depth: 1, dimension: 2,
            mips, key64: Some(key), name_hash: Some(hash), extras: Dict::new(),
        });
    }
    mat.set_texture("DiffuseTex", Some(&format!("{key:016X}")), label, Some(hash))?;
    let slot = mat.schema.param("DiffuseTex")?.slot.ok_or("Missing diffuse slot")? as usize;
    mat.textures[slot].as_mut().ok_or("Missing diffuse binding")?.set("source_texture", name);
    Ok(())
}

// GTA V opaque trim can store non-coverage data in diffuse alpha. The
// single-layer VI pass can discard it like a cutout. Give only that binding
// an opaque copy, since glass, decals or data maps may share the original.
pub(crate) fn bind_opaque_trim(
    source: &crate::ir::Shader,
    mat: &mut MaterialInstance,
    namespace: &str,
    assets: &HashMap<String, Texture>,
    generated: &mut Vec<Texture>,
) -> Result<(), String> {
    if source.draw_bucket != 0
        || !matches!(source.name.as_deref(), Some(
            "vehicle_interior" | "vehicle_interior2" | "vehicle_detail" | "vehicle_detail2"
            | "vehicle_cloth" | "vehicle_cloth2" | "vehicle_mesh"
        ))
        || mat.schema.name.as_deref() != Some("standard_vehicle")
    {
        return Ok(());
    }
    let Some(base) = mat.texture("DiffuseTex")?
        .and_then(|t| t.get("source_texture")).and_then(Value::as_str)
        .map(str::to_lowercase) else { return Ok(()) };
    let Some(tex) = assets.get(&base) else { return Ok(()) };
    if tex.depth > 1 || tex.mips.is_empty() {
        return Ok(());
    }
    let name = format!("rvc_opaque_{:08x}", joaat(&base));
    let hash = joaat(&name) as i64;
    let key = name_hash(&format!("{namespace}/{name}").to_lowercase());
    if !generated.iter().any(|t| t.name.as_ref() == Some(&name)) {
        // Only formats with independent alpha bytes. Keep RGB, compression
        // and all mip levels intact. BC3 uses endpoint 0 for every texel.
        let (stride, offset, alpha): (usize, usize, &[u8]) = match tex.dxgi_format {
            28 | 29 | 87 | 91 => (4, 3, &[255]),
            74 | 75 => (16, 0, &[255; 8]),
            77 | 78 => (16, 0, &[255, 255, 0, 0, 0, 0, 0, 0]),
            _ => return Ok(()),
        };
        let range = offset..offset + alpha.len();
        if tex.mips.iter().all(|m| m.chunks_exact(stride).all(|b| &b[range.clone()] == alpha)) {
            return Ok(());
        }
        if assets.contains_key(&name) || assets.values().chain(generated.iter())
            .any(|t| t.name_hash == Some(hash) || t.key64 == Some(key)) {
            return Err(format!("Generated opaque trim texture conflicts with {name}"));
        }
        let mut copy = tex.clone();
        copy.name = Some(name.clone());
        copy.name_hash = Some(hash);
        copy.key64 = Some(key);
        for mip in &mut copy.mips {
            for block in mip.chunks_exact_mut(stride) {
                block[range.clone()].copy_from_slice(alpha);
            }
        }
        generated.push(copy);
    }
    mat.set_texture("DiffuseTex", Some(&format!("{key:016X}")), "opaque trim", Some(hash))?;
    let slot = mat.schema.param("DiffuseTex")?.slot.ok_or("Missing diffuse slot")? as usize;
    mat.textures[slot].as_mut().ok_or("Missing trim binding")?.set("source_texture", name);
    Ok(())
}

// GTA V mesh SpecSampler stores gloss in green. The preview already uses
// 1 - gloss. Test the same roughness convention for VI single-layer trim.
// Never reinterpret a shared texture in place or touch the layered shaders.
fn trim_roughness(
    plan: &MaterialPlan,
    namespace: &str,
    source: &str,
    assets: &HashMap<String, Texture>,
    generated: &mut Vec<Texture>,
    secondary_panel: bool,
) -> Result<Option<String>, String> {
    if plan.v_shader != "vehicle_mesh" || !secondary_panel && !plan.actions.iter().any(|a| {
        a.source.eq_ignore_ascii_case("DiffuseColor")
            && a.source_floats().is_some_and(|v| super::mapping::texture_driven(&v) || v.starts_with(&[2., 7., 7.]))
    }) {
        return Ok(None);
    }
    let Some(base) = input(plan, "DiffuseTex").and_then(Value::as_str) else {
        return Ok(None);
    };
    if base.eq_ignore_ascii_case(source) || (!secondary_panel && !assets.contains_key(&base.to_lowercase())) {
        return Ok(None);
    }
    let Some(tex) = assets.get(source) else { return Ok(None) };
    if tex.mips.is_empty() || tex.depth > 1 {
        return Ok(None);
    }
    let name = format!("rvc_rough_{:08x}", joaat(source));
    let hash = joaat(&name) as i64;
    let key = name_hash(&format!("{namespace}/{name}").to_lowercase());
    if generated.iter().any(|t| t.name.as_ref() == Some(&name)) {
        return Ok(Some(name));
    }
    if assets.contains_key(&name) || assets.values().chain(generated.iter())
        .any(|t| t.name_hash == Some(hash) || t.key64 == Some(key)) {
        return Err(format!("Generated trim texture conflicts with {name}"));
    }
    // Keep the native block format and every mip. For BC2/3, the alpha
    // block is separate and RGB always uses four colours.
    let (format, stride) = match tex.dxgi_format {
        71 | 72 => (71, 8),
        74 | 75 => (74, 16),
        77 | 78 => (77, 16),
        28 | 29 => (28, 4),
        87 | 91 => (87, 4),
        _ => return Ok(None),
    };
    let mut output = tex.clone();
    output.name = Some(name.clone());
    output.name_hash = Some(hash);
    output.key64 = Some(key);
    output.dxgi_format = format;
    for mip in &mut output.mips {
        for block in mip.chunks_exact_mut(stride) {
            if stride == 4 {
                block[1] = 255 - block[1];
                continue;
            }
            let rgb = &mut block[stride - 8..];
            let (a, b) = (u16::from_le_bytes([rgb[0], rgb[1]]), u16::from_le_bytes([rgb[2], rgb[3]]));
            let (mut x, mut y) = (a ^ 0x07e0, b ^ 0x07e0);
            // BC1 endpoint order selects opaque vs. transparent mode.
            // Preserve the mode and remap selectors when order changes.
            // Canonicalize BC2/3 to four-colour order as well. Our CPU
            // decoder routes their RGB blocks through its BC1 code.
            let four_colours = stride == 16 || a > b;
            if (four_colours && x < y) || (!four_colours && x > y) {
                std::mem::swap(&mut x, &mut y);
                for bits in &mut rgb[4..] {
                    *bits ^= if four_colours { 0x55 } else { !(*bits >> 1) & 0x55 };
                }
            }
            rgb[..2].copy_from_slice(&x.to_le_bytes());
            rgb[2..4].copy_from_slice(&y.to_le_bytes());
        }
    }
    generated.push(output);
    Ok(Some(name))
}

pub(crate) fn apply(
    plan: &mut MaterialPlan,
    mat: &mut MaterialInstance,
    namespace: &str,
    assets: &HashMap<String, Texture>,
    generated: &mut Vec<Texture>,
    extras: &mut Dict,
) -> Result<(), String> {
    let paint = plan.v_shader.starts_with("vehicle_paint");
    let slots: &[u32] = match mat.schema.name.as_deref() {
        Some("standard_vehicle") => &[SPEC],
        // These descriptors use the same two parameter hashes and native
        // finish keys, even on decals where the slot numbers differ.
        Some(
            "standard_vehicle_2lyr"
            | "standard_vehicle_2lyr_lod"
            | "standard_vehicle_2lyr_cutout"
            | "standard_vehicle_2lyr_decal",
        ) if paint
            || input(plan, "SpecularTex")
                .and_then(Value::as_str)
                .is_some_and(|name| assets.contains_key(&name.to_ascii_lowercase())) =>
        {
            &PANEL
        }
        _ => return Ok(()),
    };
    let mut details = Dict::new();
    for param in [
        "SpecularColor",
        "Specular",
        "Specular2Color",
        "SpecularTex",
        "SpecularMapIntensityMask",
        "Reflectivity",
        "fresnel",
    ] {
        if let Some(value) = input(plan, param) {
            details.set(param, value.clone());
        }
    }
    let source = input(plan, "SpecularTex")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    let supplied = assets.contains_key(&source);
    let mut handled = vec!["SpecularTex"];
    let body = if supplied && extras.get("body_atlas").is_some() {
        atlas::bind(mat, namespace, assets, generated, &source)?
    } else {
        None
    };
    let name = if let Some(binding) = body {
        details.set("method", "estimated cool metallic body finish");
        plan.approximations.push(
            "Dark metallic body atlas mapped to sRGB colour with cool sheen and linear R/G finish".into(),
        );
        binding
    } else if supplied {
        let converted = if slots == [SPEC] {
            trim_roughness(plan, namespace, &source, assets, generated, extras.get("secondary_panel").is_some())?
        } else {
            None
        };
        if let Some(binding) = converted {
            details.set("method", "mesh gloss to roughness");
            plan.approximations.push(format!("{source}: converted green gloss to linear roughness for single-layer trim"));
            binding
        } else {
            details.set("method", "source map");
            source
        }
    } else if extras.get("matte_trim").is_some() && slots == [SPEC] {
        details.set("method", "local matte trim");
        plan.approximations.push("Used local matte trim finish for missing specular map".into());
        swatch(namespace, endpoint(0.05, 0.), assets, generated)?
    } else if let Some(power) = extras.get("wheel_reflection").and_then(Value::as_f64).filter(|_| slots == [SPEC]) {
        details.set("method", "estimated smooth wheel hardware reflection");
        plan.approximations.push("Flat normal with separate sidewall material: estimated reflective hardware finish".into());
        swatch(namespace, endpoint(power, 198.) ^ 0x07e0, assets, generated)?
    } else if slots == [SPEC]
        && plan.v_shader == "vehicle_mesh"
        && source == "vehicle_generic_smallspecmap"
        && input(plan, "BumpTex")
            .and_then(Value::as_str)
            .is_none_or(|b| b.eq_ignore_ascii_case("blank_normal"))
        && scalar(plan, "Reflectivity").is_some_and(|p| p >= 0.2)
    {
        let power = scalar(plan, "Reflectivity").unwrap_or(0.45);
        details.set("method", "estimated reflective shared smallspecmap trim");
        plan.approximations.push("Shared vehicle_generic_smallspecmap with reflectivePower: estimated glossy trim finish".into());
        swatch(namespace, endpoint(power, 198.) ^ 0x07e0, assets, generated)?
    } else if slots == PANEL && plan.native_paint_base() {
        // The preview's R/G intensity and smoothness encoding isn't verified
        // for layered paint. Replacing both native maps can black out the
        // runtime palette. Keep the source scalars in the audit for now.
        details.set("method", "native panel finish");
        extras.set("finish", Value::Dict(details));
        return Ok(());
    } else if let (Some(intensity), Some(falloff)) =
        (scalar(plan, "SpecularColor"), scalar(plan, "Specular"))
    {
        let roughness = slots == [SPEC] && (paint || extras.get("fixed_pearl").is_some());
        // V's specularIntensityMult is a multiplier, not an absolute
        // reflectance. For baked paint with no supplied finish texture,
        // estimate a clear coat (IOR 1.5, normal incidence reflectance 4%).
        // Keep the highlight width from the authored falloff independent.
        let strength = if paint && slots == [SPEC] { 0.04 * intensity } else { intensity };
        let code = endpoint(strength, falloff) ^ if roughness { 0x07e0 } else { 0 };
        let name = swatch(namespace, code, assets, generated)?;
        details.set("method", if roughness { "estimated clear coat with linear roughness" } else { "estimated linear intensity and smoothness" });
        details.set("intensity", ((code >> 11) as f64) / 31.);
        details.set(if roughness { "roughness" } else { "smoothness" }, (((code >> 5) & 63) as f64) / 63.);
        handled.extend(["SpecularColor", "Specular"]);
        plan.approximations.push(format!("SpecularColor {intensity:.4}, falloff {falloff:.4} -> {name} (linear BC1, estimated highlight)"));
        name
    } else {
        details.set("method", "native fallback");
        extras.set("finish", Value::Dict(details));
        return Ok(());
    };
    if slots == PANEL {
        plan.approximations
            .push(format!("Inferred paired panel finish bindings for {name}"));
    } else {
        // Fixed paint may have changed shaders after the initial transfer.
        if let Some(fresnel) = scalar(plan, "fresnel") {
            mat.set_value("fresnel", &[fresnel], "source surface Fresnel")?;
            handled.push("fresnel");
        }
        if let Some(mask) = input(plan, "SpecularMapIntensityMask").and_then(Value::as_seq) {
            let v: Vec<_> = mask
                .iter()
                .take(3)
                .filter_map(Value::as_f64)
                .filter(|x| x.is_finite())
                .collect();
            // Synthesized data always puts intensity in red.
            if v.len() == 3 && (supplied || v == [1., 0., 0.]) {
                mat.set_value("specMapIntMask", &v, "source specular map channel mask")?;
                handled.push("SpecularMapIntensityMask");
            }
        }
    }
    for &slot in slots {
        let i = mat.schema.param(slot)?.slot.ok_or("Missing finish slot")? as usize;
        mat.set_texture(
            slot,
            Some(&format!("{:016X}", name_hash(&name))),
            "vehicle finish",
            Some(joaat(&name) as i64),
        )?;
        mat.textures[i]
            .as_mut()
            .ok_or("Unbound finish")?
            .set("source_texture", name.as_str());
    }
    plan.unsupported
        .retain(|n| !handled.iter().any(|p| p.eq_ignore_ascii_case(n)));
    for action in &mut plan.actions {
        if handled
            .iter()
            .any(|p| p.eq_ignore_ascii_case(&action.source))
        {
            action.action = "finish".into();
        }
    }
    details.set("binding", name);
    extras.set("finish", Value::Dict(details));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::materials::{mapping::ParamAction, registry::ShaderRegistry};

    #[test]
    fn opaque_trim_keeps_shared_diffuse_and_data_slots_intact() {
        use crate::ir::Shader;
        let reg = ShaderRegistry::load().unwrap();
        let tex = Texture {
            name: Some("lining".into()), width: 2, height: 2, depth: 1,
            dxgi_format: 87, mip_count: 2,
            mips: vec![vec![1,2,3,0, 4,5,6,40, 7,8,9,255, 10,11,12,128], vec![1,2,3,90]].into(),
            ..Default::default()
        };
        let assets = HashMap::from([("lining".into(), tex.clone())]);
        let mut generated = vec![];
        let mut original = reg.instantiate("standard_vehicle", Some(3)).unwrap();
        for slot in ["DiffuseTex", "SpecularTex"] {
            let i = original.schema.param(slot).unwrap().slot.unwrap() as usize;
            original.set_texture(slot, Some("0000000000000012"), "test", None).unwrap();
            original.textures[i].as_mut().unwrap().set("source_texture", "Lining");
        }
        let src = |name: &str, draw_bucket| Shader {
            name: Some(name.into()), draw_bucket, ..Default::default()
        };
        for shader in [src("vehicle_vehglass", 0), src("vehicle_decal", 0), src("vehicle_cutout", 0),
                       src("vehicle_paint1", 0), src("vehicle_detail2", 1)] {
            let mut mat = original.clone();
            bind_opaque_trim(&shader, &mut mat, "car", &assets, &mut generated).unwrap();
            assert_eq!(mat.textures, original.textures);
        }
        assert!(generated.is_empty());
        for shader in ["vehicle_detail2", "vehicle_interior", "vehicle_mesh"] {
            let mut mat = original.clone();
            bind_opaque_trim(&src(shader, 0), &mut mat, "car", &assets, &mut generated).unwrap();
            assert_eq!(generated.len(), 1);
            assert_eq!(mat.texture("DiffuseTex").unwrap().unwrap().get("source_texture").unwrap().as_str(),
                generated[0].name.as_deref());
            assert_eq!(mat.texture("SpecularTex").unwrap(), original.texture("SpecularTex").unwrap());
        }
        assert_eq!(assets["lining"].mips, tex.mips);
        assert_eq!(generated[0].mips, [vec![1,2,3,255, 4,5,6,255, 7,8,9,255, 10,11,12,255], vec![1,2,3,255]]);
    }

    #[test]
    fn opaque_trim_preserves_compressed_colour_blocks() {
        let mut mat = ShaderRegistry::load().unwrap().instantiate("standard_vehicle", Some(3)).unwrap();
        let src = crate::ir::Shader { name: Some("vehicle_interior2".into()), ..Default::default() };
        let slot = mat.schema.param("DiffuseTex").unwrap().slot.unwrap() as usize;
        for format in [74, 75, 77, 78] {
            let tex = Texture {
                name: Some("fabric".into()), width: 4, height: 4, depth: 1,
                dxgi_format: format, mip_count: 1, mips: vec![(0..16).collect()].into(), ..Default::default()
            };
            let assets = HashMap::from([("fabric".into(), tex)]);
            let mut generated = vec![];
            mat.set_texture("DiffuseTex", Some("0000000000000012"), "test", None).unwrap();
            mat.textures[slot].as_mut().unwrap().set("source_texture", "fabric");
            bind_opaque_trim(&src, &mut mat, "car", &assets, &mut generated).unwrap();
            let out = &generated[0];
            assert_eq!(out.dxgi_format, format);
            assert_eq!(out.mips[0][8..], assets["fabric"].mips[0][8..]);
            let rgba = crate::textures::decode::decode_rgba(&out.mips[0], 4, 4, format).unwrap();
            assert!(rgba.data.chunks_exact(4).all(|p| p[3] == 255));
        }
    }

    fn plan(strength: f64, exponent: f64) -> MaterialPlan {
        let mut plan = MaterialPlan {
            v_shader: "vehicle_paint2".into(),
            ..Default::default()
        };
        for (label, value) in [("SpecularColor", strength), ("specular", exponent)] {
            plan.actions.push(ParamAction {
                source: label.into(),
                source_value: Value::List(vec![value.into()]),
                ..Default::default()
            });
            plan.unsupported.push(label.into());
        }
        plan
    }
    #[test]
    fn separate_mesh_gloss_is_inverted_only_for_the_game_finish() {
        use crate::textures::decode::decode_rgba;
        let mut src = MaterialPlan { v_shader: "vehicle_mesh".into(), ..Default::default() };
        for (label, value) in [
            ("DiffuseColor", Value::List(vec![2.0.into(), 5.0.into(), 5.0.into(), 0.0.into()])),
            ("DiffuseTex", "base".into()),
            ("SpecularTex", "packed".into()),
        ] {
            src.actions.push(ParamAction {
                source: label.into(), source_value: value, ..Default::default()
            });
        }
        let reg = ShaderRegistry::load().unwrap();
        let bc = vec![0xe0, 0x07, 0, 0, 0xe4, 0xe4, 0xe4, 0xe4];
        let mut cutout = bc.clone();
        cutout[..4].rotate_left(2);
        let bc3 = [vec![120, 60, 0, 0, 0, 0, 0, 0], bc.clone()].concat();
        for (fmt, data) in [(71, bc), (71, cutout), (77, bc3), (87, [30, 255, 40, 127].repeat(16))] {
            let tex = Texture {
                width: 4, height: 4, dxgi_format: fmt, mip_count: 1,
                mips: vec![data.clone()].into(), ..Default::default()
            };
            let mut assets = HashMap::from([("packed".into(), tex)]);
            let mut output = vec![];
            assert_eq!(trim_roughness(&src, "example", "packed", &assets, &mut output, false).unwrap(), None);
            assets.insert("base".into(), Texture::default());
            for _ in 0..2 {
                let mut mat = reg.instantiate("standard_vehicle", None).unwrap();
                apply(&mut src.clone(), &mut mat, "example", &assets, &mut output, &mut Dict::new()).unwrap();
                assert_eq!(mat.texture(SPEC).unwrap().unwrap().get("source_texture")
                    .and_then(Value::as_str), output[0].name.as_deref());
            }
            assert_eq!(output.len(), 1);
            assert_eq!(assets["packed"].mips[0], data);
            let before = decode_rgba(&data, 4, 4, fmt).unwrap();
            let after = decode_rgba(&output[0].mips[0], 4, 4, fmt).unwrap();
            for (a,b) in before.data.chunks_exact(4).zip(after.data.chunks_exact(4)) {
                assert_eq!([a[0], a[2], a[3]], [b[0], b[2], b[3]]);
                if a[3] != 0 {
                    assert!((255 - a[1]).abs_diff(b[1]) <= 1);
                }
            }
        }
    }

    #[test]
    fn wrap_finish_uses_linear_roughness_and_keeps_both_layers_in_sync() {
        use crate::preview_style::{Paint, PaintFinish};
        let reg = ShaderRegistry::load().unwrap();
        let mut generated = vec![];
        let src = plan(1., 180.);
        for target in ["standard_vehicle_2lyr", "standard_vehicle_2lyr_lod"] {
            let mut mat = reg.instantiate(target, None).unwrap();
            bind_wrap(&mut mat, &src, "test", &HashMap::new(), &mut generated,
                None, &mut Dict::new()).unwrap();
            for param in PANEL {
                let binding = mat.texture(param).unwrap().unwrap();
                assert_eq!(binding.get("source_texture").unwrap().as_str(), generated[0].name.as_deref());
            }
        }
        assert_eq!(generated.len(), 1);
        assert_eq!(generated[0].dxgi_format, 28);
        assert_eq!(generated[0].mips[0], [0, 27, 255, 255].repeat(16));
        let paint = Paint { rgb: [0; 3], id: None, finish: PaintFinish::Matte };
        assert_eq!(wrap_roughness(Some(paint), Some(180.)), PaintFinish::Matte.response()[1]);
        assert_eq!(wrap_roughness(None, None), PaintFinish::Standard.response()[1]);
    }

    #[test]
    fn single_layer_paint_converts_sharper_highlights_to_lower_roughness() {
        let reg = ShaderRegistry::load().unwrap();
        let mut mat = reg.instantiate("standard_vehicle", None).unwrap();
        let mut generated = vec![];
        for falloff in [10., 50.] {
            let mut src = plan(1., falloff);
            apply(&mut src, &mut mat, "car", &HashMap::new(), &mut generated, &mut Dict::new()).unwrap();
        }
        let green = |tex: &Texture| u16::from_le_bytes([tex.mips[0][0], tex.mips[0][1]]) & 0x07e0;
        assert!(green(&generated[1]) < green(&generated[0]));
        assert_eq!(green(&generated[1]) >> 5, 12);
    }

    #[test]
    fn baked_paint_uses_coat_strength_without_changing_mesh_highlights() {
        let reg = ShaderRegistry::load().unwrap();
        let mut generated = Vec::new();
        for (shader, multiplier, red) in [
            ("vehicle_paint1", 1., 1), ("vehicle_paint4", 1., 1),
            ("vehicle_paint4", 0., 0), ("vehicle_paint4", 2., 2),
            ("vehicle_mesh", 1., 31),
        ] {
            let mut src = plan(multiplier, 50.);
            src.v_shader = shader.into();
            let mut mat = reg.instantiate("standard_vehicle", None).unwrap();
            apply(&mut src, &mut mat, "car", &HashMap::new(), &mut generated, &mut Dict::new()).unwrap();
            let binding = mat.texture(SPEC).unwrap().unwrap().get("source_texture").unwrap().as_str();
            let tex = generated.iter().find(|t| t.name.as_deref() == binding).unwrap();
            let code = u16::from_le_bytes([tex.mips[0][0], tex.mips[0][1]]);
            assert_eq!(code >> 11, red);
            assert_eq!((code >> 5) & 63, if shader == "vehicle_mesh" { 51 } else { 12 });
        }
    }

    #[test]
    fn strength_and_falloff_vary_independently() {
        let a = endpoint(0.25, 30.);
        let b = endpoint(0.75, 30.);
        let c = endpoint(0.75, 90.);
        assert!(a >> 11 < b >> 11);
        assert_eq!(a & 2047, b & 2047);
        assert_eq!(b >> 11, c >> 11);
        assert!(c & 2047 > b & 2047);
        assert_eq!(endpoint(0., 0.), 0);
        assert_eq!(endpoint(2., 30.), endpoint(1., 30.));
    }
    #[test]
    fn layered_passes_preserve_explicit_finish_without_baking_unrelated_constants() {
        let reg = ShaderRegistry::load().unwrap();
        let assets = HashMap::from([("finish".into(), Texture::default())]);
        for target in [
            "standard_vehicle_2lyr",
            "standard_vehicle_2lyr_lod",
            "standard_vehicle_2lyr_cutout",
            "standard_vehicle_2lyr_decal",
        ] {
            let mut mat = reg.instantiate(target, None).unwrap();
            let mut src = plan(0.5, 40.);
            src.v_shader = "vehicle_mesh".into();
            let mut generated = Vec::new();
            apply(
                &mut src,
                &mut mat,
                "test",
                &assets,
                &mut generated,
                &mut Dict::new(),
            )
            .unwrap();
            assert!(generated.is_empty());
            src.actions.push(ParamAction {
                source: "SpecularTex".into(),
                source_value: "finish".into(),
                ..Default::default()
            });
            apply(
                &mut src,
                &mut mat,
                "test",
                &assets,
                &mut generated,
                &mut Dict::new(),
            )
            .unwrap();
            for slot in PANEL {
                assert_eq!(
                    mat.texture(slot)
                        .unwrap()
                        .unwrap()
                        .get("source_texture")
                        .and_then(Value::as_str),
                    Some("finish")
                );
            }
        }
    }
    #[test]
    fn palette_paint_keeps_native_maps_when_only_scalars_are_available() {
        let reg = ShaderRegistry::load().unwrap();
        for target in ["standard_vehicle_2lyr", "standard_vehicle_2lyr_lod"] {
            for (shader, strength, exponent) in
                [("vehicle_paint1", 0.5, 180.), ("vehicle_paint3", 0., 50.)]
            {
                let mut mat = reg.instantiate(target, None).unwrap();
                crate::materials::mapping::_panel_defaults(&mut mat).unwrap();
                let before = mat.textures.clone();
                let mut src = plan(strength, exponent);
                src.v_shader = shader.into();
                src.actions.push(ParamAction {
                    source: "DiffuseTex".into(),
                    action: "native".into(),
                    source_value: "vehicle_generic_smallspecmap".into(),
                    ..Default::default()
                });
                src.actions.push(ParamAction {
                    source: "SpecularTex".into(),
                    source_value: "vehicle_generic_smallspecmap".into(),
                    ..Default::default()
                });
                let mut generated = Vec::new();
                let mut extras = Dict::new();
                apply(
                    &mut src,
                    &mut mat,
                    "test",
                    &HashMap::new(),
                    &mut generated,
                    &mut extras,
                )
                .unwrap();
                assert_eq!(mat.textures, before);
                assert!(generated.is_empty());
                assert_eq!(src.unsupported.len(), 2);
                let finish = extras.get("finish").unwrap();
                assert_eq!(
                    finish.get("method").and_then(Value::as_str),
                    Some("native panel finish")
                );
                assert!(finish.get("binding").is_none());
            }
        }
    }
    #[test]
    fn supplied_panel_inputs_keep_their_finish() {
        let reg = ShaderRegistry::load().unwrap();
        for (base, has_map) in [("native", true), ("texture", false), ("texture", true)] {
            let mut mat = reg.instantiate("standard_vehicle_2lyr", None).unwrap();
            crate::materials::mapping::_panel_defaults(&mut mat).unwrap();
            let mut src = plan(0.5, 180.);
            src.actions.push(ParamAction {
                source: "DiffuseSampler".into(),
                action: base.into(),
                source_value: "vehicle_generic_smallspecmap".into(),
                ..Default::default()
            });
            src.actions.push(ParamAction {
                source: "SpecularTex".into(),
                source_value: "metal".into(),
                ..Default::default()
            });
            let mut assets = HashMap::new();
            if has_map {
                assets.insert("metal".into(), Texture::default());
            }
            if base == "texture" {
                assets.insert("vehicle_generic_smallspecmap".into(), Texture::default());
            }
            let mut generated = Vec::new();
            apply(
                &mut src,
                &mut mat,
                "test",
                &assets,
                &mut generated,
                &mut Dict::new(),
            )
            .unwrap();
            assert_eq!(generated.len(), usize::from(!has_map));
            for slot in PANEL {
                let binding = mat
                    .texture(slot)
                    .unwrap()
                    .unwrap()
                    .get("source_texture")
                    .and_then(Value::as_str);
                assert_eq!(
                    binding,
                    if has_map {
                        Some("metal")
                    } else {
                        generated[0].name.as_deref()
                    }
                );
            }
        }
    }
    #[test]
    fn single_layer_materials_reuse_linear_textures() {
        let reg = ShaderRegistry::load().unwrap();
        let mut generated = Vec::new();
        for _ in 0..2 {
            let mut mat = reg.instantiate("standard_vehicle", None).unwrap();
            let mut src = plan(0.6, 80.);
            apply(
                &mut src,
                &mut mat,
                "example",
                &HashMap::new(),
                &mut generated,
                &mut Dict::new(),
            )
            .unwrap();
            assert!(src.unsupported.is_empty());
            assert_eq!(generated.len(), 1);
            let texture = &generated[0];
            assert_eq!(texture.dxgi_format, 71);
            // R = round(.04 * .6 * 31), G = round(sqrt(2 / 82) * 63).
            assert_eq!(texture.mips[0][..2], ((1u16 << 11) | (10 << 5)).to_le_bytes());
            assert_eq!(
                mat.texture(SPEC)
                    .unwrap()
                    .unwrap()
                    .get("source_texture")
                    .and_then(Value::as_str),
                texture.name.as_deref()
            );
        }
    }
    #[test]
    fn explicit_map_wins_and_invalid_constants_leave_native_template_intact() {
        let mut mat = ShaderRegistry::load()
            .unwrap()
            .instantiate("standard_vehicle", None)
            .unwrap();
        let mut generated = Vec::new();
        let mut extras = Dict::new();
        let before = mat.texture(SPEC).unwrap().cloned();
        apply(
            &mut plan(f64::NAN, 5.),
            &mut mat,
            "example",
            &HashMap::new(),
            &mut generated,
            &mut extras,
        )
        .unwrap();
        assert_eq!(before.as_ref(), mat.texture(SPEC).unwrap());
        let mut src = plan(0.42, 100.);
        src.actions.push(ParamAction {
            source: "SpecularTex".into(),
            source_value: "Brushed".into(),
            ..Default::default()
        });
        let assets = HashMap::from([("brushed".into(), Texture::default())]);
        apply(
            &mut src,
            &mut mat,
            "example",
            &assets,
            &mut generated,
            &mut extras,
        )
        .unwrap();
        assert!(generated.is_empty());
        assert_eq!(
            mat.texture(SPEC)
                .unwrap()
                .unwrap()
                .get("source_texture")
                .and_then(Value::as_str),
            Some("brushed")
        );
    }
}
