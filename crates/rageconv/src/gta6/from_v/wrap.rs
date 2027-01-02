//! Opaque GTA V skins on two-layer vehicle surfaces.
use super::*;

/// Restrict the exterior wrap path to full skins over the generic paint
/// swatch. Detailed base, normal and specular maps need their own UVs.
pub(super) fn wrap_candidate(rec: &ShaderRecord, plan: &MaterialPlan, authored: bool) -> bool {
    use crate::hashes::joaat;
    let generic = "vehicle_generic_smallspecmap";
    plan.v_shader == "vehicle_paint3"
        && plan.target.as_deref() == Some("standard_vehicle")
        && (has_list_prefix(plan, [2., 1., 1.])
            || (authored && has_list_prefix(plan, [2., 2., 2.])))
        && bound_texture(rec, joaat("diffusetex")).is_some_and(|n| n.eq_ignore_ascii_case(generic))
        && bound_texture(rec, joaat("speculartex")).is_none_or(|n| n.eq_ignore_ascii_case(generic))
        && [joaat("bumptex"), mapping::SECOND_NORMAL].iter().all(|&h| {
            bound_texture(rec, h).is_none_or(|n| n.is_empty() || n.eq_ignore_ascii_case("none"))
        })
        && secondary_diffuse(rec)
            .is_some_and(|n| mapping::sign_name(&n.to_ascii_lowercase()).is_some())
}

// A declared UV1 can contain nothing but zeros. Allow individual shared
// parts to fall back to their base UVs, but require a real wrap on the body.
pub(super) fn has_wrap_uv(drawable: &Drawable, lods: Option<&[usize]>, index: usize) -> bool {
    drawable
        .lods
        .iter()
        .enumerate()
        .filter(|(level, _)| lods.is_none_or(|levels| levels.contains(level)))
        .flat_map(|(_, lod)| lod.iter())
        .flat_map(|lod| &lod.models)
        .flat_map(|m| &m.geometries)
        .any(|g| {
            g.shader_index == index as i64
                && crate::convert::geometry::livery_coords(&g.vertices).is_some()
        })
}

pub(super) fn wrap_panel(
    registry: &ShaderRegistry,
    source: &crate::materials::registry::MaterialInstance,
    target: &str,
) -> Result<crate::materials::registry::MaterialInstance, String> {
    let artwork = source
        .texture("DiffuseTex")?
        .ok_or("Missing opaque wrap texture")?;
    let mut panel = registry.instantiate(target, Some(0))?;
    mapping::_panel_defaults(&mut panel)?;
    // The two exterior colour maps are separate from the generic DiffuseTex.
    for hash in mapping::PANEL_COLOUR {
        let slot = panel
            .schema
            .param(hash)?
            .slot
            .ok_or("Missing exterior colour slot")?;
        panel.textures[slot as usize] = Some(artwork.clone());
    }
    Ok(panel)
}

pub(super) fn record_wrap(plan: &mut MaterialPlan, target: &str) {
    // The intermediate plan renamed the selected secondary sampler to
    // DiffuseTex. Report the actual source and destinations in the audit.
    plan.approximations.retain(|s| *s != plan.evidence);
    plan.target = Some(target.into());
    plan.evidence = "opaque secondary livery on two-layer exterior paint".into();
    plan.approximations.push(plan.evidence.clone());
    for action in &mut plan.actions {
        if action.source.eq_ignore_ascii_case("DiffuseTex") {
            action.source = "DiffuseSampler2".into();
            action.target = Some("exterior colour slots 0 and 8".into());
        } else if action.source.eq_ignore_ascii_case("SpecularTex") {
            action.action = "native".into();
            action.target = Some("exterior finish slots 3 and 18".into());
            action.evidence = "generic swatch replaced by the wrap finish".into();
        }
    }
}

#[test]
fn wrap_requires_primary_paint_with_no_detailed_base_or_normal() {
    use crate::materials::shadergroup::{ParamDesc, TextureSlot};
    let mut rec = ShaderRecord::default();
    rec.descriptor.params = vec![
        ParamDesc::new(0xc8e8c282, 0),
        ParamDesc::new(mapping::SECOND_DIFFUSE, 1 << 2),
        ParamDesc::new(mapping::SECOND_NORMAL, 2 << 2),
        ParamDesc::new(0x1e77bf4c, 3 << 2),
    ];
    let texture = |name: &str| {
        Some(TextureSlot {
            name: Some(name.into()),
            ..Default::default()
        })
    };
    rec.textures = vec![
        texture("vehicle_generic_smallspecmap"),
        texture("body_sign_2"),
        None,
        None,
    ];
    let mut plan = MaterialPlan {
        v_shader: "vehicle_paint3".into(),
        target: Some("standard_vehicle".into()),
        actions: vec![mapping::ParamAction {
            source: "DiffuseColor".into(),
            source_value: Value::List(vec![2.0.into(), 1.0.into(), 1.0.into()]),
            ..Default::default()
        }],
        ..Default::default()
    };
    assert!(wrap_candidate(&rec, &plan, false));
    assert!(wrap_candidate(&rec, &plan, true));
    rec.textures[2] = texture("paint_normal");
    assert!(!wrap_candidate(&rec, &plan, false));
    rec.textures[2] = None;
    rec.textures[3] = texture("body_normal");
    assert!(!wrap_candidate(&rec, &plan, true));
    rec.textures[3] = None;
    rec.textures[0] = texture("body_atlas");
    assert!(!wrap_candidate(&rec, &plan, true));
    rec.textures[0] = texture("vehicle_generic_smallspecmap");
    rec.textures[1] = None;
    assert!(!wrap_candidate(&rec, &plan, false));
    rec.textures[1] = texture("body_sign_3");
    plan.actions[0].source_value = Value::List(vec![2.0.into(), 2.0.into(), 2.0.into()]);
    assert!(!wrap_candidate(&rec, &plan, false));
    assert!(wrap_candidate(&rec, &plan, true));
    plan.actions.clear();
    assert!(!wrap_candidate(&rec, &plan, true));
}

#[test]
fn wrap_keeps_the_selected_artwork_on_both_exterior_layers() {
    let reg = ShaderRegistry::load().unwrap();
    let mut mat = reg.instantiate("standard_vehicle", None).unwrap();
    mat.set_texture(
        "DiffuseTex",
        Some("0123456789ABCDEF"),
        "selected artwork",
        Some(123),
    )
    .unwrap();
    for target in ["standard_vehicle_2lyr", "standard_vehicle_2lyr_lod"] {
        let panel = wrap_panel(&reg, &mat, target).unwrap();
        for hash in [0x346394eau32, 0x7d4f12e2] {
            let slot = panel.texture(hash).unwrap().unwrap();
            assert_eq!(slot.get("name_hash").unwrap().as_int(), Some(123));
        }
    }
}

// The exterior shader indexes the surface table with COLOR0.a. A curved
// black/white test chart showed that 24 keeps neutral artwork and a highlight
// across paint choices. 1 selects palette paint and 254 reflects like metal.
const TEXTURED_PANEL: u8 = 24;

/// The textured panel samples UV0. Keep the base coordinates in UV1
/// and copy the artwork coordinates to the native livery stream.
pub(super) fn wrap_vertices(v: &mut VertexData) {
    // Some fragments reuse a body shader on geometry with only UV0.
    // Leave that stream in place when the secondary coordinates are absent.
    if crate::convert::geometry::livery_coords(v).is_some() {
        v.uvs.swap(0, 1);
    }
    if v.uvs.len() < 3 {
        v.uvs.resize(3, None);
    }
    v.uvs[2] = v.uvs[0].clone();
    v.tangents = None;
    let count = v.count();
    v.colors = vec![Some(NdArray::from_u8(
        vec![count, 4],
        &[0u8, 0, 0, TEXTURED_PANEL].repeat(count),
    ))];
}

#[test]
fn wrap_uvs_preserve_the_base_and_tolerate_shared_parts_without_a_skin() {
    let base = NdArray::from_f32(vec![3, 2], &[0., 0., 0., 1., 1., 0.]);
    let skin = NdArray::from_f32(vec![3, 2], &[1., 1., 0., 1., 1., 0.]);
    let mut v = VertexData {
        positions: NdArray::from_f32(vec![3, 3], &[0.; 9]),
        uvs: vec![Some(base.clone()), Some(skin.clone())],
        ..Default::default()
    };
    wrap_vertices(&mut v);
    assert_eq!(v.uvs[0].as_ref().unwrap().as_f64_vec(), skin.as_f64_vec());
    assert_eq!(v.uvs[1].as_ref().unwrap().as_f64_vec(), base.as_f64_vec());
    assert_eq!(v.uvs[2].as_ref().unwrap().as_f64_vec(), skin.as_f64_vec());
    assert_eq!(
        v.colors[0].as_ref().unwrap().to_u8(),
        [0, 0, 0, 24].repeat(3)
    );
    for uvs in [
        vec![Some(base.clone())],
        vec![
            Some(base.clone()),
            Some(NdArray::from_f32(vec![3, 2], &[0.; 6])),
        ],
    ] {
        v.uvs = uvs;
        wrap_vertices(&mut v);
        assert_eq!(v.uvs[0].as_ref().unwrap().as_f64_vec(), base.as_f64_vec());
    }
}

// On these panels the paired maps control brightness, not hue. Supply the
// missing colour through the native transparent vehicle pass used for badges.
// BC3 keeps RGB and alpha in separate halves of each 4x4 block. Reuse the
// original RGB, dimensions and mip chain, changing only the coverage bits.
fn colour_blocks(bytes: &mut [u8], width: usize, height: usize) -> Result<bool, String> {
    let stride = width.div_ceil(4);
    if bytes.len() != stride * height.div_ceil(4) * 16 {
        return Err("Unexpected BC3 wrap mip size".into());
    }
    let pixels = crate::textures::decode::decode_rgba(bytes, width, height, 77)
        .map_err(|e| format!("Cannot read wrap colours: {e:?}"))?;
    let mut any = false;
    for (block, row) in bytes.chunks_exact_mut(16).enumerate() {
        let mut mask = 0u64;
        for i in 0..16 {
            let x = block % stride * 4 + i % 4;
            let y = block / stride * 4 + i / 4;
            if x >= width || y >= height {
                continue;
            }
            let start = 4 * (x + y * width);
            let p = &pixels.data[start..start + 3];
            // A nominal grey can vary by one RGB565 quantization step.
            if p[0].max(p[1]).max(p[2]) - p[0].min(p[1]).min(p[2]) > 255 / 31 {
                mask |= 1u64 << (3 * i);
            }
        }
        any |= mask != 0;
        row[..2].copy_from_slice(&[0, 255]);
        row[2..8].copy_from_slice(&mask.to_le_bytes()[..6]);
    }
    Ok(any)
}

fn colour_texture(asset: &Texture) -> Result<Option<Texture>, String> {
    asset.cached("opaque wrap colour BC3", || {
        let mut out = asset.clone();
        let (mut w, mut h) = (asset.width as usize, asset.height as usize);
        for (i, bytes) in out.mips.iter_mut().enumerate() {
            if !colour_blocks(bytes, w, h)? && i == 0 {
                return Ok(None);
            }
            w = (w / 2).max(1);
            h = (h / 2).max(1);
        }
        Ok(Some(out))
    })
}

// The second pass is for coloured details on a predominantly neutral body.
// A full-colour skin would hide the panel and redraw most of the car. Leave
// those, unsupported formats and malformed mip chains on the RGB path.
pub(super) fn neutral_body(asset: &Texture) -> bool {
    if !matches!(asset.dxgi_format, 77 | 78) || asset.mips.is_empty() {
        return false;
    }
    asset.cached("neutral opaque wrap", || match colour_texture(asset) {
        Ok(None) => true,
        Ok(Some(mask)) => {
            // One set bit per coloured pixel in the six BC3 index bytes.
            let coloured: i64 = mask.mips[0]
                .chunks_exact(16)
                .map(|block| {
                    let bits = u64::from_le_bytes(block[..8].try_into().unwrap());
                    i64::from((bits >> 16).count_ones())
                })
                .sum();
            2 * coloured < asset.width * asset.height
        }
        Err(_) => false,
    })
}

pub(super) struct Artwork {
    shader: i64,
    mask: Texture,
}

impl Artwork {
    // A conservative UV box includes a block around the edges for filtering.
    // Keep wrapping triangles whole. Their coverage can cross the image seam.
    fn intersects(&self, vertices: [[f32; 2]; 3]) -> bool {
        if vertices.iter().flatten().any(|v| !(0.0..=1.0).contains(v)) {
            return true;
        }
        let range = |axis: usize, size: i64| {
            let scaled = vertices.map(|uv| (uv[axis] * size as f32) as usize / 4);
            let lo = scaled[0].min(scaled[1]).min(scaled[2]);
            let hi = scaled[0].max(scaled[1]).max(scaled[2]);
            lo.saturating_sub(1)..(hi + 2).min((size as usize).div_ceil(4))
        };
        let cols = range(0, self.mask.width);
        let stride = (self.mask.width as usize).div_ceil(4);
        let bytes = &self.mask.mips[0];
        range(1, self.mask.height).any(|row| {
            let start = row * stride;
            bytes[16 * (start + cols.start)..16 * (start + cols.end)]
                .chunks_exact(16)
                .any(|block| block[2..8] != [0; 6])
        })
    }

    pub(super) fn geometry(&self, part: &Geometry) -> Option<Geometry> {
        let uv = crate::convert::geometry::livery_coords(&part.vertices)?;
        let mask: Vec<_> = lamp_lenses::tris(&part.indices)
            .into_iter()
            .map(|[a, b, c]| Some(self.intersects([*uv.get(a)?, *uv.get(b)?, *uv.get(c)?])))
            .collect::<Option<_>>()?;
        if !mask.iter().any(|&v| v) {
            return None;
        }
        let mut ink = lamp_lenses::_subset(part, &mask);
        ink.shader_index = self.shader;
        // Subsetting may leave a thin or constant-UV strip. Its UV1 was
        // validated on the complete panel, so copy it without retesting.
        ink.vertices.uvs[0] = ink.vertices.uvs[1].clone();
        ink.vertices.tangents = None;
        Some(ink)
    }
}

pub(super) fn artwork(
    shaders: &mut Vec<Shader>,
    assets: &HashMap<String, Texture>,
    generated: &mut Vec<Texture>,
    namespace: &str,
    registry: &ShaderRegistry,
    white_modulation: &mut HashSet<i64>,
) -> Result<HashMap<i64, Artwork>, String> {
    let mut result = HashMap::new();
    let mut by_texture = HashMap::new();
    for index in 0..shaders.len() {
        let src = &shaders[index];
        if src.extras.get("exterior_wrap").is_none() {
            continue;
        }
        let panel = src.material.as_ref().ok_or("Missing wrap panel")?;
        let key = panel
            .texture(mapping::PANEL_COLOUR[0])?
            .and_then(|t| t.get("source_texture")?.as_str())
            .ok_or("Missing wrap colour")?
            .to_ascii_lowercase();
        let asset = assets.get(&key).ok_or("Missing wrap artwork")?;
        let Some(mut mask) = colour_texture(asset)? else {
            continue;
        };
        let name = format!("rvc_wrap_rgb_{:08x}", crate::hashes::joaat(&key));
        let hash = crate::hashes::joaat(&name) as i64;
        let key64 = name_hash(&format!("{namespace}/{name}").to_lowercase());
        if let Some(&shader) = by_texture.get(&key) {
            result.insert(index as i64, Artwork { shader, mask });
            continue;
        }
        if assets.contains_key(&name)
            || assets
                .values()
                .any(|t| t.key64 == Some(key64) || t.name_hash == Some(hash))
        {
            return Err(format!("Wrap colour texture conflicts with {name}"));
        }
        if !generated.iter().any(|t| t.name.as_deref() == Some(&name)) {
            mask.name = Some(name.clone());
            mask.name_hash = Some(hash);
            mask.key64 = Some(key64);
            generated.push(mask.clone());
        }
        let mut mat = registry.instantiate("standard_vehicle_alpha", Some(1))?;
        mat.set_texture(
            "DiffuseTex",
            Some(&format!("{key64:016X}")),
            "wrap colour",
            Some(hash),
        )?;
        let diffuse = mat
            .schema
            .param("DiffuseTex")?
            .slot
            .ok_or("Missing colour slot")? as usize;
        mat.textures[diffuse]
            .as_mut()
            .ok_or("Missing colour binding")?
            .set("source_texture", name);
        mat.set_texture(
            "BumpTex",
            Some("AD54F974B44DD962"),
            "flat wrap normal",
            Some(0x89ae2dd8),
        )?;
        let spec = mat
            .schema
            .param("SpecularTex")?
            .slot
            .ok_or("Missing finish slot")? as usize;
        mat.textures[spec] = panel.texture(0x4d56d7feu32)?.cloned();
        let mut extras = Dict::new();
        extras.set("v_shader", "livery_colour");
        let shader = shaders.len() as i64;
        shaders.push(Shader {
            name: mat.schema.name.clone(),
            name_hash: mat.schema.hash,
            draw_bucket: mat.draw_bucket,
            material: Some(Box::new(mat)),
            extras,
            ..Default::default()
        });
        white_modulation.insert(shader);
        by_texture.insert(key, shader);
        result.insert(index as i64, Artwork { shader, mask });
    }
    Ok(result)
}

#[test]
fn wrap_leaves_predominantly_coloured_liveries_on_the_rgb_path() {
    let swatch = |picks| Texture {
        width: 4,
        height: 4,
        dxgi_format: 77,
        mips: vec![vec![
            255, 255, 0, 0, 0, 0, 0, 0, 0, 248, 0, 0, picks, picks, picks, picks,
        ]]
        .into(),
        ..Default::default()
    };
    assert!(neutral_body(&swatch(0x55))); // black
    assert!(neutral_body(&swatch(0x54))); // one red pixel per row
    assert!(!neutral_body(&swatch(0))); // solid red
    assert!(!neutral_body(&Texture::default()));
}

#[test]
fn wrap_colour_changes_only_coverage_and_preserves_the_rgb_block() {
    // Red, black, red, black on all four rows.
    let mut bc3 = [
        255, 255, 0, 0, 0, 0, 0, 0, 0, 248, 0, 0, 0x44, 0x44, 0x44, 0x44,
    ];
    let original = bc3;
    assert!(colour_blocks(&mut bc3, 4, 4).unwrap());
    assert_eq!(bc3[8..], original[8..]);
    let rgba = crate::textures::decode::decode_rgba(&bc3, 4, 4, 77).unwrap();
    for row in rgba.data.chunks_exact(8) {
        assert_eq!(row, [255, 0, 0, 255, 0, 0, 0, 0]);
    }
    bc3[8..10].copy_from_slice(&[255, 255]);
    assert!(!colour_blocks(&mut bc3, 4, 4).unwrap());
    assert!(colour_blocks(&mut bc3[..8], 4, 4).is_err());
}

#[test]
fn wrap_colour_skips_triangles_away_from_the_markings() {
    let mut bytes = vec![0; 16 * 8 * 8];
    bytes[2] = 1;
    let overlay = Artwork {
        shader: 1,
        mask: Texture {
            width: 32,
            height: 32,
            mips: vec![bytes].into(),
            ..Default::default()
        },
    };
    assert!(overlay.intersects([[0.05, 0.1]; 3]));
    assert!(overlay.intersects([[0.15, 0.1]; 3]));
    assert!(!overlay.intersects([[0.6, 0.6]; 3]));
    assert!(overlay.intersects([[1.01, 0.6]; 3]));
}
