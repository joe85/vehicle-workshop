//! Inspect the final, pruned draws. A valid resource may still depend on a
//! substituted diffuse, an external texture, or a different rendering pass.
use crate::{
    ir::{Drawable, Texture},
    textures::decode::decode_rgba,
    value::{Dict, Value},
};
use std::collections::{BTreeMap, HashMap};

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

pub fn inspect(drawable: &Drawable, assets: &HashMap<String, Texture>) -> Value {
    let mut draws = BTreeMap::<usize, Vec<Value>>::new();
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
                    .push(Value::Dict(draw));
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
        row.set("draws", Value::List(geometry));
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
        let diffuse = m.schema.param_by_label("DiffuseTex").and_then(|p| p.slot);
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
                risks.push("diffuse has no source texture binding".into());
                continue;
            }
            let Some(tx) = assets.get(&key) else { continue };
            let counts = samples.entry(key).or_insert_with(|| {
                let rgba = decode_rgba(
                    tx.mips.first()?,
                    tx.width as usize,
                    tx.height as usize,
                    tx.dxgi_format,
                )
                .ok()?;
                Some((rgba.data.len() / 4, alpha(&rgba.data)))
            });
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
