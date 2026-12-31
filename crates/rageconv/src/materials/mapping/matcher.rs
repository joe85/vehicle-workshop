//! Rank only render passes the exporter knows how to populate. A matching
//! parameter name on a glass, animated or glow shader is not enough.
use super::{rule_for, supplied_has, tex_name_lower, unpack_f32, ShaderRecord, ShaderRegistry};
use crate::gta6::vertex_requirements::required_slots;
use std::collections::{HashMap, HashSet};

const SINGLE: &str = "standard_vehicle";
const PANEL: &str = "standard_vehicle_2lyr";
const LOD: &str = "standard_vehicle_2lyr_lod";
const ALPHA: &str = "standard_vehicle_alpha";
const GLOW: &str = "standard_vehicle_emissive_layer";
const DECAL: &str = "standard_vehicle_2lyr_decal";
const CUTOUT: &str = "standard_vehicle_2lyr_cutout";
const GLASS: &str = "standard_vehicle_glass";

#[derive(Default)]
struct Inputs<'a> {
    textures: Vec<&'a str>,
    diffuse: Option<String>,
    values: Vec<&'a str>,
    palette: bool,
}

impl<'a> Inputs<'a> {
    fn read(
        rec: &ShaderRecord,
        names: &'a HashMap<u32, String>,
        available: Option<&HashSet<String>>,
    ) -> Self {
        let mut result = Self::default();
        for p in &rec.descriptor.params {
            let Some(label) = names.get(&p.hash) else {
                continue;
            };
            if p.kind() == 0 {
                let texture = tex_name_lower(rec, p.index());
                if texture.as_deref().is_some_and(|n| supplied_has(available, n)) {
                    result.textures.push(label);
                }
                if label.eq_ignore_ascii_case("DiffuseTex") {
                    result.diffuse = texture;
                }
            } else if p.kind() == 3 {
                result.values.push(label);
                if label.eq_ignore_ascii_case("DiffuseColor") {
                    let v = unpack_f32(rec.value(p));
                    result.palette = v.first() == Some(&2.)
                        && !v.starts_with(&[2., 5., 5.])
                        && !v.starts_with(&[2., 6., 6.]);
                }
            }
        }
        result
    }

    fn has(&self, label: &str) -> bool {
        self.textures.iter().any(|n| n.eq_ignore_ascii_case(label))
    }
}

// Explicit behavior wins over inferred inputs. For an unknown shader,
// consider the material name and draw pass before comparing its bindings.
fn candidates<'a>(
    name: &str,
    bucket: i64,
    preferred: Option<&'a str>,
    input: &Inputs,
    low: bool,
) -> Vec<&'a str> {
    let panel = if low { LOD } else { PANEL };
    let base = input.has("DiffuseTex") || input.has("PlateBgTex");
    if let Some(target) = preferred {
        if !matches!(target, PANEL | LOD)
            || !base
            || input.palette
            || name.starts_with("vehicle_paint")
            || name == "vehicle_shuts"
        {
            return vec![target];
        }
        return vec![target, SINGLE];
    }
    if name.contains("glass") {
        return vec![GLASS];
    }
    if name.contains("decal") {
        return vec![DECAL];
    }
    if name.contains("cutout") {
        return vec![CUTOUT];
    }
    if name.contains("alpha") || name.contains("rotor") || name.contains("transparent") {
        return vec![ALPHA];
    }
    if name.contains("emissive") || input.has("EmissiveTex") {
        return vec![GLOW];
    }
    if name.contains("paint") || input.palette {
        return vec![panel];
    }
    if bucket == 1 && !matches!(name, "vehicle_tire" | "vehicle_licenseplate") {
        return vec![ALPHA];
    }
    if !base {
        return vec![panel];
    }
    vec![SINGLE, panel]
}

pub(super) struct Choice {
    pub name: String,
    pub bucket: i64,
    pub reason: String,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn select(
    rec: &ShaderRecord,
    names: &HashMap<u32, String>,
    registry: &ShaderRegistry,
    available: Option<&HashSet<String>>,
    name: &str,
    preferred: Option<&str>,
    low: bool,
    streams: u32,
) -> Option<Choice> {
    let input = Inputs::read(rec, names, available);
    let shared_window = !input.has("EmissiveTex")
        && available.is_some_and(|local| {
            super::shared_window_glass(name, input.diffuse.as_deref(), |n| local.contains(n))
        });
    let preferred = if shared_window { Some(GLASS) } else { preferred };
    let candidates = candidates(name, rec.draw_bucket, preferred, &input, low);
    let mut best = None;
    for target in candidates {
        let Ok(schema) = registry.get(target) else {
            continue;
        };
        let bucket = match target {
            SINGLE | GLOW | CUTOUT => 3,
            ALPHA | GLASS => 1,
            DECAL => 2,
            PANEL | LOD => 0,
            _ => continue,
        };
        if !schema.has_draw_bucket(bucket) {
            continue;
        }
        let Some(required) = required_slots(schema.hash as u32, None) else {
            continue;
        };
        let missing = required
            .iter()
            .filter(|&&slot| streams & (1 << slot) == 0)
            .count();
        let supported = |source: &str, texture: bool| {
            let rule = rule_for(source, Some(target));
            if rule.action != if texture { "texture" } else { "copy" } {
                return false;
            }
            rule.target
                .as_deref()
                .and_then(|n| schema.param_by_label(n))
                .is_some_and(|p| {
                    if texture {
                        p.slot.is_some()
                    } else {
                        p.kind == "value"
                    }
                })
        };
        let maps = input
            .textures
            .iter()
            .filter(|&&label| supported(label, true))
            .count();
        let params = input
            .values
            .iter()
            .filter(|&&label| supported(label, false))
            .count();
        // Keep an established mapping on equal coverage. For unrecognized
        // surfaces, prefer more usable controls and fewer synthesized streams.
        let rank = (
            maps,
            Some(target) == preferred,
            params,
            std::cmp::Reverse(missing),
            target == SINGLE,
        );
        if best.as_ref().is_none_or(|(score, _)| rank > *score) {
            let reason = if shared_window {
                "shared window diffuse supplies the glass opacity".into()
            } else {
                format!(
                    "compatible {target} pass, {maps} directly mapped local samplers, \
                     {params} controls, {missing} vertex streams to supply"
                )
            };
            best = Some((
                rank,
                Choice {
                    name: target.to_owned(),
                    bucket,
                    reason,
                },
            ));
        }
    }
    best.map(|(_, choice)| choice)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::materials::mapping::translate;
    use crate::materials::shadergroup::{ParamDesc, TextureSlot};
    use crate::value::Value;

    fn surface(shader: &str, samplers: &[&str]) -> super::super::MaterialPlan {
        let mut rec = ShaderRecord {
            name_hash: 1,
            ..Default::default()
        };
        let mut names = HashMap::from([(1, shader.to_owned())]);
        let mut local = HashSet::new();
        for (i, &label) in samplers.iter().enumerate() {
            let hash = crate::hashes::joaat(label);
            names.insert(hash, label.to_string());
            rec.descriptor
                .params
                .push(ParamDesc::new(hash, (i as u32) << 2));
            let texture = format!("generic_image{i}");
            local.insert(texture.clone());
            rec.textures.push(Some(TextureSlot {
                name: Some(texture),
                ..Default::default()
            }));
        }
        translate(
            &rec,
            &names,
            &ShaderRegistry::load().unwrap(),
            false,
            Some(&local),
            &HashSet::new(),
            false,
            false,
        )
        .unwrap()
    }

    #[test]
    fn unknown_surface_transfers_every_local_map_by_role() {
        let inputs = ["DiffuseTex", "SpecularTex", "BumpTex"];
        for shader in [
            "unknown_surface_9",
            "normal_spec",
            "vehicle_tire",
            "normal_spec_reflect",
        ] {
            let plan = surface(shader, &inputs);
            assert_eq!(plan.target.as_deref(), Some(SINGLE));
            let mat = plan.material.unwrap();
            for (i, param) in inputs.iter().enumerate() {
                let binding = mat.texture(*param).unwrap().unwrap();
                assert_eq!(
                    binding.get("source_texture").and_then(Value::as_str),
                    Some(format!("generic_image{i}").as_str())
                );
            }
        }
    }

    #[test]
    fn shared_window_diffuse_selects_glass_across_passes_and_levels() {
        let registry = ShaderRegistry::load().unwrap();
        let empty = HashSet::new();
        let local = HashSet::from([crate::textures::shared_windows::NAME.to_owned()]);
        let map = |shader: &str, slot: &str, available: Option<&HashSet<String>>, low| {
            let hash = crate::hashes::joaat(slot);
            let names = HashMap::from([(1, shader.to_owned()), (hash, slot.to_owned())]);
            let mut rec = ShaderRecord { name_hash: 1, draw_bucket: 1, ..Default::default() };
            rec.descriptor.params.push(ParamDesc::new(hash, 0));
            rec.textures.push(Some(TextureSlot {
                name: Some("Vehicle_Generic_GlassWindows2".into()),
                ..Default::default()
            }));
            translate(&rec, &names, &registry, low, available, &empty, false, false).unwrap()
        };
        for shader in ["vehicle_badges", "vehicle_mesh", "vehicle_vehglass_inner"] {
            for low in [false, true] {
                let plan = map(shader, "DiffuseTex", Some(&empty), low);
                assert_eq!(plan.v_shader, shader);
                assert_eq!(plan.target.as_deref(), Some(GLASS));
                assert_eq!(plan.material.unwrap().draw_bucket, 1);
            }
        }
        for available in [Some(&local), None] {
            let plan = map("vehicle_badges", "DiffuseTex", available, false);
            assert_eq!(plan.target.as_deref(), Some(DECAL));
        }
        for slot in ["DiffuseTex2", "SpecularTex"] {
            assert_eq!(map("vehicle_badges", slot, Some(&empty), false).target.as_deref(), Some(DECAL));
        }
        assert_eq!(map("emissive", "DiffuseTex", Some(&empty), false).target.as_deref(), Some(GLOW));
    }

    #[test]
    fn snow_variants_convert_as_the_mesh_shader() {
        let inputs = ["DiffuseTex", "SpecularTex", "BumpTex"];
        let plain = surface("vehicle_mesh", &inputs);
        for shader in ["vehicle_mesh_enveff", "vehicle_mesh2_enveff"] {
            let snow = surface(shader, &inputs);
            assert_eq!((snow.v_shader, snow.target), (plain.v_shader.clone(), plain.target.clone()), "{shader}");
        }
    }

    #[test]
    fn material_behavior_wins_over_sampler_count() {
        for (shader, target) in [
            ("vehicle_paint3", PANEL),
            ("normal_spec_decal", DECAL),
            ("emissive_speclum", GLOW),
            ("unknown_alpha", ALPHA),
            ("vehicle_vehglass", GLASS),
            ("unknown_cutout", CUTOUT),
        ] {
            let p = surface(shader, &["DiffuseTex", "BumpTex", "SpecularTex"]);
            assert_eq!(p.target.as_deref(), Some(target), "{shader}");
        }
    }

    #[test]
    fn static_plate_uses_background_and_leaves_font_unmapped() {
        let p = surface(
            "vehicle_licenseplate",
            &["PlateBgTex", "PlateBgBumpTex", "FontTexture"],
        );
        let mat = p.material.unwrap();
        for slot in ["DiffuseTex", "BumpTex"] {
            assert!(mat
                .texture(slot)
                .unwrap()
                .unwrap()
                .get("source_texture")
                .is_some());
        }
        assert!(p.unsupported.iter().any(|s| s == "FontTexture"));
    }
}
