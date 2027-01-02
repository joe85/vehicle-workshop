//! Inspect the final, pruned draws. A valid resource may still depend on a
//! substituted diffuse, an external texture, or a different rendering pass.
use crate::{
    ir::{Drawable, Texture},
    textures::decode::decode_rgba,
    value::{Dict, Value},
};
use std::collections::{BTreeMap, HashMap};

// A native panel shader supplies the surface response, but it does not by
// itself select paint. Keep source intent separate from the final bindings.
fn intent(plan: &super::mapping::MaterialPlan) -> Option<&'static str> {
    let input = |key: &str| {
        plan.actions
            .iter()
            .find(|a| a.source.eq_ignore_ascii_case(key))
    };
    let texture = |key| input(key)?.source_value.as_str();
    if plan.v_shader == "vehicle_mesh"
        && (plan.actions.iter().any(|a| a.action == "chrome_preset")
            || texture("DiffuseTex")
                .is_some_and(|s| s.eq_ignore_ascii_case("vehicle_generic_chrome_colour")))
    {
        return Some("chrome");
    }
    let selector = input("DiffuseColor")?.source_floats()?;
    if plan.v_shader.starts_with("vehicle_paint") {
        if selector.starts_with(&[2., 1., 1.]) {
            return Some("primary paint");
        }
        if selector.starts_with(&[2., 2., 2.]) {
            return Some("secondary paint");
        }
    }
    if plan.v_shader != "vehicle_mesh" {
        return None;
    }
    if selector.starts_with(&[2., 2., 2.])
        && texture("DiffuseTex")
            .is_some_and(|s| s.eq_ignore_ascii_case("vehicle_generic_smallspecmap"))
    {
        return Some("secondary trim");
    }
    // A shared specular map on a flat neutral swatch is worth inspecting.
    // It also occurs on plastic, so never infer a chrome preset from this.
    if selector.starts_with(&[2., 5., 5.])
        && texture("SpecularTex")?.eq_ignore_ascii_case("vehicle_generic_smallspecmap")
        && texture("BumpTex").is_none_or(|n| n.eq_ignore_ascii_case("blank_normal"))
        && *input("Reflectivity")?.source_floats()?.first()? > 0.
    {
        return Some("reflective trim");
    }
    None
}

pub(crate) fn source(
    index: usize,
    rec: &super::shadergroup::ShaderRecord,
    names: &HashMap<u32, String>,
    plan: &super::mapping::MaterialPlan,
    assets: Option<&HashMap<String, Texture>>,
) -> Value {
    use super::mapping;
    let mut audit = Dict::new();
    audit.set("id", index);
    audit.set("rule", plan.evidence.as_str());
    if let Some(expected) = intent(plan) {
        audit.set("finish_intent", expected);
    }
    let mut inputs = vec![];
    for p in &rec.descriptor.params {
        if p.kind() != 0 {
            continue;
        }
        let Some(slot) = rec.textures[p.index()].as_ref() else {
            continue;
        };
        let Some(tex) = slot.name.as_deref().filter(|s| !s.is_empty()) else {
            continue;
        };
        let low = tex.to_lowercase();
        let label = match p.hash {
            mapping::SECOND_DIFFUSE => "DiffuseSampler2".into(),
            mapping::SECOND_NORMAL => "BumpSampler2".into(),
            _ => names
                .get(&p.hash)
                .cloned()
                .unwrap_or_else(|| format!("{:08x}", p.hash)),
        };
        let mut inp = Dict::new();
        inp.set("param", label.as_str());
        inp.set("name", tex);
        inp.set(
            "shared",
            mapping::generic_v_texture(&low) && !assets.is_some_and(|a| a.contains_key(&low)),
        );
        if let Some(t) = assets.and_then(|a| a.get(&low)) {
            inp.set("size", format!("{}x{}", t.width, t.height));
            inp.set("format", t.dxgi_format);
        }
        if let Some(act) = plan
            .actions
            .iter()
            .find(|a| a.source.eq_ignore_ascii_case(&label))
        {
            inp.set("action", act.action.as_str());
            if act.action == "unsupported" || act.action == "native" {
                inp.set("reason", act.evidence.as_str());
            }
            if let Some(tgt) = &act.target {
                inp.set("dest", tgt.as_str());
            }
        }
        inputs.push(Value::Dict(inp));
    }
    audit.set("inputs", Value::List(inputs));
    Value::Dict(audit)
}

fn alpha(rgba: &[u8]) -> (usize, usize) {
    let mut transparent = 0;
    let mut partial = 0;
    for p in rgba.chunks_exact(4) {
        match p[3] {
            0 => transparent += 1,
            255 => (),
            _ => partial += 1,
        }
    }
    (transparent, partial)
}

fn finish_risk(
    expected: &str,
    diffuse: Option<&str>,
    assets: &HashMap<String, Texture>,
    preset: Option<u8>,
    has_finish: bool,
) -> Option<&'static str> {
    let texture = diffuse.map(str::to_ascii_lowercase);
    let pixel = || super::mapping::uniform_pixel(assets.get(texture.as_ref()?)?);
    if expected == "reflective trim" {
        if has_finish
            || assets.contains_key("vehicle_generic_smallspecmap")
            || assets.contains_key("blank_normal")
            || preset == Some(11)
        {
            return None;
        }
        let [r, g, b, 255] = pixel()? else {
            return None;
        };
        return (r.max(g).max(b) - r.min(g).min(b) <= 5)
            .then_some("review neutral trim: shared specular map without a mapped finish");
    }
    // A white modulation map alone carries no paint colour. Respect other
    // diffuse bindings, including liveries, fixed swatches and baked artwork.
    if let Some(name) = texture.as_deref() {
        if name != "vehicle_generic_smallspecmap" || pixel() != Some([255; 4]) {
            return None;
        }
    }
    match expected {
        "primary paint" if preset != Some(1) => Some("primary paint selector not mapped"),
        "secondary paint" => Some("secondary paint selector not mapped"),
        "secondary trim" => Some("review trim: secondary colour not mapped"),
        "chrome" if preset != Some(11) => Some("chrome preset not mapped"),
        _ => None,
    }
}

fn uniform_preset(colour: &crate::value::NdArray) -> Option<u8> {
    if colour.dtype != crate::value::DType::U8 || colour.shape.get(1) != Some(&4) {
        return None;
    }
    let preset = *colour.data.get(3)?;
    colour
        .data
        .chunks_exact(4)
        .all(|v| v[3] == preset)
        .then_some(preset)
}

pub fn inspect(drawable: &Drawable, assets: &HashMap<String, Texture>) -> Value {
    let mut draws = BTreeMap::<usize, Vec<(Value, &crate::ir::Geometry)>>::new();
    for (lod, level) in drawable.lods.iter().enumerate() {
        for (model, m) in level.iter().flat_map(|l| &l.models).enumerate() {
            for (index, g) in m.geometries.iter().enumerate() {
                let mut draw = Dict::new();
                draw.set("lod", lod);
                draw.set("model", model);
                draw.set("geometry", index);
                draw.set("triangles", g.indices.shape.iter().product::<usize>() / 3);
                draws
                    .entry(g.shader_index as usize)
                    .or_default()
                    .push((Value::Dict(draw), g));
            }
        }
    }
    let mut samples = HashMap::new();
    let mut result = Vec::new();
    for (index, geometry) in draws {
        let s = &drawable.shaders[index];
        let Some(m) = s.material.as_ref() else {
            continue;
        };
        let mut row = Dict::new();
        let mut risks = Vec::<Value>::new();
        let src = s
            .extras
            .get("v_shader")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        row.set("shader", index);
        row.set("source", src);
        if let Some(source) = s.extras.get("source_material") {
            row.set("source_material", source.clone());
        }
        let mut outs = Dict::new();
        for p in &m.schema.params {
            let Some(k) = p.slot else { continue };
            if let Some(n) = m
                .textures
                .get(k as usize)
                .and_then(Option::as_ref)
                .and_then(|t| t.get("source_texture"))
                .and_then(Value::as_str)
            {
                outs.set(format!("{}:{:08x}", p.label(), p.hash), n);
            }
        }
        row.set("outputs", Value::Dict(outs));
        row.set("target", m.schema.label());
        row.set("bucket", s.draw_bucket);
        // A textured exterior uses the paired panel inputs. Its generic
        // DiffuseTex is unused, including for paint and alpha checks.
        let diffuse = if s.extras.get("exterior_wrap").is_some() {
            m.schema.param(super::mapping::PANEL_COLOUR[0]).ok().and_then(|p| p.slot)
        } else {
            m.schema.param_by_label("DiffuseTex").and_then(|p| p.slot)
        };
        let native_chrome = s.extras.get("explicit_chrome").is_some();
        if let Some(expected) = native_chrome.then_some("chrome").or_else(|| s
            .extras
            .get("source_material")
            .and_then(|source| source.get("finish_intent"))
            .and_then(Value::as_str))
            .filter(|_| {
                matches!(
                    m.schema.label().as_str(),
                    "standard_vehicle_2lyr" | "standard_vehicle_2lyr_lod"
                ) && s.draw_bucket == 0
                    && s.extras.get("finish_override").is_none()
            })
        {
            let base = diffuse
                .and_then(|slot| m.textures.get(slot as usize)?.as_ref())
                .and_then(|t| t.get("source_texture"))
                .and_then(Value::as_str);
            let mut issues = geometry.iter().filter_map(|(_, g)| {
                let preset = g
                    .vertices
                    .colors
                    .first()
                    .and_then(Option::as_ref)
                    .and_then(uniform_preset);
                finish_risk(
                    expected,
                    base,
                    assets,
                    preset,
                    s.extras.get("finish").is_some(),
                )
            });
            if let Some(risk) = issues.next() {
                risks.push(risk.into());
                row.set("finish_review", risk);
                row.set("finish_review_draws", 1 + issues.count());
            }
        }
        row.set(
            "draws",
            Value::List(geometry.into_iter().map(|(draw, _)| draw).collect()),
        );
        if let Some(finish) = s.extras.get("finish") {
            row.set("finish", finish.clone());
            if finish.get("method").and_then(Value::as_str) == Some("native fallback") {
                risks.push("source finish unresolved, using native fallback".into());
            }
            if let Some(key) = finish.get("binding").and_then(Value::as_str) {
                if !assets.contains_key(key) {
                    risks.push(format!("missing finish texture: {key}").into());
                }
            }
        }
        if src == "siren_lens" {
            risks.push("unverified blue siren tint".into());
        }
        if s.draw_bucket == 3 && s.name.as_deref() == Some("standard_vehicle") {
            risks.push("single-layer bucket 3 substitution".into());
        }
        for (field, param) in [("specular", "SpecularTex"), ("normal", "BumpTex")] {
            let Some(slot) = m.schema.param_by_label(param).and_then(|p| p.slot) else {
                continue;
            };
            let Some(tex) = m.textures.get(slot as usize).and_then(Option::as_ref) else {
                continue;
            };
            if let Some(name) = tex.get("source_texture").and_then(Value::as_str) {
                row.set(field, name);
            } else if let Some(key) = tex.get("key64").and_then(Value::as_str) {
                row.set(field, format!("native:{key}"));
            }
        }
        for (slot, tex) in m.textures.iter().enumerate() {
            let name = tex
                .as_ref()
                .and_then(|t| t.get("source_texture"))
                .and_then(Value::as_str);
            let key = name.unwrap_or_default().to_lowercase();
            if !key.is_empty() && !assets.contains_key(&key) {
                risks.push(format!("external texture in slot {slot}: {key}").into());
            }
            if Some(slot as i64) != diffuse {
                continue;
            }
            row.set("diffuse", name.map(String::from));
            if key.is_empty() {
                if !native_chrome { risks.push("diffuse has no source texture binding".into()); }
                continue;
            }
            let Some(tx) = assets.get(&key) else { continue };
            let counts = samples.entry(key).or_insert_with(|| tx.cached("alpha counts", || {
                let rgba = decode_rgba(
                    tx.mips.first()?,
                    tx.width as usize,
                    tx.height as usize,
                    tx.dxgi_format,
                )
                .ok()?;
                Some((rgba.data.len() / 4, alpha(&rgba.data)))
            }));
            if let Some((pixels, (zero, partial))) = *counts {
                row.set("pixels", pixels);
                row.set("zero_alpha", zero);
                row.set("partial_alpha", partial);
                if zero > 0 && s.draw_bucket == 3 {
                    risks.push("zero-alpha pixels in bucket 3 diffuse".into());
                }
            } else {
                risks.push("diffuse alpha unavailable".into());
            }
        }
        row.set("risks", Value::List(risks));
        result.push(Value::Dict(row));
    }
    Value::List(result)
}

#[test]
fn alpha_distinguishes_transparent_and_partial_pixels() {
    assert_eq!(
        alpha(&[0, 0, 0, 255, 255, 255, 255, 0, 0, 0, 0, 1, 0, 0, 0, 254]),
        (1, 2)
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::materials::mapping::{MaterialPlan, ParamAction};
    use crate::value::NdArray;

    fn paint(slot: f64) -> MaterialPlan {
        MaterialPlan {
            v_shader: "vehicle_paint2".into(),
            actions: vec![ParamAction {
                source: "DiffuseColor".into(),
                source_value: Value::List(vec![2.0.into(), slot.into(), slot.into(), 0.0.into()]),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn panel_selection_is_independent_of_gloss_and_colour() {
        let assets = HashMap::new();
        let primary = intent(&paint(1.)).unwrap();
        let secondary = intent(&paint(2.)).unwrap();
        let white = NdArray::from_u8(vec![2, 4], &[255; 8]);
        let panel = NdArray::from_u8(vec![2, 4], &[216, 0, 0, 1, 94, 0, 0, 1]);
        assert_eq!(intent(&paint(5.)), None);
        assert!(finish_risk(primary, None, &assets, uniform_preset(&panel), true).is_none());
        assert!(finish_risk(secondary, None, &assets, uniform_preset(&white), true).is_some());
        assert!(finish_risk(secondary, Some("custom_skin"), &assets, None, false).is_none());
        assert!(finish_risk(secondary, Some("rvc_paint_000000"), &assets, None, false).is_none());
    }

    #[test]
    fn chrome_needs_its_preset_across_the_draw() {
        let assets = HashMap::new();
        let chrome = NdArray::from_u8(vec![2, 4], &[216, 0, 0, 11].repeat(2));
        let mixed = NdArray::from_u8(vec![2, 4], &[216, 0, 0, 11, 255, 255, 255, 255]);
        assert!(finish_risk("chrome", None, &assets, uniform_preset(&chrome), true).is_none());
        assert!(finish_risk("chrome", None, &assets, uniform_preset(&mixed), true).is_some());
        assert!(finish_risk("reflective trim", Some("black"), &assets, None, false).is_none());
    }

    #[test]
    fn shared_specular_review_requires_a_neutral_unfinished_swatch() {
        let swatch = |pixel: [u8; 4]| Texture {
            width: 4,
            height: 4,
            dxgi_format: 28,
            mips: vec![pixel.repeat(16)].into(),
            ..Default::default()
        };
        let mut assets = HashMap::from([
            ("grey".into(), swatch([140, 141, 141, 255])),
            ("paint".into(), swatch([140, 30, 16, 255])),
        ]);
        let check = |assets: &HashMap<String, Texture>, name, preset, finish| {
            finish_risk("reflective trim", Some(name), assets, preset, finish)
        };
        assert!(check(&assets, "Grey", None, false).is_some());
        assert!(check(&assets, "paint", None, false).is_none());
        assert!(check(&assets, "grey", Some(11), false).is_none());
        assert!(check(&assets, "grey", None, true).is_none());
        assets.insert("vehicle_generic_smallspecmap".into(), swatch([255; 4]));
        assert!(check(&assets, "grey", None, false).is_none());
    }
}
