//! The colour a GTA V material multiplies into its picture.
//!
//! `matDiffuseColor` has two meanings. A first value of 2 picks one of the vehicle's paints. Any other value is a
//! colour, and GTA V multiplies the picture by it: authors make dark windows and red lamp covers out of one light
//! grey glass picture that way. No GTA VI material has such a multiplier, so it goes into a copy of the picture.
//! Lamps only take the tone of the colour. Its brightness stays in the material (see `glowing::strength`).
use super::decode::decode_rgba;
use super::formats::{info, mip_dims};
use super::glass_picture::{flat, RGBA8_UNORM, RGBA8_UNORM_SRGB};
use super::shared_windows;
use super::solid::solid_colour;
use crate::convert::pipeline::texture_key_name;
use crate::hashes::{joaat, name_hash};
use crate::ir::{ConversionReport, Shader, Texture};
use crate::materials::mapping::{mesh_selector, mesh_slot, mesh_texture, texture_driven};
use crate::materials::shadergroup::ShaderRecord;
use crate::value::{Dict, NdArray, Value};
use std::collections::HashMap;

/// First value of a `matDiffuseColor` that picks a paint.
pub(crate) const PAINT: f64 = 2.;
/// A lighter grey only dims the picture. Modelling tools set 0.8 on every new material, so it is not a choice.
const DARKEST_PLAIN_GREY: f64 = 0.5;
/// Channels closer than this look grey.
const GREY_SPREAD: f64 = 0.1;

/// Stands between a picture's name and what a copy of it is made for.
const COPY: &str = "_rvc_";

/// Name of a copy. A copy is not copied again for the same purpose.
pub(crate) fn copy_name(picture: &str, purpose: &str) -> String {
    let end = format!("{COPY}{purpose}");
    if picture.ends_with(&end) {
        picture.into()
    } else {
        format!("{picture}{end}")
    }
}

/// A new picture of the car `model` under its name.
pub(crate) fn named_copy(picture: Texture, model: &str, name: &str) -> Texture {
    Texture {
        key64: Some(name_hash(&texture_key_name(model, name))),
        name_hash: Some(joaat(name).into()),
        name: Some(name.into()),
        ..picture
    }
}

/// Name of the picture that a copy was made from.
pub(crate) fn source_name(picture: &str) -> &str {
    picture.split_once(COPY).map_or(picture, |(source, _)| source)
}

/// The `matDiffuseColor` of a material, unless it picks a paint or leaves the picture as it is.
pub(crate) fn own_colour(shader: &Shader) -> Option<[f64; 3]> {
    let value = shader.params.iter().find(|p| p.name.as_deref() == Some("matDiffuseColor"))?.value.as_nd()?;
    let c: [f64; 3] = value.as_f64_vec().get(..3)?.try_into().ok()?;
    (c[0] < PAINT && c.iter().all(|v| v.is_finite() && *v >= 0.)).then_some(c)
}

/// The colour that goes into the picture of a material, and the brightness that stays.
fn colour(shader: &Shader) -> Option<([f64; 3], f64)> {
    let mut c = own_colour(shader)?;
    let mut rest = 1.;
    let range = |c: [f64; 3]| (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
    if shader.name.as_deref().is_some_and(|n| n.contains("emissive")) {
        let (_, brightest) = range(c);
        if brightest == 0. {
            return None;
        }
        c = c.map(|v| v / brightest);
        rest = brightest;
    }
    let (low, high) = range(c);
    (low < DARKEST_PLAIN_GREY || high - low >= GREY_SPREAD).then_some((c.map(|v| v.min(1.)), rest))
}

fn scaled(value: u16, by: f64) -> u16 {
    (f64::from(value) * by).round() as u16
}

/// Multiplies the two colours a compressed block is mixed from, which multiplies all 16 pixels.
/// `cutout`: the format is BC1, where the order of the two colours says whether the block has see-through pixels.
fn scale_block(block: &mut [u8], by: [f64; 3], cutout: bool) {
    const LOW_BITS: u32 = 0x5555_5555;
    let end = |at: usize| u16::from_le_bytes([block[at], block[at + 1]]);
    let scale = |c: u16| scaled(c >> 11, by[0]) << 11 | scaled(c >> 5 & 63, by[1]) << 5 | scaled(c & 31, by[2]);
    let (old, mut new) = ([end(0), end(2)], [scale(end(0)), scale(end(2))]);
    let mut picks = u32::from_le_bytes([block[4], block[5], block[6], block[7]]);
    let has_holes = cutout && old[0] <= old[1];
    if has_holes {
        if new[0] > new[1] {
            new.swap(0, 1);
            // 0 and 1 are the two colours. 2 is halfway between them and 3 is the hole.
            picks ^= !(picks >> 1) & LOW_BITS;
        }
    } else if new[0] == new[1] {
        // Equal colours would turn pick 3 into a hole.
        picks = 0;
    } else if old[0] > old[1] && new[0] < new[1] {
        new.swap(0, 1);
        picks ^= LOW_BITS;
    }
    block[..2].copy_from_slice(&new[0].to_le_bytes());
    block[2..4].copy_from_slice(&new[1].to_le_bytes());
    block[4..8].copy_from_slice(&picks.to_le_bytes());
}

/// The picture times a colour. Alpha stays.
fn multiplied(picture: &Texture, by: [f64; 3]) -> Result<Texture, String> {
    let mut out = picture.clone();
    let format = info(picture.dxgi_format)?;
    let pixels = |mip: &mut Vec<u8>, order: [usize; 3]| {
        for pixel in mip.chunks_exact_mut(4) {
            for (at, by) in order.into_iter().zip(by) {
                pixel[at] = scaled(pixel[at].into(), by) as u8;
            }
        }
    };
    match format.name.trim_end_matches("_SRGB") {
        "BC1_UNORM" => out.mips.iter_mut().flat_map(|m| m.chunks_exact_mut(8)).for_each(|b| scale_block(b, by, true)),
        "BC2_UNORM" | "BC3_UNORM" => {
            out.mips.iter_mut().flat_map(|m| m.chunks_exact_mut(16)).for_each(|b| scale_block(&mut b[8..], by, false));
        }
        "R8G8B8A8_UNORM" => out.mips.iter_mut().for_each(|m| pixels(m, [0, 1, 2])),
        "B8G8R8A8_UNORM" => out.mips.iter_mut().for_each(|m| pixels(m, [2, 1, 0])),
        "BC7_UNORM" => {
            for (level, mip) in out.mips.iter_mut().enumerate() {
                let (w, h) = mip_dims(picture.width, picture.height, level as u32);
                *mip = decode_rgba(mip, w as usize, h as usize, picture.dxgi_format).map_err(|e| e.to_string())?.data;
                pixels(mip, [0, 1, 2]);
            }
            out.dxgi_format = if format.srgb { RGBA8_UNORM_SRGB } else { RGBA8_UNORM };
        }
        other => return Err(format!("{other} pictures have no colour to multiply")),
    }
    Ok(out)
}

/// The fields of a texture reference.
fn reference(value: &mut Value) -> Option<&mut Dict> {
    match value {
        Value::Obj(o) => Some(&mut o.fields),
        Value::Dict(d) => Some(d),
        _ => None,
    }
}

fn is_glass(shader: &Shader) -> bool {
    shader.name.as_deref().is_some_and(|n| n.contains("vehglass"))
}

/// The reference to the picture of a material, and the picture's (lowercase) name.
fn picture(shader: &mut Shader) -> Option<(&mut Dict, String)> {
    let sampler = if shader.name.as_deref() == Some("vehicle_mesh") {
        let slot = mesh_slot(shader, "DiffuseSampler")?;
        &mut shader.params[slot]
    } else {
        shader.params.iter_mut().find(|p| p.name.as_deref() == Some("DiffuseSampler"))?
    };
    let reference = reference(&mut sampler.value)?;
    let name = reference.get("name")?.as_str()?.to_lowercase();
    Some((reference, name))
}

fn rename(reference: &mut Dict, name: &str) {
    reference.set("name_hash", Value::Int(joaat(name).into()));
    reference.set("name", name);
}

fn is_named(texture: &Texture, name: &str) -> bool {
    texture.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(name))
}

const CARBON_SPEC: &str = "carbon_mesh_shader_spec";

/// Approximate the shared linear intensity/gloss swatch. The median opaque
/// pixel in 21 supplied 4x4 versions was [90, 205, 33, 255]. Keep V gloss here:
/// the game finish pass converts green to roughness, the preview reads gloss.
fn missing_carbon_spec<'a>(
    shader: &Shader,
    lookup: impl Fn(&str) -> Option<&'a Texture>,
) -> bool {
    if shader.name.as_deref() != Some("vehicle_mesh") { return false; }
    mesh_texture(shader, "SpecSampler").is_some_and(|s| s.eq_ignore_ascii_case(CARBON_SPEC))
        && mesh_selector(shader).is_some_and(|v| texture_driven(&v))
        && mesh_texture(shader, "DiffuseSampler").is_some_and(|base|
            solid_colour(base).is_some() || lookup(&base.to_lowercase()).is_some())
}

/// Give each fallback a private binding. A global "black" or specular entry
/// would also change unrelated masks, paint, chrome, and interior materials.
pub fn draw_plain_meshes<'a>(
    shaders: &mut [Shader],
    model: &str,
    lookup: impl Fn(&str) -> Option<&'a Texture>,
) -> Vec<Texture> {
    use crate::materials::mapping::{mesh_trim, TrimFinish};
    let private_name = |base: &str| {
        let mut name = copy_name(base, "mesh");
        let mut suffix = 0;
        while lookup(&name).is_some() {
            suffix += 1;
            name = copy_name(base, &format!("mesh_{suffix}"));
        }
        name
    };
    let mut spec = None;
    if lookup(CARBON_SPEC).is_none() {
        for shader in shaders.iter_mut().filter(|s| missing_carbon_spec(s, &lookup)) {
            let Some(index) = mesh_slot(shader, "SpecSampler") else { continue };
            let Some(slot) = reference(&mut shader.params[index].value) else { continue };
            let tex = spec.get_or_insert_with(|| {
                named_copy(flat([90, 205, 33, 255]), model, &private_name(CARBON_SPEC))
            });
            rename(slot, tex.name.as_deref().unwrap());
        }
    }
    let mut generated = Vec::new();
    for shader in shaders {
        let resolve = |n: &str| lookup(n).or_else(|| spec.as_ref().filter(|t| is_named(t, n)));
        let Some((base, TrimFinish::Textured)) = mesh_trim(shader, resolve) else { continue };
        let Some((reference, _)) = picture(shader) else { continue };
        let name = private_name(&base);
        if !generated.iter().any(|t| is_named(t, &name)) {
            generated.push(super::solid::solid_texture(model, &name, solid_colour(&base).unwrap()));
        }
        rename(reference, &name);
    }
    generated.extend(spec);
    generated
}

/// Draws the plain pictures that the glass of a car uses and that do not come with it, such as `black`. Other materials
/// have rules of their own for these names, so the glass gets a name of its own.
pub(crate) fn draw_plain_glass(shaders: &mut [Shader], textures: &mut Vec<Texture>, model: &str) {
    for shader in shaders.iter_mut().filter(|s| is_glass(s)) {
        let Some((reference, source)) = picture(shader) else { continue };
        let Some([r, g, b]) = solid_colour(&source).filter(|_| !textures.iter().any(|t| is_named(t, &source))) else {
            continue;
        };
        let name = copy_name(&source, "plain");
        if !textures.iter().any(|t| is_named(t, &name)) {
            textures.push(named_copy(flat([r, g, b, u8::MAX]), model, &name));
        }
        rename(reference, &name);
    }
}

/// Gives every material with a colour of its own a copy of its picture in that colour.
pub(crate) fn multiply_material_colours(
    shaders: &mut [Shader],
    textures: &mut Vec<Texture>,
    model: &str,
    report: &mut ConversionReport,
) {
    for shader in shaders {
        let Some((by, rest)) = colour(shader) else { continue };
        let is_glass = is_glass(shader);
        let Some((reference, source)) = picture(shader) else { continue };
        let [r, g, b] = by.map(|v| (v * 255.).round() as u8);
        let name = copy_name(&source, &format!("times_{r:02x}{g:02x}{b:02x}"));
        if !textures.iter().any(|t| is_named(t, &name)) {
            let shared;
            let picture = match textures.iter().find(|t| is_named(t, &source)) {
                Some(picture) => picture,
                None if is_glass && source == shared_windows::NAME => {
                    shared = shared_windows::picture();
                    &shared
                }
                None => {
                    report.add(
                        "unsupported",
                        "textures",
                        format!("{source}: not supplied, material colour {by:?} is lost"),
                    );
                    continue;
                }
            };
            let copy = match multiplied(picture, by) {
                Ok(copy) if copy.mips == picture.mips => continue,
                Ok(copy) => copy,
                Err(e) => {
                    report.add("unsupported", "textures", format!("{source}: material colour {by:?} is lost: {e}"));
                    continue;
                }
            };
            textures.push(named_copy(copy, model, &name));
            report.add("info", "textures", format!("{source}: copy multiplied by the material colour {by:?}"));
        }
        rename(reference, &name);
        // The colour is in the picture now.
        for p in shader.params.iter_mut().filter(|p| p.name.as_deref() == Some("matDiffuseColor")) {
            if let Some(v) = p.value.as_nd() {
                let mut values: Vec<f32> = v.as_f64_vec().iter().map(|v| *v as f32).collect();
                values[..3].fill(rest as f32);
                p.value = Value::Nd(NdArray::from_f32(v.shape.clone(), &values));
            }
        }
    }
}

/// Premultiply RGB by alpha on textures used by emissive shaders when transparent pixels carry bright RGB
/// (e.g. `[255, 255, 255, 0]`). VI `standard_vehicle_emissive_layer` is opaque and would otherwise show white.
pub(crate) fn premultiply_emissive_alpha(
    shaders: &mut [Shader],
    textures: &mut Vec<Texture>,
    model: &str,
    report: &mut ConversionReport,
) {
    let is_emissive = |name: Option<&str>| {
        matches!(
            name,
            Some(
                "vehicle_lightsemissive"
                    | "vehicle_lightsemissive_siren"
                    | "vehicle_dash_emissive"
                    | "vehicle_dash_emissive_opaque"
                    | "vehicle_emissive_opaque"
                    | "vehicle_emissive_alpha"
            )
        )
    };
    let mut built: HashMap<String, String> = HashMap::new();
    for shader in shaders.iter_mut() {
        if !is_emissive(shader.name.as_deref()) {
            continue;
        }
        let Some((reference, name)) = picture(shader) else {
            continue;
        };
        let low = name.to_lowercase();
        if let Some(copy) = built.get(&low) {
            rename(reference, copy);
            continue;
        }
        let Some(tex) = textures.iter().find(|t| is_named(t, &name)) else {
            continue;
        };
        let Some(mip0) = tex.mips.first() else { continue };
        let Ok(dec0) = decode_rgba(mip0, tex.width as usize, tex.height as usize, tex.dxgi_format) else {
            continue;
        };
        let needs_premul = dec0
            .data
            .chunks_exact(4)
            .any(|px| px[3] < 128 && px[0].max(px[1]).max(px[2]) >= 16);
        if !needs_premul {
            continue;
        }
        let copy_id = copy_name(&name, "opaque");
        if !textures.iter().any(|t| is_named(t, &copy_id)) {
            let mut mips = Vec::with_capacity(tex.mips.len());
            let mut ok = true;
            for (level, mip) in tex.mips.iter().enumerate() {
                let (w, h) = mip_dims(tex.width, tex.height, level as u32);
                let Ok(mut dec) = decode_rgba(mip, w as usize, h as usize, tex.dxgi_format) else {
                    ok = false;
                    break;
                };
                for px in dec.data.chunks_exact_mut(4) {
                    let a = u16::from(px[3]);
                    for c in &mut px[..3] {
                        *c = ((u16::from(*c) * a + 127) / 255) as u8;
                    }
                    px[3] = 255;
                }
                mips.push(dec.data);
            }
            if !ok || mips.is_empty() {
                continue;
            }
            let srgb = info(tex.dxgi_format).is_ok_and(|f| f.srgb);
            let mut copy = named_copy(tex.clone(), model, &copy_id);
            copy.dxgi_format = if srgb { RGBA8_UNORM_SRGB } else { RGBA8_UNORM };
            copy.mips = mips.into();
            textures.push(copy);
        }
        rename(reference, &copy_id);
        built.insert(low, copy_id.clone());
        report.add(
            "approximation",
            "materials",
            format!("Premultiplied transparent RGB on emissive texture {name} -> {copy_id}"),
        );
    }
}

/// Position of the picture among the textures of a material.
fn picture_slot(record: &ShaderRecord, names: &HashMap<u32, String>) -> Option<usize> {
    let is_picture = |hash| names.get(&hash).is_some_and(|n: &String| n.eq_ignore_ascii_case("DiffuseTex"));
    record.descriptor.params.iter().find(|p| is_picture(p.hash)).map(|p| p.index())
}

/// Takes the textures of a material away. Its picture stays if there is a copy to replace it (see `bind_copy`).
pub(crate) fn clear_textures(record: &mut ShaderRecord, shader: &Shader, names: &HashMap<u32, String>) {
    let has_copy = shader.params.iter().any(|p| p.name.as_deref() == Some("DiffuseSampler"));
    let kept = picture_slot(record, names).filter(|_| has_copy);
    record.textures.iter_mut().enumerate().filter(|(slot, _)| Some(*slot) != kept).for_each(|(_, t)| *t = None);
}

/// Apply the resolved references to the shader record read from the source file.
pub(crate) fn bind_copy(record: &mut ShaderRecord, shader: &Shader, names: &HashMap<u32, String>) {
    if let Some(copy) = mesh_texture(shader, "SpecSampler")
        .filter(|n| *n != CARBON_SPEC && source_name(n) == CARBON_SPEC)
    {
        let slot = record.descriptor.params.iter()
            .find(|p| p.kind() == 0 && names.get(&p.hash).is_some_and(|s| s.eq_ignore_ascii_case("SpecularTex")))
            .map(|p| p.index());
        if let Some(Some(t)) = slot.and_then(|i| record.textures.get_mut(i)) {
            if t.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(CARBON_SPEC)) {
                t.name = Some(copy.into());
                t.name_hash = Some(joaat(copy));
            }
        }
    }
    let Some(copy) = mesh_texture(shader, "DiffuseSampler").filter(|n| source_name(n) != *n) else {
        return;
    };
    let Some(slot) = picture_slot(record, names) else { return };
    if let Some(Some(texture)) = record.textures.get_mut(slot) {
        texture.name = Some(copy.into());
        texture.name_hash = Some(joaat(copy));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::ShaderParam;

    fn shader(picture: &str, colour: [f32; 4]) -> Shader {
        let mut sampler = Dict::new();
        sampler.set("name", picture);
        let param = |name: &str, value| ShaderParam { name: Some(name.into()), value, ..Default::default() };
        Shader {
            name: Some("vehicle_vehglass".into()),
            params: vec![
                param("DiffuseSampler", Value::Dict(sampler)),
                param("matDiffuseColor", Value::Nd(NdArray::from_f32(vec![4], &colour))),
            ],
            ..Default::default()
        }
    }

    fn picture(name: &str, dxgi_format: i64, mip: Vec<u8>) -> Texture {
        Texture {
            name: Some(name.into()),
            width: 4,
            height: 4,
            mip_count: 1,
            dxgi_format,
            mips: vec![mip].into(),
            ..Default::default()
        }
    }

    fn run(shaders: &mut [Shader], textures: &mut Vec<Texture>) {
        multiply_material_colours(shaders, textures, "car", &mut ConversionReport::default());
    }

    #[test]
    fn enhanced_carbon_uses_the_texture_slot_and_keeps_its_weave() {
        let mut s = shader("carbon", [2., 5., 5., 0.]);
        s.name = Some("vehicle_mesh".into());
        s.params[0].name = Some("DiffuseTex".into());
        s.params[1].name = Some("DiffuseColor".into());
        let mut spec = shader(CARBON_SPEC, [1.; 4]).params.remove(0);
        spec.name = Some("SpecularTex".into());
        s.params.push(spec);
        s.params.insert(0, ShaderParam { name: Some("DiffuseSampler".into()), ..Default::default() });
        let mut supplied = s.clone();
        let weave = flat([16, 16, 16, 255]);
        let copies = draw_plain_meshes(std::slice::from_mut(&mut s), "car", |key| (key == "carbon").then_some(&weave));
        assert_eq!(copies.len(), 1);
        assert_eq!(mesh_texture(&s, "DiffuseSampler"), Some("carbon"));
        assert_eq!(mesh_texture(&s, "SpecSampler"), copies[0].name.as_deref());
        assert_eq!(copies[0].mips[0], [90, 205, 33, 255].repeat(16));
        assert!(draw_plain_meshes(std::slice::from_mut(&mut supplied), "car", |_| Some(&weave)).is_empty());
        assert_eq!(mesh_texture(&supplied, "SpecSampler"), Some(CARBON_SPEC));
    }

    #[test]
    fn calibrated_trim_keeps_source_bindings_intact_until_shader_selection() {
        const SMALL_SPEC: &str = "vehicle_generic_smallspecmap";
        let mesh = |base: &str| {
            let mut s = shader(base, [2., 5., 5., 0.]);
            s.name = Some("vehicle_mesh".into());
            for (key, name) in [("SpecSampler", SMALL_SPEC), ("BumpSampler", "blank_normal"),
                                ("DirtSampler", "vehicle_genericmud_car")] {
                let mut p = shader(name, [1.; 4]).params.remove(0);
                p.name = Some(key.into());
                s.params.push(p);
            }
            s
        };
        let mut shaders = [mesh("grey"), mesh("red"), mesh("mirror"), mesh("black"),
            mesh("grey"), mesh("grey"), mesh("graphic"), mesh("alpha"), mesh("missing")];
        shaders[4].name = Some("vehicle_paint1".into());
        shaders[5].params[1].value = Value::Nd(NdArray::from_f32(vec![3], &[2., 2., 2.]));
        shaders[1].params[2].name = Some("SpecularTex".into());
        let mut graphic = flat([255; 4]);
        graphic.mips[0][0] = 0;
        let mut assets = HashMap::from([
            ("grey", flat([115, 115, 115, 255])), ("red", flat([148, 0, 0, 255])),
            ("mirror", flat([90, 93, 99, 255])), ("graphic", graphic), ("alpha", flat([128; 4])),
        ]);
        let original = shaders.clone();
        for local in [false, true] {
            if local { assets.insert(SMALL_SPEC, flat([5, 7, 9, 255])); }
            assert!(draw_plain_meshes(&mut shaders, "car", |n| assets.get(n)).is_empty());
            for (s, before) in shaders.iter().zip(&original) {
                for sampler in ["DiffuseSampler", "SpecSampler"] {
                    assert_eq!(mesh_texture(s, sampler), mesh_texture(before, sampler));
                }
            }
        }
    }

    #[test]
    fn carbon_finish_is_private_to_eligible_meshes_and_never_replaces_a_supplied_map() {
        let mesh = |base: &str, spec: &str| {
            let mut s = shader(base, [2., 5., 5., 0.]);
            s.name = Some("vehicle_mesh".into());
            let mut p = shader(spec, [1.; 4]).params.remove(0);
            p.name = Some("SpecSampler".into());
            s.params.push(p);
            s
        };
        let spec_of = |s: &Shader| s.params[2].value.get("name").unwrap().as_str().unwrap().to_owned();
        let base = flat([16, 16, 16, 255]);
        let mut shaders = [
            mesh("carbon", CARBON_SPEC), mesh("black", "CARBON_MESH_SHADER_SPEC"),
            mesh("carbon", CARBON_SPEC), mesh("carbon", CARBON_SPEC),
            mesh("missing", CARBON_SPEC), mesh("carbon", "carbon_spec"),
        ];
        shaders[2].name = Some("vehicle_badges".into());
        shaders[3].params[1].value = Value::Nd(NdArray::from_f32(vec![3], &[2., 1., 1.]));
        let mut local = shaders.clone();
        let maps = draw_plain_meshes(&mut shaders, "car", |n| (n == "carbon").then_some(&base));
        assert_eq!(maps.len(), 2);
        let name = spec_of(&shaders[0]);
        assert_ne!(name, CARBON_SPEC);
        assert_eq!(spec_of(&shaders[1]), name);
        let spec = maps.iter().find(|t| is_named(t, &name)).unwrap();
        assert_eq!(spec.dxgi_format, RGBA8_UNORM);
        assert_eq!(spec.mips[0], [90, 205, 33, 255].repeat(16));
        assert_eq!(picture_of(&shaders[0]), "carbon");
        assert_eq!(picture_of(&shaders[1]), "black_rvc_mesh");
        for i in 2..shaders.len() {
            assert_eq!(spec_of(&shaders[i]), spec_of(&local[i]));
        }
        let maps = draw_plain_meshes(&mut local, "car", |n| matches!(n, "carbon" | CARBON_SPEC).then_some(&base));
        assert_eq!(spec_of(&local[0]), CARBON_SPEC);
        assert!(maps.iter().all(|t| is_named(t, "black_rvc_mesh")));
    }

    #[test]
    fn shared_mesh_colours_are_local_to_diffuse_and_keep_supplied_finishes() {
        let mesh = |base, spec, colour| {
            let mut s = shader(base, colour);
            s.name = Some("vehicle_mesh".into());
            for (slot, name) in [("SpecSampler", spec), ("DirtSampler", "black")] {
                let mut param = shader(name, colour).params.remove(0);
                param.name = Some(slot.into());
                s.params.push(param);
            }
            s
        };
        let trim = [2., 5., 5., 0.];
        let mut shaders = [
            mesh("Black", "#31", trim), mesh("black", "#31", trim),
            mesh("gray", "#31", trim), mesh("grey", "#31", trim), mesh("white", "#31", trim),
            mesh("black", "mirror", trim), mesh("black", "#31", [2., 1., 1., 0.]),
            mesh("black", "missing", trim), mesh("unknown", "#31", trim),
        ];
        let maps = HashMap::from([
            ("#31", picture("#31", 28, [90, 204, 90, 255].repeat(16))),
            ("mirror", picture("mirror", 28, [126, 255, 126, 255].repeat(16))),
            ("black_rvc_mesh", picture("black_rvc_mesh", 28, vec![9; 64])),
        ]);
        let generated = draw_plain_meshes(&mut shaders, "car", |n| maps.get(n));
        assert_eq!(generated.len(), 4);
        assert_eq!(shaders.each_ref().map(picture_of), [
            "black_rvc_mesh_1","black_rvc_mesh_1","gray_rvc_mesh","grey_rvc_mesh","white_rvc_mesh",
            "black","black","black","unknown",
        ]);
        assert_eq!(generated[0].mips[0], [0; 8]);
        assert_eq!(shaders[0].params[2].value.get("name").unwrap().as_str(), Some("#31"));
        assert_eq!(shaders[0].params[3].value.get("name").unwrap().as_str(), Some("black"));
        let mut local = [mesh("Black", "#31", trim)];
        assert!(draw_plain_meshes(&mut local, "car", |_| maps.get("#31")).is_empty());
        assert_eq!(picture_of(&local[0]), "Black");
    }

    #[test]
    fn plain_pictures_are_drawn_for_glass_only() {
        let white = [1.; 4];
        let mut shaders =
            [shader("Black", white), shader("black", white), shader("black", white), shader("lamp", white)];
        shaders[2].name = Some("vehicle_mesh".into());
        let mut textures = vec![];
        draw_plain_glass(&mut shaders, &mut textures, "car");
        assert_eq!(shaders.each_ref().map(picture_of), ["black_rvc_plain", "black_rvc_plain", "black", "lamp"]);
        assert_eq!((textures.len(), &textures[0].mips[0][..4]), (1, [0, 0, 0, 255].as_slice()));
        // A picture that comes with the car stays.
        shaders = shaders.map(|_| shader("black", white));
        draw_plain_glass(&mut shaders, &mut vec![picture("Black", 87, vec![9; 64])], "car");
        assert_eq!(picture_of(&shaders[0]), "black");
    }

    #[test]
    fn the_shared_window_picture_gets_the_colour_too() {
        let mut shaders = [shader(shared_windows::NAME, [0.5, 0.2, 0.1, 1.])];
        let mut textures = vec![];
        run(&mut shaders, &mut textures);
        assert_eq!(picture_of(&shaders[0]), textures[0].name.as_deref().unwrap());
        assert!(textures[0].mips[0].as_chunks::<4>().0.contains(&[5, 5, 2, shared_windows::CLEAR[3]]));
        // Other materials show another part of the shared pictures.
        shaders = [shader(shared_windows::NAME, [0.5, 0.2, 0.1, 1.])];
        shaders[0].name = Some("vehicle_mesh".into());
        run(&mut shaders, &mut vec![]);
        assert_eq!(picture_of(&shaders[0]), shared_windows::NAME);
    }

    fn picture_of(shader: &Shader) -> &str {
        shader.params[0].value.get("name").unwrap().as_str().unwrap()
    }

    #[test]
    fn one_grey_glass_picture_gives_dark_windows_and_red_lamp_covers() {
        let grey = [181, 182, 181, 127].repeat(16);
        let mut textures = vec![picture("Glass_Grey", 28, grey.clone())];
        let mut shaders = [[0., 0., 0., 0.], [1., 0., 0., 0.], [0., 0., 0., 0.]].map(|c| shader("glass_grey", c));
        run(&mut shaders, &mut textures);
        let [black, red] = ["glass_grey_rvc_times_000000", "glass_grey_rvc_times_ff0000"];
        assert_eq!(shaders.each_ref().map(picture_of), [black, red, black]);
        assert_eq!([red, "glass_grey"].map(source_name), ["glass_grey"; 2]);
        let pixels: Vec<_> = textures.iter().map(|t| t.mips[0][..4].to_vec()).collect();
        assert_eq!(pixels, [[181, 182, 181, 127], [0, 0, 0, 127], [181, 0, 0, 127]]);
        assert_eq!(textures[0].mips[0], grey);
        // The colour is not applied a second time.
        run(&mut shaders, &mut textures);
        assert_eq!(textures.len(), 3);
    }

    #[test]
    fn lamps_keep_their_brightness() {
        let run_lamp = |colour| {
            let mut textures = vec![picture("lamp", 28, [200, 200, 200, 255].repeat(16))];
            let mut shaders = [shader("lamp", colour)];
            shaders[0].name = Some("vehicle_lightsemissive".into());
            let strength = crate::convert::glowing::strength(&shaders[0]);
            run(&mut shaders, &mut textures);
            assert_eq!(crate::convert::glowing::strength(&shaders[0]), strength);
            textures.last().unwrap().mips[0][..4].to_vec()
        };
        assert_eq!(run_lamp([0.5, 0.125, 0., 0.]), [200, 50, 0, 255]);
        for plain in [[0.2, 0.2, 0.2, 0.], [0.; 4], [2., 5., 5., 0.]] {
            assert_eq!(run_lamp(plain), [200, 200, 200, 255], "{plain:?}");
        }
    }

    #[test]
    fn paints_plain_greys_and_black_pictures_stay() {
        let mut textures = vec![picture("grey", 28, vec![100; 64]), picture("black", 28, vec![0; 64])];
        for colour in [[2., 5., 5., 0.], [2., 1., 1., 0.], [0.8, 0.8, 0.8, 0.], [1., 1., 1., 0.], [1., 0.98, 0.94, 0.]]
        {
            let mut shaders = [shader("grey", colour)];
            run(&mut shaders, &mut textures);
            assert_eq!(picture_of(&shaders[0]), "grey", "{colour:?}");
        }
        let mut shaders = [shader("black", [1., 0., 0., 0.]), shader("not supplied", [1., 0., 0., 0.])];
        run(&mut shaders, &mut textures);
        assert_eq!(shaders.each_ref().map(picture_of), ["black", "not supplied"]);
        assert_eq!(textures.len(), 2);
    }

    /// Every pixel of a compressed block is the old pixel times the colour, whatever the order of its two colours.
    #[test]
    fn compressed_blocks_keep_their_pixels_and_holes() {
        let block = |a: u16, b: u16| [&a.to_le_bytes()[..], &b.to_le_bytes(), &[0b1110_0100; 4]].concat();
        let (orange, blue) = (0xfd20, 0x3a7f);
        for (a, b) in [(orange, blue), (blue, orange), (orange, orange), (0x001f, 0x0010), (0x0010, 0x001f)] {
            for by in [[1., 0., 0.], [0., 0., 0.], [0.5, 0.125, 0.], [0., 0., 1.]] {
                for (format, alpha) in [(71, vec![]), (74, vec![0x77; 8]), (77, vec![127, 0, 0, 0, 0, 0, 0, 0])] {
                    // Graphics cards ignore the order in BC2 and BC3. The decoder does not, but encoders never write this.
                    if format != 71 && a <= b {
                        continue;
                    }
                    let before = picture("lamp", format, [alpha, block(a, b)].concat());
                    let after = multiplied(&before, by).unwrap();
                    let [old, new] = [&before, &after].map(|t| decode_rgba(&t.mips[0], 4, 4, format).unwrap().data);
                    for (old, new) in old.chunks_exact(4).zip(new.chunks_exact(4)) {
                        assert_eq!(old[3], new[3], "{format} {a:x} {b:x} {by:?}");
                        for k in 0..3 {
                            // Compressed colours have 5 or 6 bits, so half a step is up to 5 of 255.
                            let gap = f64::from(old[k]) * by[k] - f64::from(new[k]);
                            assert!(gap.abs() <= 5., "{format} {a:x} {b:x} {by:?}: {old:?} -> {new:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn channel_order_follows_the_format() {
        let bgra = multiplied(&picture("lamp", 87, [10, 20, 200, 9].repeat(16)), [1., 0.5, 0.]).unwrap();
        assert_eq!(bgra.mips[0][..4], [0, 10, 200, 9]);
        assert!(multiplied(&picture("mask", 65, vec![255; 16]), [1., 0., 0.]).is_err());
    }

    #[test]
    fn emissive_alpha_background_is_premultiplied_to_black() {
        let mut s = shader("display_number", [1., 1., 1., 1.]);
        s.name = Some("vehicle_lightsemissive".into());
        let mut pixels = [255, 255, 255, 0].repeat(12);
        pixels.extend([0, 161, 213, 255].repeat(4));
        let mut textures = vec![picture("display_number", 87, pixels)];
        let mut shaders = [s];
        premultiply_emissive_alpha(&mut shaders, &mut textures, "bus", &mut ConversionReport::default());
        assert_eq!(picture_of(&shaders[0]), "display_number_rvc_opaque");
        assert_eq!(textures.len(), 2);
        assert_eq!(&textures[1].mips[0][..4], &[0, 0, 0, 255]);
        assert_eq!(&textures[1].mips[0][48..52], &[213, 161, 0, 255]);
    }
}
