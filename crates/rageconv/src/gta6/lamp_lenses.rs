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

/// One geometry of Python `split_rear_emitters` (yields 1 or 2 geometries).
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
    if !v_shader(sh).starts_with("vehicle_lightsemissive")
        || sh.name.as_deref() != Some("standard_vehicle_emissive_layer")
        || palette.is_empty()
        || v.blend_indices.is_none()
        || v.blend_weights.is_none()
        || !registry.contains("standard_vehicle_2lyr_reflector")
    {
        return Ok(vec![g]);
    }
    let rear: Vec<bool> = palette
        .iter()
        .map(|&b| {
            lower_starts(
                &bones[b as usize].name,
                &["taillight_", "brakelight_", "reversinglight_"],
            )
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
        let mut mat = registry.instantiate("standard_vehicle_2lyr_reflector", Some(0))?;
        let atlas = _diffuse(sh)?;
        if source_texture(atlas).is_some() {
            let slot = mat.schema.param("DiffuseTex")?.slot.unwrap() as usize;
            mat.textures[slot] = atlas.cloned();
        }
        let vs = v_shader(sh).to_string();
        variants.push((si, shaders.len() as i64));
        shaders.push(shader_from_material(mat, 0, &vs));
    }
    lamp.shader_index = variant_of(variants, si).unwrap();
    // Let fill_missing supply the reflector's three native colour streams.
    lamp.vertices.colors = vec![];
    report.add(
        "approximation",
        "materials",
        format!("{count} rear emitter triangles use standard_vehicle_2lyr_reflector with native vertex defaults"),
    );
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
                let vm: Vec<_> = ids.iter().enumerate().map(|(i, &slot)| {
                    siren_cover(&names[slot]) && c.shape[1] == 4
                        && (0..4).all(|j| c.get_int(4*i+j) == 255)
                }).collect();
                let mask = tri_all(&tris(&g.indices), &vm);
                let count = mask.iter().filter(|&&x| x).count();
                if count > 0 {
                    // Negative keys keep these distinct from rear lens variants.
                    let key = -1 - g.shader_index;
                    let mut rest = vec![];
                    let mut cover = split_off(g, &mask, &mut rest);
                    if variant_of(variants, key).is_none() {
                        let mut mat = material(sh).clone();
                        mat.set_value("TintOverride", &[0.02, 0.16, 1.0, 0.0], "fallback blue siren lens")?;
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
