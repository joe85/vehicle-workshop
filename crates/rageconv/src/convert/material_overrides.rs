//! Per-material appearance overrides (`workshop-materials.json`) and 3D inspector.
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use base64::Engine as _;
use serde::{Deserialize, Serialize};

use crate::gta6::lamp_lenses::tris;
use crate::ir::{Fragment, Shader, Texture};
use crate::materials::mapping;
use crate::preview_style::{self, PaintFinish};
use crate::textures::decode::decode_rgba;
use crate::value::Value;

pub const FILE: &str = "workshop-materials.json";

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct MaterialOverrideEntry {
    pub shader_index: usize,
    pub shader_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diffuse_tex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub specular_tex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[u8; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metalness: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roughness: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub specular_intensity: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fresnel: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bumpiness: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dirt_intensity: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chrome: Option<bool>,
}

impl MaterialOverrideEntry {
    pub fn has_edits(&self) -> bool {
        self.preset.as_deref().is_some_and(|p| p != "auto")
            || self.color.is_some()
            || self.metalness.is_some()
            || self.roughness.is_some()
            || self.specular_intensity.is_some()
            || self.fresnel.is_some()
            || self.bumpiness.is_some()
            || self.opacity.is_some()
            || self.dirt_intensity.is_some()
            || self.chrome.is_some()
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct MaterialOverridesFile {
    #[serde(default)]
    pub overrides: Vec<MaterialOverrideEntry>,
}

impl MaterialOverridesFile {
    pub fn load(source_dir: &Path) -> Result<Option<Self>, String> {
        let path = source_dir.join(FILE);
        if !path.is_file() {
            return Ok(None);
        }
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let parsed: Self = serde_json::from_slice(&bytes)
            .map_err(|e| format!("{FILE}: {e}"))?;
        if parsed.overrides.is_empty() {
            return Ok(None);
        }
        Ok(Some(parsed))
    }

    pub fn is_empty(&self) -> bool {
        !self.overrides.iter().any(MaterialOverrideEntry::has_edits)
    }

    /// Find matching override for a shader slot, first by exact index+name,
    /// then by (shader_name, diffuse_tex, specular_tex) so LODs match even if indices shift.
    pub fn find_for_shader(
        &self,
        index: usize,
        shader_name: &str,
        diffuse_tex: Option<&str>,
        specular_tex: Option<&str>,
    ) -> Option<&MaterialOverrideEntry> {
        if let Some(exact) = self.overrides.iter().find(|o| {
            o.shader_index == index
                && o.shader_name.eq_ignore_ascii_case(shader_name)
                && o.diffuse_tex.as_deref().map(str::to_ascii_lowercase)
                    == diffuse_tex.map(str::to_ascii_lowercase)
        }) {
            return Some(exact);
        }
        self.overrides.iter().find(|o| {
            o.shader_name.eq_ignore_ascii_case(shader_name)
                && o.diffuse_tex.as_deref().map(str::to_ascii_lowercase)
                    == diffuse_tex.map(str::to_ascii_lowercase)
                && o.specular_tex.as_deref().map(str::to_ascii_lowercase)
                    == specular_tex.map(str::to_ascii_lowercase)
        })
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct InspectedMaterialPart {
    pub shader_index: usize,
    pub shader_name: String,
    pub diffuse_tex: Option<String>,
    pub specular_tex: Option<String>,
    pub tris: usize,
    pub is_emissive: bool,
    pub is_glass: bool,
    pub is_paint: bool,
    pub is_chrome: bool,
    pub default_color: [u8; 3],
    pub default_metalness: f32,
    pub default_roughness: f32,
    pub default_specular: f32,
    pub default_fresnel: f32,
    pub default_bumpiness: f32,
    pub default_opacity: f32,
    pub tex_size: Option<u32>,
    pub tex_b64: Option<String>,
    pub positions: Vec<f32>,
    pub normals: Vec<f32>,
    pub uvs: Vec<f32>,
    pub indices: Vec<u32>,
}

#[derive(Clone, Debug, Serialize)]
pub struct MaterialsInspectReport {
    pub parts: Vec<InspectedMaterialPart>,
    pub overrides: Vec<MaterialOverrideEntry>,
}

pub fn is_emissive_shader(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    low.contains("emissive")
}

pub fn is_glass_shader(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    low.starts_with("vehicle_vehglass")
}

pub fn shader_tex_name(shader: &Shader, param_name: &str) -> Option<String> {
    shader
        .params
        .iter()
        .find(|p| p.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(param_name)))
        .and_then(|p| p.value.get("name"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}

fn shader_scalar(shader: &Shader, param_name: &str) -> Option<f32> {
    shader
        .params
        .iter()
        .find(|p| p.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(param_name)))
        .and_then(|p| p.value.as_seq())
        .and_then(|seq| seq.first())
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite())
        .map(|v| v as f32)
}

fn shader_vec4(shader: &Shader, param_name: &str) -> Option<[f32; 4]> {
    let seq = shader
        .params
        .iter()
        .find(|p| p.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(param_name)))
        .and_then(|p| p.value.as_seq())?;
    if seq.len() < 3 {
        return None;
    }
    Some([
        seq[0].as_f64()? as f32,
        seq[1].as_f64()? as f32,
        seq[2].as_f64()? as f32,
        seq.get(3).and_then(Value::as_f64).unwrap_or(1.0) as f32,
    ])
}

pub fn preset_response(preset: &str) -> Option<[u8; 2]> {
    match preset {
        "standard" => Some(PaintFinish::Standard.response()),
        "metallic" => Some(PaintFinish::Metallic.response()),
        "matte" => Some(PaintFinish::Matte.response()),
        "satin" => Some([45, 120]),
        "chrome" => Some(PaintFinish::Chrome.response()),
        "brushed" => Some(PaintFinish::Brushed.response()),
        "anodized" => Some(PaintFinish::Anodized.response()),
        "plastic" => Some([0, 170]),
        "leather" => Some([0, 135]),
        _ => None,
    }
}

fn downsample_rgba_64(src: &[u8], w: usize, h: usize) -> (u32, String, [u8; 3]) {
    let mut sum_r = 0u64;
    let mut sum_g = 0u64;
    let mut sum_b = 0u64;
    let mut count = 0u64;
    for px in src.chunks_exact(4) {
        if px[3] > 16 {
            sum_r += px[0] as u64;
            sum_g += px[1] as u64;
            sum_b += px[2] as u64;
            count += 1;
        }
    }
    let avg = if count > 0 {
        [
            (sum_r / count) as u8,
            (sum_g / count) as u8,
            (sum_b / count) as u8,
        ]
    } else {
        [200, 200, 200]
    };

    let tw = 64usize.min(w.max(1));
    let th = 64usize.min(h.max(1));
    let mut out = vec![0u8; tw * th * 4];
    for ty in 0..th {
        let sy0 = ty * h / th;
        let sy1 = ((ty + 1) * h / th).max(sy0 + 1).min(h);
        for tx in 0..tw {
            let sx0 = tx * w / tw;
            let sx1 = ((tx + 1) * w / tw).max(sx0 + 1).min(w);
            let mut r = 0u32;
            let mut g = 0u32;
            let mut b = 0u32;
            let mut a = 0u32;
            let mut n = 0u32;
            for sy in sy0..sy1 {
                for sx in sx0..sx1 {
                    let i = (sy * w + sx) * 4;
                    r += src[i] as u32;
                    g += src[i + 1] as u32;
                    b += src[i + 2] as u32;
                    a += src[i + 3] as u32;
                    n += 1;
                }
            }
            let oi = (ty * tw + tx) * 4;
            if n > 0 {
                out[oi] = (r / n) as u8;
                out[oi + 1] = (g / n) as u8;
                out[oi + 2] = (b / n) as u8;
                out[oi + 3] = (a / n) as u8;
            }
        }
    }
    let b64 = base64::engine::general_purpose::STANDARD.encode(&out);
    (tw as u32, b64, avg)
}

fn load_assets(source_dir: &Path, frag: &Fragment) -> HashMap<String, Texture> {
    let mut assets = HashMap::new();
    for t in &frag.drawable.embedded_textures {
        if let Some(name) = &t.name {
            assets.insert(name.to_ascii_lowercase(), t.clone());
        }
    }
    if let Ok(rd) = std::fs::read_dir(source_dir) {
        let mut paths: Vec<PathBuf> = rd
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ytd")))
            .collect();
        paths.sort();
        for p in paths {
            if let Ok(ytd) = crate::gta5::read_ytd(&p) {
                for t in ytd.textures.into_iter().flatten() {
                    if let Some(name) = &t.name {
                        assets.insert(name.to_ascii_lowercase(), t);
                    }
                }
            }
        }
    }
    crate::textures::embedded::insert_shared_assets(&mut assets);
    assets
}

struct PartBucket {
    positions: Vec<f32>,
    normals: Vec<f32>,
    uvs: Vec<f32>,
    indices: Vec<u32>,
    tris: usize,
}

fn push_geom(
    g: &crate::ir::Geometry,
    offset: [f32; 3],
    mirror_x: bool,
    buckets: &mut HashMap<usize, PartBucket>,
) {
    let si = g.shader_index.max(0) as usize;
    let pos = g.vertices.positions.to_f32();
    let vcount = g.vertices.count();
    if vcount == 0 {
        return;
    }
    let faces = tris(&g.indices);
    if faces.is_empty() {
        return;
    }
    let norm = g.vertices.normals.as_ref().map(|n| n.to_f32());
    let norm_stride = g.vertices.normals.as_ref().and_then(|n| n.shape.get(1).copied()).unwrap_or(3);
    let uv0 = g.vertices.uvs.first().and_then(|u| u.as_ref()).map(|u| u.to_f32());
    let uv_stride = g.vertices.uvs.first().and_then(|u| u.as_ref()).and_then(|u| u.shape.get(1).copied()).unwrap_or(2);

    let entry = buckets.entry(si).or_insert_with(|| PartBucket {
        positions: Vec::new(),
        normals: Vec::new(),
        uvs: Vec::new(),
        indices: Vec::new(),
        tris: 0,
    });
    let base_v = (entry.positions.len() / 3) as u32;
    let sx = if mirror_x { -1.0 } else { 1.0 };
    for vi in 0..vcount {
        entry.positions.push(((pos[vi * 3] * sx + offset[0]) * 1000.0).round() / 1000.0);
        entry.positions.push(((pos[vi * 3 + 1] + offset[1]) * 1000.0).round() / 1000.0);
        entry.positions.push(((pos[vi * 3 + 2] + offset[2]) * 1000.0).round() / 1000.0);

        if let Some(n) = &norm {
            let nx = n.get(vi * norm_stride).copied().unwrap_or(0.0) * sx;
            let ny = n.get(vi * norm_stride + 1).copied().unwrap_or(0.0);
            let nz = n.get(vi * norm_stride + 2).copied().unwrap_or(1.0);
            entry.normals.push((nx * 1000.0).round() / 1000.0);
            entry.normals.push((ny * 1000.0).round() / 1000.0);
            entry.normals.push((nz * 1000.0).round() / 1000.0);
        } else {
            entry.normals.extend_from_slice(&[0.0, 0.0, 1.0]);
        }

        if let Some(u) = &uv0 {
            entry.uvs.push(u.get(vi * uv_stride).copied().unwrap_or(0.0));
            entry.uvs.push(u.get(vi * uv_stride + 1).copied().unwrap_or(0.0));
        } else {
            entry.uvs.extend_from_slice(&[0.0, 0.0]);
        }
    }
    for f in &faces {
        if mirror_x {
            entry.indices.push(base_v + f[0] as u32);
            entry.indices.push(base_v + f[2] as u32);
            entry.indices.push(base_v + f[1] as u32);
        } else {
            entry.indices.push(base_v + f[0] as u32);
            entry.indices.push(base_v + f[1] as u32);
            entry.indices.push(base_v + f[2] as u32);
        }
    }
    entry.tris += faces.len();

    if norm.is_none() {
        for f in &faces {
            let i0 = (base_v as usize + f[0]) * 3;
            let i1 = (base_v as usize + (if mirror_x { f[2] } else { f[1] })) * 3;
            let i2 = (base_v as usize + (if mirror_x { f[1] } else { f[2] })) * 3;
            let ax = entry.positions[i1] - entry.positions[i0];
            let ay = entry.positions[i1 + 1] - entry.positions[i0 + 1];
            let az = entry.positions[i1 + 2] - entry.positions[i0 + 2];
            let bx = entry.positions[i2] - entry.positions[i0];
            let by = entry.positions[i2 + 1] - entry.positions[i0 + 1];
            let bz = entry.positions[i2 + 2] - entry.positions[i0 + 2];
            let nx = ay * bz - az * by;
            let ny = az * bx - ax * bz;
            let nz = ax * by - ay * bx;
            let len = (nx * nx + ny * ny + nz * nz).sqrt().max(1e-5);
            for idx in [i0, i1, i2] {
                entry.normals[idx] = nx / len;
                entry.normals[idx + 1] = ny / len;
                entry.normals[idx + 2] = nz / len;
            }
        }
    }
}

fn build_parts(
    shaders: &[Shader],
    assets: &HashMap<String, Texture>,
    mut buckets: HashMap<usize, PartBucket>,
    auto_paint: Option<&preview_style::FactoryRow>,
    dash_paint: Option<[u8; 3]>,
) -> Vec<InspectedMaterialPart> {
    let mut tex_cache: HashMap<String, (u32, String, [u8; 3])> = HashMap::new();
    let mut parts = Vec::new();
    let mut indices_sorted: Vec<usize> = buckets.keys().copied().collect();
    indices_sorted.sort_unstable();

    for si in indices_sorted {
        let Some(bucket) = buckets.remove(&si) else { continue };
        let shader = shaders.get(si);
        let shader_name = shader
            .and_then(|s| s.name.clone())
            .unwrap_or_else(|| format!("shader_{si}"));
        let diffuse_tex = shader.and_then(|s| shader_tex_name(s, "DiffuseSampler"));
        let specular_tex = shader.and_then(|s| shader_tex_name(s, "SpecSampler"));

        let is_emissive = is_emissive_shader(&shader_name);
        let is_glass = is_glass_shader(&shader_name);
        let is_paint = shader_name.starts_with("vehicle_paint");
        let trim = shader.and_then(|s| mapping::mesh_trim_finish(s, |n| assets.get(n)));
        let is_chrome = trim == Some(mapping::TrimFinish::Chrome)
            || (is_paint && auto_paint.is_some_and(|p| p.primary.finish == PaintFinish::Chrome));
        let is_shared_dark_trim = diffuse_tex.as_deref().is_some_and(|n| {
            matches!(
                n.to_ascii_lowercase().as_str(),
                "black" | "dinghyblack" | "vehicle_generic_black_plastic"
            )
        });

        let mut default_color = if is_shared_dark_trim {
            mapping::TRIM_BLACK
        } else {
            [180u8, 185, 195]
        };
        let mut tex_size = None;
        let mut tex_b64 = None;

        if let Some(tex_name) = diffuse_tex.as_deref().map(str::to_ascii_lowercase) {
            if let Some((sz, b64, avg)) = tex_cache.get(&tex_name) {
                tex_size = Some(*sz);
                tex_b64 = Some(b64.clone());
                if !is_shared_dark_trim {
                    default_color = *avg;
                }
            } else if let Some(tex) = assets.get(&tex_name).filter(|t| !t.mips.is_empty() && t.depth <= 1) {
                if let Ok(rgba) = decode_rgba(&tex.mips[0], tex.width as usize, tex.height as usize, tex.dxgi_format) {
                    let (sz, b64, avg) = downsample_rgba_64(&rgba.data, tex.width as usize, tex.height as usize);
                    tex_size = Some(sz);
                    tex_b64 = Some(b64.clone());
                    if !is_shared_dark_trim {
                        default_color = avg;
                    }
                    tex_cache.insert(tex_name, (sz, b64, avg));
                }
            }
        }

        let mut default_metalness = 0.0f32;
        let mut default_roughness = 0.45f32;
        if let Some(mapping::TrimFinish::Calibrated(swatch)) = trim {
            default_color = swatch.diffuse;
            default_metalness = swatch.finish[0] as f32 / 255.0;
            default_roughness = swatch.finish[1] as f32 / 255.0;
        } else if is_paint {
            let paint_slot = shader.and_then(|s| shader_vec4(s, "DiffuseColor")).map(|v| v[1] as usize);
            let chosen = match paint_slot {
                Some(2) => auto_paint.map(|r| r.secondary),
                _ => auto_paint.map(|r| r.primary),
            };
            if let Some(p) = chosen {
                default_color = p.rgb;
                let [m, r] = p.finish.response();
                default_metalness = m as f32 / 255.0;
                default_roughness = r as f32 / 255.0;
            } else {
                default_metalness = 0.14;
                default_roughness = 0.24;
            }
        } else if is_chrome {
            default_color = [235, 240, 245];
            default_metalness = 1.0;
            default_roughness = 0.04;
        } else if is_glass {
            default_color = [200, 220, 235];
            default_metalness = 0.0;
            default_roughness = 0.05;
        } else if is_shared_dark_trim {
            default_metalness = 0.0;
            default_roughness = 0.55;
        } else if shader_name.starts_with("vehicle_tire") {
            if tex_b64.is_none() {
                default_color = [32, 34, 38];
            }
            default_metalness = 0.0;
            default_roughness = 0.72;
        } else if let Some(s) = shader {
            if let Some(tint) = preview_style::mesh_tint(
                s,
                auto_paint.map(|r| r.secondary.rgb),
                dash_paint,
            ) {
                default_color = tint;
            }
            if let Some(falloff) = shader_scalar(s, "Specular") {
                default_roughness = (2.0 / (falloff.max(0.0) + 2.0)).sqrt().clamp(0.04, 0.98);
            }
            if let Some(refl) = shader_scalar(s, "Reflectivity") {
                default_metalness = (refl * 0.5).clamp(0.0, 0.9);
            }
        }

        let default_specular = shader
            .and_then(|s| shader_scalar(s, "SpecularColor"))
            .unwrap_or(if is_paint { 0.8 } else { 0.5 })
            .clamp(0.0, 2.0);
        let default_fresnel = shader
            .and_then(|s| shader_scalar(s, "fresnel"))
            .unwrap_or(if is_glass { 1.2 } else { 0.9 })
            .clamp(0.0, 5.0);
        let default_bumpiness = shader
            .and_then(|s| shader_scalar(s, "bumpiness"))
            .unwrap_or(1.0)
            .clamp(0.0, 3.0);
        let default_opacity = if is_glass {
            shader
                .and_then(|s| shader_vec4(s, "DiffuseColorTint"))
                .map(|c| c[3].clamp(0.05, 1.0))
                .unwrap_or(0.28)
        } else {
            1.0
        };

        parts.push(InspectedMaterialPart {
            shader_index: si,
            shader_name,
            diffuse_tex,
            specular_tex,
            tris: bucket.tris,
            is_emissive,
            is_glass,
            is_paint,
            is_chrome,
            default_color,
            default_metalness,
            default_roughness,
            default_specular,
            default_fresnel,
            default_bumpiness,
            default_opacity,
            tex_size,
            tex_b64,
            positions: bucket.positions,
            normals: bucket.normals,
            uvs: bucket.uvs,
            indices: bucket.indices,
        });
    }
    parts
}

/// Inspect a standalone `.ydr` wheel for the 3D Material Editor.
pub fn inspect_wheel(
    ydr_path: &Path,
    saved_overrides: Option<&MaterialOverridesFile>,
) -> Result<MaterialsInspectReport, String> {
    let d = crate::gta5::read_ydr(ydr_path).map_err(|e| format!("{e:?}"))?;
    let mut assets = HashMap::new();
    for t in &d.embedded_textures {
        if let Some(name) = &t.name {
            assets.insert(name.to_ascii_lowercase(), t.clone());
        }
    }
    crate::textures::embedded::insert_shared_assets(&mut assets);
    let lod = d.lods.iter().flatten().next().ok_or("Wheel has no LOD0 geometry")?;
    let mut buckets: HashMap<usize, PartBucket> = HashMap::new();
    for model in &lod.models {
        for g in &model.geometries {
            push_geom(g, [0.0, 0.0, 0.0], false, &mut buckets);
        }
    }
    let parts = build_parts(&d.shaders, &assets, buckets, None, None);
    Ok(MaterialsInspectReport {
        parts,
        overrides: saved_overrides.map(|o| o.overrides.clone()).unwrap_or_default(),
    })
}

/// Inspect all LOD0 material parts of a vehicle (including stock wheels) for the 3D Material Editor.
pub fn inspect_vehicle(
    source_dir: &Path,
    mods: &[super::mods::ModAttachment],
    hidden_extras: &BTreeSet<String>,
    shells: &[PathBuf],
) -> Result<MaterialsInspectReport, String> {
    let base = source_dir
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("Invalid vehicle folder")?;
    let hi_path = source_dir.join(format!("{base}_hi.yft"));
    let base_path = source_dir.join(format!("{base}.yft"));
    let primary_path = if hi_path.is_file() { &hi_path } else { &base_path };
    if !primary_path.is_file() {
        return Err(format!("Missing vehicle model in {}", source_dir.display()));
    }

    let mut report = crate::ir::ConversionReport::default();
    let mut frag = crate::gta5::read_yft(primary_path)
        .map_err(|e| format!("{e:?}"))?
        .fragment;

    if !mods.is_empty() {
        super::mods::apply_mods(&mut frag, &primary_path.to_string_lossy(), mods, None, &mut report)?;
    }
    if !hidden_extras.is_empty() {
        super::mods::hide_bones(&mut frag, hidden_extras);
    }
    if !shells.is_empty() {
        super::shell::attach_shells(&mut frag, shells, primary_path, &mut report);
    }

    let assets = load_assets(source_dir, &frag);
    let palette = preview_style::factory_palette(source_dir, base);
    let auto_paint = palette.automatic(&source_dir, base);
    let saved_overrides = MaterialOverridesFile::load(source_dir)?.unwrap_or_default();

    let d = &frag.drawable;
    let lod = d.lods.iter().flatten().next().ok_or("Vehicle has no LOD0 geometry")?;

    let mut buckets: HashMap<usize, PartBucket> = HashMap::new();
    for model in &lod.models {
        for g in &model.geometries {
            push_geom(g, [0.0, 0.0, 0.0], false, &mut buckets);
        }
    }

    // Include stock wheel child drawables placed at wheel bones.
    if let Some(sk) = &d.skeleton {
        if let Ok(worlds) = crate::skeleton::derive::worlds_any(&sk.bones) {
            let mut wheels = Vec::new();
            for ch in &frag.children {
                let Some(draw) = &ch.drawable else { continue };
                let has_tire = draw.lods.iter().flatten().next().is_some_and(|l| {
                    l.models.iter().flat_map(|m| &m.geometries).any(|g| {
                        d.shaders
                            .get(g.shader_index as usize)
                            .and_then(|s| s.name.as_deref())
                            .is_some_and(|n| n.contains("tire"))
                    })
                });
                if has_tire {
                    if let Some(bi) = sk.bones.iter().position(|b| b.tag == ch.bone_tag) {
                        wheels.push((sk.bones[bi].name.as_str(), draw));
                    }
                }
            }
            for (b, w) in sk.bones.iter().zip(&worlds) {
                let n = b.name.as_str();
                if !(n.starts_with("wheel_l") || n.starts_with("wheel_r")) || n.len() < 8 {
                    continue;
                }
                if let Some((key, draw)) = wheels.iter().min_by_key(|(key, _)| {
                    if *key == n { 0 } else if key.get(7..) == n.get(7..) { 1 } else { 2 }
                }) {
                    let pos = [w[0][3] as f32, w[1][3] as f32, w[2][3] as f32];
                    let mirror_x = n.as_bytes().get(6) != key.as_bytes().get(6);
                    if let Some(wlod) = draw.lods.iter().flatten().next() {
                        for m in &wlod.models {
                            for g in &m.geometries {
                                push_geom(g, pos, mirror_x, &mut buckets);
                            }
                        }
                    }
                }
            }
        }
    }

    let parts = build_parts(
        &d.shaders,
        &assets,
        buckets,
        auto_paint,
        preview_style::dashboard_paint(source_dir, base),
    );

    Ok(MaterialsInspectReport {
        parts,
        overrides: saved_overrides.overrides,
    })
}
