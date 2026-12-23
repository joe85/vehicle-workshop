//! Resolve source highlights after shader selection. The same paint can end
//! up on a palette shader or on a fixed-colour, single-layer shader.
use super::{mapping::MaterialPlan, registry::MaterialInstance};
use crate::{
    hashes::{joaat, name_hash},
    ir::Texture,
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
    let name = format!("rvc_finish_{code:04x}");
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
    let mut block = vec![0; 8];
    block[..2].copy_from_slice(&code.to_le_bytes());
    generated.push(Texture {
        name: Some(name.clone()),
        width: 4,
        height: 4,
        mip_count: 1,
        dxgi_format: 71,
        depth: 1,
        dimension: 2,
        mips: vec![block],
        key64: Some(key),
        name_hash: Some(hash),
        extras: Dict::new(),
    });
    Ok(name)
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
        details.set("method", "source map");
        source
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
        let code = endpoint(intensity, falloff);
        let name = swatch(namespace, code, assets, generated)?;
        details.set("method", "estimated linear intensity and smoothness");
        details.set("intensity", ((code >> 11) as f64) / 31.);
        details.set("smoothness", (((code >> 5) & 63) as f64) / 63.);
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
            assert_eq!(texture.mips[0][..2], endpoint(0.6, 80.).to_le_bytes());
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
