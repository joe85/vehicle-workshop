//! Port of rageconv/textures/embedded.py: `prepare_textures` (GTA V .ytd -> translated textures ready for
//! embedding). `embed_textures` belongs to the writer area (textures/embed.rs).
use super::translate;
use crate::gta5::read_ytd;
use crate::hashes::{joaat, name_hash};
use crate::ir::{ConversionReport, Texture};
use std::path::Path;
use std::sync::{Arc, OnceLock};

/// Private copy of rageconv.convert.pipeline._COLOR_USAGE (lead area).
const COLOR_USAGE: [&str; 3] = ["DIFFUSE", "EMISSIVE", "DETAIL_COLOR"];

/// Private copy of rageconv.convert.pipeline.texture_key_name (lead area): '<model>/<texture>', lower case.
fn texture_key_name(model: &str, texture: &str) -> String {
    format!("{model}/{texture}").to_lowercase()
}

/// Python `str(value)` for the texture usage extra (a name or an int).
fn usage_str(t: &Texture) -> String {
    match t.extras.get("usage") {
        None => String::new(),
        Some(crate::value::Value::Str(s)) => s.clone(),
        Some(crate::value::Value::Int(i)) => i.to_string(),
        Some(crate::value::Value::None) => "None".into(),
        Some(other) => panic!("unexpected usage {}", other.kind()),
    }
}

/// DEFAULT dictionaries don't distinguish base colour from packed masks.
/// Use the mesh selector and sampler together. A texture also bound to
/// a data slot must keep its original interpretation.
pub(crate) fn resolve_mesh_colours(
    shaders: &[crate::ir::Shader],
    textures: &mut [Texture],
    report: &mut ConversionReport,
) {
    use crate::materials::mapping::texture_driven;
    use std::collections::HashSet;

    let mut colours = HashSet::new();
    let mut other = HashSet::new();
    for shader in shaders {
        let mesh = shader.name.as_deref() == Some("vehicle_mesh")
            && shader.params.iter()
                .find(|p| p.name.as_deref() == Some("matDiffuseColor"))
                .and_then(|p| p.value.as_nd())
                .is_some_and(|v| texture_driven(&v.as_f64_vec()));
        for p in &shader.params {
            let Some(name) = p.value.get("name").and_then(|v| v.as_str()) else {
                continue;
            };
            if mesh && p.name.as_deref() == Some("DiffuseSampler") {
                colours.insert(name.to_lowercase());
            } else {
                other.insert(name.to_lowercase());
            }
        }
    }
    for t in textures {
        let Some(name) = t.name.as_deref() else { continue };
        let key = name.to_lowercase();
        if !colours.contains(&key) || other.contains(&key) || usage_str(t) != "DEFAULT" {
            continue;
        }
        let Ok(plan) = translate::plan(t, Some("color"), Some(true)) else { continue };
        if plan.action == "relabel_srgb" {
            report.add("approximation", "textures", format!(
                "{name}: DEFAULT mesh diffuse uses sRGB based on exclusive colour binding"
            ));
            *t = translate::apply(t, &plan);
        }
    }
}

#[test]
fn only_unambiguous_default_mesh_colour_is_relabelled() {
    use crate::ir::{Shader, ShaderParam};
    use crate::value::{Dict, NdArray, Value};
    let sampler = |role: &str, name: &str| {
        let mut fields = Dict::new();
        fields.set("name", name);
        ShaderParam {
            name: Some(role.into()), value: Value::Dict(fields), ..Default::default()
        }
    };
    let shader = |base| Shader {
        name: Some("vehicle_mesh".into()),
        params: vec![
            sampler("DiffuseSampler", base),
            sampler("SpecSampler", "packed"),
            ShaderParam {
                name: Some("matDiffuseColor".into()),
                value: Value::Nd(NdArray::from_f32(vec![3], &[2., 5., 5.])),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let tex = |name: &str, usage: &str| {
        let mut t = Texture {
            name: Some(name.into()), dxgi_format: 87, mips: vec![vec![22; 4]].into(), ..Default::default()
        };
        t.extras.set("usage", usage);
        t
    };
    let mut maps = [tex("Base", "DEFAULT"), tex("packed", "DEFAULT"), tex("other", "NORMAL")];
    resolve_mesh_colours(&[shader("base"), shader("packed"), shader("other")],
        &mut maps, &mut ConversionReport::default());
    assert_eq!(maps[0].mips, [vec![22; 4]]);
    assert_eq!(maps.map(|t| t.dxgi_format), [91, 87, 87]);
}

/// Target VI colour slots: the converted schema names these `DiffuseTex`/`EmissiveTex`.
fn colour_slot(name: &str) -> bool {
    name.eq_ignore_ascii_case("DiffuseTex") || name.eq_ignore_ascii_case("EmissiveTex")
}

/// Relabel every texture bound to a colour slot to its sRGB twin (payload unchanged). Returns the
/// lower-case names it changed.
pub(crate) fn resolve_material_colours(
    shaders: &[crate::ir::Shader],
    textures: &mut [Texture],
    report: &mut ConversionReport,
) -> Vec<String> {
    use std::collections::HashSet;
    let mut colours = HashSet::new();
    let mut glass = HashSet::new();
    for shader in shaders {
        let Some(mat) = shader.material.as_deref() else { continue };
        // Both exterior and inner glass use this schema; their alpha-bearing diffuse must stay linear.
        let is_glass = mat.schema.name.as_deref() == Some("standard_vehicle_glass");
        for p in &mat.schema.params {
            if p.kind != "texture" || !p.name.as_deref().is_some_and(colour_slot) {
                continue;
            }
            let Some(slot) = p.slot else { continue };
            let name = mat.textures.get(slot as usize).and_then(Option::as_ref)
                .and_then(|t| t.get("source_texture")).and_then(|v| v.as_str());
            if let Some(name) = name.filter(|n| !n.is_empty()) {
                let key = name.to_lowercase();
                if is_glass {
                    glass.insert(key);
                } else {
                    colours.insert(key);
                }
            }
        }
    }
    let mut out = vec![];
    for t in textures.iter_mut() {
        let Some(name) = t.name.as_deref() else { continue };
        let key = name.to_lowercase();
        if !colours.contains(&key) || glass.contains(&key) {
            continue;
        }
        let Ok(plan) = translate::plan(t, Some("color"), Some(true)) else {
            report.add("unsupported", "textures", format!(
                "{name}: colour slot texture could not be relabelled to sRGB"
            ));
            continue;
        };
        if plan.action == "relabel_srgb" {
            report.add("approximation", "textures", format!(
                "{name}: colour slot texture relabelled to sRGB (DXGI {} -> {})",
                t.dxgi_format, plan.target_format
            ));
            *t = translate::apply(t, &plan);
            out.push(key);
        }
    }
    out
}

#[test]
fn colour_slots_relabel_only_the_bound_texture() {
    use crate::ir::Shader;
    use crate::materials::registry::{MaterialInstance, ParamSchema, ShaderSchema};
    use crate::value::Dict;
    use std::sync::Arc;
    let param = |name: &str, slot: i64| ParamSchema {
        kind: "texture".into(), name: Some(name.into()), slot: Some(slot), ..Default::default()
    };
    let binding = |name: &str| {
        let mut d = Dict::new();
        d.set("source_texture", name);
        Some(d)
    };
    let shader = Shader {
        material: Some(Box::new(MaterialInstance {
            schema: Arc::new(ShaderSchema {
                params: vec![
                    param("DiffuseTex", 0), param("SpecularTex", 1),
                    param("EmissiveTex", 2), param("DiffuseTex", 3),
                ],
                ..Default::default()
            }),
            textures: vec![binding("base"), binding("packed"), binding("srgb"), binding("odd")],
            ..Default::default()
        })),
        ..Default::default()
    };
    let tex = |name: &str, dxgi: i64| Texture {
        name: Some(name.into()), dxgi_format: dxgi, mips: vec![vec![22; 4]].into(), ..Default::default()
    };
    let mut maps = [tex("base", 87), tex("packed", 87), tex("srgb", 72), tex("odd", 65)];
    let mut report = ConversionReport::default();
    let relabelled = resolve_material_colours(&[shader], &mut maps, &mut report);
    // Already-sRGB and no-twin textures keep their format; only the linear twin is relabelled.
    assert_eq!(maps.map(|t| t.dxgi_format), [91, 87, 72, 65]);
    assert_eq!(relabelled, ["base"]);
    assert_eq!(report.items.len(), 2);
    assert!(report.items.iter().any(|i| i.severity == "approximation" && i.message.contains("base")));
    assert!(report.items.iter().any(|i| i.severity == "unsupported" && i.message.contains("odd")));
}

#[test]
fn glass_colour_slot_keeps_its_linear_texture() {
    use crate::ir::Shader;
    use crate::materials::registry::{MaterialInstance, ParamSchema, ShaderSchema};
    use crate::value::Dict;
    use std::sync::Arc;
    let material = |schema: &str, texture: &str| {
        let mut binding = Dict::new();
        binding.set("source_texture", texture);
        Shader {
            material: Some(Box::new(MaterialInstance {
                schema: Arc::new(ShaderSchema {
                    name: Some(schema.into()),
                    params: vec![ParamSchema {
                        kind: "texture".into(), name: Some("DiffuseTex".into()), slot: Some(0),
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
                textures: vec![Some(binding)],
                ..Default::default()
            })),
            ..Default::default()
        }
    };
    let tex = |name: &str| Texture {
        name: Some(name.into()), dxgi_format: 87, mips: vec![vec![22; 4]].into(), ..Default::default()
    };
    let mut maps = [tex("glass_tex"), tex("lamp_tex")];
    let mut report = ConversionReport::default();
    resolve_material_colours(
        &[
            material("standard_vehicle_glass", "glass_tex"),
            material("standard_vehicle_emissive_layer", "lamp_tex"),
        ],
        &mut maps, &mut report);
    assert_eq!(maps[0].dxgi_format, 87, "glass texture must stay linear");
    assert_eq!(maps[1].dxgi_format, 91, "lamp texture is relabelled to sRGB");
    assert!(!report.items.iter().any(|i| i.message.contains("glass_tex")));
}

#[test]
fn choose_texture_prefers_the_model_ytd_then_area() {
    let tex = |w: i64, h: i64| Texture {
        name: Some("preto".into()), width: w, height: h, ..Default::default()
    };
    let (small, large) = (tex(16, 16), tex(64, 64));
    let (blista, blista3) = (Path::new("blista.ytd"), Path::new("blista3.ytd"));
    // `blista` is a prefix, not the model stem, so it must not beat `blista3`.
    assert_eq!(choose_texture(&[(small.clone(), blista), (large.clone(), blista3)], Some("blista3_gta5")), 1);
    assert_eq!(choose_texture(&[(small.clone(), blista3), (large.clone(), blista)], Some("blista3_gta5")), 0);
    // No stem match: larger mip0 area wins, then the later input for stability.
    assert_eq!(choose_texture(&[(small.clone(), Path::new("a.ytd")), (large.clone(), Path::new("b.ytd"))], Some("other_gta5")), 1);
    assert_eq!(choose_texture(&[(large.clone(), Path::new("a.ytd")), (small.clone(), Path::new("b.ytd"))], Some("other_gta5")), 0);
    assert_eq!(choose_texture(&[(small.clone(), Path::new("a.ytd")), (small.clone(), Path::new("b.ytd"))], Some("other_gta5")), 1);
}

/// Index of the copy to keep for one case-insensitive texture name: the YTD whose stem is the model base
/// (`blista3` from `blista3_gta5`), then the larger mip0 area, then the later input for stability.
fn choose_texture(candidates: &[(Texture, &Path)], model: Option<&str>) -> usize {
    let base = model.map(|m| m.strip_suffix("_gta5").unwrap_or(m)).unwrap_or_default();
    let score = |(t, p): &(Texture, &Path)| {
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
        (stem.eq_ignore_ascii_case(base), t.width * t.height)
    };
    let mut best = 0;
    for (i, cand) in candidates.iter().enumerate().skip(1) {
        // >= keeps the later input when the scores tie.
        if score(cand) >= score(&candidates[best]) {
            best = i;
        }
    }
    best
}

/// GTA V .ytd -> translated textures ready for embedding (same plan as the external pack path: colour usages
/// relabelled to the sRGB twin, payload unchanged; keys in the add-on '<model>/<texture>' namespace when `model`
/// is given). The joaat stays joaat(GTA V name). Returns one texture per case-insensitive name.
pub fn prepare_textures<P: AsRef<Path>>(
    ytd_paths: &[P],
    model: Option<&str>,
    mut report: Option<&mut ConversionReport>,
) -> Result<Vec<Texture>, String> {
    let mut prepared: Vec<(Texture, &Path)> = vec![];
    for p in ytd_paths {
        let p = p.as_ref();
        for t in read_ytd(p)?.textures {
            let t = t.ok_or(
                "ytd texture pointer is null ('NoneType' object has no attribute 'key64')",
            )?;
            if let Some(nt) = prepare_texture(t, model, report.as_deref_mut()) {
                prepared.push((nt, p));
            }
        }
    }
    // One copy per name, so keys, assets and embed_textures all see the same texture.
    let mut groups: Vec<(String, Vec<(Texture, &Path)>)> = vec![];
    for (t, p) in prepared {
        let key = t.name.as_deref().unwrap_or("None").to_lowercase();
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, v)) => v.push((t, p)),
            None => groups.push((key, vec![(t, p)])),
        }
    }
    let ytd_name = |p: &Path| p.file_name().and_then(|s| s.to_str()).unwrap_or_default().to_string();
    let mut out = vec![];
    for (_, mut cands) in groups {
        let win = choose_texture(&cands, model);
        if let Some(r) = report.as_deref_mut() {
            let (kept, kept_path) = &cands[win];
            for (t, p) in cands.iter().enumerate().filter_map(|(i, c)| (i != win).then_some(c)) {
                r.add("info", "textures", format!(
                    "duplicate texture {}: kept {} ({}x{}), discarded {} ({}x{})",
                    t.name.as_deref().unwrap_or("None"), ytd_name(kept_path), kept.width, kept.height,
                    ytd_name(p), t.width, t.height
                ));
            }
        }
        out.push(cands.swap_remove(win).0);
    }
    Ok(out)
}

/// The textures of a car, loaded once for all of its detail levels.
#[derive(Clone, Debug, Default)]
pub struct SharedTextures(Arc<OnceLock<Result<(Vec<Texture>, ConversionReport), String>>>);

impl SharedTextures {
    /// Load the textures now, or wait for the thread that is loading them.
    pub(crate) fn load<P: AsRef<Path>>(&self, ytd_paths: &[P], model: Option<&str>)
        -> &Result<(Vec<Texture>, ConversionReport), String> {
        self.0.get_or_init(|| {
            let mut notes = ConversionReport::default();
            Ok((prepare_textures(ytd_paths, model, Some(&mut notes))?, notes))
        })
    }

    /// `prepare_textures` for one level. Every level reports the same notes.
    pub(crate) fn take<P: AsRef<Path>>(
        &self, ytd_paths: &[P], model: Option<&str>, report: &mut ConversionReport,
    ) -> Result<Vec<Texture>, String> {
        let (textures, notes) = self.load(ytd_paths, model).as_ref().map_err(Clone::clone)?;
        report.items.extend(notes.items.iter().cloned());
        Ok(textures.clone())
    }
}

/// Apply the same key, color space and format conversion to YTD and YFT assets.
pub fn prepare_texture(
    mut t: Texture,
    model: Option<&str>,
    report: Option<&mut ConversionReport>,
) -> Option<Texture> {
    if let Some(m) = model.filter(|m| !m.is_empty()) {
        let tn = t.name.clone().unwrap_or_else(|| "None".into());
        t.key64 = Some(name_hash(&texture_key_name(m, &tn)));
    }
    let usage = usage_str(&t).to_uppercase();
    let srgb = if COLOR_USAGE.iter().any(|u| usage.contains(u)) {
        Some(true)
    } else {
        None
    };
    let pl = match translate::plan(
        &t,
        if srgb.is_some() { Some("color") } else { None },
        srgb,
    ) {
        Ok(pl) => pl,
        Err(e) => {
            if let Some(r) = report {
                r.add(
                    "unsupported",
                    "textures",
                    format!("{}: {e}", t.name.as_deref().unwrap_or("None")),
                );
            }
            return None;
        }
    };
    let mut nt = translate::apply(&t, &pl);
    nt.key64 = Some(pl.key64);
    if nt.name_hash.is_none() {
        if let Some(n) = nt.name.as_ref().filter(|n| !n.is_empty()) {
            nt.name_hash = Some(joaat(&n.to_lowercase()) as i64);
        }
    }
    Some(nt)
}

/// Optional folder of user-supplied GTA V shared `.ytd` files (e.g. `vehshare*.ytd`).
pub fn shared_textures_dir() -> Option<std::path::PathBuf> {
    if let Some(v) = std::env::var_os("RAGECONV_SHARED_TEXTURES") {
        let p = std::path::PathBuf::from(v);
        if !p.as_os_str().is_empty() && p.is_dir() {
            return Some(p);
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let p = std::path::PathBuf::from(local)
            .join("local.rageconv.workshop")
            .join("shared_textures");
        if p.is_dir() {
            return Some(p);
        }
    }
    None
}

fn shared_ytd_paths() -> Vec<std::path::PathBuf> {
    let Some(dir) = shared_textures_dir() else {
        return vec![];
    };
    let Ok(rd) = std::fs::read_dir(dir) else {
        return vec![];
    };
    let mut paths: Vec<_> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ytd")))
        .collect();
    paths.sort();
    paths
}

/// Append fallback textures from `shared_textures/*.ytd`, preserving any vehicle-local textures
/// and skipping generic placeholder names that have dedicated native VI replacements.
pub fn append_shared_textures(
    texs: &mut Vec<Texture>,
    model: Option<&str>,
    mut report: Option<&mut ConversionReport>,
) {
    let paths = shared_ytd_paths();
    if paths.is_empty() {
        return;
    }
    let mut seen: std::collections::HashSet<String> = texs
        .iter()
        .filter_map(|t| t.name.as_deref())
        .map(str::to_lowercase)
        .collect();
    for p in paths {
        let Ok(ytd) = read_ytd(&p) else { continue };
        for t in ytd.textures.into_iter().flatten() {
            let Some(name) = t.name.as_deref().filter(|n| !n.is_empty()) else {
                continue;
            };
            let low = name.to_lowercase();
            if seen.contains(&low) || crate::materials::mapping::generic_v_texture(&low) {
                continue;
            }
            if let Some(nt) = prepare_texture(t, model, report.as_deref_mut()) {
                seen.insert(low);
                texs.push(nt);
            }
        }
    }
}

/// Insert fallback textures from `shared_textures/*.ytd` into a preview asset map.
pub fn insert_shared_assets(assets: &mut std::collections::HashMap<String, Texture>) {
    for p in shared_ytd_paths() {
        let Ok(ytd) = read_ytd(&p) else { continue };
        for t in ytd.textures.into_iter().flatten() {
            let Some(name) = t.name.as_deref().filter(|n| !n.is_empty()) else {
                continue;
            };
            let low = name.to_lowercase();
            if !assets.contains_key(&low) && !crate::materials::mapping::generic_v_texture(&low) {
                assets.insert(low, t);
            }
        }
    }
}
