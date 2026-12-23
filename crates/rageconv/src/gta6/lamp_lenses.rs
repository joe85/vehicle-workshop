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
use std::collections::HashSet;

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

fn source_texture(d: Option<&Dict>) -> Option<String> {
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

fn _lens_material(shader: &Shader, registry: &ShaderRegistry) -> Result<Shader, String> {
    let mut mat = registry.instantiate("standard_vehicle_alpha", Some(1))?;
    let slot = mat.schema.param("DiffuseTex")?.slot.unwrap() as usize;
    mat.textures[slot] = _diffuse(shader)?.cloned();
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

fn lower_starts(name: &str, prefixes: &[&str]) -> bool {
    let n = name.to_lowercase();
    prefixes.iter().any(|p| n.starts_with(p))
}

/// The whole geometry (copy.copy with copied vertices) or the masked/unmasked parts.
fn split_off(g: Geometry, mask: &[bool], out: &mut Vec<Geometry>) -> Geometry {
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

#[derive(Default)]
pub(super) struct RearEmitters {
    animated: Variants,
    other: Variants,
}

impl RearEmitters {
    pub(super) fn split(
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
            || sh.name.as_deref() != Some("standard_vehicle_emissive_layer")
            || !registry.contains(ANIMATED_LAMP)
            || palette.is_empty()
            || v.blend_indices.is_none()
            || v.blend_weights.is_none()
        {
            return split_rear_emitter(g, bones, shaders, registry, &mut self.other, report);
        }

        // Never animate a triangle across two independently switched lights.
        let red: Vec<_> = palette
            .iter()
            .map(|&b| {
                matches!(
                    bones[b as usize].name.to_ascii_lowercase().as_str(),
                    "taillight_l"
                        | "taillight_r"
                        | "taillight_m"
                        | "brakelight_l"
                        | "brakelight_r"
                        | "brakelight_m"
                )
            })
            .collect();
        let (ids, weights) = dominant(v);
        let mask: Vec<_> = tris(&g.indices)
            .iter()
            .map(|face| {
                let id = ids[face[0]];
                red[id] && face.iter().all(|&i| weights[i] == 255 && ids[i] == id)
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
        lamp.shader_index = if let Some(index) = variant_of(&self.animated, si) {
            index
        } else {
            let index = shaders.len() as i64;
            shaders.push(animated_lamp(&shaders[si as usize], registry)?);
            self.animated.push((si, index));
            index
        };
        // GTA V uses vertex alpha for lamp IDs. Use the native strip's
        // white modulation and red control stream from vertex_requirements.
        lamp.vertices.colors.clear();
        lamp.vertices.uvs.truncate(2);
        let repaired = repair_shared_atlas_uv(
            &mut lamp.vertices,
            material(&shaders[lamp.shader_index as usize]),
        )?;
        let uv_note = if repaired {
            " (blank UV1 repaired from shared atlas)"
        } else {
            ""
        };
        report.add(
            "approximation",
            "materials",
            format!(
            "{} running/brake light triangles use {ANIMATED_LAMP} on their source joints{uv_note}",
            lamp.indices.size() / 3
        ),
        );
        draws.push(lamp);
        Ok(draws)
    }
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
struct RearLamp {
    name: String,
    joint: i64,
    lo: [f32; 3],
    hi: [f32; 3],
}

impl RearLamp {
    fn colors(&self) -> [[u8; 4]; 3] {
        // Banshee high-detail lens samples. Keep the per-function bytes
        // exact and use representative values for the varying mask channels.
        let (kind, tint, mask) = match self.name.as_str() {
            "indicator_lr" | "indicator_rr" => (7, 10, 32),
            "reversinglight_l" | "reversinglight_r" => (5, 2, 32),
            "taillight_l" | "taillight_r" => (5, 14, 24),
            _ => (5, 14, 36), // brake, including the high-mounted stop light
        };
        [[63, 255, kind, 255], [tint, 0, 0, mask], [128, 0, 128, 0]]
    }

    fn fits_insert(&self, bounds: Box3) -> bool {
        // An entire separate insert can be skinned to the surrounding
        // assembly. Require both edges on all axes to match within 15 mm.
        (0..3).all(|k| {
            (self.lo[k] - bounds.0[k]).abs() < 0.015 && (self.hi[k] - bounds.1[k]).abs() < 0.015
        })
    }

    fn contains(&self, p: [f32; 3]) -> bool {
        (0..3).all(|k| (self.lo[k] - 0.025..=self.hi[k] + 0.025).contains(&p[k]))
    }
}

#[derive(Default)]
pub(super) struct RearLenses {
    lamps: Vec<RearLamp>,
    variants: Variants,
}

impl RearLenses {
    pub(super) fn new(d: &ir::Drawable, source: &[Bone], target: &[Bone]) -> Self {
        let mut result = Self::default();
        for (name, lo, hi) in crate::skeleton::derive::rear_lamp_bounds(d, source) {
            let glass = format!("{name}_glass");
            let Some(joint) = target.iter().position(|b| {
                b.name.eq_ignore_ascii_case(&glass)
                    && target
                        .get(b.parent as usize)
                        .is_some_and(|p| p.name.eq_ignore_ascii_case(&name))
            }) else {
                continue;
            };
            result.lamps.push(RearLamp {
                name,
                joint: joint as i64,
                lo,
                hi,
            });
        }
        result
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
        let palette = g.bone_palette.as_ref().unwrap();
        let (ids, weights) = dominant(v);
        let pos = rows3_f32(&v.positions);
        let faces = tris(&g.indices);
        let mut owners = vec![None; faces.len()];
        for (slot, &bone) in palette.iter().enumerate() {
            let name = bones[bone as usize].name.to_ascii_lowercase();
            let explicit = self.lamps.iter().position(|l| l.name == name);
            // Some authors place both ends in a single glass draw. Never
            // redirect windows, body paint, badges on trim or blended faces.
            if explicit.is_none()
                && !(glass && (name == "light" || name == "bodyshell" || name.starts_with("misc_")))
            {
                continue;
            }
            let mut group = vec![];
            let mut lo = [f32::INFINITY; 3];
            let mut hi = [f32::NEG_INFINITY; 3];
            for (i, face) in faces.iter().enumerate() {
                if !face
                    .iter()
                    .all(|&j| ids[j] == slot && weights[j] == 255 && pos[j][1] < 0.)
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
                .filter(|(_, l)| l.fits_insert((lo, hi)));
            let owner = match (inserts.next(), inserts.next()) {
                (Some((i, _)), None)
                    if explicit.is_some_and(|j| self.lamps[j].name.starts_with("taillight_")) =>
                {
                    Some(i)
                }
                _ => explicit,
            };
            for i in group {
                owners[i] = owner.or_else(|| {
                    let mut matches = self
                        .lamps
                        .iter()
                        .enumerate()
                        .filter(|(_, l)| faces[i].iter().all(|&j| l.contains(pos[j])));
                    let (k, _) = matches.next()?;
                    matches.next().is_none().then_some(k)
                });
            }
        }
        if owners.iter().all(Option::is_none) {
            return Ok(vec![(g, None)]);
        }
        let variant = if let Some(index) = variant_of(&self.variants, si) {
            index
        } else {
            let mut lens = if alpha {
                sh.clone()
            } else {
                _lens_material(sh, registry)?
            };
            let mat = lens
                .material
                .as_deref_mut()
                .ok_or("missing rear lens material")?;
            mat.set_value("fresnel", &[0.], "native rear lens")?;
            mat.set_value("bumpiness", &[0.01], "native rear lens")?;
            mat.set_value(0x2eee1528u32, &[0.21], "native rear lens")?;
            let index = shaders.len() as i64;
            shaders.push(lens);
            self.variants.push((si, index));
            index
        };
        let mut draws = Vec::new();
        if owners.iter().any(Option::is_none) {
            draws.push((
                _subset(&g, &owners.iter().map(Option::is_none).collect::<Vec<_>>()),
                None,
            ));
        }
        for (i, lamp) in self.lamps.iter().enumerate() {
            let mask: Vec<_> = owners.iter().map(|&x| x == Some(i)).collect();
            if !mask.contains(&true) {
                continue;
            }
            let mut lens = _subset(&g, &mask);
            lens.shader_index = variant;
            let n = lens.vertices.count();
            lens.vertices.colors = lamp
                .colors()
                .iter()
                .map(|c| Some(NdArray::from_u8(vec![n, 4], &c.repeat(n))))
                .collect();
            report.add(
                "approximation",
                "materials",
                format!(
                    "{} rear lens triangles bound to {}_glass with native lamp channels",
                    lens.indices.size() / 3,
                    lamp.name
                ),
            );
            draws.push((lens, Some(lamp.joint)));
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
                lamp_y.push(-b.inverse_bind.as_ref().unwrap().to_f32()[4 + 3]);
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
        let body: Vec<bool> = names
            .iter()
            .map(|n| {
                n.starts_with("misc_") || n.starts_with("bumper_r") || n.starts_with("bodyshell")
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
            let s = _lens_material(&shaders[si as usize], registry)?;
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
        let bones = ["taillight_l", "bodyshell"].map(|name| Bone {
            name: name.into(),
            ..Default::default()
        });
        let mut lenses = RearLenses {
            lamps: vec![
                RearLamp {
                    name: "taillight_l".into(),
                    joint: 2,
                    lo: [-0.8, -2., 0.5],
                    hi: [-0.7, -2., 0.6],
                },
                RearLamp {
                    name: "reversinglight_l".into(),
                    joint: 3,
                    lo: [-0.3, -2., 0.5],
                    hi: [-0.2, -2., 0.6],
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
            assert_eq!(lens.indices.size(), 3);
            assert_eq!(lens.shader_index, 1);
            let c = &lens.vertices.colors;
            assert_eq!(c[0].as_ref().unwrap().data, [63, 255, 5, 255].repeat(3));
            assert_eq!(c[1].as_ref().unwrap().data[0], tint);
            assert_eq!(c[2].as_ref().unwrap().data, [128, 0, 128, 0].repeat(3));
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
            "taillight_l",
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
        // Indicators and reverse inserts stay on the existing material.
        assert_eq!(draws[1].indices.size(), 6);
        assert_eq!(
            draws[1].vertices.uvs[1].as_ref().unwrap().to_f32(),
            vec![0.7; 12]
        );
        let lamp = material(&shaders[draws[1].shader_index as usize]);
        assert_eq!(
            lamp.schema.name.as_deref(),
            Some("standard_vehicle_emissive_layer")
        );
        assert_eq!(lamp.draw_bucket, 0);
        assert_eq!(lamp.value("emissivemultiplier")?, [1.]);
        let strip = &draws[2];
        assert_eq!(strip.indices.size(), 6);
        assert_eq!(
            strip.vertices.blend_indices.as_ref().unwrap().data,
            [2, 2, 2, 4, 4, 4]
        );
        assert_eq!(
            strip.vertices.uvs[1].as_ref().unwrap().to_f32(),
            vec![0.7; 12]
        );
        let animated = material(&shaders[strip.shader_index as usize]);
        assert_eq!(animated.schema.name.as_deref(), Some(ANIMATED_LAMP));
        assert_eq!(animated.draw_bucket, 0);
        let vertices = crate::gta6::vertex_requirements::fill_missing(
            &strip.vertices,
            &strip.indices,
            animated.schema.hash as u32,
            &mut Default::default(),
            "test",
            None,
        );
        assert_eq!(
            vertices.colors[1].as_ref().unwrap().data,
            [255, 0, 27, 27].repeat(6)
        );
        for slot in ["DiffuseTex", "EmissiveTex"] {
            assert_eq!(
                source_texture(animated.texture(slot)?).as_deref(),
                Some("fixture")
            );
            assert_eq!(
                source_texture(lamp.texture(slot)?).as_deref(),
                Some("fixture")
            );
        }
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
