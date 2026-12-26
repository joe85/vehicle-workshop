//! Port of rageconv/gta6/lamp_lenses.py: separate rear lamp covers from window glass, and rear emitters
//! from shared light materials, without changing the front covers.
//!
//! Python's `split_lenses` / `split_rear_emitters` are lazy generators chained in prepare_from_gta5, so the
//! two interleave per geometry (variant shaders are appended to `shaders` in that interleaved order). To
//! reproduce that, use `SplitLenses::new(..)` + `SplitLenses::apply(g, ..)` and `split_rear_emitter(g, ..)`
//! per geometry; `split_lenses`/`split_rear_emitters` are the eager forms (one stage over a whole list).
use crate::ir::{self, Bone, ConversionReport, Geometry, Shader, VertexData};
use crate::materials::registry::{MaterialInstance, ShaderRegistry};
use crate::pyobj::StrMap;
use crate::value::{Dict, NdArray, Value};
use crate::convert::lamps::{carrier, plain_name, OUTER_TAILS};
use crate::convert::signals::area;
use crate::skeleton::derive::{emitter_faces, rear_lamp_bounds, rigid_faces, Face};
use super::lens_glass::{LensGlass, SHARED_GLASS};
use super::{lamp_reflector, lens_cut, recovery};
use std::collections::{HashMap, HashSet};

/// Python `variants` dict (source shader index -> variant shader index), insertion ordered.
pub type Variants = Vec<(i64, i64)>;

fn variant_of(variants: &Variants, k: i64) -> Option<i64> {
    variants.iter().find(|(a, _)| *a == k).map(|(_, b)| *b)
}

// ---- small numpy helpers ----------------------------------------------------------------------------------

/// `a[rows]` (fancy indexing along axis 0), any dtype.
pub(crate) fn take_rows(a: &NdArray, rows: &[usize]) -> NdArray {
    let row: usize = a.shape.iter().skip(1).product::<usize>() * a.dtype.size();
    let mut data = Vec::with_capacity(rows.len() * row);
    for &r in rows {
        data.extend_from_slice(&a.data[r * row..(r + 1) * row]);
    }
    let mut shape = a.shape.clone();
    shape[0] = rows.len();
    NdArray {
        dtype: a.dtype,
        shape,
        data,
        descr: a.descr.clone(),
    }
}

/// Triangle list as rows of three vertex indices.
pub(crate) fn tris(indices: &NdArray) -> Vec<[usize; 3]> {
    (0..indices.size() / 3)
        .map(|t| {
            [
                indices.get_int(3 * t) as usize,
                indices.get_int(3 * t + 1) as usize,
                indices.get_int(3 * t + 2) as usize,
            ]
        })
        .collect()
}

pub(crate) fn rows3_f32(a: &NdArray) -> Vec<[f32; 3]> {
    a.to_f32()
        .chunks_exact(3)
        .map(|c| [c[0], c[1], c[2]])
        .collect()
}

/// `blend_indices[arange(n), blend_weights.argmax(1)]` and `blend_weights.max(1)`.
pub(crate) fn dominant(v: &VertexData) -> (Vec<usize>, Vec<i128>) {
    let bi = v.blend_indices.as_ref().unwrap();
    let bw = v.blend_weights.as_ref().unwrap();
    let k = bw.shape[1];
    let kb = bi.shape[1];
    let mut ids = Vec::with_capacity(v.count());
    let mut mx = Vec::with_capacity(v.count());
    for i in 0..v.count() {
        let mut best = 0;
        let mut bv = bw.get_int(i * k);
        for j in 1..k {
            let w = bw.get_int(i * k + j);
            if w > bv {
                bv = w;
                best = j;
            }
        }
        ids.push(bi.get_int(i * kb + best) as usize);
        mx.push(bv);
    }
    (ids, mx)
}

/// `vertex_mask[indices].all(axis=1)`.
pub(crate) fn tri_all(t: &[[usize; 3]], m: &[bool]) -> Vec<bool> {
    t.iter().map(|f| m[f[0]] && m[f[1]] && m[f[2]]).collect()
}

/// Private copy of rageconv.geometry.encode.permute_vertexdata (geometry area).
pub(crate) fn permute_vertexdata(vd: &VertexData, order: &[usize]) -> VertexData {
    let p = |a: &NdArray| take_rows(a, order);
    VertexData {
        positions: p(&vd.positions),
        normals: vd.normals.as_ref().map(p),
        tangents: vd.tangents.as_ref().map(p),
        extra_tangents: StrMap(
            vd.extra_tangents
                .0
                .iter()
                .map(|(k, v)| (k.clone(), p(v)))
                .collect(),
        ),
        uvs: vd.uvs.iter().map(|u| u.as_ref().map(p)).collect(),
        colors: vd.colors.iter().map(|c| c.as_ref().map(p)).collect(),
        blend_indices: vd.blend_indices.as_ref().map(p),
        blend_weights: vd.blend_weights.as_ref().map(p),
        extra_streams: StrMap(
            vd.extra_streams
                .0
                .iter()
                .map(|(k, v)| (k.clone(), p(v)))
                .collect(),
        ),
    }
}

/// Python `_subset(g, mask)`: the triangles selected by `mask`, with only the vertices they use.
pub fn _subset(g: &Geometry, mask: &[bool]) -> Geometry {
    let t = tris(&g.indices);
    let sel: Vec<[usize; 3]> = t
        .iter()
        .zip(mask)
        .filter(|(_, &m)| m)
        .map(|(f, _)| *f)
        .collect();
    // np.unique(..., return_inverse=True): sorted unique vertex ids + inverse
    let mut used: Vec<usize> = sel.iter().flatten().copied().collect();
    used.sort_unstable();
    used.dedup();
    let n = g.vertices.count();
    let mut remap = vec![usize::MAX; n.max(used.last().map_or(0, |&u| u + 1))];
    for (i, &u) in used.iter().enumerate() {
        remap[u] = i;
    }
    let inv: Vec<u32> = sel.iter().flatten().map(|&u| remap[u] as u32).collect();
    let vertices = permute_vertexdata(&g.vertices, &used);
    Geometry {
        vertices,
        indices: NdArray::from_u32(vec![sel.len(), 3], &inv),
        shader_index: g.shader_index,
        bone_palette: g.bone_palette.clone(),
        aabb_min: None,
        aabb_max: None,
        encoded: None,
        extras: g.extras.clone(),
    }
}

fn v_shader(sh: &Shader) -> &str {
    sh.extras
        .get("v_shader")
        .and_then(|v| v.as_str())
        .unwrap_or("")
}

fn material(sh: &Shader) -> &MaterialInstance {
    sh.material
        .as_deref()
        .expect("shader without extras['material']")
}

/// Python `_diffuse(shader)`: the texture dict in the material's DiffuseTex slot.
fn _diffuse(sh: &Shader) -> Result<Option<&Dict>, String> {
    material(sh).texture("DiffuseTex")
}

pub(super) fn source_texture(d: Option<&Dict>) -> Option<String> {
    d.and_then(|d| d.get("source_texture"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(String::from)
}

fn shader_from_material(mat: MaterialInstance, draw_bucket: i64, v_shader: &str) -> Shader {
    let mut extras = Dict::new();
    extras.set("v_shader", v_shader);
    Shader {
        name: mat.schema.name.clone(),
        name_hash: mat.schema.hash,
        params: vec![],
        draw_bucket,
        render_bucket_mask: 0,
        preset: None,
        material: Some(Box::new(mat)),
        extras,
    }
}

/// Picture and spot of a clear lens on stock cars.
struct ClearLens {
    key64: &'static str,
    name_hash: i64,
    spot: [f32; 2],
}

/// The spot that most stock rear lamps with this picture use (144 of 320, on 35 of 58 cars).
const CLEAR_LENS: ClearLens = ClearLens { key64: "DFD1DAF8B106D06A", name_hash: 0xFA8B3A2E, spot: [0.3185, 0.4205] };

/// GTA V cars often leave out the shared glass picture. Their glass then has the window picture of GTA VI, and texture
/// coordinates that were not made for it: whether a lamp shines through is a matter of luck.
pub(super) fn own_picture(glass: &Shader) -> Result<Option<String>, String> {
    Ok(source_texture(_diffuse(glass)?))
}

/// Shows the clear spot of the stock picture on the whole geometry.
pub(super) fn clear_lens(g: &mut Geometry) {
    let n = g.vertices.count();
    if let Some(uv) = g.vertices.uvs.first_mut() {
        *uv = Some(NdArray::from_f32(vec![n, 2], &CLEAR_LENS.spot.repeat(n)));
    }
}

fn _lens_material(shader: &Shader, registry: &ShaderRegistry, own_picture: bool) -> Result<Shader, String> {
    let mut mat = registry.instantiate("standard_vehicle_alpha", Some(1))?;
    if own_picture {
        let slot = mat.schema.param("DiffuseTex")?.slot.unwrap() as usize;
        mat.textures[slot] = _diffuse(shader)?.cloned();
    } else {
        mat.set_texture("DiffuseTex", Some(CLEAR_LENS.key64), "native clear lens", Some(CLEAR_LENS.name_hash))?;
    }
    mat.set_texture(
        "SpecularTex",
        Some("78D93E08A015F5B5"),
        "native lamp specular",
        Some(0xD59E55EB),
    )?;
    mat.set_texture(
        "BumpTex",
        Some("AD54F974B44DD962"),
        "native flat lamp normal",
        Some(0x89AE2DD8),
    )?;
    let b = mat.draw_bucket;
    Ok(shader_from_material(mat, b, v_shader(shader)))
}

/// Glass of a lamp cover, with the picture of the car or the clear one of the stock cars.
pub(super) fn lens_material(shader: &Shader, registry: &ShaderRegistry, own_picture: bool) -> Result<Shader, String> {
    let mut lens = _lens_material(shader, registry, own_picture)?;
    set_lens_values(lens.material.as_deref_mut().ok_or("missing lens material")?)?;
    Ok(lens)
}

fn set_lens_values(mat: &mut MaterialInstance) -> Result<(), String> {
    mat.set_value("fresnel", &[0.], "native lamp lens")?;
    mat.set_value("bumpiness", &[0.01], "native lamp lens")?;
    mat.set_value(0x2eee1528u32, &[0.21], "native lamp lens")
}

fn lower_starts(name: &str, prefixes: &[&str]) -> bool {
    let n = name.to_lowercase();
    prefixes.iter().any(|p| n.starts_with(p))
}

/// The whole geometry (copy.copy with copied vertices) or the masked/unmasked parts.
pub(super) fn split_off(g: Geometry, mask: &[bool], out: &mut Vec<Geometry>) -> Geometry {
    if mask.iter().all(|&m| m) {
        g
    } else {
        let rest: Vec<bool> = mask.iter().map(|&m| !m).collect();
        out.push(_subset(&g, &rest));
        _subset(&g, mask)
    }
}

// A single source material can cover both ends of a car, the gauges and
// badges. Defer changes to individual triangles until we know their joints.
pub(super) fn record_lamp_inputs(
    source: &Shader,
    mat: &MaterialInstance,
    available: Option<&HashSet<String>>,
    extras: &mut Dict,
) -> Result<(), String> {
    let Some(names) = available else {
        return Ok(());
    };
    let emitter = source.name.as_deref() == Some("vehicle_lightsemissive")
        && mat.schema.name.as_deref() == Some("standard_vehicle_emissive_layer")
        && mat.schema.has_draw_bucket(0);
    let cover = matches!(
        source.name.as_deref(),
        Some("vehicle_badges" | "vehicle_decal" | "vehicle_decal2")
    ) && mat.schema.name.as_deref() == Some("standard_vehicle_alpha");
    if !(emitter || cover)
        || !source_texture(mat.texture("DiffuseTex")?)
            .is_some_and(|n| names.contains(&n.to_lowercase()))
    {
        return Ok(());
    }
    if emitter {
        extras.set("supplied_lamp_atlas", true);
    } else if let Some(intensity) = source
        .params
        .iter()
        .find(|p| {
            p.name.as_deref().is_some_and(|n| {
                n.eq_ignore_ascii_case("specularIntensityMult")
                    || n.eq_ignore_ascii_case("SpecularColor")
            })
        })
        .and_then(|p| p.value.as_nd())
        .filter(|a| a.size() > 0)
        .map(|a| a.get_f64(0))
        .filter(|s| (0.0..1.0).contains(s))
    {
        extras.set("lamp_specular_strength", intensity);
    }
    Ok(())
}

/// Lamp of a mod part. A part can leave its lamp without a texture, so light it white.
pub(super) fn part_lamp_material(sh: &Shader, glow: Option<i64>) -> Result<Shader, String> {
    let mut lamp = sh.clone();
    let mat = lamp.material.as_deref_mut().ok_or("Missing part lamp material")?;
    if mat.texture("DiffuseTex")?.is_none() {
        mat.set_texture("DiffuseTex", Some("5D7A3A87CC19967D"), "native white", Some(0x5C74C225))?;
    }
    let mut variant = textured_rear_material(&lamp, None)?;
    if let (Some(glow), Some(mat)) = (glow, variant.material.as_deref_mut()) {
        mat.set_value("emissivemultiplier", &[glow as f64], "strength of a dark lamp texture")?;
    }
    Ok(variant)
}

pub(super) fn textured_rear_material(sh: &Shader, strength: Option<f64>) -> Result<Shader, String> {
    let mut variant = sh.clone();
    let mat = variant
        .material
        .as_deref_mut()
        .ok_or("Missing rear lamp material")?;
    if let Some(scale) = strength {
        // Preserve the alpha cover and its maps. V scales the selected
        // specular channels separately, VI has a single intensity mask.
        let mask: Vec<_> = mat
            .value("specMapIntMask")?
            .iter()
            .map(|x| *x as f64 * scale)
            .collect();
        mat.set_value("specMapIntMask", &mask, "source lens specular intensity")?;
    } else {
        // The bucket-0 native emissive sample has unit gain and -0.5
        // Fresnel. The common bucket-3 preset is also used for exhaust glow.
        variant.draw_bucket = 0;
        mat.draw_bucket = 0;
        mat.set_value("fresnel", &[-0.5], "native bucket-0 emissive")?;
        let gain = mat.value("emissivemultiplier")?[0] as f64;
        mat.set_value(
            "emissivemultiplier",
            &[gain.clamp(0., 1.)],
            "native bucket-0 emissive range",
        )?;
        let emission = mat.schema.param("EmissiveTex")?.slot.unwrap() as usize;
        if mat.textures[emission].is_none() {
            mat.textures[emission] = mat.texture("DiffuseTex")?.cloned();
        }
    }
    Ok(variant)
}

// Some exporters use subnormal floats for an unused UV channel.
pub(super) fn repair_shared_atlas_uv(
    v: &mut VertexData,
    mat: &MaterialInstance,
) -> Result<bool, String> {
    let Some(diffuse) = source_texture(mat.texture("DiffuseTex")?) else {
        return Ok(false);
    };
    if !source_texture(mat.texture("EmissiveTex")?)
        .is_some_and(|s| s.eq_ignore_ascii_case(&diffuse))
    {
        return Ok(false);
    }
    let [Some(base), Some(second), ..] = v.uvs.as_mut_slice() else {
        // fill_missing supplies UV0 when the second stream is absent.
        return Ok(false);
    };
    // Match format 0x28's rounding, preserving even a single packed offset.
    if base.shape != second.shape
        || !second
            .to_f32()
            .iter()
            .all(|x| (x * 8192.).round_ties_even() == 0.)
    {
        return Ok(false);
    }
    *second = base.clone();
    Ok(true)
}

/// The (emissive slot, diffuse binding) the embedding pass copies when the emissive slot is empty
/// and the diffuse source is one of the packaged textures.
pub(crate) fn shared_emissive_texture(
    mat: &MaterialInstance,
    available: impl Fn(&str) -> bool,
) -> Option<(usize, Dict)> {
    if mat.schema.name.as_deref() != Some("standard_vehicle_emissive_layer") {
        return None;
    }
    let eslot = mat.schema.param("EmissiveTex").ok()?.slot? as usize;
    if mat.textures.get(eslot)?.is_some() {
        return None;
    }
    let dslot = mat.schema.param("DiffuseTex").ok()?.slot? as usize;
    let diffuse = mat.textures.get(dslot)?.clone()?;
    let src = diffuse.get("source_texture")?.as_str()?.to_lowercase();
    available(&src).then_some((eslot, diffuse))
}

/// Repair blank UV1 when the shared emissive atlas will be bound; leaves the material untouched.
pub(crate) fn shared_atlas_uv_repair(
    v: &mut VertexData,
    mat: &MaterialInstance,
    available: impl Fn(&str) -> bool,
) -> Result<bool, String> {
    let mut shared = mat.clone();
    if let Some((slot, diffuse)) = shared_emissive_texture(mat, available) {
        shared.textures[slot] = Some(diffuse);
    }
    repair_shared_atlas_uv(v, &shared)
}

pub(super) fn reflector(sh: &Shader, registry: &ShaderRegistry) -> Result<Shader, String> {
    let mut mat = registry.instantiate("standard_vehicle_2lyr_reflector", Some(0))?;
    let diffuse = _diffuse(sh)?;
    if source_texture(diffuse).is_some() {
        let slot = mat.schema.param("DiffuseTex")?.slot.unwrap() as usize;
        mat.textures[slot] = diffuse.cloned();
    }
    Ok(shader_from_material(mat, 0, v_shader(sh)))
}

const ANIMATED_LAMP: &str = "standard_vehicle_emissive_animated_bones";
const LAYER_LAMP: &str = "standard_vehicle_emissive_layer";
const REFLECTOR: &str = "standard_vehicle_2lyr_reflector";
/// Output of a lit tail strip on the layered material, relative to a white texture at multiplier 1.
/// GTA V's own multiplier for these lamps, which is clearly visible in game on a bright texture.
pub(super) const TAIL_OUTPUT: f64 = 3.0;
/// Output of a tail lamp that also brakes, relative to its light. The stock lamps have a white texture at multiplier 1.
const SHARED_OUTPUT: f64 = 1.0;
/// Highest emissivemultiplier of the game's own lamp materials.
const MAX_GLOW: f64 = 30.0;
/// Left and right tail lamp. GTA V keeps the lamp number in the vertex colour alpha.
const V_TAIL_LAMPS: std::ops::RangeInclusive<i128> = 3..=4;
/// Joints that switch a rear lamp in stock cars, on the body and on the boot lid.
const REAR_JOINTS: [&str; 17] = [
    "taillight_l",
    "taillight_r",
    "taillight_m",
    "taillight_m1",
    "brakelight_l",
    "brakelight_r",
    "brakelight_m",
    "brakelight_m1",
    "brakelight_m2",
    "reversinglight_l",
    "reversinglight_r",
    "reversinglight_m",
    "reversinglight_m1",
    "indicator_lr",
    "indicator_rr",
    "indicator_lm",
    "indicator_rm",
];

/// Whether a (lowercase) joint carries a rear lamp, with or without a light.
pub(crate) fn is_rear_joint(name: &str) -> bool {
    REAR_JOINTS.contains(&plain_name(name))
}

/// Whether a (lowercase) joint carries a lamp that glows with the light of its joint.
pub(crate) fn is_lamp_joint(name: &str) -> bool {
    is_rear_joint(name) || crate::convert::signals::is_signal_joint(name)
}

/// Brake, reverse and signal lamps glow evenly over their whole surface, with the colour and strength of the light on
/// their joint. Keep the native emission independent of the unlit diffuse picture.
fn switched_lamp(sh: &Shader, registry: &ShaderRegistry, authored: bool) -> Result<Shader, String> {
    let mut mat = registry.instantiate(ANIMATED_LAMP, Some(0))?;
    let slot = mat.schema.param("DiffuseTex")?.slot.unwrap() as usize;
    mat.textures[slot] = if authored {
        _diffuse(sh)?.cloned()
    } else {
        registry.instantiate(REFLECTOR, Some(0))?.texture("DiffuseTex")?.cloned()
    };
    Ok(shader_from_material(mat, 0, v_shader(sh)))
}

// Coquette and Coquette D10 use bucket 0 on the actual running-light
// strips, skinned to the parent light joint. The transparent outer covers
// have a separate material and *_glass joint (see RearLenses).
fn animated_lamp(sh: &Shader, registry: &ShaderRegistry) -> Result<Shader, String> {
    let mut mat = registry.instantiate(ANIMATED_LAMP, Some(0))?;
    let original = material(sh);
    // The two shaders have different slot numbers. Keep supplied maps by
    // semantic, leaving native defaults in place for missing inputs.
    for key in [
        "DiffuseTex",
        "EmissiveTex",
        "BumpTex",
        "SpecularTex",
        "SpecularTex2",
    ] {
        let tex = original.texture(key)?;
        if source_texture(tex).is_some() {
            let slot = mat.schema.param(key)?.slot.unwrap() as usize;
            mat.textures[slot] = tex.cloned();
        }
    }
    if source_texture(mat.texture("EmissiveTex")?).is_none() {
        let slot = mat.schema.param("EmissiveTex")?.slot.unwrap() as usize;
        mat.textures[slot] = mat.texture("DiffuseTex")?.cloned();
    }
    Ok(shader_from_material(mat, 0, v_shader(sh)))
}

pub(super) struct Pixels {
    width: usize,
    height: usize,
    rgba: Vec<u8>,
}

impl Pixels {
    pub(super) fn decode(tex: &ir::Texture) -> Option<Self> {
        let (width, height) = (usize::try_from(tex.width).ok()?, usize::try_from(tex.height).ok()?);
        let rgba = crate::textures::decode::decode_rgba(tex.mips.first()?, width, height, tex.dxgi_format).ok()?.data;
        (width > 0 && height > 0 && rgba.len() == 4 * width * height).then_some(Self { width, height, rgba })
    }

    /// Colour and opacity at wrapped texture coordinates.
    pub(super) fn at(&self, uv: [f32; 2]) -> [u8; 4] {
        let at = |t: f32, size: usize| ((t.rem_euclid(1.) * size as f32) as usize).min(size - 1);
        let i = 4 * (at(uv[1], self.height) * self.width + at(uv[0], self.width));
        [0, 1, 2, 3].map(|k| self.rgba[i + k])
    }

    /// Strongest colour channel (sRGB) at wrapped texture coordinates.
    fn peak(&self, uv: [f32; 2]) -> u8 {
        let [r, g, b, _] = self.at(uv);
        r.max(g).max(b)
    }
}

/// emissivemultiplier that brings a lamp texture of this strength (sRGB) to the given output.
///
/// GTA V multiplies its lamp textures in the shader, so authors draw them dark (80 to 110 of 255).
pub(super) fn glow_for(peak: u8, output: f64) -> i64 {
    let v = peak as f64 / 255.;
    let linear = if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    (output / linear.max(output / MAX_GLOW)).round() as i64
}

/// How a rear lamp is lit, with the emissivemultiplier for the texture of a tail lamp.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Glow {
    /// Only with the light of its joint.
    Switched,
    /// Same joint-driven glow, with the source lens colour on UV0 while off.
    Textured,
    /// A tail lamp that glows by itself.
    Always(i64),
    /// A tail lamp with the light of its joint, which also brakes.
    Shared(i64),
}

#[derive(Default)]
pub(super) struct RearEmitters<'a> {
    textures: Option<&'a HashMap<String, ir::Texture>>,
    decoded: HashMap<String, Option<Pixels>>,
    /// (source shader, glow) -> strip shader
    strips: Vec<((i64, Glow), i64)>,
    other: Variants,
}

impl<'a> RearEmitters<'a> {
    pub(super) fn new(textures: Option<&'a HashMap<String, ir::Texture>>) -> Self {
        Self { textures, ..Default::default() }
    }

    /// Median strength (sRGB) of the part of a texture that a strip uses.
    pub(super) fn strength(&mut self, uv: Option<&NdArray>, faces: &[[usize; 3]], texture: Option<String>) -> Option<u8> {
        let (name, textures) = (texture?.to_lowercase(), self.textures?);
        let pixels = self.decoded.entry(name.clone()).or_insert_with(|| textures.get(&name).and_then(Pixels::decode));
        let uv = uv.filter(|u| u.shape.get(1) == Some(&2));
        let (pixels, uv) = (pixels.as_ref()?, uv?.to_f32());
        let mut peaks: Vec<u8> = faces
            .iter()
            .map(|f| pixels.peak([0, 1].map(|k| f.iter().map(|&i| uv[2 * i + k]).sum::<f32>() / 3.)))
            .collect();
        peaks.sort_unstable();
        peaks.get(peaks.len() / 2).copied()
    }

    pub(super) fn split(
        &mut self,
        g: Geometry,
        bones: &[Bone],
        shaders: &mut Vec<Shader>,
        registry: &ShaderRegistry,
        report: &mut ConversionReport,
    ) -> Result<Vec<Geometry>, String> {
        let si = g.shader_index;
        let mut out = vec![];
        for part in self.split_joints(g, bones, shaders, registry, report)? {
            if part.shader_index == si {
                out.extend(light_trim(part, shaders, report)?);
            } else {
                out.push(part);
            }
        }
        Ok(out)
    }

    fn split_joints(
        &mut self,
        g: Geometry,
        bones: &[Bone],
        shaders: &mut Vec<Shader>,
        registry: &ShaderRegistry,
        report: &mut ConversionReport,
    ) -> Result<Vec<Geometry>, String> {
        let si = g.shader_index;
        let sh = &shaders[si as usize];
        let v = &g.vertices;
        let palette = g.bone_palette.as_deref().unwrap_or_default();
        if v_shader(sh) != "vehicle_lightsemissive"
            || sh.name.as_deref() != Some(LAYER_LAMP)
            || !registry.contains(ANIMATED_LAMP)
            || !registry.contains(REFLECTOR)
            || palette.is_empty()
            || v.blend_indices.is_none()
            || v.blend_weights.is_none()
        {
            return split_rear_emitter(g, bones, shaders, registry, &mut self.other, report);
        }

        // Never animate a triangle across two independently switched lights.
        let switched: Vec<_> = palette
            .iter()
            .map(|&b| is_lamp_joint(&bones[b as usize].name.to_ascii_lowercase()))
            .collect();
        let tails: Vec<Option<bool>> = palette
            .iter()
            .map(|&b| {
                let name = bones[b as usize].name.to_ascii_lowercase();
                lower_starts(&name, &["taillight_"]).then(|| OUTER_TAILS.contains(&name.as_str()))
            })
            .collect();
        let (ids, weights) = dominant(v);
        let mask: Vec<_> = tris(&g.indices)
            .iter()
            .map(|face| {
                let id = ids[face[0]];
                switched[id] && face.iter().all(|&i| weights[i] == 255 && ids[i] == id)
            })
            .collect();
        if !mask.contains(&true) {
            return split_rear_emitter(g, bones, shaders, registry, &mut self.other, report);
        }

        let mut rest = vec![];
        let mut lamp = split_off(g, &mask, &mut rest);
        let mut draws = vec![];
        for other in rest {
            draws.extend(split_rear_emitter(
                other,
                bones,
                shaders,
                registry,
                &mut self.other,
                report,
            )?);
        }
        let strip = animated_lamp(&shaders[si as usize], registry)?;
        let layer = shaders[si as usize].clone();
        let diffuse = source_texture(_diffuse(&layer)?);
        // GTA V uses vertex alpha for lamp IDs. Use the native strip's
        // white modulation and red control stream from vertex_requirements.
        lamp.vertices.colors.clear();
        lamp.vertices.uvs.truncate(2);
        let repaired = repair_shared_atlas_uv(&mut lamp.vertices, material(&strip))?;
        let uv_note = if repaired {
            " (blank UV1 repaired from shared atlas)"
        } else {
            ""
        };
        report.add(
            "approximation",
            "materials",
            format!(
            "{} light triangles use lamp materials on their joints{uv_note}",
            lamp.indices.size() / 3
        ),
        );
        // Lamps share an atlas, but a dark red tail strip and a grey brake strip need different multipliers.
        let texture = source_texture(material(&strip).texture("EmissiveTex")?);
        let (ids, _) = dominant(&lamp.vertices);
        let faces = tris(&lamp.indices);
        // The layered material glows all the time, whatever its joint does. The animated one glows with the light of its
        // joint, as long as the skeleton lists the surface of that joint (see `glow_areas`).
        let palette = lamp.bone_palette.as_deref().unwrap_or_default();
        let mut owners = vec![Glow::Switched; faces.len()];
        for (slot, tail) in tails.iter().enumerate() {
            // A single source material can span the front signals and the rear cluster.
            // Pick the unlit picture per joint so the front keeps its native reflector.
            if tail.is_none() && !is_rear_joint(&bones[palette[slot] as usize].name.to_ascii_lowercase()) {
                continue;
            }
            let own: Vec<_> = (0..faces.len()).filter(|&i| ids[faces[i][0]] == slot).collect();
            if own.is_empty() {
                continue;
            }
            let own_faces: Vec<_> = own.iter().map(|&i| faces[i]).collect();
            let Some(shared) = *tail else {
                let uv = lamp.vertices.uvs.first().and_then(Option::as_ref);
                if self.strength(uv, &own_faces, diffuse.clone()).is_some_and(|peak| peak > 0) {
                    for i in own {
                        owners[i] = Glow::Textured;
                    }
                }
                continue;
            };
            let output = if shared { SHARED_OUTPUT } else { TAIL_OUTPUT };
            let uv = lamp.vertices.uvs.iter().take(2).rev().flatten().next();
            let peak = self.strength(uv, &own_faces, texture.clone());
            let multiplier = peak.map_or(output as i64, |peak| glow_for(peak, output));
            for i in own {
                owners[i] = if shared { Glow::Shared(multiplier) } else { Glow::Always(multiplier) };
            }
        }
        let mut kinds = owners.clone();
        kinds.sort_unstable();
        kinds.dedup();
        for glow in kinds {
            let mut part = _subset(&lamp, &owners.iter().map(|&x| x == glow).collect::<Vec<_>>());
            let known = self.strips.iter().find(|(k, _)| *k == (si, glow)).map(|x| x.1);
            if matches!(glow, Glow::Switched | Glow::Textured) {
                part = lamp_reflector::lay_pattern(part, glow == Glow::Textured);
            }
            part.shader_index = match known {
                Some(index) => index,
                None => {
                    let mut variant = match glow {
                        Glow::Switched | Glow::Textured => switched_lamp(&layer, registry, glow == Glow::Textured)?,
                        Glow::Always(_) => layer.clone(),
                        Glow::Shared(_) => strip.clone(),
                    };
                    if let Glow::Always(multiplier) | Glow::Shared(multiplier) = glow {
                        let mat = variant.material.as_deref_mut().ok_or("Missing rear lamp material")?;
                        mat.set_value("emissivemultiplier", &[multiplier as f64], "strength of a dark lamp texture")?;
                    }
                    shaders.push(variant);
                    let index = shaders.len() as i64 - 1;
                    self.strips.push(((si, glow), index));
                    index
                }
            };
            draws.push(part);
        }
        Ok(draws)
    }
}

/// Surface per bone of the lamps that glow with the light of their joint, as rows of (bone, square metres). `bones` has
/// the bone of every palette position.
pub(super) fn glowing_faces(g: &Geometry, shader: Option<&str>, bones: &[i64]) -> Value {
    let v = &g.vertices;
    if !matches!(shader, Some(ANIMATED_LAMP | REFLECTOR)) || v.blend_indices.is_none() || v.blend_weights.is_none() {
        return Value::None;
    }
    let (slots, _) = dominant(v);
    let pos = rows3_f32(&v.positions);
    let mut areas: Vec<(i64, f64)> = vec![];
    for f in tris(&g.indices) {
        let Some(&bone) = bones.get(slots[f[0]]) else { continue };
        let side = |i: usize| [0, 1, 2].map(|k| (pos[f[i]][k] - pos[f[0]][k]) as f64);
        let area = crate::skeleton::derive::cross(side(1), side(2)).iter().map(|x| x * x).sum::<f64>().sqrt() / 2.;
        match areas.iter_mut().find(|(b, _)| *b == bone) {
            Some((_, sum)) => *sum += area,
            None => areas.push((bone, area)),
        }
    }
    Value::List(areas.into_iter().map(|(b, a)| Value::List(vec![Value::Int(b as i128), Value::Float(a)])).collect())
}

/// Tail lamps on other moving parts have no light joint to switch them. They keep the layered material and always glow.
fn light_trim(
    g: Geometry,
    shaders: &[Shader],
    report: &mut ConversionReport,
) -> Result<Vec<Geometry>, String> {
    let sh = &shaders[g.shader_index as usize];
    if v_shader(sh) != "vehicle_lightsemissive" || sh.name.as_deref() != Some("standard_vehicle_emissive_layer") {
        return Ok(vec![g]);
    }
    let tail: Vec<bool> = match g.vertices.colors.first() {
        Some(Some(c)) if c.shape[1] == 4 => (0..g.vertices.count())
            .map(|i| V_TAIL_LAMPS.contains(&c.get_int(4 * i + 3)))
            .collect(),
        _ => return Ok(vec![g]),
    };
    let mask = tri_all(&tris(&g.indices), &tail);
    if !mask.contains(&true) {
        return Ok(vec![g]);
    }
    let mut out = vec![];
    let mut lamp = split_off(g, &mask, &mut out);
    // The lamp number in the vertex alpha would make the strip almost invisible.
    lamp.vertices.colors.clear();
    repair_shared_atlas_uv(&mut lamp.vertices, material(sh))?;
    report.add(
        "approximation",
        "materials",
        format!("{} tail lamp triangles have no light joint and always glow", lamp.indices.size() / 3),
    );
    out.push(lamp);
    Ok(out)
}

/// Separate rear light faces and translucent covers from shared materials.
pub fn split_rear_emitter(
    g: Geometry,
    bones: &[Bone],
    shaders: &mut Vec<Shader>,
    registry: &ShaderRegistry,
    variants: &mut Variants,
    report: &mut ConversionReport,
) -> Result<Vec<Geometry>, String> {
    let sh = &shaders[g.shader_index as usize];
    let v = &g.vertices;
    let palette = g.bone_palette.clone().unwrap_or_default();
    let atlas = sh.extras.get("supplied_lamp_atlas").is_some();
    let strength = sh
        .extras
        .get("lamp_specular_strength")
        .and_then(Value::as_f64);
    let textured = atlas || strength.is_some();
    let fallback = v_shader(sh).starts_with("vehicle_lightsemissive")
        && sh.name.as_deref() == Some("standard_vehicle_emissive_layer")
        && registry.contains("standard_vehicle_2lyr_reflector");
    if !(textured || fallback)
        || palette.is_empty()
        || v.blend_indices.is_none()
        || v.blend_weights.is_none()
    {
        return Ok(vec![g]);
    }
    let rear: Vec<bool> = palette
        .iter()
        .map(|&b| {
            let name = bones[b as usize].name.to_ascii_lowercase();
            lower_starts(&name, &["taillight_", "brakelight_", "reversinglight_"])
                || (textured
                    && matches!(
                        name.as_str(),
                        "indicator_lr"
                            | "indicator_rr"
                            | "breaklight_l"
                            | "breaklight_r"
                            | "reversingslight_l"
                            | "reversingslight_r"
                    ))
        })
        .collect();
    let (ids, mx) = dominant(v);
    let vm: Vec<bool> = ids
        .iter()
        .zip(&mx)
        .map(|(&i, &m)| rear[i] && m == 255)
        .collect();
    let mask = tri_all(&tris(&g.indices), &vm);
    if !mask.iter().any(|&m| m) {
        return Ok(vec![g]);
    }
    let count = mask.iter().filter(|&&m| m).count();
    let mut out = vec![];
    let si = g.shader_index;
    let mut lamp = split_off(g, &mask, &mut out);
    if variant_of(variants, si).is_none() {
        let sh = &shaders[si as usize];
        let variant = if textured {
            textured_rear_material(sh, strength)?
        } else {
            reflector(sh, registry)?
        };
        variants.push((si, shaders.len() as i64));
        shaders.push(variant);
    }
    lamp.shader_index = variant_of(variants, si).unwrap();
    // V encodes lamp IDs in vertex alpha. VI's light shader expects
    // white modulation. Keep the texture alpha separate on the cover.
    lamp.vertices.colors = vec![];
    let note = if atlas {
        if repair_shared_atlas_uv(
            &mut lamp.vertices,
            material(&shaders[lamp.shader_index as usize]),
        )? {
            report.add("approximation", "materials", format!(
                "{count} rear emitter triangles use diffuse coordinates for the shared atlas (blank UV1)"
            ));
        }
        format!("{count} rear emitter triangles retain the supplied atlas on standard_vehicle_emissive_layer, bucket 0")
    } else if let Some(scale) = strength {
        format!("{count} rear lens triangles retain source alpha and specular strength {scale:.3}")
    } else {
        format!("{count} rear emitter triangles use standard_vehicle_2lyr_reflector with native vertex defaults")
    };
    report.add("approximation", "materials", note);
    out.push(lamp);
    Ok(out)
}

/// Python `split_rear_emitters` (eager).
pub fn split_rear_emitters(
    geometries: Vec<Geometry>,
    bones: &[Bone],
    shaders: &mut Vec<Shader>,
    registry: &ShaderRegistry,
    variants: &mut Variants,
    report: &mut ConversionReport,
) -> Result<Vec<Geometry>, String> {
    let mut out = vec![];
    for g in geometries {
        out.extend(split_rear_emitter(
            g, bones, shaders, registry, variants, report,
        )?);
    }
    Ok(out)
}

type Box3 = ([f32; 3], [f32; 3]);

/// Python `_tail_boxes`: each rear emitter's model-space box (float32), grown by 10 cm.
fn _tail_boxes(geometries: &[Geometry], bones: &[Bone], shaders: &[Shader]) -> Vec<Box3> {
    let mut bounds: Vec<(i64, [f32; 3], [f32; 3])> = vec![];
    for g in geometries {
        if !v_shader(&shaders[g.shader_index as usize]).starts_with("vehicle_lightsemissive") {
            continue;
        }
        let v = &g.vertices;
        let palette = match &g.bone_palette {
            Some(p) if !p.is_empty() => p,
            _ => continue,
        };
        if v.blend_indices.is_none() || v.blend_weights.is_none() {
            continue;
        }
        let (ids, _) = dominant(v);
        let mut ks = ids.clone();
        ks.sort_unstable();
        ks.dedup();
        let t = tris(&g.indices);
        let pos = rows3_f32(&v.positions);
        for k in ks {
            let bone = palette[k];
            if !bones[bone as usize]
                .name
                .to_lowercase()
                .starts_with("taillight_")
            {
                continue;
            }
            let faces: Vec<&[usize; 3]> = t
                .iter()
                .filter(|f| f.iter().all(|&i| ids[i] == k))
                .collect();
            if faces.is_empty() {
                continue;
            }
            let mut lo = [f32::INFINITY; 3];
            let mut hi = [f32::NEG_INFINITY; 3];
            let mut first = true;
            for f in &faces {
                for &i in f.iter() {
                    for c in 0..3 {
                        // p.min(0)/p.max(0) over the unique vertices (order-independent)
                        if first {
                            lo[c] = pos[i][c];
                            hi[c] = pos[i][c];
                        } else {
                            lo[c] = lo[c].min(pos[i][c]);
                            hi[c] = hi[c].max(pos[i][c]);
                        }
                    }
                    first = false;
                }
            }
            if let Some(e) = bounds.iter_mut().find(|e| e.0 == bone) {
                for c in 0..3 {
                    e.1[c] = e.1[c].min(lo[c]);
                    e.2[c] = e.2[c].max(hi[c]);
                }
            } else {
                bounds.push((bone, lo, hi));
            }
        }
    }
    bounds
        .into_iter()
        .filter(|(_, lo, hi)| hi[1] < 0.0 && hi[1] - lo[1] < 0.6f32)
        .map(|(_, lo, hi)| {
            (
                [lo[0] - 0.1f32, lo[1] - 0.1f32, lo[2] - 0.1f32],
                [hi[0] + 0.1f32, hi[1] + 0.1f32, hi[2] + 0.1f32],
            )
        })
        .collect()
}

// Stock rear lamps have two distinct surfaces. The reflector belongs to
// the lamp itself. The broad alpha surface uses its *_glass child and three
// packed vertex streams, unlike both ordinary glass and the tiny bulb mesh.
#[derive(Default)]
struct RearLamp {
    name: String,
    joint: i64,
    /// Source bone of the moving part that carries the lamp.
    part: usize,
    lo: [f32; 3],
    hi: [f32; 3],
    /// Triangles of the lamp itself.
    faces: Vec<Face>,
    /// Separate pane of its own size in front of the lamp, for example clear glass in a hole of a red cover.
    pane: Vec<Face>,
    /// Whether that pane sits in a hole of a larger cover.
    in_hole: bool,
}

/// Glass this close in front of a lamp shows the unlit lamp itself. It is no cover.
const CLOSE: f32 = 0.003;
/// Share of a lamp that such glass covers at least. Less is the frame around it.
const CLOSE_COVER: f64 = 0.5;
/// How far a lamp may lie behind its cover.
const COVER_DEPTH: f32 = 0.1;
/// A pane belongs to a lamp when their edges are this close.
const PANE_FIT: f32 = 0.015;
/// Share of a lamp that its pane covers at least.
const PANE_COVER: f64 = 2. / 3.;
/// Share of a pane that other glass may cover at its edges. More than that means a layer behind a closed cover.
const PANE_OVERLAP: f64 = 1. / 3.;
/// Thickness of the layer in which glass counts as part of a pane.
const PANE_SKIN: f64 = 0.0005;
/// Slopes of the view on the rear of a car: level, and slightly down from the height of the game's camera.
const VIEWS: [f64; 2] = [0., 0.15];
/// Slack around a lamp for glass that belongs to it.
const LAMP_MARGIN: f32 = 0.025;
/// Reach of the cover of a whole lamp cluster around its tail lamp. Covers wrap around the corner of the car.
const CLUSTER_MARGIN: f32 = 0.08;
/// Covers of lamps stay this close to a lamp, seen from the rear. Fog lamps, windows and roofs reach further away.
const COVER_REACH: f32 = 0.12;
/// The same along the length of the car. Covers wrap around its corners.
const COVER_WRAP: f32 = 0.4;
/// Size of the glass pieces in front of lamps. The thinnest lamp strips are about this high.
const PIECE: f32 = 0.012;
/// The same along the outline of a lamp, where the colour of the glass changes.
const EDGE_PIECE: f32 = 0.004;

impl RearLamp {
    fn colors(&self) -> [[u8; 4]; 3] {
        // Banshee high-detail lens samples. Keep the per-function bytes
        // exact and use representative values for the varying mask channels.
        let (kind, tint, mask) = match self.name.as_str() {
            name if name.starts_with("indicator_") => (7, 10, 32),
            name if name.starts_with("reversinglight_") => (5, 2, 32),
            name if name.starts_with("taillight_") => (5, 14, 24),
            _ => (5, 14, 36), // brake, including the high-mounted stop light
        };
        [[63, 255, kind, 255], [tint, 0, 0, mask], [128, 0, 128, 0]]
    }

    fn fits_insert(&self, bounds: Box3) -> bool {
        // An entire separate insert can be skinned to the surrounding
        // assembly. Require both edges on all axes to match.
        (0..3).all(|k| self.fits(bounds, k))
    }

    fn fits(&self, bounds: Box3, axis: usize) -> bool {
        (self.lo[axis] - bounds.0[axis]).abs() < PANE_FIT && (self.hi[axis] - bounds.1[axis]).abs() < PANE_FIT
    }

    /// Whether glass of this extent is a pane of the lamp's size in front of it.
    fn fits_pane(&self, bounds: Box3) -> bool {
        self.fits(bounds, 0)
            && self.fits(bounds, 2)
            && bounds.0[1] > self.lo[1] - COVER_DEPTH
            && bounds.1[1] < self.hi[1] + PANE_FIT
    }

    /// Whether the lamp can be seen through glass at `p`. A lamp with its own pane is only seen through that. It is
    /// often a little larger than the hole, but the cover around the hole belongs to the lamps next to it.
    fn seen_through(&self, p: [f32; 3]) -> bool {
        self.pane.is_empty()
            || self.pane.iter().any(|f| depth(f, p, 0.).is_some_and(|d| d.abs() <= COVER_DEPTH))
    }

    fn contains(&self, p: [f32; 3], margin: f32) -> bool {
        (0..3).all(|k| (self.lo[k] - margin..=self.hi[k] + margin).contains(&p[k]))
    }

    /// Whether a cover of this lamp can reach `p`.
    fn within_reach(&self, p: [f32; 3]) -> bool {
        let reach = [COVER_REACH, COVER_WRAP, COVER_REACH];
        (0..3).all(|k| (self.lo[k] - reach[k]..=self.hi[k] + reach[k]).contains(&p[k]))
    }

    fn holds(&self, face: &[[f32; 3]; 3], margin: f32) -> bool {
        face.iter().all(|&p| self.contains(p, margin))
    }

    fn is_tail(&self) -> bool {
        self.name.starts_with("taillight_")
    }

    /// Whether a glass triangle lies right on the lamp.
    fn touches(&self, face: &[[f32; 3]; 3]) -> bool {
        let points = samples(face);
        let close = |p: &&[f32; 3]| self.depth_behind(**p, VIEWS[0]).is_some_and(|d| d <= CLOSE);
        2 * points.iter().filter(close).count() >= points.len()
    }

    /// Distance from `p` to the lamp for somebody who looks at the rear of the car.
    fn depth_behind(&self, p: [f32; 3], view: f64) -> Option<f32> {
        self.faces.iter().filter_map(|f| depth(f, p, view)).filter(|d| (0. ..=COVER_DEPTH).contains(d)).reduce(f32::min)
    }
}

/// Distance from `p` to a triangle along the length of the car, with a view that falls by `view` per metre.
fn depth(face: &Face, p: [f32; 3], view: f64) -> Option<f32> {
    let p = p.map(f64::from);
    let [a, b, c] = &face.map(|[x, y, z]| [x, y, z + view * (y - p[1])]);
    let cross = |u: &[f64; 3], v: &[f64; 3], x: f64, z: f64| (v[0] - u[0]) * (z - u[2]) - (v[2] - u[2]) * (x - u[0]);
    let area = cross(a, b, c[0], c[2]);
    if area.abs() < 1e-12 {
        return None;
    }
    let (u, v) = (cross(b, c, p[0], p[2]) / area, cross(c, a, p[0], p[2]) / area);
    let w = 1. - u - v;
    (u >= 0. && v >= 0. && w >= 0.).then_some((u * a[1] + v * b[1] + w * c[1] - p[1]) as f32)
}

/// Share of a surface that has the other one within `reach` before or behind it, seen from the rear.
pub(crate) fn overlap<'a>(faces: &[Face], other: impl Iterator<Item = &'a Face> + Clone, reach: f32) -> f64 {
    let (mut hidden, mut total) = (0., 0.);
    for f in faces {
        let side = |i: usize, k: usize| f[i][k] - f[0][k];
        let area = (side(1, 0) * side(2, 2) - side(1, 2) * side(2, 0)).abs();
        let points = samples(&f.map(|p| p.map(|x| x as f32)));
        let covered = |p: &&[f32; 3]| other.clone().any(|o| depth(o, **p, 0.).is_some_and(|d| d.abs() <= reach));
        hidden += area * points.iter().filter(covered).count() as f64 / points.len() as f64;
        total += area;
    }
    if total > 0. { hidden / total } else { 0. }
}

/// Whether `p` is on a triangle. This also finds the rim of a pane, which cannot be seen from behind.
fn lies_on(face: &Face, p: [f32; 3]) -> bool {
    let from = |o: [f64; 3], q: [f64; 3]| [0, 1, 2].map(|k| q[k] - o[k]);
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (a, b, q) = (from(face[0], face[1]), from(face[0], face[2]), from(face[0], p.map(f64::from)));
    let (aa, ab, bb, aq, bq) = (dot(a, a), dot(a, b), dot(b, b), dot(a, q), dot(b, q));
    let area = aa * bb - ab * ab;
    if area < 1e-18 {
        return false;
    }
    let (u, v) = ((bb * aq - ab * bq) / area, (aa * bq - ab * aq) / area);
    let off = [0, 1, 2].map(|k| q[k] - u * a[k] - v * b[k]);
    u >= 0. && v >= 0. && u + v <= 1. && dot(off, off) < PANE_SKIN * PANE_SKIN
}

/// The centre of a triangle and the points halfway to its corners.
fn samples(face: &[[f32; 3]; 3]) -> [[f32; 3]; 4] {
    let centre = [0, 1, 2].map(|k| (face[0][k] + face[1][k] + face[2][k]) / 3.);
    let half = |p: [f32; 3]| [0, 1, 2].map(|k| (p[k] + centre[k]) / 2.);
    [centre, half(face[0]), half(face[1]), half(face[2])]
}

#[derive(Default)]
pub(super) struct RearLenses<'a> {
    lamps: Vec<RearLamp>,
    /// (source shader, colour of see-through glass) -> lens shader
    variants: Vec<((i64, Option<[u8; 3]>), i64)>,
    glass: LensGlass<'a>,
}

impl<'a> RearLenses<'a> {
    pub(super) fn new(d: &ir::Drawable, source: &[Bone], target: &[Bone], glass: LensGlass<'a>) -> Self {
        let mut result = Self { glass, ..Default::default() };
        let mut emitters = emitter_faces(d, source);
        for (name, lo, hi) in rear_lamp_bounds(d, source) {
            let glass = format!("{name}_glass");
            let Some(joint) = target.iter().position(|b| {
                b.name.eq_ignore_ascii_case(&glass)
                    && target
                        .get(b.parent as usize)
                        .is_some_and(|p| p.name.eq_ignore_ascii_case(&name))
            }) else {
                continue;
            };
            let Some(own) = source.iter().position(|b| b.name.eq_ignore_ascii_case(&name)) else {
                continue;
            };
            result.lamps.push(RearLamp {
                faces: emitters.iter_mut().find(|(n, _)| *n == name).map(|(_, f)| std::mem::take(f)).unwrap_or_default(),
                name,
                joint: joint as i64,
                part: carrier(source, own),
                lo,
                hi,
                pane: vec![],
                in_hole: false,
            });
        }
        let mut glass = vec![];
        for (bone, faces) in rigid_faces(d, source, "vehicle_vehglass") {
            let Some(bone) = source.iter().position(|b| b.name.eq_ignore_ascii_case(&bone)) else { continue };
            let faces: Vec<_> = faces.iter().map(|f| f.map(|p| p.map(|x| x as f32))).collect();
            let part = carrier(source, bone);
            glass.extend(recovery::islands(&faces).into_iter().map(|piece| (part, piece)));
        }
        result.find_panes(&glass);
        result
    }

    /// Finds the switched lamps that have their own pane in a hole of the cover. `glass` has the connected pieces of
    /// glass and the moving parts they are on.
    fn find_panes(&mut self, glass: &[(usize, Vec<[[f32; 3]; 3]>)]) {
        let glass: Vec<(usize, Box3, Vec<Face>)> = glass
            .iter()
            .map(|(part, piece)| {
                let edge = |pick: fn(f32, f32) -> f32, from: f32| {
                    [0, 1, 2].map(|k| piece.iter().flatten().map(|p| p[k]).fold(from, pick))
                };
                let bounds = (edge(f32::min, f32::INFINITY), edge(f32::max, f32::NEG_INFINITY));
                (*part, bounds, piece.iter().map(|f| f.map(|p| p.map(f64::from))).collect())
            })
            .collect();
        for lamp in self.lamps.iter_mut().filter(|l| !l.is_tail()) {
            let (panes, covers): (Vec<_>, Vec<_>) = glass.iter().filter(|g| g.0 == lamp.part).partition(|g| {
                lamp.fits_pane(g.1) && overlap(&lamp.faces, g.2.iter(), COVER_DEPTH) >= PANE_COVER
            });
            let pane: Vec<Face> = panes.into_iter().flat_map(|g| g.2.iter().copied()).collect();
            if overlap(&pane, covers.iter().flat_map(|g| &g.2), COVER_DEPTH) <= PANE_OVERLAP {
                let around = |b: &Box3| {
                    [0, 2].iter().all(|&k| b.0[k] <= lamp.lo[k] && b.1[k] >= lamp.hi[k])
                        && b.0[1] - COVER_DEPTH < lamp.hi[1]
                        && b.1[1] + COVER_DEPTH > lamp.lo[1]
                };
                lamp.in_hole = !pane.is_empty() && covers.iter().any(|g| around(&g.1));
                lamp.pane = pane;
            }
        }
    }

    /// Whether a connected piece of glass on moving part `part` covers lamps. Authors use any bone for covers and for
    /// windows, so only the place of the glass tells them apart.
    fn is_cover(&self, piece: &[[[f32; 3]; 3]], part: usize) -> bool {
        piece.iter().flatten().all(|&p| self.lamps.iter().any(|l| l.part == part && l.within_reach(p)))
    }

    /// Marks the triangles that may become the glass of a lamp: everything skinned to a lamp, and covers on other bones.
    /// Windows, body paint, badges on trim and blended triangles stay as they are.
    fn cover_faces(&self, g: &Geometry, palette: &[i64], bones: &[Bone], glass: bool) -> Vec<bool> {
        let (ids, weights) = dominant(&g.vertices);
        let pos = rows3_f32(&g.vertices.positions);
        let faces = tris(&g.indices);
        let mut covers = vec![false; faces.len()];
        for (slot, &bone) in palette.iter().enumerate() {
            let group: Vec<usize> = (0..faces.len())
                .filter(|&i| faces[i].iter().all(|&j| ids[j] == slot && weights[j] == 255))
                .collect();
            if self.lamps.iter().any(|l| l.name.eq_ignore_ascii_case(&bones[bone as usize].name)) {
                group.iter().for_each(|&i| covers[i] = true);
            } else if glass {
                let part = carrier(bones, bone as usize);
                let shape: Vec<_> = group.iter().map(|&i| faces[i].map(|j| pos[j])).collect();
                for island in recovery::island_indices(&shape) {
                    let piece: Vec<_> = island.iter().map(|&i| shape[i]).collect();
                    if self.is_cover(&piece, part) {
                        island.iter().for_each(|&i| covers[group[i]] = true);
                    }
                }
            }
        }
        covers
    }

    fn cluster(&self, face: &[[f32; 3]; 3], part: usize, margin: f32) -> Option<usize> {
        self.lamps.iter().position(|l| l.part == part && l.is_tail() && l.holds(face, margin))
    }

    /// Whether a triangle of a cover may lie in front of a switched lamp and of something else.
    fn needs_cut(&self, face: &[[f32; 3]; 3], part: usize) -> bool {
        self.lamps.iter().any(|l| {
            let near = |k: usize, reach: f32| {
                face.iter().any(|p| p[k] >= l.lo[k] - reach) && face.iter().any(|p| p[k] <= l.hi[k])
            };
            l.part == part && !l.is_tail() && near(0, 0.) && near(1, COVER_DEPTH) && near(2, 0.)
        })
    }

    /// Whether the outline of a switched lamp runs behind a glass triangle.
    fn on_outline(&self, face: &[[f32; 3]; 3], part: usize) -> bool {
        let points = samples(face);
        self.needs_cut(face, part)
            && self.lamps.iter().filter(|l| l.part == part && !l.is_tail()).any(|l| {
                let behind = |p: &[f32; 3]| l.seen_through(*p) && l.depth_behind(*p, VIEWS[0]).is_some();
                let count = face.iter().chain(&points).filter(|p| behind(p)).count();
                count > 0 && count < face.len() + points.len()
            })
    }

    /// The lamp that a triangle of a cover on moving part `part` belongs to: the one behind it, else the tail lamp.
    ///
    /// Stock cars give the glass in front of each lamp to that lamp, so that it lights up together with it. GTA V
    /// authors often use one cover for a whole cluster, on any bone. `authored` is the lamp it is skinned to.
    fn owner(&self, face: &[[f32; 3]; 3], part: usize, authored: Option<usize>) -> Option<usize> {
        let lamps = || self.lamps.iter().enumerate().filter(|(_, l)| l.part == part);
        let cluster = self.cluster(face, part, CLUSTER_MARGIN);
        // Tail strips glow by themselves. The other lamps behind the same glass need it more.
        let points = samples(face);
        if let Some((i, _)) = lamps().find(|(_, l)| l.pane.iter().any(|f| lies_on(f, points[0]))) {
            return Some(i);
        }
        let behind = lamps()
            .filter(|(_, l)| !l.is_tail() && l.seen_through(points[0]))
            .filter_map(|(i, l)| {
                let depths: Vec<f32> = VIEWS
                    .iter()
                    .flat_map(|&view| points.iter().filter_map(move |&p| l.depth_behind(p, view)))
                    .collect();
                let mean = depths.iter().sum::<f32>() / depths.len().max(1) as f32;
                // Lamp strips can be thinner than a piece of glass, so a quarter is enough.
                (4 * depths.len() >= VIEWS.len() * points.len()).then_some((i, depths.len(), mean))
            })
            .min_by(|a, b| b.1.cmp(&a.1).then(a.2.total_cmp(&b.2)));
        if let Some((i, ..)) = behind {
            return Some(i);
        }
        if authored.is_some_and(|i| self.lamps[i].holds(face, LAMP_MARGIN)) {
            return authored;
        }
        self.cluster(face, part, LAMP_MARGIN)
            .or(cluster)
            .or(authored)
            .or_else(|| lamps().find(|(_, l)| l.holds(face, LAMP_MARGIN)).map(|(i, _)| i))
    }

    /// The see-through glass made for the lenses.
    pub(super) fn into_textures(self) -> Vec<ir::Texture> {
        self.glass.into_textures()
    }

    /// Splits the glass of a lamp by the look it needs: its own picture (None), or see-through glass of a colour. That is
    /// for solid pictures right on the lamp, and for a pane in a hole of the cover that has no picture.
    fn looks(
        &mut self,
        lamp: usize,
        lens: Geometry,
        picture: Option<&str>,
    ) -> Vec<(Geometry, Option<[u8; 3]>)> {
        let own = &self.lamps[lamp];
        let Some(picture) = picture else {
            return vec![(lens, own.in_hole.then_some(SHARED_GLASS))];
        };
        let v = &lens.vertices;
        let Some(Some(uv)) = v.uvs.first().filter(|u| u.as_ref().is_some_and(|u| u.shape.get(1) == Some(&2))) else {
            return vec![(lens, None)];
        };
        let (pos, uv, faces) = (rows3_f32(&v.positions), uv.to_f32(), tris(&lens.indices));
        let close: Vec<bool> = faces.iter().map(|f| own.touches(&f.map(|i| pos[i]))).collect();
        let on: Vec<_> = faces.iter().zip(&close).filter(|(_, close)| **close).map(|(f, _)| *f).collect();
        let surface: Vec<Face> = on.iter().map(|f| f.map(|i| pos[i].map(f64::from))).collect();
        if on.is_empty() || overlap(&own.faces, surface.iter(), CLOSE) < CLOSE_COVER {
            return vec![(lens, None)];
        }
        let middle = |f: &[usize; 3]| [0, 1].map(|k| f.iter().map(|&i| uv[2 * i + k]).sum::<f32>() / 3.);
        let places: Vec<_> = on.iter().map(|f| (middle(f), area(f.map(|i| pos[i])))).collect();
        let Some(colour) = self.glass.solid_colour(picture, &places) else { return vec![(lens, None)] };
        let mut rest = vec![];
        let solid = split_off(lens, &close, &mut rest);
        rest.into_iter().map(|g| (g, None)).chain([(solid, Some(colour))]).collect()
    }

    /// The shader of a lens made from the glass shader `si`.
    fn lens_shader(
        &mut self,
        si: i64,
        colour: Option<[u8; 3]>,
        shaders: &mut Vec<Shader>,
        registry: &ShaderRegistry,
    ) -> Result<i64, String> {
        if let Some((_, index)) = self.variants.iter().find(|(key, _)| *key == (si, colour)) {
            return Ok(*index);
        }
        let sh = &shaders[si as usize];
        let mut lens = if sh.name.as_deref() == Some("standard_vehicle_alpha") {
            sh.clone()
        } else {
            _lens_material(sh, registry, own_picture(sh)?.is_some())?
        };
        let mat = lens.material.as_deref_mut().ok_or("missing rear lens material")?;
        set_lens_values(mat)?;
        if let Some(colour) = colour {
            self.glass.apply(mat, colour)?;
        }
        shaders.push(lens);
        self.variants.push(((si, colour), shaders.len() as i64 - 1));
        Ok(shaders.len() as i64 - 1)
    }

    pub(super) fn bind(
        &mut self,
        g: Geometry,
        bones: &[Bone],
        shaders: &mut Vec<Shader>,
        registry: &ShaderRegistry,
        report: &mut ConversionReport,
    ) -> Result<Vec<(Geometry, Option<i64>)>, String> {
        let si = g.shader_index;
        let sh = &shaders[si as usize];
        let glass = v_shader(sh) == "vehicle_vehglass";
        let alpha = sh.name.as_deref() == Some("standard_vehicle_alpha");
        let v = &g.vertices;
        if self.lamps.is_empty()
            || !(glass
                || (alpha
                    && matches!(
                        v_shader(sh),
                        "vehicle_badges" | "vehicle_decal" | "vehicle_decal2"
                    )))
            || v.blend_indices.is_none()
            || v.blend_weights.is_none()
            || g.bone_palette.as_ref().is_none_or(Vec::is_empty)
        {
            return Ok(vec![(g, None)]);
        }
        let palette = g.bone_palette.clone().unwrap();
        let covers = self.cover_faces(&g, &palette, bones, glass);
        let parts: Vec<usize> = palette.iter().map(|&bone| carrier(bones, bone as usize)).collect();
        let (g, covers) = lens_cut::cut(g, PIECE, covers, |slot, face| self.needs_cut(face, parts[slot]));
        let (g, covers) = lens_cut::cut(g, EDGE_PIECE, covers, |slot, face| self.on_outline(face, parts[slot]));
        let v = &g.vertices;
        let (ids, weights) = dominant(v);
        let pos = rows3_f32(&v.positions);
        let faces = tris(&g.indices);
        let mut owners = vec![None; faces.len()];
        for (slot, &bone) in palette.iter().enumerate() {
            let name = bones[bone as usize].name.to_ascii_lowercase();
            let explicit = self.lamps.iter().position(|l| l.name == name);
            let part = carrier(bones, bone as usize);
            let mut group = vec![];
            let mut lo = [f32::INFINITY; 3];
            let mut hi = [f32::NEG_INFINITY; 3];
            for (i, face) in faces.iter().enumerate() {
                if !covers[i]
                    || !face.iter().all(|&j| ids[j] == slot && weights[j] == 255 && pos[j][1] < 0.)
                {
                    continue;
                }
                group.push(i);
                for &j in face {
                    for k in 0..3 {
                        lo[k] = lo[k].min(pos[j][k]);
                        hi[k] = hi[k].max(pos[j][k]);
                    }
                }
            }
            if group.is_empty() {
                continue;
            }
            let mut inserts = self
                .lamps
                .iter()
                .enumerate()
                .filter(|(_, l)| l.part == part && l.fits_insert((lo, hi)));
            let insert = match (inserts.next(), inserts.next()) {
                (Some((i, _)), None) if explicit.is_some_and(|j| self.lamps[j].is_tail()) => Some(i),
                _ => None,
            };
            for i in group {
                owners[i] = insert.or_else(|| self.owner(&faces[i].map(|j| pos[j]), part, explicit));
            }
        }
        if owners.iter().all(Option::is_none) {
            return Ok(vec![(g, None)]);
        }
        let picture = own_picture(sh)?;
        let clear = !alpha && picture.is_none();
        let mut draws = Vec::new();
        if owners.iter().any(Option::is_none) {
            draws.push((
                _subset(&g, &owners.iter().map(Option::is_none).collect::<Vec<_>>()),
                None,
            ));
        }
        for i in 0..self.lamps.len() {
            let mask: Vec<_> = owners.iter().map(|&x| x == Some(i)).collect();
            if !mask.contains(&true) {
                continue;
            }
            for (mut lens, colour) in self.looks(i, _subset(&g, &mask), picture.as_deref().filter(|_| !clear)) {
                lens.shader_index = self.lens_shader(si, colour, shaders, registry)?;
                if clear {
                    clear_lens(&mut lens);
                }
                let lamp = &self.lamps[i];
                let n = lens.vertices.count();
                lens.vertices.colors = lamp
                    .colors()
                    .iter()
                    .map(|c| Some(NdArray::from_u8(vec![n, 4], &c.repeat(n))))
                    .collect();
                let look = if colour.is_some() { "see-through " } else { "" };
                report.add(
                    "approximation",
                    "materials",
                    format!(
                        "{} {look}rear lens triangles bound to {}_glass with native lamp channels",
                        lens.indices.size() / 3,
                        lamp.name
                    ),
                );
                draws.push((lens, Some(lamp.joint)));
            }
        }
        Ok(draws)
    }
}

/// State of Python `split_lenses` computed when the generator starts.
pub struct SplitLenses {
    boxes: Vec<Box3>,
    emissive: HashSet<String>,
    lamp_y: Vec<f32>,
}

impl SplitLenses {
    pub fn new(
        geometries: &[Geometry],
        bones: &[Bone],
        shaders: &[Shader],
    ) -> Result<SplitLenses, String> {
        let boxes = _tail_boxes(geometries, bones, shaders);
        let mut emissive = HashSet::new();
        for s in shaders {
            if v_shader(s).starts_with("vehicle_lightsemissive")
                && material(s).schema.name.as_deref() == Some("standard_vehicle_emissive_layer")
            {
                if let Some(t) = source_texture(_diffuse(s)?) {
                    emissive.insert(t);
                }
            }
        }
        let mut lamp_y = vec![];
        for b in bones {
            if !lower_starts(&b.name, &["taillight_", "brakelight_"]) {
                continue;
            }
            let ib = match &b.inverse_bind {
                Some(m) => m.as_f64_vec(),
                None => continue,
            };
            // np.allclose(ib[:3, :3], eye(3), atol=1e-5)
            let close = (0..3).all(|r| {
                (0..3).all(|c| {
                    let e = if r == c { 1.0 } else { 0.0 };
                    (ib[4 * r + c] - e).abs() <= 1e-5 + 1e-5 * f64::abs(e)
                })
            });
            if close {
                lamp_y.push(-ib[4 + 3] as f32);
            }
        }
        Ok(SplitLenses {
            boxes,
            emissive,
            lamp_y,
        })
    }

    /// One geometry of Python `split_lenses` (yields 1 or 2 geometries).
    pub fn apply(
        &self,
        g: Geometry,
        bones: &[Bone],
        shaders: &mut Vec<Shader>,
        registry: &ShaderRegistry,
        variants: &mut Variants,
        report: &mut ConversionReport,
    ) -> Result<Vec<Geometry>, String> {
        let sh = &shaders[g.shader_index as usize];
        let v = &g.vertices;
        let palette = g.bone_palette.clone().unwrap_or_default();
        if v_shader(sh) != "vehicle_vehglass"
            || material(sh).schema.name.as_deref() != Some("standard_vehicle_glass")
            || palette.is_empty()
            || v.blend_indices.is_none()
            || v.blend_weights.is_none()
        {
            return Ok(vec![g]);
        }
        let (ids, _) = dominant(v);
        let names: Vec<String> = palette
            .iter()
            .map(|&b| bones[b as usize].name.to_lowercase())
            .collect();
        // Shared window materials also cover light bars. Isolate only uncolored
        // covers with missing generic glass, never the windows or lamp emitters.
        if sh.extras.get("missing_generic_glass").is_some() {
            if let Some(Some(c)) = v.colors.first() {
                let vm: Vec<_> = ids
                    .iter()
                    .enumerate()
                    .map(|(i, &slot)| {
                        siren_cover(&names[slot])
                            && c.shape[1] == 4
                            && (0..4).all(|j| c.get_int(4 * i + j) == 255)
                    })
                    .collect();
                let mask = tri_all(&tris(&g.indices), &vm);
                let count = mask.iter().filter(|&&x| x).count();
                if count > 0 {
                    // Negative keys keep these distinct from rear lens variants.
                    let key = -1 - g.shader_index;
                    let mut rest = vec![];
                    let mut cover = split_off(g, &mask, &mut rest);
                    if variant_of(variants, key).is_none() {
                        let mut mat = material(sh).clone();
                        mat.set_value(
                            "TintOverride",
                            &[0.02, 0.16, 1.0, 0.0],
                            "fallback blue siren lens",
                        )?;
                        variants.push((key, shaders.len() as i64));
                        shaders.push(shader_from_material(mat, 1, "siren_lens"));
                    }
                    cover.shader_index = variant_of(variants, key).unwrap();
                    report.add("approximation", "materials", format!("{count} siren cover triangles use fallback blue tint (missing generic glass)"));
                    let mut out = vec![cover];
                    for part in rest {
                        out.extend(self.apply(part, bones, shaders, registry, variants, report)?);
                    }
                    return Ok(out);
                }
            }
        }
        let tex = match source_texture(_diffuse(sh)?) {
            Some(t) => t,
            None => return Ok(vec![g]),
        };
        let tail: Vec<bool> = names
            .iter()
            .map(|n| n.starts_with("taillight_") || n.starts_with("brakelight_"))
            .collect();
        let shared = self.emissive.contains(&tex) || ids.iter().any(|&i| tail[i]);
        // The rear window of a hatchback is on the boot too, so there the glass must use the texture of the lamps.
        let lamp_texture = self.emissive.contains(&tex);
        let body: Vec<bool> = names
            .iter()
            .map(|n| {
                n.starts_with("misc_") || n.starts_with("bumper_r") || n.starts_with("bodyshell")
                    || (lamp_texture && n == "boot")
            })
            .collect();
        let pos = rows3_f32(&v.positions);
        let n = v.count();
        let mut near = vec![false; n];
        if shared {
            for &depth in &self.lamp_y {
                for i in 0..n {
                    near[i] |= (pos[i][1] - depth).abs() < 0.35f32;
                }
            }
        }
        let t = tris(&g.indices);
        let vm: Vec<bool> = (0..n)
            .map(|i| (tail[ids[i]] || (near[i] && body[ids[i]])) && pos[i][1] < 0.0)
            .collect();
        let mut mask = tri_all(&t, &vm);
        if !shared {
            if let Some(Some(c0)) = v.colors.first() {
                let k = c0.shape[1];
                let eligible: Vec<bool> = (0..n)
                    .map(|i| body[ids[i]] && pos[i][1] < 0.0 && c0.get_int(i * k + 3) == 0)
                    .collect();
                for (lo, hi) in &self.boxes {
                    let inside: Vec<bool> = (0..n)
                        .map(|i| {
                            eligible[i] && (0..3).all(|c| pos[i][c] >= lo[c] && pos[i][c] <= hi[c])
                        })
                        .collect();
                    for (m, x) in mask.iter_mut().zip(tri_all(&t, &inside)) {
                        *m |= x;
                    }
                }
            }
        }
        if !mask.iter().any(|&m| m) {
            return Ok(vec![g]);
        }
        let count = mask.iter().filter(|&&m| m).count();
        let si = g.shader_index;
        let mut out = vec![];
        let mut lens = split_off(g, &mask, &mut out);
        if variant_of(variants, si).is_none() {
            variants.push((si, shaders.len() as i64));
            let sh = &shaders[si as usize];
            let s = _lens_material(sh, registry, own_picture(sh)?.is_some())?;
            shaders.push(s);
        }
        lens.shader_index = variant_of(variants, si).unwrap();
        lens.vertices.colors = vec![];
        report.add(
            "approximation",
            "materials",
            format!("{tex}: {count} rear lamp triangles use standard_vehicle_alpha and native lamp vertex colors"),
        );
        out.push(lens);
        Ok(out)
    }
}

fn siren_cover(name: &str) -> bool {
    name.strip_prefix("siren_glass")
        .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
}

#[test]
fn siren_cover_excludes_emitters_and_windows() {
    assert!(siren_cover("siren_glass4"));
    for name in ["siren1", "window_lf", "siren_glass", "siren_glass1_mount"] {
        assert!(!siren_cover(name));
    }
}

/// Python `split_lenses` (eager).
pub fn split_lenses(
    geometries: Vec<Geometry>,
    bones: &[Bone],
    shaders: &mut Vec<Shader>,
    registry: &ShaderRegistry,
    variants: &mut Variants,
    report: &mut ConversionReport,
) -> Result<Vec<Geometry>, String> {
    let st = SplitLenses::new(&geometries, bones, shaders)?;
    let mut out = vec![];
    for g in geometries {
        out.extend(st.apply(g, bones, shaders, registry, variants, report)?);
    }
    Ok(out)
}

#[allow(dead_code)]
fn _uses(_: ir::Model, _: Value) {}

#[cfg(test)]
mod rear_tests {
    use super::*;

    fn mapped(
        reg: &ShaderRegistry,
        source: &Shader,
        target: &str,
        bucket: i64,
    ) -> Result<Shader, String> {
        let mut mat = reg.instantiate(target, Some(bucket))?;
        let mut texture = Dict::new();
        texture.set("source_texture", "fixture");
        let slot = mat.schema.param("DiffuseTex")?.slot.unwrap() as usize;
        mat.textures[slot] = Some(texture);
        let mut sh = shader_from_material(mat, bucket, source.name.as_deref().unwrap());
        record_lamp_inputs(
            source,
            sh.material.as_deref().unwrap(),
            Some(&HashSet::from(["fixture".to_owned()])),
            &mut sh.extras,
        )?;
        Ok(sh)
    }

    #[test]
    fn rear_cover_and_insert_get_distinct_lamp_channels_without_rebinding_trim(
    ) -> Result<(), String> {
        let reg = ShaderRegistry::load()?;
        let mut shaders = vec![mapped(
            &reg,
            &Shader {
                name: Some("vehicle_badges".into()),
                ..Default::default()
            },
            "standard_vehicle_alpha",
            1,
        )?];
        shaders[0].material.as_deref_mut().unwrap().set_value(
            "bumpiness",
            &[5.],
            "authored badge material",
        )?;
        let bones = [("taillight_l", -1), ("bodyshell", 0)].map(|(name, parent)| Bone {
            name: name.into(),
            parent,
            ..Default::default()
        });
        let mut lenses = RearLenses {
            lamps: vec![
                RearLamp {
                    name: "taillight_l".into(),
                    joint: 2,
                    part: 0,
                    lo: [-0.8, -2., 0.5],
                    hi: [-0.7, -2., 0.6],
                    ..Default::default()
                },
                RearLamp {
                    name: "reversinglight_l".into(),
                    joint: 3,
                    part: 0,
                    lo: [-0.3, -2., 0.5],
                    hi: [-0.2, -2., 0.6],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        for (left, joint, tint) in [(-0.8, 2, 14), (-0.3, 3, 2)] {
            let g = Geometry {
                bone_palette: Some(vec![0, 1]),
                indices: NdArray::from_u32(vec![2, 3], &[0, 1, 2, 3, 4, 5]),
                vertices: VertexData {
                    positions: NdArray::from_f32(
                        vec![6, 3],
                        &[
                            left, -2., 0.5, -0.2, -2., 0.5, -0.2, -2., 0.6, left, -2., 0.5, -0.2,
                            -2., 0.5, -0.2, -2., 0.6,
                        ],
                    ),
                    blend_weights: Some(NdArray::from_u8(vec![6, 1], &[255; 6])),
                    blend_indices: Some(NdArray::from_u8(vec![6, 1], &[0, 0, 0, 1, 1, 1])),
                    ..Default::default()
                },
                ..Default::default()
            };
            let parts = lenses.bind(g, &bones, &mut shaders, &reg, &mut Default::default())?;
            assert_eq!(parts.len(), 2);
            assert_eq!(parts[0].1, None);
            assert_eq!(parts[0].0.shader_index, 0);
            assert!(parts[0].0.vertices.colors.is_empty());
            let (lens, target) = &parts[1];
            assert_eq!(*target, Some(joint));
            // The cover on the lamp is cut, because it also reaches the lamp next to it.
            assert!(lens.indices.size() > 100);
            let n = lens.vertices.count();
            assert_eq!(lens.shader_index, 1);
            let c = &lens.vertices.colors;
            assert_eq!(c[0].as_ref().unwrap().data, [63, 255, 5, 255].repeat(n));
            assert_eq!(c[1].as_ref().unwrap().data[0], tint);
            assert_eq!(c[2].as_ref().unwrap().data, [128, 0, 128, 0].repeat(n));
        }
        assert_eq!(shaders.len(), 2);
        assert_eq!(
            source_texture(_diffuse(&shaders[1])?).as_deref(),
            Some("fixture")
        );
        assert_eq!(material(&shaders[1]).value("bumpiness")?, [0.01]);
        assert_eq!(material(&shaders[0]).value("bumpiness")?, [5.]);
        Ok(())
    }

    #[test]
    fn rear_glass_without_its_own_picture_becomes_a_clear_lens() -> Result<(), String> {
        let reg = ShaderRegistry::load()?;
        let bones = [Bone { name: "taillight_l".into(), parent: -1, ..Default::default() }];
        for (own, picture) in [(true, None), (false, Some(CLEAR_LENS.key64))] {
            let source = Shader { name: Some("vehicle_vehglass".into()), ..Default::default() };
            let mut glass = mapped(&reg, &source, "standard_vehicle_glass", 1)?;
            if !own {
                glass.material = Some(Box::new(reg.instantiate("standard_vehicle_glass", Some(1))?));
            }
            let mut shaders = vec![glass];
            let lamp = RearLamp {
                name: "taillight_l".into(),
                joint: 1,
                lo: [-0.8, -2., 0.5],
                hi: [-0.7, -2., 0.6],
                ..Default::default()
            };
            let mut lenses = RearLenses { lamps: vec![lamp], ..Default::default() };
            let authored = [0.45, 0.22, 0.5, 0.22, 0.5, 0.25];
            let g = Geometry {
                bone_palette: Some(vec![0]),
                indices: NdArray::from_u32(vec![1, 3], &[0, 1, 2]),
                vertices: VertexData {
                    positions: NdArray::from_f32(vec![3, 3], &[-0.8, -2., 0.5, -0.7, -2., 0.5, -0.7, -2., 0.6]),
                    uvs: vec![Some(NdArray::from_f32(vec![3, 2], &authored))],
                    blend_weights: Some(NdArray::from_u8(vec![3, 1], &[255; 3])),
                    blend_indices: Some(NdArray::from_u8(vec![3, 1], &[0; 3])),
                    ..Default::default()
                },
                ..Default::default()
            };
            let parts = lenses.bind(g, &bones, &mut shaders, &reg, &mut Default::default())?;
            let lens = &parts.iter().find(|(_, lamp)| lamp.is_some()).ok_or("the lamp has no lens")?.0;
            let shader = &shaders[lens.shader_index as usize];
            assert_eq!(shader.name.as_deref(), Some("standard_vehicle_alpha"));
            assert_eq!(_diffuse(shader)?.and_then(|d| d.get("key64")).and_then(|k| k.as_str()), picture);
            let uv = lens.vertices.uvs[0].as_ref().unwrap().to_f32();
            if own {
                assert!(uv.chunks(2).all(|p| p[0] >= 0.45 && p[1] >= 0.22));
            } else {
                assert!(uv.chunks(2).all(|p| p == CLEAR_LENS.spot));
            }
        }
        Ok(())
    }

    #[test]
    fn shared_atlas_keeps_front_draw_and_rear_colours() -> Result<(), String> {
        let reg = ShaderRegistry::load()?;
        let source = Shader {
            name: Some("vehicle_lightsemissive".into()),
            ..Default::default()
        };
        let mut shaders = vec![mapped(&reg, &source, "standard_vehicle_emissive_layer", 3)?];
        let bones = [
            "headlight_l",
            "indicator_lr",
            "brakelight_l",
            "reversinglight_r",
            "taillight_l_strip",
        ]
        .map(|s| Bone {
            name: s.into(),
            ..Default::default()
        });
        let g = Geometry {
            bone_palette: Some((0..5).collect()),
            indices: NdArray::from_u32(vec![5, 3], &(0..15).collect::<Vec<_>>()),
            vertices: VertexData {
                positions: NdArray::from_f32(vec![15, 3], &[0.; 45]),
                uvs: vec![
                    Some(NdArray::from_f32(vec![15, 2], &[0.7; 30])),
                    Some(NdArray::from_f32(vec![15, 2], &[f32::from_bits(1); 30])),
                ],
                blend_indices: Some(NdArray::from_u8(
                    vec![15, 1],
                    &(0..15).map(|i| i / 3).collect::<Vec<_>>(),
                )),
                blend_weights: Some(NdArray::from_u8(vec![15, 1], &[255; 15])),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut emitters = RearEmitters::default();
        let draws = emitters.split(g, &bones, &mut shaders, &reg, &mut Default::default())?;
        assert_eq!(draws.len(), 3);
        assert_eq!(draws[0].indices.size(), 3);
        assert_eq!(draws[0].shader_index, 0);
        assert_eq!(
            draws[0].vertices.uvs[1].as_ref().unwrap().to_f32()[0].to_bits(),
            1
        );
        assert_eq!(shaders[0].draw_bucket, 3);
        // Tail lamps burn with the lights. They keep the layered material.
        let tail = &draws[2];
        assert_eq!(dominant(&tail.vertices).0, [4; 3]);
        let layer = material(&shaders[tail.shader_index as usize]);
        assert_eq!(layer.schema.name.as_deref(), Some(LAYER_LAMP));
        assert_eq!(layer.value("emissivemultiplier")?, [3.]);
        assert_eq!(tail.vertices.uvs[1].as_ref().unwrap().to_f32(), [0.7; 6]);
        // Every other rear lamp has to wait for its joint, indicators and reverse inserts included.
        let strip = &draws[1];
        assert_eq!(strip.indices.size(), 9);
        assert_eq!(
            strip.vertices.blend_indices.as_ref().unwrap().data,
            [1, 1, 1, 2, 2, 2, 3, 3, 3]
        );
        // Their coordinates belong to the texture of the game's own lamps.
        assert!(strip.vertices.uvs.iter().flatten().all(|uv| uv.to_f32().iter().all(|&x| x != 0.7)));
        let lamp = material(&shaders[strip.shader_index as usize]);
        assert_eq!(lamp.schema.name.as_deref(), Some(ANIMATED_LAMP));
        assert_eq!((lamp.draw_bucket, lamp.value("emissivemultiplier")?), (0, vec![1.]));
        let vertices = crate::gta6::vertex_requirements::fill_missing(
            &strip.vertices,
            &strip.indices,
            lamp.schema.hash as u32,
            &mut Default::default(),
            "test",
            None,
        );
        assert_eq!(vertices.positions.shape, strip.vertices.positions.shape);
        // The dark GTA V texture stays out of the lamp. It looks like the game's own ones while it is off.
        for key in ["DiffuseTex", "EmissiveTex"] {
            assert_eq!(source_texture(lamp.texture(key)?), None);
        }
        let stock = reg.instantiate(REFLECTOR, Some(0))?;
        assert_eq!(lamp.texture("DiffuseTex")?, stock.texture("DiffuseTex")?);
        Ok(())
    }

    #[test]
    fn tail_lamps_on_trim_bones_glow_and_indicators_keep_their_strength() -> Result<(), String> {
        let reg = ShaderRegistry::load()?;
        let source = Shader {
            name: Some("vehicle_lightsemissive".into()),
            ..Default::default()
        };
        let mut shaders = vec![mapped(&reg, &source, "standard_vehicle_emissive_layer", 3)?];
        shaders[0].material.as_deref_mut().unwrap().set_value("emissivemultiplier", &[3.], "source")?;
        let bones = [Bone { name: "misc_v".into(), ..Default::default() }];
        let (tail, indicator) = ([0, 0, 0, 3], [0, 0, 0, 7]);
        let g = Geometry {
            bone_palette: Some(vec![0]),
            indices: NdArray::from_u32(vec![2, 3], &[0, 1, 2, 3, 4, 5]),
            vertices: VertexData {
                positions: NdArray::from_f32(vec![6, 3], &[0.; 18]),
                colors: vec![Some(NdArray::from_u8(vec![6, 4], &[tail.repeat(3), indicator.repeat(3)].concat()))],
                blend_weights: Some(NdArray::from_u8(vec![6, 1], &[255; 6])),
                blend_indices: Some(NdArray::from_u8(vec![6, 1], &[0; 6])),
                ..Default::default()
            },
            ..Default::default()
        };
        let parts = RearEmitters::default().split(g, &bones, &mut shaders, &reg, &mut Default::default())?;
        // The tail strip becomes opaque. The indicator would glow all the time, so it keeps its faint lamp number.
        let alphas: Vec<_> =
            parts.iter().map(|p| p.vertices.colors.first().map(|c| c.as_ref().unwrap().get_int(3))).collect();
        assert_eq!(alphas, [Some(7), None]);
        assert!(parts.iter().all(|p| p.shader_index == 0));
        Ok(())
    }

    #[test]
    fn body_glass_never_follows_a_lamp_on_the_lid() -> Result<(), String> {
        let reg = ShaderRegistry::load()?;
        let glass = Shader { name: Some("vehicle_vehglass".into()), ..Default::default() };
        let bones = [("chassis", -1), ("bodyshell", 0), ("boot", 0), ("misc_a", 2)]
            .map(|(n, parent)| Bone { name: n.into(), parent, ..Default::default() });
        for (bone, bound) in [(1, None), (3, Some(5))] {
            let mut shaders = vec![mapped(&reg, &glass, "standard_vehicle_glass", 1)?];
            let mut lenses = RearLenses {
                lamps: vec![RearLamp {
                    name: "taillight_m".into(),
                    joint: 5,
                    part: 2,
                    lo: [-0.6, -2., 0.4],
                    hi: [0.6, -2., 0.6],
                    ..Default::default()
                }],
                ..Default::default()
            };
            let g = Geometry {
                bone_palette: Some(vec![bone]),
                indices: NdArray::from_u32(vec![1, 3], &[0, 1, 2]),
                vertices: VertexData {
                    positions: NdArray::from_f32(vec![3, 3], &[-0.5, -2., 0.4, 0.5, -2., 0.4, 0.5, -2., 0.5]),
                    blend_weights: Some(NdArray::from_u8(vec![3, 1], &[255; 3])),
                    blend_indices: Some(NdArray::from_u8(vec![3, 1], &[0; 3])),
                    ..Default::default()
                },
                ..Default::default()
            };
            let parts = lenses.bind(g, &bones, &mut shaders, &reg, &mut Default::default())?;
            assert_eq!(parts.iter().map(|p| p.1).collect::<Vec<_>>(), [bound]);
        }
        Ok(())
    }

    #[test]
    fn glass_belongs_to_the_lamp_behind_it() {
        let lamp = |name: &str, part, x: [f32; 2], z: [f32; 2]| {
            let corner = |i: usize, k: usize| [x[i], -2., z[k]];
            let wide = |i, k| corner(i, k).map(f64::from);
            RearLamp {
                name: name.into(),
                part,
                lo: corner(0, 0),
                hi: corner(1, 1),
                faces: vec![
                    [wide(0, 0), wide(1, 0), wide(1, 1)],
                    [wide(0, 0), wide(1, 1), wide(0, 1)],
                ],
                ..Default::default()
            }
        };
        let lenses = RearLenses {
            lamps: vec![
                lamp("taillight_l", 0, [-0.8, -0.5], [0.4, 0.6]),
                lamp("brakelight_l", 0, [-0.7, -0.6], [0.45, 0.55]),
                lamp("reversinglight_l", 0, [-0.6, -0.5], [0.45, 0.55]),
                lamp("brakelight_m", 0, [-0.1, 0.1], [1., 1.01]),
                lamp("indicator_lr", 0, [-1.1, -1.], [0.45, 0.55]),
            ],
            ..Default::default()
        };
        let glass = |x: f32, z: f32, size: f32| [[x, -2.03, z], [x + size, -2.03, z], [x, -2.03, z + size]];
        let (tail, brake, reverse) = (Some(0), Some(1), Some(2));
        // The brake lamp lies within the bounds of the tail lamp and still gets its glass, on whatever bone it is.
        for authored in [None, tail, reverse] {
            assert_eq!(lenses.owner(&glass(-0.66, 0.49, 0.03), 0, authored), brake);
            assert_eq!(lenses.owner(&glass(-0.56, 0.49, 0.03), 0, authored), reverse);
        }
        // The cover also reaches lamps that are far from the tail lamp.
        assert!(lenses.needs_cut(&glass(-1.3, 0.4, 0.4), 0));
        let outline = [(-1.12, 0.49), (-1.06, 0.49), (-1.2, 0.49), (-1.06, 0.2)].map(|(x, z)| lenses.on_outline(&glass(x, z, 0.03), 0));
        assert_eq!(outline, [true, false, false, false]);
        assert_eq!(lenses.owner(&glass(-1.06, 0.49, 0.03), 0, brake), Some(4));
        // Nothing behind it: the rest of the cover is red, also when it is skinned to the reversing lamp.
        for authored in [None, reverse] {
            assert_eq!(lenses.owner(&glass(-0.79, 0.41, 0.02), 0, authored), tail);
            assert_eq!(lenses.owner(&glass(-0.86, 0.41, 0.02), 0, authored), tail);
        }
        // The rear window in front of the high stop lamp, and glass on another part.
        assert_eq!(lenses.owner(&glass(-0.3, 0.9, 0.5), 0, None), None);
        assert_eq!(lenses.owner(&glass(-0.66, 0.49, 0.03), 1, None), None);
        // Seen from above, the lamp also shines through the glass over its upper edge.
        let mut deep = lamp("brakelight_l", 0, [-0.7, -0.6], [0.45, 0.55]);
        deep.faces.iter_mut().flatten().for_each(|p| p[1] += 0.06);
        let upper = glass(-0.66, 0.553, 0.008);
        let owner = |l| RearLenses { lamps: vec![lamp("taillight_l", 0, [-0.8, -0.5], [0.4, 0.6]), l], ..Default::default() }
            .owner(&upper, 0, None);
        assert_eq!(owner(deep), Some(1));
        assert_eq!(owner(lamp("brakelight_l", 0, [-0.7, -0.6], [0.45, 0.545])), tail);
        // With its own pane, the lamp leaves the cover around that to the tail lamp, even in front of the lamp.
        let mut lenses = lenses;
        let quad = |x: [f32; 2], z: [f32; 2]| {
            let p = |i: usize, k: usize| [x[i], -2.03, z[k]];
            [[p(0, 0), p(1, 0), p(1, 1)], [p(0, 0), p(1, 1), p(0, 1)]]
        };
        let beside = glass(-0.6, 0.49, 0.003);
        assert_eq!(lenses.owner(&beside, 0, None), reverse);
        let cover = quad([-0.75, -0.5], [0.4, 0.6]).to_vec();
        let pane = quad([-0.595, -0.505], [0.455, 0.545]).to_vec();
        // A large cover, a pane on another part, half a layer, and a layer behind a closed cover.
        for glass in [
            vec![(0, cover.clone())],
            vec![(1, pane.clone())],
            vec![(0, vec![pane[0]])],
            vec![(0, pane.clone()), (0, cover)],
        ] {
            lenses.find_panes(&glass);
            assert!(lenses.lamps.iter().all(|l| l.pane.is_empty()));
        }
        // The cover may reach a little over the edge of the pane.
        lenses.find_panes(&[(0, pane.clone()), (0, quad([-0.75, -0.59], [0.4, 0.6]).to_vec())]);
        assert_eq!(lenses.owner(&beside, 0, None), tail);
        assert_eq!(lenses.owner(&glass(-0.56, 0.49, 0.03), 0, None), reverse);
        assert_eq!(lenses.owner(&glass(-0.66, 0.49, 0.03), 0, None), brake);
        assert!(!lenses.lamps[2].in_hole, "the cover is only beside the pane");
        let frame = [([-0.75, -0.59], [0.4, 0.6]), ([-0.51, -0.45], [0.4, 0.6]), ([-0.75, -0.45], [0.54, 0.6])];
        lenses.find_panes(&[(0, pane), (0, frame.iter().flat_map(|f| quad(f.0, f.1)).collect())]);
        assert!(lenses.lamps[2].in_hole);
        // The rim of the pane runs along the view, so nothing lies behind it. It still belongs to the pane.
        let rim = [[-0.595, -2.03, 0.48], [-0.595, -2.02, 0.48], [-0.595, -2.03, 0.5]];
        lenses.lamps[2].pane.push(rim.map(|p| p.map(f64::from)));
        assert_eq!(lenses.owner(&rim, 0, None), reverse);
        // A lamp in front of the glass does not count.
        let inner = glass(-0.66, 0.49, 0.03).map(|p| [p[0], -1.97, p[2]]);
        assert_eq!(lenses.owner(&inner, 0, None), tail);
    }

    #[test]
    fn glass_that_hides_its_lamp_becomes_see_through() {
        let mips = vec![[74, 76, 74, 255].repeat(16)];
        let solid = ir::Texture { width: 4, height: 4, dxgi_format: 28, mips, ..Default::default() };
        let textures = HashMap::from([("lights".to_string(), solid)]);
        let square = |y: f64| vec![[[-0.8, y, 0.5], [-0.7, y, 0.5], [-0.7, y, 0.6]]];
        let lens = |y: f32| Geometry {
            indices: NdArray::from_u32(vec![1, 3], &[0, 1, 2]),
            vertices: VertexData {
                positions: NdArray::from_f32(vec![3, 3], &[-0.8, y, 0.5, -0.7, y, 0.5, -0.7, y, 0.6]),
                uvs: vec![Some(NdArray::from_f32(vec![3, 2], &[0.1, 0.1, 0.2, 0.1, 0.2, 0.2]))],
                ..Default::default()
            },
            ..Default::default()
        };
        let looks = |y: f32, pane: bool, picture: Option<&str>| {
            let lamp = RearLamp {
                name: "indicator_lr".into(),
                faces: square(-2.),
                pane: if pane { square(-2.02) } else { vec![] },
                in_hole: pane,
                ..Default::default()
            };
            let glass = LensGlass::new(Some(&textures), Some("car"));
            let mut lenses = RearLenses { lamps: vec![lamp], glass, ..Default::default() };
            lenses.looks(0, lens(y), picture).into_iter().map(|l| l.1).collect::<Vec<_>>()
        };
        // Half a millimetre in front of the lamp, and a cover at some distance.
        assert_eq!(looks(-2.0005, false, Some("lights")), [Some([74, 76, 74])]);
        assert_eq!(looks(-2.02, false, Some("lights")), [None]);
        // Glass without a picture is seen in a hole of the cover, but not in front of a whole lamp.
        assert_eq!(looks(-2.02, true, None), [Some(SHARED_GLASS)]);
        assert_eq!(looks(-2.02, false, None), [None]);
    }

    #[test]
    fn covers_are_found_by_place_on_any_bone() -> Result<(), String> {
        let reg = ShaderRegistry::load()?;
        let glass = Shader { name: Some("vehicle_vehglass".into()), ..Default::default() };
        let bones = [("chassis", -1), ("glassy", 0), ("misc_a", 0), ("boot", 0)]
            .map(|(n, parent)| Bone { name: n.into(), parent, ..Default::default() });
        let mut lenses = RearLenses {
            lamps: vec![RearLamp {
                name: "taillight_l".into(),
                joint: 5,
                lo: [-0.8, -2., 0.4],
                hi: [-0.5, -1.9, 0.6],
                ..Default::default()
            }],
            ..Default::default()
        };
        // A cover that wraps around the corner, a side window that comes close to the lamp, and a fog lamp below it.
        let cover = [[-0.55, -2.05, 0.45], [-0.85, -1.95, 0.45], [-0.55, -2.05, 0.55]];
        let side = [cover[2], cover[1], [-0.88, -1.6, 0.55]];
        let window = [[-0.75, -1.8, 0.7], [-0.75, -1., 0.7], [-0.7, -1.7, 1.]];
        let fog = [[-0.7, -2., 0.2], [-0.6, -2., 0.2], [-0.6, -2., 0.26]];
        for bone in [1, 2] {
            let corners = [cover, side, window, fog].concat().concat();
            let g = Geometry {
                bone_palette: Some(vec![bone]),
                indices: NdArray::from_u32(vec![4, 3], &(0..12).collect::<Vec<_>>()),
                vertices: VertexData {
                    positions: NdArray::from_f32(vec![12, 3], &corners),
                    blend_weights: Some(NdArray::from_u8(vec![12, 1], &[255; 12])),
                    blend_indices: Some(NdArray::from_u8(vec![12, 1], &[0; 12])),
                    ..Default::default()
                },
                ..Default::default()
            };
            assert_eq!(lenses.cover_faces(&g, &[bone], &bones, true), [true, true, false, false]);
            assert_eq!(lenses.cover_faces(&g, &[bone], &bones, false), [false; 4]);
            // The lid moves away from the lamp on the body.
            assert_eq!(lenses.cover_faces(&g, &[3], &bones, true), [false; 4]);
            let mut shaders = vec![mapped(&reg, &glass, "standard_vehicle_glass", 1)?];
            let parts = lenses.bind(g, &bones, &mut shaders, &reg, &mut Default::default())?;
            // The glass around the corner is too far from the lamp to light up with it.
            let sizes: Vec<_> = parts.iter().map(|p| (p.0.indices.size() / 3, p.1)).collect();
            assert_eq!(sizes, [(3, None), (1, Some(5))]);
        }
        Ok(())
    }

    #[test]
    fn joints_added_during_conversion_count_as_lamps() -> Result<(), String> {
        // Source joints carry f32 matrices, added ones f64.
        let bind = [1., 0., 0., 0., 0., 1., 0., 2.5, 0., 0., 1., 0., 0., 0., 0., 1.];
        let bones = [
            ("taillight_l", NdArray::from_f32(vec![4, 4], &bind.map(|x: f64| x as f32))),
            ("taillight_m", NdArray::from_f64(vec![4, 4], &bind)),
        ]
        .map(|(name, m)| Bone { name: name.into(), inverse_bind: Some(m), ..Default::default() });
        assert_eq!(SplitLenses::new(&[], &bones, &[])?.lamp_y, [-2.5, -2.5]);
        Ok(())
    }

    #[test]
    fn switched_rear_lamps_keep_diffuse_uvs_and_native_glow_on_a_shared_atlas() -> Result<(), String> {
        let reg = ShaderRegistry::load()?;
        let source = Shader { name: Some("vehicle_lightsemissive".into()), ..Default::default() };
        let mut shaders = vec![mapped(&reg, &source, LAYER_LAMP, 3)?];
        // One material for front, red brake, amber signal, grey reverse and an empty black patch.
        let bones = ["indicator_lf", "brakelight_r", "indicator_lr", "reversinglight_l", "brakelight_m"]
            .map(|name| Bone { name: name.into(), ..Default::default() });
        let atlas = ir::Texture {
            width: 4, height: 1, dxgi_format: 28,
            mips: vec![vec![90, 0, 0, 200, 120, 40, 0, 180, 60, 60, 60, 255, 0, 0, 0, 255]],
            ..Default::default()
        };
        let textures = HashMap::from([("fixture".to_owned(), atlas)]);
        let us = [0.125, 0.125, 0.375, 0.625, 0.875];
        let uv: Vec<_> = us.iter().flat_map(|&u| [u, 0.5].repeat(3)).collect();
        let g = Geometry {
            bone_palette: Some((0..5).collect()),
            indices: NdArray::from_u32(vec![5, 3], &(0..15).collect::<Vec<_>>()),
            vertices: VertexData {
                positions: NdArray::from_f32(vec![15, 3], &[0., 0., 0., 0.1, 0., 0., 0., 0., 0.1].repeat(5)),
                uvs: vec![Some(NdArray::from_f32(vec![15, 2], &uv))],
                blend_indices: Some(NdArray::from_u8(vec![15, 1], &(0..15).map(|i| i / 3).collect::<Vec<_>>())),
                blend_weights: Some(NdArray::from_u8(vec![15, 1], &[255; 15])),
                ..Default::default()
            },
            ..Default::default()
        };
        let parts = RearEmitters::new(Some(&textures)).split(g, &bones, &mut shaders, &reg, &mut Default::default())?;
        let native = reg.instantiate(ANIMATED_LAMP, Some(0))?;
        let stock = reg.instantiate(REFLECTOR, Some(0))?;
        assert_eq!(parts.len(), 2);
        let mut seen = [false; 5];
        for part in parts {
            let mat = material(&shaders[part.shader_index as usize]);
            assert_eq!(mat.schema.name.as_deref(), Some(ANIMATED_LAMP));
            assert_eq!(mat.texture("EmissiveTex")?, native.texture("EmissiveTex")?);
            assert_eq!(mat.value("emissivemultiplier")?, [1.]);
            let uv = part.vertices.uvs[0].as_ref().unwrap().to_f32();
            let second = part.vertices.uvs[1].as_ref().unwrap().to_f32();
            for (i, slot) in dominant(&part.vertices).0.into_iter().enumerate() {
                seen[slot] = true;
                if (1..=3).contains(&slot) {
                    assert_eq!(source_texture(mat.texture("DiffuseTex")?).as_deref(), Some("fixture"));
                    assert_eq!(uv[2 * i..2 * i + 2], [us[slot], 0.5]);
                } else {
                    assert_eq!(mat.texture("DiffuseTex")?, stock.texture("DiffuseTex")?);
                }
                assert_ne!(second[2 * i + 1], 0.5);
            }
        }
        assert!(seen.into_iter().all(|x| x));
        Ok(())
    }


    #[test]
    fn dark_lamp_textures_get_full_strength_per_lamp() -> Result<(), String> {
        assert_eq!([255, 188, 100, 0].map(|p| glow_for(p, TAIL_OUTPUT)), [3, 6, 24, 30]);
        let reg = ShaderRegistry::load()?;
        let source = Shader { name: Some("vehicle_lightsemissive".into()), ..Default::default() };
        let mut shaders = vec![mapped(&reg, &source, "standard_vehicle_emissive_layer", 3)?];
        // Left half dark red, right half white.
        let atlas = ir::Texture {
            width: 2,
            height: 1,
            dxgi_format: 28,
            mips: vec![vec![80, 0, 0, 255, 255, 255, 255, 255]],
            ..Default::default()
        };
        let textures = HashMap::from([("fixture".to_string(), atlas)]);
        let bones =
            ["taillight_m_strip", "reversinglight_m"].map(|n| Bone { name: n.into(), ..Default::default() });
        let g = Geometry {
            bone_palette: Some(vec![0, 1]),
            indices: NdArray::from_u32(vec![2, 3], &[0, 1, 2, 3, 4, 5]),
            vertices: VertexData {
                positions: NdArray::from_f32(vec![6, 3], &[0.; 18]),
                uvs: vec![Some(NdArray::from_f32(
                    vec![6, 2],
                    &[[0.25, 0.5].repeat(3), [1.75, 0.5].repeat(3)].concat(),
                ))],
                blend_weights: Some(NdArray::from_u8(vec![6, 1], &[255; 6])),
                blend_indices: Some(NdArray::from_u8(vec![6, 1], &[0, 0, 0, 1, 1, 1])),
                ..Default::default()
            },
            ..Default::default()
        };
        let parts =
            RearEmitters::new(Some(&textures)).split(g, &bones, &mut shaders, &reg, &mut Default::default())?;
        let glow: Vec<_> = parts
            .iter()
            .map(|p| {
                let mat = material(&shaders[p.shader_index as usize]);
                let tail = mat.schema.name.as_deref() == Some(LAYER_LAMP);
                assert!(tail || mat.schema.name.as_deref() == Some(ANIMATED_LAMP));
                (dominant(&p.vertices).0[0], tail.then(|| mat.value("emissivemultiplier").unwrap()[0]))
            })
            .collect();
        assert_eq!(glow, [(1, None), (0, Some(30.))]);
        Ok(())
    }

    #[test]
    fn a_tail_lamp_that_brakes_follows_its_joint_and_lists_its_surface() -> Result<(), String> {
        let reg = ShaderRegistry::load()?;
        let source = Shader { name: Some("vehicle_lightsemissive".into()), ..Default::default() };
        let mut shaders = vec![mapped(&reg, &source, "standard_vehicle_emissive_layer", 3)?];
        let bones = ["taillight_l", "taillight_m_strip"].map(|n| Bone { name: n.into(), ..Default::default() });
        let corners = [[0., 0., 0.], [0.2, 0., 0.], [0., 0., 0.1]].concat();
        let g = Geometry {
            bone_palette: Some(vec![0, 1]),
            indices: NdArray::from_u32(vec![2, 3], &[0, 1, 2, 3, 4, 5]),
            vertices: VertexData {
                positions: NdArray::from_f32(vec![6, 3], &corners.repeat(2)),
                uvs: vec![Some(NdArray::from_f32(vec![6, 2], &[0.5; 12]))],
                blend_weights: Some(NdArray::from_u8(vec![6, 1], &[255; 6])),
                blend_indices: Some(NdArray::from_u8(vec![6, 1], &[0, 0, 0, 1, 1, 1])),
                ..Default::default()
            },
            ..Default::default()
        };
        let parts = RearEmitters::default().split(g, &bones, &mut shaders, &reg, &mut Default::default())?;
        let shader = |i: usize| &shaders[parts[i].shader_index as usize];
        assert_eq!([0, 1].map(|i| shader(i).name.as_deref()), [Some(LAYER_LAMP), Some(ANIMATED_LAMP)]);
        let lamp = material(shader(1));
        assert_eq!(lamp.value("emissivemultiplier")?, [1.]);
        assert_eq!(source_texture(lamp.texture("EmissiveTex")?).as_deref(), Some("fixture"));
        assert!(glowing_faces(&parts[0], Some(LAYER_LAMP), &[7, 8]).is_none());
        let rows = glowing_faces(&parts[1], Some(ANIMATED_LAMP), &[7, 8]);
        let row = rows.as_seq().unwrap()[0].as_seq().unwrap();
        assert_eq!((rows.as_seq().unwrap().len(), row[0].as_int()), (1, Some(7)));
        assert!((row[1].as_f64().unwrap() - 0.01).abs() < 1e-6);
        Ok(())
    }

    #[test]
    fn animated_lamp_keeps_distinct_maps_across_slot_changes() -> Result<(), String> {
        let reg = ShaderRegistry::load()?;
        let source = Shader {
            name: Some("vehicle_lightsemissive".into()),
            ..Default::default()
        };
        let mut sh = mapped(&reg, &source, "standard_vehicle_emissive_layer", 0)?;
        let mat = sh.material.as_deref_mut().unwrap();
        let keys = ["EmissiveTex", "BumpTex", "SpecularTex", "SpecularTex2"];
        for key in keys {
            let mut tex = Dict::new();
            tex.set("source_texture", key);
            let slot = mat.schema.param(key)?.slot.unwrap() as usize;
            mat.textures[slot] = Some(tex);
        }
        let animated = animated_lamp(&sh, &reg)?;
        for key in keys {
            assert_eq!(
                source_texture(material(&animated).texture(key)?).as_deref(),
                Some(key)
            );
        }
        Ok(())
    }

    #[test]
    fn lamp_uv_fallback_respects_separate_maps_and_authored_coordinates() -> Result<(), String> {
        let reg = ShaderRegistry::load()?;
        let src = Shader {
            name: Some("vehicle_lightsemissive".into()),
            ..Default::default()
        };
        let sh = mapped(&reg, &src, "standard_vehicle_emissive_layer", 3)?;
        let mut variant = textured_rear_material(&sh, None)?;
        let mat = variant.material.as_deref_mut().unwrap();
        let mut v = VertexData {
            uvs: vec![
                Some(NdArray::from_f32(
                    vec![3, 2],
                    &[0.757, 0.147, 0.864, 0.433, 0.665, 0.212],
                )),
                Some(NdArray::from_f32(
                    vec![3, 2],
                    &[0., 0., 0., 0., 0., 1. / 8192.],
                )),
            ],
            ..Default::default()
        };
        assert!(!repair_shared_atlas_uv(&mut v, mat)?);
        v.uvs[1] = Some(NdArray::from_f32(vec![3, 2], &[0.; 6]));
        let slot = mat.schema.param("EmissiveTex")?.slot.unwrap() as usize;
        mat.textures[slot]
            .as_mut()
            .unwrap()
            .set("source_texture", "other");
        assert!(!repair_shared_atlas_uv(&mut v, mat)?);
        mat.textures[slot]
            .as_mut()
            .unwrap()
            .set("source_texture", "fixture");
        assert!(repair_shared_atlas_uv(&mut v, mat)?);
        let encoded = |i: usize| {
            crate::geometry::formats::uv28_encode(&crate::geometry::npx::rows_f32::<2>(
                v.uvs[i].as_ref().unwrap(),
            ))
        };
        assert_eq!(encoded(0)?, encoded(1)?);
        Ok(())
    }

    #[test]
    fn lens_scales_specular_without_altering_shared_badges() -> Result<(), String> {
        let reg = ShaderRegistry::load()?;
        let source = Shader {
            name: Some("vehicle_badges".into()),
            params: vec![ir::ShaderParam {
                name: Some("specularIntensityMult".into()),
                value: Value::Nd(NdArray::from_f32(vec![4], &[0.45, 0., 0., 0.])),
                ..Default::default()
            }],
            ..Default::default()
        };
        let shared = mapped(&reg, &source, "standard_vehicle_alpha", 1)?;
        let scale = shared
            .extras
            .get("lamp_specular_strength")
            .and_then(Value::as_f64);
        let lens = textured_rear_material(&shared, scale)?;
        assert_eq!(material(&shared).value("specMapIntMask")?, [1., 0., 0.]);
        assert_eq!(material(&lens).value("specMapIntMask")?, [0.45, 0., 0.]);
        assert_eq!(material(&lens).draw_bucket, 1);
        assert_eq!(source_texture(_diffuse(&lens)?).as_deref(), Some("fixture"));
        Ok(())
    }

    #[test]
    fn shared_atlas_uv_repair_copies_blank_uv1_only() -> Result<(), String> {
        let reg = ShaderRegistry::load()?;
        let mut mat = reg.instantiate("standard_vehicle_emissive_layer", Some(3))?;
        let bind = |mat: &mut MaterialInstance, key: &str, name: &str| -> Result<(), String> {
            let mut tex = Dict::new();
            tex.set("source_texture", name);
            let slot = mat.schema.param(key)?.slot.unwrap() as usize;
            mat.textures[slot] = Some(tex);
            Ok(())
        };
        bind(&mut mat, "DiffuseTex", "vehiclelights")?;
        bind(&mut mat, "EmissiveTex", "vehiclelights")?;
        let mut v = VertexData {
            uvs: vec![
                Some(NdArray::from_f32(vec![2, 2], &[0.1, 0.2, 0.3, 0.4])),
                Some(NdArray::from_f32(vec![2, 2], &[0.; 4])),
            ],
            ..Default::default()
        };
        assert!(repair_shared_atlas_uv(&mut v, &mat)?);
        assert_eq!(
            v.uvs[1].as_ref().unwrap().to_f32(),
            v.uvs[0].as_ref().unwrap().to_f32()
        );
        // A separate emissive atlas is not repaired.
        bind(&mut mat, "EmissiveTex", "other")?;
        v.uvs[1] = Some(NdArray::from_f32(vec![2, 2], &[0.; 4]));
        assert!(!repair_shared_atlas_uv(&mut v, &mat)?);
        assert_eq!(v.uvs[1].as_ref().unwrap().to_f32(), vec![0.; 4]);
        // Authored UV1 is preserved.
        bind(&mut mat, "EmissiveTex", "vehiclelights")?;
        v.uvs[1] = Some(NdArray::from_f32(vec![2, 2], &[0.5; 4]));
        assert!(!repair_shared_atlas_uv(&mut v, &mat)?);
        assert_eq!(v.uvs[1].as_ref().unwrap().to_f32(), vec![0.5; 4]);
        Ok(())
    }

    #[test]
    fn shared_atlas_uv_repair_skips_unavailable_diffuse_atlas() -> Result<(), String> {
        let reg = ShaderRegistry::load()?;
        let mut mat = reg.instantiate("standard_vehicle_emissive_layer", Some(3))?;
        let mut tex = Dict::new();
        tex.set("source_texture", "vehiclelights");
        let slot = mat.schema.param("DiffuseTex")?.slot.unwrap() as usize;
        mat.textures[slot] = Some(tex);
        let mut v = VertexData {
            uvs: vec![
                Some(NdArray::from_f32(vec![2, 2], &[0.1, 0.2, 0.3, 0.4])),
                Some(NdArray::from_f32(vec![2, 2], &[0.; 4])),
            ],
            ..Default::default()
        };
        // The embedding pass will not bind an emissive map, so neither fill nor report happens.
        assert!(!shared_atlas_uv_repair(&mut v, &mat, |_| false)?);
        assert_eq!(v.uvs[1].as_ref().unwrap().to_f32(), vec![0.; 4]);
        assert!(mat.texture("EmissiveTex")?.is_none());
        assert!(shared_atlas_uv_repair(&mut v, &mat, |n| n == "vehiclelights")?);
        Ok(())
    }
}
