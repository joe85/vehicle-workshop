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
use crate::convert::lamps::{both_sides, carrier, family, plain_name};
use crate::convert::signals::{area, is_front_joint, is_headlight_joint};
use crate::skeleton::derive::{emitter_faces, rear_lamp_bounds, rigid_faces, Face};
use crate::textures::material_colour::source_name;
use super::lens_glass::{is_red_or_orange, LensGlass, Place, SHARED_GLASS};
use super::{face_grid::FaceGrid, lamp_reflector, lens_cut, recovery};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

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

fn rear_overlay(sh: &Shader) -> bool {
    sh.name.as_deref() == Some("standard_vehicle_alpha")
        && matches!(v_shader(sh), "vehicle_badges" | "vehicle_decal" | "vehicle_decal2")
}

/// What the selected meshes can use. The source's finest mesh supplies the reference
/// shapes for the lenses, even when a coarser mesh has no glass to bind to them.
#[derive(Default)]
pub(super) struct GlassUse {
    pub windows: bool,
    pub front: bool,
    pub rear: bool,
}

impl GlassUse {
    pub(super) fn selected(d: &ir::Drawable, slots: &[usize], shaders: &[Shader], bones: &[Bone]) -> Self {
        let mut used = Self::default();
        let models = slots.iter().filter_map(|&i| d.lods[i].as_ref()).flat_map(|l| &l.models);
        for g in models.flat_map(|m| &m.geometries) {
            let sh = &shaders[g.shader_index as usize];
            let window = sh.name.as_deref() == Some("standard_vehicle_glass");
            used.windows |= window;
            if v_shader(sh) == "vehicle_vehglass" {
                // Rear covers can be on any joint. FrontLenses excludes named panes,
                // but still handles door-mounted mirror signals.
                used.rear = true;
                used.front |= window && !g.bone_palette.as_ref().is_some_and(|palette| {
                    palette.iter().all(|&i| bones.get(i as usize).is_some_and(|b| super::lens_glass::is_pane(&b.name)))
                });
            } else if rear_overlay(sh) {
                // For decals, cover_faces accepts only triangles on explicit rear lamp joints.
                used.rear |= g.bone_palette.iter().flatten().any(|&i| {
                    bones.get(i as usize).is_some_and(|b| is_rear_joint(&b.name.to_ascii_lowercase()))
                });
            }
            if used.front {
                break; // Front glass also needs both other passes.
            }
        }
        used
    }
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

pub(crate) fn source_texture(d: Option<&Dict>) -> Option<String> {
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
        if mat.texture("DiffuseTex")?.is_none() {
            mat.set_texture(
                "DiffuseTex",
                Some("5D7A3A87CC19967D"),
                "native white",
                Some(0x5C74C225),
            )?;
        }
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
pub(super) const TAIL_OUTPUT: f64 = 3.0;
/// Output of a tail lamp relative to the light of its joint. The stock lamps have a white texture at multiplier 1.
const LIT_OUTPUT: f64 = 1.0;
/// Highest emissivemultiplier of the game's own lamp materials.
const MAX_GLOW: f64 = 30.0;
/// Steps of the emissivemultiplier per unit. Fine enough that lamps with nearly the same picture look the same.
const GLOW_STEPS: f64 = 10.0;
/// GTA V shows a lamp of this strength in full. More looks the same.
const FULL_STRENGTH: f64 = 1.0;
/// Steps of the strength of a dimmer lamp part, up to that of the brightest part. Nobody sees a smaller difference.
const SHARE_STEPS: f64 = 20.0;
/// Strength of a lamp part next to the brightest one of its kind, on its shader. None for the brightest.
const LAMP_SHARE: &str = "workshop_lamp_share";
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

/// Whether a (lowercase) joint carries a tail lamp.
fn is_tail_joint(name: &str) -> bool {
    name.starts_with("taillight_")
}

/// Whether a (lowercase) joint carries a lamp that glows with the light of its joint.
pub(crate) fn is_lamp_joint(name: &str) -> bool {
    is_rear_joint(name) || is_front_joint(name)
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

/// Neutral reflector and palette used by the common roof bar. The joint
/// supplies the colour on each flash, even on lenses that alternate colours.
pub(super) fn emergency_lamp(registry: &ShaderRegistry) -> Result<Shader, String> {
    let mut mat = registry.instantiate(REFLECTOR, Some(0))?;
    mat.set_texture("TintPaletteTex", Some("E2A94FEC5FCBCEB5"), "siren palette", Some(0xECE40A20))?;
    mat.set_texture("DiffuseTex", Some("5D7A3A87CC19967D"), "native white", Some(0x5C74C225))?;
    Ok(shader_from_material(mat, 0, "vehicle_lightsemissive"))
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

pub(crate) struct Pixels {
    width: usize,
    height: usize,
    rgba: Vec<u8>,
}

impl Pixels {
    pub(crate) fn decode(tex: &ir::Texture) -> Option<Self> {
        let (width, height) = (usize::try_from(tex.width).ok()?, usize::try_from(tex.height).ok()?);
        let rgba = crate::textures::decode::decode_rgba(tex.mips.first()?, width, height, tex.dxgi_format).ok()?.data;
        (width > 0 && height > 0 && rgba.len() == 4 * width * height).then_some(Self { width, height, rgba })
    }

    /// Colour and opacity at wrapped texture coordinates.
    pub(crate) fn at(&self, uv: [f32; 2]) -> [u8; 4] {
        let at = |t: f32, size: usize| ((t.rem_euclid(1.) * size as f32) as usize).min(size - 1);
        let i = 4 * (at(uv[1], self.height) * self.width + at(uv[0], self.width));
        [0, 1, 2, 3].map(|k| self.rgba[i + k])
    }

    /// The lowest and the highest opacity.
    pub(super) fn opacity(&self) -> std::ops::RangeInclusive<u8> {
        let all = || self.rgba.chunks_exact(4).map(|p| p[3]);
        all().min().unwrap_or(0)..=all().max().unwrap_or(0)
    }

    /// Strongest colour channel (sRGB) at wrapped texture coordinates.
    fn peak(&self, uv: [f32; 2]) -> u8 {
        let [r, g, b, _] = self.at(uv);
        r.max(g).max(b)
    }
}

/// Strength of the light of an sRGB value.
fn linear(value: u8) -> f64 {
    let v = f64::from(value) / 255.;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// emissivemultiplier that brings a lamp texture of this strength (sRGB) to the given output.
///
/// GTA V multiplies its lamp textures in the shader, so authors draw them dark (80 to 110 of 255).
fn glow_for(peak: u8, output: f64) -> f64 {
    output / linear(peak).max(output / MAX_GLOW)
}

/// How a rear lamp is lit, with the emissivemultiplier for the texture of a tail lamp in `GLOW_STEPS`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Glow {
    /// Only with the light of its joint.
    Switched,
    /// Same joint-driven glow, with the source lens colour on UV0 while off.
    Textured,
    /// A tail lamp with the light of its joint.
    Lit(i64),
}

/// Which triangles of a draw are lamps that glow with the light of their joint. None without such lamps.
fn switched_faces(
    g: &Geometry,
    bones: &[Bone],
    headlights: bool,
    sh: &Shader,
    registry: &ShaderRegistry,
) -> Option<Vec<bool>> {
    let v = &g.vertices;
    let palette = g.bone_palette.as_deref().unwrap_or_default();
    let known = v_shader(sh) == "vehicle_lightsemissive"
        && sh.name.as_deref() == Some(LAYER_LAMP)
        && registry.contains(ANIMATED_LAMP)
        && registry.contains(REFLECTOR);
    if !known || palette.is_empty() || v.blend_indices.is_none() || v.blend_weights.is_none() {
        return None;
    }
    let switches = |name: &str| is_lamp_joint(name) && (headlights || !is_headlight_joint(name));
    let switched: Vec<_> = palette.iter().map(|&b| switches(&bones[b as usize].name.to_ascii_lowercase())).collect();
    let (ids, weights) = dominant(v);
    // Never animate a triangle across two independently switched lights.
    let on_joint = |face: &[usize; 3]| {
        let id = ids[face[0]];
        switched[id] && face.iter().all(|&i| weights[i] == 255 && ids[i] == id)
    };
    let faces = tris(&g.indices);
    let mut mask: Vec<_> = faces.iter().map(on_joint).collect();
    if mask.contains(&true) && mask.contains(&false) {
        // Never split a two-triangle quad (such as a sign quad) diagonally across its shared edge,
        // while still allowing larger multi-triangle lamp assemblies to split from unswitched trim.
        let p = v.positions.as_f64_vec();
        let pos_key = |i: usize| [0, 1, 2].map(|k| (p[3 * i + k] as f32).to_bits());
        let mut by_edge: HashMap<([u32; 3], [u32; 3]), Vec<usize>> = HashMap::new();
        for (fi, f) in faces.iter().enumerate() {
            let ks = f.map(pos_key);
            if ks[0] == ks[1] || ks[1] == ks[2] || ks[0] == ks[2] {
                continue;
            }
            for (a, b) in [(ks[0], ks[1]), (ks[1], ks[2]), (ks[2], ks[0])] {
                let edge = if a <= b { (a, b) } else { (b, a) };
                by_edge.entry(edge).or_default().push(fi);
            }
        }
        let mut seen = vec![false; faces.len()];
        for start in 0..faces.len() {
            if seen[start] {
                continue;
            }
            seen[start] = true;
            let mut stack = vec![start];
            let mut island = vec![];
            while let Some(fi) = stack.pop() {
                island.push(fi);
                let ks = faces[fi].map(pos_key);
                for (a, b) in [(ks[0], ks[1]), (ks[1], ks[2]), (ks[2], ks[0])] {
                    let edge = if a <= b { (a, b) } else { (b, a) };
                    if let Some(adj) = by_edge.get(&edge) {
                        if adj.iter().any(|&o| faces[o].map(pos_key) != ks) {
                            for &other in adj {
                                if !seen[other] {
                                    seen[other] = true;
                                    stack.push(other);
                                }
                            }
                        }
                    }
                }
            }
            let any_on = island.iter().any(|&f| mask[f]);
            let any_off = island.iter().any(|&f| !mask[f]);
            if island.len() <= 2 && any_on && any_off {
                for f in island {
                    mask[f] = false;
                }
            }
        }
    }
    mask.contains(&true).then_some(mask)
}

/// Lamps of one draw that glow with the light of their joints.
struct SwitchedLamp {
    geometry: Geometry,
    /// Material that shows the source picture with the light of the joint.
    strip: Shader,
    /// (Lowercase) name of the joint of every palette position.
    joints: Vec<String>,
    /// The second set of texture coordinates was blank and now is a copy of the first.
    repaired: bool,
}

impl SwitchedLamp {
    fn new(
        mut geometry: Geometry,
        source: &Shader,
        bones: &[Bone],
        registry: &ShaderRegistry,
    ) -> Result<Self, String> {
        let strip = animated_lamp(source, registry)?;
        // GTA V uses vertex alpha for lamp IDs. Use the native strip's
        // white modulation and red control stream from vertex_requirements.
        geometry.vertices.colors.clear();
        geometry.vertices.uvs.truncate(2);
        let repaired = repair_shared_atlas_uv(&mut geometry.vertices, material(&strip))?;
        let palette = geometry.bone_palette.as_deref().unwrap_or_default();
        let joints = palette.iter().map(|&b| bones[b as usize].name.to_ascii_lowercase()).collect();
        Ok(Self { geometry, strip, joints, repaired })
    }

    /// (Lowercase) name of the picture on the lamps of a joint, with its texture coordinates.
    fn picture(&self, joint: &str) -> Result<(Option<String>, Option<&NdArray>), String> {
        let uvs = &self.geometry.vertices.uvs;
        let (key, uv) = if is_tail_joint(joint) {
            ("EmissiveTex", uvs.iter().rev().flatten().next())
        } else {
            ("DiffuseTex", uvs.first().and_then(Option::as_ref))
        };
        let texture = source_texture(material(&self.strip).texture(key)?).map(|name| name.to_lowercase());
        Ok((texture, uv.filter(|uv| uv.shape.get(1) == Some(&2))))
    }
}

/// The middle one of (value, weight).
fn median(mut values: Vec<(u8, f64)>) -> Option<u8> {
    values.sort_unstable_by_key(|x| x.0);
    let half = values.iter().map(|x| x.1).sum::<f64>() / 2.;
    let mut sum = 0.;
    let middle = values.iter().find(|x| {
        sum += x.1;
        sum >= half
    });
    middle.map(|x| x.0)
}

#[derive(Default)]
pub(super) struct RearEmitters<'a> {
    textures: Option<&'a HashMap<String, ir::Texture>>,
    /// Lamps with the light of another joint, as (bone of the lamp, bone of the light).
    shared: Vec<(usize, usize)>,
    /// How bright the source draws each of its materials, apart from the picture.
    materials: Vec<f64>,
    /// (source shader, family of lamps) -> strength of the material with its picture on these lamps
    shown: HashMap<(i64, String), f64>,
    decoded: HashMap<String, Option<Pixels>>,
    /// (picture, lamp on both sides of the car) -> strength (sRGB) of the picture on that lamp
    strengths: HashMap<(String, String), u8>,
    /// (source shader, glow, share in `SHARE_STEPS`) -> strip shader
    strips: Vec<((i64, Glow, i64), i64)>,
    other: Variants,
    /// The vehicle has a light for headlights.
    pub(super) headlights: bool,
}

impl<'a> RearEmitters<'a> {
    pub(super) fn new(
        textures: Option<&'a HashMap<String, ir::Texture>>,
        shared: Vec<(usize, usize)>,
        materials: Vec<f64>,
    ) -> Self {
        Self { textures, shared, materials, ..Default::default() }
    }

    /// Median strength (sRGB) of the part of a texture that a strip uses.
    pub(super) fn strength(&mut self, uv: Option<&NdArray>, faces: &[[usize; 3]], texture: Option<String>) -> Option<u8> {
        let name = texture?.to_lowercase();
        let uv = uv.filter(|u| u.shape.get(1) == Some(&2))?;
        let mut peaks: Vec<u8> = faces
            .iter()
            .filter_map(|&f| self.peak(&name, uv, f))
            .collect();
        peaks.sort_unstable();
        peaks.get(peaks.len() / 2).copied()
    }

    /// Strength of a material next to the brightest one on lamps like `joint`, in `SHARE_STEPS`.
    ///
    /// The strips get the same strength whatever their picture (see `measure`), so without it a frame that the author
    /// only lets glimmer would shine like the lamp inside.
    fn share(&self, shader: i64, joint: &str) -> i64 {
        let family = family(joint);
        let brightest = self.shown.iter().filter(|((_, f), _)| *f == family).map(|x| *x.1).fold(0., f64::max);
        let shown = self.shown.get(&(shader, family)).copied().unwrap_or(brightest);
        (if brightest > 0. { shown / brightest * SHARE_STEPS } else { SHARE_STEPS }).round() as i64
    }

    /// Finds how strong the pictures of the lamps are, before `split` picks the materials.
    ///
    /// The source cuts a large lamp into several draws, and its picture can be a little different on the other side of the
    /// car. All of that is one lamp for the eye, so it gets one strength.
    pub(super) fn measure<'g>(
        &mut self,
        geometries: impl Iterator<Item = &'g Geometry>,
        bones: &[Bone],
        shaders: &[Shader],
        registry: &ShaderRegistry,
    ) -> Result<(), String> {
        let mut samples: HashMap<(String, String), Vec<(u8, f64)>> = HashMap::new();
        let mut pictures: HashMap<(i64, String), Vec<(u8, f64)>> = HashMap::new();
        for g in geometries {
            let sh = &shaders[g.shader_index as usize];
            let Some(mask) = switched_faces(g, bones, self.headlights, sh, registry) else { continue };
            let lamp = SwitchedLamp::new(_subset(g, &mask), sh, bones, registry)?;
            let (slots, _) = dominant(&lamp.geometry.vertices);
            let positions = rows3_f32(&lamp.geometry.vertices.positions);
            // A draw can mix tail lamps (emissive) and other lamps (diffuse).
            // Resolve each picture and its UVs on first use, including missing inputs.
            let (mut emissive, mut diffuse) = (None, None);
            for face in tris(&lamp.geometry.indices) {
                let name = &lamp.joints[slots[face[0]]];
                let on_material = pictures.entry((g.shader_index, family(name))).or_default();
                let entry = if is_tail_joint(name) { &mut emissive } else { &mut diffuse };
                let picture = match entry {
                    Some(picture) => picture,
                    None => entry.insert(lamp.picture(name)?),
                };
                let (Some(texture), Some(uv)) = picture else { continue };
                if let Some(peak) = self.peak(texture, uv, face) {
                    let sample = (peak, area(face.map(|i| positions[i])).into());
                    on_material.push(sample);
                    samples.entry((texture.clone(), both_sides(name))).or_default().push(sample);
                }
            }
        }
        self.strengths = samples.into_iter().filter_map(|(lamp, peaks)| Some((lamp, median(peaks)?))).collect();
        let shown = |((shader, family), peaks): ((i64, String), _)| {
            // A picture that does not come with the car counts as white.
            let picture = median(peaks).map_or(1., linear);
            let strength = self.materials.get(shader as usize).copied().unwrap_or(FULL_STRENGTH);
            ((shader, family), (picture * strength).min(FULL_STRENGTH))
        };
        self.shown = pictures.into_iter().map(shown).collect();
        Ok(())
    }

    /// Strength (sRGB) of a texture in the middle of a triangle.
    fn peak(&mut self, texture: &str, uv: &NdArray, face: [usize; 3]) -> Option<u8> {
        let textures = self.textures?;
        if !self.decoded.contains_key(texture) {
            self.decoded.insert(texture.into(), textures.get(texture).and_then(Pixels::decode));
        }
        let pixels = self.decoded[texture].as_ref()?;
        Some(pixels.peak([0, 1].map(|k| face.iter().map(|&i| uv.get_f64(2 * i + k) as f32).sum::<f32>() / 3.)))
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
        let layer = shaders[si as usize].clone();
        let Some(mask) = switched_faces(&g, bones, self.headlights, &layer, registry) else {
            return split_rear_emitter(g, bones, shaders, registry, &mut self.other, report);
        };

        let mut rest = vec![];
        let lamp = split_off(g, &mask, &mut rest);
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
        let lamp = SwitchedLamp::new(lamp, &layer, bones, registry)?;
        let uv_note = if lamp.repaired { " (blank UV1 repaired from shared atlas)" } else { "" };
        report.add(
            "approximation",
            "materials",
            format!(
            "{} light triangles use lamp materials on their joints{uv_note}",
            lamp.geometry.indices.size() / 3
        ),
        );
        let (ids, _) = dominant(&lamp.geometry.vertices);
        let faces = tris(&lamp.geometry.indices);
        // The layered material glows all the time, whatever its joint does. The animated one glows with the light of its
        // joint, as long as the skeleton lists the surface of that joint (see `glow_areas`).
        let mut glows = vec![Glow::Switched; lamp.joints.len()];
        for (glow, name) in glows.iter_mut().zip(&lamp.joints) {
            if !is_lamp_joint(name) {
                continue;
            }
            // Lamps share an atlas, but a dark red tail strip and a grey brake strip need different multipliers.
            let strength = lamp.picture(name)?.0.and_then(|texture| self.strengths.get(&(texture, both_sides(name))));
            let lit = strength.map_or(LIT_OUTPUT, |&peak| glow_for(peak, LIT_OUTPUT)) * GLOW_STEPS;
            *glow = match strength {
                _ if is_tail_joint(name) => Glow::Lit(lit.round() as i64),
                // A black lamp is black while it is off, and its light does not depend on the picture.
                Some(_) => Glow::Textured,
                None => Glow::Switched,
            };
        }
        // Lamps with the light of another joint need two joints per vertex, so they are draws of their own.
        let palette = lamp.geometry.bone_palette.as_deref().unwrap_or_default();
        let shares = |slot: usize| self.shared.iter().any(|x| x.0 as i64 == palette[slot]);
        let strengths: Vec<_> = lamp.joints.iter().map(|name| self.share(si, name)).collect();
        let owners: Vec<_> =
            faces.iter().map(|f| ids[f[0]]).map(|slot| (glows[slot], strengths[slot], shares(slot))).collect();
        let mut kinds = owners.clone();
        kinds.sort_unstable();
        kinds.dedup();
        for kind in kinds {
            let mut part = _subset(&lamp.geometry, &owners.iter().map(|&x| x == kind).collect::<Vec<_>>());
            let (glow, share, _) = kind;
            let key = (si, glow, share);
            let known = self.strips.iter().find(|(k, _)| *k == key).map(|x| x.1);
            if matches!(glow, Glow::Switched | Glow::Textured) {
                part = lamp_reflector::lay_pattern(part, glow == Glow::Textured);
            }
            part.shader_index = match known {
                Some(index) => index,
                None => {
                    let mut variant = match glow {
                        Glow::Switched | Glow::Textured => switched_lamp(&layer, registry, glow == Glow::Textured)?,
                        Glow::Lit(_) => lamp.strip.clone(),
                    };
                    if let Glow::Lit(steps) = glow {
                        let mat = variant.material.as_deref_mut().ok_or("Missing rear lamp material")?;
                        let multiplier = steps as f64 / GLOW_STEPS;
                        mat.set_value("emissivemultiplier", &[multiplier], "strength of a dark lamp texture")?;
                    }
                    let share = share as f64 / SHARE_STEPS;
                    if share < 1. {
                        let mat = variant.material.as_deref_mut().ok_or("Missing rear lamp material")?;
                        let full = f64::from(mat.value("emissivemultiplier")?[0]);
                        mat.set_value("emissivemultiplier", &[full * share], "part dimmer than the rest of the lamp")?;
                        variant.extras.set(LAMP_SHARE, Value::Float(share));
                    }
                    if let Some(scale) = layer.extras.get("emissive_scale").and_then(Value::as_f64) {
                        let mat = variant.material.as_deref_mut().ok_or("Missing rear lamp material")?;
                        let full = f64::from(mat.value("emissivemultiplier")?[0]);
                        mat.set_value("emissivemultiplier", &[(full * scale).max(0.0)], "user light intensity override")?;
                    }
                    shaders.push(variant);
                    let index = shaders.len() as i64 - 1;
                    self.strips.push((key, index));
                    index
                }
            };
            draws.push(part);
        }
        Ok(draws)
    }
}

/// Whether the light of a material comes from the joints of its vertices.
pub(super) fn shines_with_joint(shader: Option<&str>) -> bool {
    shader == Some(ANIMATED_LAMP)
}

/// Surface of the lamps that glow with the light of a joint, as rows of (bone of the light, bone of the lamp, square
/// metres that look away from the middle of the car, square metres). A dimmer part counts as much less. `bones` has the
/// bone of every palette position and `lights` the lamps with the light of another joint.
pub(super) fn glowing_faces(g: &Geometry, sh: &Shader, bones: &[i64], lights: &[(i64, i64)]) -> Value {
    let v = &g.vertices;
    let glows = matches!(sh.name.as_deref(), Some(ANIMATED_LAMP | REFLECTOR));
    if !glows || v.blend_indices.is_none() || v.blend_weights.is_none() {
        return Value::None;
    }
    let share = sh.extras.get(LAMP_SHARE).and_then(Value::as_f64).unwrap_or(1.);
    let (slots, _) = dominant(v);
    let pos = rows3_f32(&v.positions);
    let mut areas: Vec<(i64, [f64; 2])> = vec![];
    for f in tris(&g.indices) {
        let Some(&bone) = bones.get(slots[f[0]]) else { continue };
        let side = |i: usize| [0, 1, 2].map(|k| (pos[f[i]][k] - pos[f[0]][k]) as f64);
        let normal = crate::skeleton::derive::cross(side(1), side(2));
        let area = share * normal.iter().map(|x| x * x).sum::<f64>().sqrt() / 2.;
        let away: f64 = [0, 1].map(|k| normal[k] * f.map(|i| pos[i][k] as f64).iter().sum::<f64>()).iter().sum();
        let outwards = if away >= 0. { area } else { 0. };
        match areas.iter_mut().find(|(b, _)| *b == bone) {
            Some((_, sum)) => *sum = [sum[0] + outwards, sum[1] + area],
            None => areas.push((bone, [outwards, area])),
        }
    }
    let light = |bone: i64| lights.iter().find(|x| x.0 == bone).map_or(bone, |x| x.1);
    let row = |(b, [outwards, all]): (i64, [f64; 2])| {
        Value::List(vec![Value::Int(light(b).into()), Value::Int(b.into()), Value::Float(outwards), Value::Float(all)])
    };
    Value::List(areas.into_iter().map(row).collect())
}

/// Tail lamps that are no rear lamps, such as buttons on the steering wheel, have no light joint to switch them. They
/// keep the layered material and always glow.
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
                    && matches!(name.as_str(), "indicator_lr" | "indicator_rr"))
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
    /// Built only for lamps that a cover reaches. Emitter geometry stays fixed after construction.
    face_grid: OnceLock<FaceGrid>,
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

/// Numbers for the colour of lamp glass. The lamps of GTA VI have one clear picture on clear, orange and red glass.
const CLEAR_GLASS: u8 = 2;
const ORANGE_GLASS: u8 = 10;
const RED_GLASS: u8 = 14;

impl RearLamp {
    /// Vertex colours of glass over this lamp. `glass` is the colour of its picture, if that is known.
    fn colors(&self, glass: Option<[u8; 3]>) -> [[u8; 4]; 3] {
        // Banshee high-detail lens samples. Keep the per-function bytes
        // exact and use representative values for the varying mask channels.
        let (kind, tint, mask) = match self.name.as_str() {
            // A signal has orange light of its own, so clear glass stays clear. Orange glass shows when it is off.
            name if name.starts_with("indicator_") => {
                (7, if glass.is_none_or(is_red_or_orange) { ORANGE_GLASS } else { CLEAR_GLASS }, 32)
            }
            name if name.starts_with("reversinglight_") => (5, CLEAR_GLASS, 32),
            name if name.starts_with("taillight_") => (5, RED_GLASS, 24),
            _ => (5, RED_GLASS, 36), // brake, including the high-mounted stop light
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

    /// Distance from `p` to the box around the lamp.
    fn distance(&self, p: [f32; 3]) -> f32 {
        (0..3).map(|k| (p[k] - p[k].clamp(self.lo[k], self.hi[k])).powi(2)).sum::<f32>().sqrt()
    }

    fn holds(&self, face: &[[f32; 3]; 3], margin: f32) -> bool {
        face.iter().all(|&p| self.contains(p, margin))
    }

    fn is_tail(&self) -> bool {
        is_tail_joint(&self.name)
    }

    /// Whether a glass triangle lies right on the lamp.
    fn touches(&self, face: &[[f32; 3]; 3]) -> bool {
        let points = samples(face);
        let close = |p: &&[f32; 3]| self.depth_behind(**p, VIEWS[0]).is_some_and(|d| d <= CLOSE);
        2 * points.iter().filter(close).count() >= points.len()
    }

    /// Distance from `p` to the lamp for somebody who looks at the rear of the car.
    fn depth_behind(&self, p: [f32; 3], view: f64) -> Option<f32> {
        // The exact depth rounds to f32 before the reach test, so keep the next value as slack.
        let drop = view * f64::from(COVER_DEPTH.next_up());
        let grid = self.face_grid.get_or_init(|| FaceGrid::new(&self.faces));
        grid.near(&self.faces, p, drop)
            .filter_map(|f| depth(f, p, view))
            .filter(|d| (0. ..=COVER_DEPTH).contains(d))
            .reduce(f32::min)
    }
}

/// Distance from `p` to a triangle along the length of the car, with a view that falls by `view` per metre.
fn depth(face: &Face, p: [f32; 3], view: f64) -> Option<f32> {
    let p = p.map(f64::from);
    // Nearly all triangles of a lamp are to the left or right of the point.
    if face.iter().all(|corner| corner[0] < p[0]) || face.iter().all(|corner| corner[0] > p[0]) {
        return None;
    }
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

/// Share of a surface with another one within `reach` along the car. The caller can narrow the
/// candidate triangles at each sample, but the same depth test decides coverage in either direction.
pub(super) fn overlap<'a, I: Iterator<Item = &'a Face>>(
    faces: &[Face],
    candidates: impl Fn([f32; 3]) -> I,
    reach: f32,
) -> f64 {
    let (mut hidden, mut total) = (0., 0.);
    for f in faces {
        let side = |i: usize, k: usize| f[i][k] - f[0][k];
        let area = (side(1, 0) * side(2, 2) - side(1, 2) * side(2, 0)).abs();
        let points = samples(&f.map(|p| p.map(|x| x as f32)));
        let covered = |&p: &[f32; 3]| candidates(p).any(|o| depth(o, p, 0.).is_some_and(|d| d.abs() <= reach));
        hidden += area * points.into_iter().filter(covered).count() as f64 / points.len() as f64;
        total += area;
    }
    if total > 0. { hidden / total } else { 0. }
}

/// The spots of the picture that these triangles show. None without texture coordinates.
fn places(v: &VertexData, faces: &[[usize; 3]]) -> Vec<Place> {
    let Some(Some(uv)) = v.uvs.first().filter(|u| u.as_ref().is_some_and(|u| u.shape.get(1) == Some(&2))) else {
        return vec![];
    };
    let (pos, uv) = (rows3_f32(&v.positions), uv.to_f32());
    let middle = |f: &[usize; 3]| [0, 1].map(|k| f.iter().map(|&i| uv[2 * i + k]).sum::<f32>() / 3.);
    faces.iter().map(|f| (middle(f), area(f.map(|i| pos[i])))).collect()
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
                face_grid: OnceLock::new(),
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
                lamp.fits_pane(g.1) && overlap(&lamp.faces, |_| g.2.iter(), COVER_DEPTH) >= PANE_COVER
            });
            let pane: Vec<Face> = panes.into_iter().flat_map(|g| g.2.iter().copied()).collect();
            if overlap(&pane, |_| covers.iter().flat_map(|g| &g.2), COVER_DEPTH) <= PANE_OVERLAP {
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

    /// Whether `bind` makes a piece of glass on this source bone the glass of a lamp.
    pub(super) fn covers(&self, piece: &[[[f32; 3]; 3]], bones: &[Bone], bone: usize) -> bool {
        self.lamps.iter().any(|l| l.name.eq_ignore_ascii_case(&bones[bone].name))
            || self.is_cover(piece, carrier(bones, bone))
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
        // Tail lamps fill most of a cluster. The other lamps behind the same glass need it more.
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

    /// The lamp for a triangle of a cover without an owner: the closest tail lamp, else the closest lamp. A cover can
    /// reach further round the corner of the car than its lamps. As window glass that piece would be missing.
    fn nearest(&self, face: &[[f32; 3]; 3], part: usize) -> Option<usize> {
        let centre = samples(face)[0];
        let away = |i: &usize| (!self.lamps[*i].is_tail(), self.lamps[*i].distance(centre));
        (0..self.lamps.len()).filter(|&i| self.lamps[i].part == part).min_by(|a, b| {
            let (a, b) = (away(a), away(b));
            a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
        })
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
        let (pos, faces) = (rows3_f32(&lens.vertices.positions), tris(&lens.indices));
        let close: Vec<bool> = faces.iter().map(|f| own.touches(&f.map(|i| pos[i]))).collect();
        let on: Vec<_> = faces.iter().zip(&close).filter(|(_, close)| **close).map(|(f, _)| *f).collect();
        let surface: Vec<Face> = on.iter().map(|f| f.map(|i| pos[i].map(f64::from))).collect();
        if on.is_empty() || overlap(&own.faces, |_| surface.iter(), CLOSE) < CLOSE_COVER {
            return vec![(lens, None)];
        }
        let Some(colour) = self.glass.solid_colour(picture, &places(&lens.vertices, &on)) else {
            return vec![(lens, None)];
        };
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
            || !(glass || rear_overlay(sh))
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
                let face = faces[i].map(|j| pos[j]);
                owners[i] = insert.or_else(|| self.owner(&face, part, explicit)).or_else(|| self.nearest(&face, part));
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
                let glass = if clear {
                    clear_lens(&mut lens);
                    Some(SHARED_GLASS)
                } else {
                    let own = |name| self.glass.colour(name, &places(&lens.vertices, &tris(&lens.indices)));
                    colour.or_else(|| picture.as_deref().and_then(own))
                };
                let lamp = &self.lamps[i];
                let n = lens.vertices.count();
                lens.vertices.colors = lamp
                    .colors(glass)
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
#[derive(Default)]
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
        if !geometries.iter().any(|g| v_shader(&shaders[g.shader_index as usize]) == "vehicle_vehglass") {
            return Ok(Self::default());
        }
        let boxes = _tail_boxes(geometries, bones, shaders);
        let mut emissive = HashSet::new();
        for s in shaders {
            if v_shader(s).starts_with("vehicle_lightsemissive")
                && material(s).schema.name.as_deref() == Some("standard_vehicle_emissive_layer")
            {
                if let Some(t) = source_texture(_diffuse(s)?) {
                    emissive.insert(source_name(&t).to_string());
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
        // The rear window of a hatchback is on the boot too, so there the glass must use the texture of the lamps.
        let lamp_texture = self.emissive.contains(source_name(&tex));
        let shared = lamp_texture || ids.iter().any(|&i| tail[i]);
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

    #[test]
    fn glass_setup_only_uses_the_selected_meshes() {
        let shader = |source: &str, name: &str| {
            let mut sh = Shader { name: Some(name.into()), ..Default::default() };
            sh.extras.set("v_shader", source);
            sh
        };
        let shaders = [
            shader("vehicle_vehglass", "standard_vehicle_glass"),
            shader("vehicle_lightsemissive", "standard_vehicle_emissive_layer"),
            shader("vehicle_decal2", "standard_vehicle_alpha"),
        ];
        let bones = ["door_dside_f", "windscreen", "taillight_l"].map(|name| Bone {
            name: name.into(), ..Default::default()
        });
        let draw = |shader_index, bone| Geometry {
            shader_index, bone_palette: Some(vec![bone]), ..Default::default()
        };
        let level = |geometries| Some(ir::Lod {
            models: vec![ir::Model { geometries, ..Default::default() }], ..Default::default()
        });
        let d = ir::Drawable {
            lods: vec![
                level(vec![draw(0, 0)]), // Mirror signal on a door
                level(vec![draw(0, 1)]), // Windscreen only
                level(vec![draw(1, 2), draw(2, 0)]), // Emitter and unrelated decal
                level(vec![draw(2, 2)]), // Rear cover drawn with a decal
            ],
            ..Default::default()
        };
        let usage = |slots: &[usize]| {
            let used = GlassUse::selected(&d, slots, &shaders, &bones);
            (used.windows, used.front, used.rear)
        };
        assert_eq!(usage(&[2]), (false, false, false));
        assert_eq!(usage(&[2, 2]), (false, false, false));
        assert_eq!(usage(&[2, 0]), (true, true, true));
        assert_eq!(usage(&[3]), (false, false, true));
        assert_eq!(usage(&[1, 3]), (true, false, true));
    }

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

    /// Glass at the rear on the first bone, with these texture coordinates.
    fn glass_triangle(uv: [f32; 6]) -> Geometry {
        Geometry {
            bone_palette: Some(vec![0]),
            indices: NdArray::from_u32(vec![1, 3], &[0, 1, 2]),
            vertices: VertexData {
                positions: NdArray::from_f32(vec![3, 3], &[-0.8, -2., 0.5, -0.7, -2., 0.5, -0.7, -2., 0.6]),
                uvs: vec![Some(NdArray::from_f32(vec![3, 2], &uv))],
                blend_weights: Some(NdArray::from_u8(vec![3, 1], &[255; 3])),
                blend_indices: Some(NdArray::from_u8(vec![3, 1], &[0; 3])),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn only_red_or_orange_glass_colours_a_signal() -> Result<(), String> {
        let reg = ShaderRegistry::load()?;
        let source = Shader { name: Some("vehicle_vehglass".into()), ..Default::default() };
        let number = |lamp: &str, own: bool, colour: Option<[u8; 4]>| -> Result<u8, String> {
            let mut glass = mapped(&reg, &source, "standard_vehicle_glass", 1)?;
            if !own {
                glass.material = Some(Box::new(reg.instantiate("standard_vehicle_glass", Some(1))?));
            }
            let picture = |pixel: [u8; 4]| ir::Texture {
                width: 1,
                height: 1,
                dxgi_format: 28,
                mips: vec![pixel.to_vec()].into(),
                ..Default::default()
            };
            let textures = colour.map(|c| ("fixture".to_string(), picture(c))).into_iter().collect();
            let bones = [Bone { name: lamp.into(), parent: -1, ..Default::default() }];
            let lamp = RearLamp {
                name: lamp.into(),
                joint: 1,
                lo: [-0.8, -2., 0.5],
                hi: [-0.7, -2., 0.6],
                ..Default::default()
            };
            let glass_pictures = LensGlass::new(Some(&textures), Some("car"));
            let mut lenses = RearLenses { lamps: vec![lamp], glass: glass_pictures, ..Default::default() };
            let g = glass_triangle([0.5; 6]);
            let parts = lenses.bind(g, &bones, &mut vec![glass], &reg, &mut Default::default())?;
            let lens = &parts.iter().find(|(_, lamp)| lamp.is_some()).ok_or("the lamp has no lens")?.0;
            Ok(lens.vertices.colors[1].as_ref().ok_or("no glass number")?.data[0])
        };
        let (dark, red) = ([8, 28, 24, 42], [181, 0, 0, 127]);
        for signal in ["indicator_lr", "indicator_rm"] {
            assert_eq!(number(signal, true, Some(dark))?, CLEAR_GLASS);
            assert_eq!(number(signal, true, Some(red))?, ORANGE_GLASS);
            // The clear lens of the stock cars, and a picture that did not come with the car.
            assert_eq!(number(signal, false, None)?, CLEAR_GLASS);
            assert_eq!(number(signal, true, None)?, ORANGE_GLASS);
        }
        assert_eq!(number("taillight_l", true, Some(dark))?, RED_GLASS);
        assert_eq!(number("reversinglight_l", true, Some(red))?, CLEAR_GLASS);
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
            let g = glass_triangle([0.45, 0.22, 0.5, 0.22, 0.5, 0.25]);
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
            "taillight_l_spare",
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
        // A tail lamp shows its picture with the light, also when it borrows that.
        let tail = &draws[2];
        assert_eq!(dominant(&tail.vertices).0, [4; 3]);
        let strip = material(&shaders[tail.shader_index as usize]);
        assert_eq!(strip.schema.name.as_deref(), Some(ANIMATED_LAMP));
        assert_eq!(strip.value("emissivemultiplier")?, [1.]);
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
    fn rear_depth_matches_all_faces_at_both_view_angles() {
        // Tiny strips with gaps between them, plus a triangle spanning the grid.
        let mut faces: Vec<Face> = (0..32).flat_map(|i| (0..32).map(move |j| {
            let (x, z) = (i as f64 / 128., j as f64 / 128.);
            [[x, 0.09, z], [x + 0.005, 0.09, z], [x, 0.09, z + 0.005]]
        })).collect();
        faces.push([[0., 0.1, 0.], [0.25, 0.1, 0.], [0., 0.1, 0.25]]);
        let lamp = RearLamp { faces, ..Default::default() };
        for view in VIEWS {
            for i in -1..=33 {
                for j in -1..=34 {
                    let p = [i as f32 / 128., 0., j as f32 / 128.];
                    let full = lamp.faces.iter().filter_map(|f| depth(f, p, view))
                        .filter(|d| (0. ..=COVER_DEPTH).contains(d)).reduce(f32::min);
                    assert_eq!(lamp.depth_behind(p, view), full, "{p:?} at {view}");
                }
            }
        }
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
        // A piece of a cover further away goes to the tail lamp, although the signal is closer.
        assert_eq!(lenses.nearest(&glass(-1.3, 0.5, 0.02), 0), tail);
        assert_eq!(lenses.nearest(&glass(-1.3, 0.5, 0.02), 1), None);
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
        let solid = ir::Texture { width: 4, height: 4, dxgi_format: 28, mips: mips.into(), ..Default::default() };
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
            // The whole cover belongs to the lamp, also the piece around the corner.
            let sizes: Vec<_> = parts.iter().map(|p| (p.0.indices.size() / 3, p.1)).collect();
            assert_eq!(sizes, [(2, None), (2, Some(5))]);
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
        assert!(SplitLenses::new(&[], &bones, &[])?.lamp_y.is_empty());
        let mut glass = Shader::default();
        glass.extras.set("v_shader", "vehicle_vehglass");
        let panel = Geometry { shader_index: 0, ..Default::default() };
        assert_eq!(SplitLenses::new(&[panel], &bones, &[glass])?.lamp_y, [-2.5, -2.5]);
        Ok(())
    }

    #[test]
    fn switched_lamps_keep_diffuse_uvs_and_native_glow_on_a_shared_atlas() -> Result<(), String> {
        let reg = ShaderRegistry::load()?;
        let source = Shader { name: Some("vehicle_lightsemissive".into()), ..Default::default() };
        let mut shaders = vec![mapped(&reg, &source, LAYER_LAMP, 3)?];
        // One material for front, red brake, amber signal and grey reverse and a black one.
        let bones = ["indicator_lf", "brakelight_r", "indicator_lr", "reversinglight_l", "brakelight_m"]
            .map(|name| Bone { name: name.into(), ..Default::default() });
        let atlas = ir::Texture {
            width: 4, height: 1, dxgi_format: 28,
            mips: vec![vec![90, 0, 0, 200, 120, 40, 0, 180, 60, 60, 60, 255, 0, 0, 0, 255]].into(),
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
        let native = reg.instantiate(ANIMATED_LAMP, Some(0))?;
        let stock = reg.instantiate(REFLECTOR, Some(0))?;
        // Without its pixels, a lamp gets the picture of the game.
        for textures in [Some(&textures), None] {
            let mut emitters = RearEmitters::new(textures, vec![], vec![]);
            emitters.measure([&g].into_iter(), &bones, &shaders, &reg)?;
            let parts = emitters.split(g.clone(), &bones, &mut shaders, &reg, &mut Default::default())?;
            assert_eq!(parts.len(), 1);
            let part = &parts[0];
            let mat = material(&shaders[part.shader_index as usize]);
            assert_eq!(mat.schema.name.as_deref(), Some(ANIMATED_LAMP));
            assert_eq!(mat.texture("EmissiveTex")?, native.texture("EmissiveTex")?);
            assert_eq!(mat.value("emissivemultiplier")?, [1.]);
            let picture = mat.texture("DiffuseTex")?;
            if textures.is_some() {
                assert_eq!(source_texture(picture).as_deref(), Some("fixture"));
            } else {
                assert_eq!(picture, stock.texture("DiffuseTex")?);
            }
            let uv = part.vertices.uvs[0].as_ref().unwrap().to_f32();
            let second = part.vertices.uvs[1].as_ref().unwrap().to_f32();
            let mut seen = [false; 5];
            for (i, slot) in dominant(&part.vertices).0.into_iter().enumerate() {
                seen[slot] = true;
                assert!(textures.is_none() || uv[2 * i..2 * i + 2] == [us[slot], 0.5]);
                assert_ne!(second[2 * i + 1], 0.5);
            }
            assert!(seen.into_iter().all(|x| x));
        }
        Ok(())
    }


    #[test]
    fn mixed_lamps_keep_separate_pictures_and_uvs_per_draw() -> Result<(), String> {
        let reg = ShaderRegistry::load()?;
        let source = Shader { name: Some("vehicle_lightsemissive".into()), ..Default::default() };
        let mut sh = mapped(&reg, &source, LAYER_LAMP, 3)?;
        let mat = sh.material.as_deref_mut().unwrap();
        let mut tail = Dict::new();
        tail.set("source_texture", "Tail");
        let slot = mat.schema.param("EmissiveTex")?.slot.unwrap() as usize;
        mat.textures[slot] = Some(tail);
        let mut missing = sh.clone();
        let mat = missing.material.as_deref_mut().unwrap();
        let slot = mat.schema.param("DiffuseTex")?.slot.unwrap() as usize;
        mat.textures[slot] = None;

        let atlas = |left, right| ir::Texture {
            width: 2, height: 1, dxgi_format: 28,
            mips: vec![vec![left, 0, 0, 255, right, 0, 0, 255]].into(),
            ..Default::default()
        };
        let textures = HashMap::from([("fixture".to_owned(), atlas(60, 90)), ("tail".to_owned(), atlas(120, 180))]);
        let bones = ["taillight_l", "brakelight_l"].map(|name| Bone { name: name.into(), ..Default::default() });
        // Alternate between the two lamps twice. Only the first draw has a diffuse picture.
        let draw = |shader_index| Geometry {
            shader_index,
            bone_palette: Some(vec![0, 1]),
            indices: NdArray::from_u32(vec![4, 3], &[0, 1, 2, 3, 4, 5].repeat(2)),
            vertices: VertexData {
                positions: NdArray::from_f32(vec![6, 3], &[0., 0., 0., 1., 0., 0., 0., 0., 1.].repeat(2)),
                uvs: vec![
                    Some(NdArray::from_f32(vec![6, 2], &[0.25, 0.5].repeat(6))),
                    Some(NdArray::from_f32(vec![6, 2], &[0.75, 0.5].repeat(6))),
                ],
                blend_weights: Some(NdArray::from_u8(vec![6, 1], &[255; 6])),
                blend_indices: Some(NdArray::from_u8(vec![6, 1], &[0, 0, 0, 1, 1, 1])),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut emitters = RearEmitters::new(Some(&textures), vec![], vec![]);
        emitters.measure([draw(0), draw(1)].iter(), &bones, &[sh, missing], &reg)?;
        for i in [0, 1] {
            assert_eq!(emitters.shown[&(i, family("taillight_l"))], linear(180));
        }
        assert_eq!(emitters.shown[&(0, family("brakelight_l"))], linear(60));
        assert_eq!(emitters.shown[&(1, family("brakelight_l"))], FULL_STRENGTH);
        Ok(())
    }

    #[test]
    fn dark_lamp_textures_get_full_strength_per_lamp() -> Result<(), String> {
        assert_eq!([255, 188, 100, 0].map(|p| glow_for(p, 3.).round()), [3., 6., 24., 30.]);
        let reg = ShaderRegistry::load()?;
        let source = Shader { name: Some("vehicle_lightsemissive".into()), ..Default::default() };
        let mut shaders = vec![mapped(&reg, &source, "standard_vehicle_emissive_layer", 3)?];
        // Left half dark red, right half white.
        let atlas = ir::Texture {
            width: 2,
            height: 1,
            dxgi_format: 28,
            mips: vec![vec![80, 0, 0, 255, 255, 255, 255, 255]].into(),
            ..Default::default()
        };
        let textures = HashMap::from([("fixture".to_string(), atlas)]);
        let bones =
            ["taillight_m_spare", "reversinglight_m"].map(|n| Bone { name: n.into(), ..Default::default() });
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
        let mut emitters = RearEmitters::new(Some(&textures), vec![], vec![]);
        emitters.measure([&g].into_iter(), &bones, &shaders, &reg)?;
        let parts = emitters.split(g, &bones, &mut shaders, &reg, &mut Default::default())?;
        let glow: Vec<_> = parts
            .iter()
            .map(|p| {
                let mat = material(&shaders[p.shader_index as usize]);
                assert_eq!(mat.schema.name.as_deref(), Some(ANIMATED_LAMP));
                (dominant(&p.vertices).0[0], mat.value("emissivemultiplier").unwrap()[0])
            })
            .collect();
        // The dark picture of the tail lamp gets a stronger glow, and the brighter one of the other lamp does not count.
        assert_eq!(glow, [(1, 1.), (0, 12.5)]);
        Ok(())
    }

    #[test]
    fn all_pieces_of_a_lamp_and_both_sides_get_one_strength() -> Result<(), String> {
        let reg = ShaderRegistry::load()?;
        let source = Shader { name: Some("vehicle_lightsemissive".into()), ..Default::default() };
        let mut shaders = vec![mapped(&reg, &source, LAYER_LAMP, 3)?];
        let mips = vec![[100, 188, 255].map(|r| [r, 0, 0, 255]).concat()];
        let atlas = ir::Texture { width: 3, height: 1, dxgi_format: 28, mips: mips.into(), ..Default::default() };
        let textures = HashMap::from([("fixture".to_string(), atlas)]);
        let bones =
            ["taillight_l", "taillight_r", "taillight_m"].map(|n| Bone { name: n.into(), ..Default::default() });
        // One triangle with this width on a joint, with the picture's column `u`.
        let piece = |bone, u: f32, width: f32| Geometry {
            bone_palette: Some(vec![bone]),
            indices: NdArray::from_u32(vec![1, 3], &[0, 1, 2]),
            vertices: VertexData {
                positions: NdArray::from_f32(vec![3, 3], &[0., 0., 0., width, 0., 0., 0., 0., 0.1]),
                uvs: vec![Some(NdArray::from_f32(vec![3, 2], &[u, 0.5].repeat(3)))],
                blend_weights: Some(NdArray::from_u8(vec![3, 1], &[255; 3])),
                blend_indices: Some(NdArray::from_u8(vec![3, 1], &[0; 3])),
                ..Default::default()
            },
            ..Default::default()
        };
        // Most of the outer lamps shows the dark part of the picture, although more of their triangles are bright.
        let [dark, middle, bright] = [0.2, 0.5, 0.8];
        let lamps = [piece(0, dark, 0.9), piece(0, bright, 0.1), piece(1, bright, 0.2), piece(2, middle, 0.1)];
        let mut emitters = RearEmitters::new(Some(&textures), vec![], vec![]);
        emitters.measure(lamps.iter(), &bones, &shaders, &reg)?;
        let mut glow = vec![];
        for g in lamps {
            let parts = emitters.split(g, &bones, &mut shaders, &reg, &mut Default::default())?;
            assert_eq!(parts.len(), 1);
            glow.extend(material(&shaders[parts[0].shader_index as usize]).value("emissivemultiplier")?);
        }
        assert_eq!(glow, [7.8, 7.8, 7.8, 2.]);
        Ok(())
    }

    #[test]
    fn headlights_wait_for_their_light_only_on_vehicles_that_have_one() -> Result<(), String> {
        let reg = ShaderRegistry::load()?;
        let source = Shader { name: Some("vehicle_lightsemissive".into()), ..Default::default() };
        for (headlights, joint, expected) in [
            (true, "headlight_l", ANIMATED_LAMP),
            (true, "headlight_hi_r", ANIMATED_LAMP),
            (false, "headlight_l", LAYER_LAMP),
            (false, "headlight_hi_r", LAYER_LAMP),
            (false, "brakelight_l", ANIMATED_LAMP),
        ] {
            let bones = [Bone { name: joint.into(), ..Default::default() }];
            let mut shaders = vec![mapped(&reg, &source, LAYER_LAMP, 3)?];
            let mut emitters = RearEmitters { headlights, ..Default::default() };
            let lamp = rear_triangle(0, 0.5, true);
            let parts = emitters.split(lamp, &bones, &mut shaders, &reg, &mut Default::default())?;
            let names: Vec<_> = parts.iter().map(|g| shaders[g.shader_index as usize].name.as_deref()).collect();
            assert_eq!(names, [Some(expected)], "{joint}");
        }
        Ok(())
    }

    #[test]
    fn a_tail_lamp_follows_its_joint_and_lists_its_surface() -> Result<(), String> {
        let reg = ShaderRegistry::load()?;
        let source = Shader { name: Some("vehicle_lightsemissive".into()), ..Default::default() };
        let mut shaders = vec![mapped(&reg, &source, "standard_vehicle_emissive_layer", 3)?];
        let bones = ["taillight_l", "misc_a"].map(|n| Bone { name: n.into(), ..Default::default() });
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
        let parts = RearEmitters::default().split(g.clone(), &bones, &mut shaders, &reg, &mut Default::default())?;
        let shader = |i: usize| &shaders[parts[i].shader_index as usize];
        assert_eq!([0, 1].map(|i| shader(i).name.as_deref()), [Some(LAYER_LAMP), Some(ANIMATED_LAMP)]);
        let lamp = material(shader(1));
        assert_eq!(lamp.value("emissivemultiplier")?, [1.]);
        assert_eq!(source_texture(lamp.texture("EmissiveTex")?).as_deref(), Some("fixture"));
        assert!(glowing_faces(&parts[0], shader(0), &[7, 8], &[]).is_none());
        for (lights, light) in [(&[][..], 7), (&[(7, 5)], 5)] {
            let rows = glowing_faces(&parts[1], shader(1), &[7, 8], lights);
            let row = rows.as_seq().unwrap()[0].as_seq().unwrap();
            assert_eq!((rows.as_seq().unwrap().len(), row[0].as_int(), row[1].as_int()), (1, Some(light), Some(7)));
            assert!((row[2].as_f64().unwrap() - 0.01).abs() < 1e-6);
        }
        // A lamp with the light of another joint is a draw of its own, with the same material.
        for (other, shared, draws) in [
            ("taillight_m", vec![], 1),
            ("taillight_m", vec![(1, 0)], 2),
            ("taillight_l_spare_door_dside_r", vec![(1, 0)], 2),
        ] {
            let bones = ["taillight_l", other].map(|n| Bone { name: n.into(), ..Default::default() });
            let mut emitters = RearEmitters::new(None, shared, vec![]);
            let parts = emitters.split(g.clone(), &bones, &mut shaders, &reg, &mut Default::default())?;
            assert_eq!(parts.len(), draws);
            assert!(parts.iter().all(|p| p.shader_index == parts[0].shader_index));
        }
        Ok(())
    }

    /// One triangle with this lamp material and column of its picture on the first bone, 2 m behind the middle of the
    /// car.
    fn rear_triangle(shader_index: i64, u: f32, facing_back: bool) -> Geometry {
        let corners = [[0., -2., 0.], [0.2, -2., 0.], [0., -2., 0.1]].concat();
        Geometry {
            shader_index,
            bone_palette: Some(vec![0]),
            indices: NdArray::from_u32(vec![1, 3], if facing_back { &[0, 1, 2] } else { &[0, 2, 1] }),
            vertices: VertexData {
                positions: NdArray::from_f32(vec![3, 3], &corners),
                uvs: vec![Some(NdArray::from_f32(vec![3, 2], &[u, 0.5].repeat(3)))],
                blend_weights: Some(NdArray::from_u8(vec![3, 1], &[255; 3])),
                blend_indices: Some(NdArray::from_u8(vec![3, 1], &[0; 3])),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn a_dim_frame_stays_dimmer_than_its_lamp() -> Result<(), String> {
        let reg = ShaderRegistry::load()?;
        let source = Shader { name: Some("vehicle_lightsemissive".into()), ..Default::default() };
        let mips = vec![[89, 188, 255].map(|v| [v, v, v, 255]).concat()];
        let atlas = ir::Texture { width: 3, height: 1, dxgi_format: 28, mips: mips.into(), ..Default::default() };
        let textures = HashMap::from([("fixture".to_string(), atlas)]);
        let [tenth, half, white] = [0.2, 0.5, 0.8];
        // Strength of the two materials, the picture on them, and how much of the lamps shines.
        for (materials, pictures, expected) in [
            ([1.5, 0.45], Some([half, half]), [100., 30.]),
            ([3., 1.], Some([tenth, white]), [30., 100.]),
            // Both overexposed, and both without a picture.
            ([450., 20.], Some([half, tenth]), [100., 100.]),
            ([3., 0.45], None, [100., 45.]),
        ] {
            for joint in ["taillight_l", "brakelight_l", "reversinglight_l"] {
                let bones = [Bone { name: joint.into(), ..Default::default() }];
                let mut shaders = vec![mapped(&reg, &source, LAYER_LAMP, 3)?, mapped(&reg, &source, LAYER_LAMP, 3)?];
                let parts = [0, 1].map(|i| rear_triangle(i as i64, pictures.map_or(half, |p| p[i]), true));
                let mut emitters = RearEmitters::new(pictures.map(|_| &textures), vec![], materials.to_vec());
                emitters.measure(parts.iter(), &bones, &shaders, &reg)?;
                for (g, expected) in parts.into_iter().zip(expected) {
                    let part = &emitters.split(g, &bones, &mut shaders, &reg, &mut Default::default())?[0];
                    let sh = &shaders[part.shader_index as usize];
                    let rows = glowing_faces(part, sh, &[4], &[]);
                    let area = rows.as_seq().unwrap()[0].as_seq().unwrap()[2].as_f64().unwrap();
                    assert_eq!((area * 1e4).round(), expected, "{joint} {materials:?}");
                    if !is_tail_joint(joint) {
                        let strength = material(sh).value("emissivemultiplier")?[0];
                        assert!((f64::from(strength) - expected / 100.).abs() < 1e-6, "{joint} {materials:?}");
                    }
                }
            }
        }
        Ok(())
    }

    #[test]
    fn only_the_front_of_a_lamp_looks_outwards() {
        let sh = Shader { name: Some(ANIMATED_LAMP.into()), ..Default::default() };
        for (facing_back, outwards) in [(true, 100.), (false, 0.)] {
            let rows = glowing_faces(&rear_triangle(0, 0.5, facing_back), &sh, &[4], &[]);
            let row = rows.as_seq().unwrap()[0].as_seq().unwrap();
            assert_eq!([2, 3].map(|i| (row[i].as_f64().unwrap() * 1e4).round()), [outwards, 100.]);
        }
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

    #[test]
    fn switched_faces_keeps_multi_triangle_lamps_connected_to_chassis_but_avoids_diagonal_quad_splits() -> Result<(), String> {
        let reg = ShaderRegistry::load()?;
        let sh = mapped(
            &reg,
            &Shader {
                name: Some("vehicle_lightsemissive".into()),
                ..Default::default()
            },
            LAYER_LAMP,
            3,
        )?;
        let bones = vec![
            Bone { name: "chassis".into(), ..Default::default() },
            Bone { name: "taillight_l".into(), ..Default::default() },
        ];
        // 2-triangle quad split across taillight_l and chassis -> must not split diagonally (returns None).
        let quad = Geometry {
            bone_palette: Some(vec![0, 1]),
            indices: NdArray::from_u16(vec![6], &[0, 1, 2, 0, 2, 3]),
            vertices: VertexData {
                positions: NdArray::from_f32(vec![4, 3], &[0., 0., 0., 1., 0., 0., 1., 1., 0., 0., 1., 0.]),
                blend_indices: Some(NdArray::from_u8(vec![4, 4], &[1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0])),
                blend_weights: Some(NdArray::from_u8(vec![4, 4], &[255, 0, 0, 0].repeat(4))),
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(switched_faces(&quad, &bones, true, &sh, &reg).is_none());

        // 4-triangle mesh sharing an edge between taillight_l (2 tris) and chassis (2 tris) -> keeps taillight_l faces.
        let mesh = Geometry {
            bone_palette: Some(vec![0, 1]),
            indices: NdArray::from_u16(vec![12], &[0, 1, 2, 0, 2, 3, 2, 3, 4, 2, 4, 5]),
            vertices: VertexData {
                positions: NdArray::from_f32(vec![6, 3], &[0., 0., 0., 1., 0., 0., 1., 1., 0., 0., 1., 0., 1., 2., 0., 0., 2., 0.]),
                blend_indices: Some(NdArray::from_u8(vec![6, 4], &[1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])),
                blend_weights: Some(NdArray::from_u8(vec![6, 4], &[255, 0, 0, 0].repeat(6))),
                ..Default::default()
            },
            ..Default::default()
        };
        let mask = switched_faces(&mesh, &bones, true, &sh, &reg).expect("4-tri lamp mesh must keep switched faces");
        assert_eq!(mask, vec![true, true, false, false]);
        Ok(())
    }
}
