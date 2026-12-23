//! Port of rageconv/textures/embedded.py: `prepare_textures` (GTA V .ytd -> translated textures ready for
//! embedding). `embed_textures` belongs to the writer area (textures/embed.rs).
use super::translate;
use crate::gta5::read_ytd;
use crate::hashes::{joaat, name_hash};
use crate::ir::{ConversionReport, Texture};
use std::path::Path;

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
            name: Some(name.into()), dxgi_format: 87, mips: vec![vec![22; 4]], ..Default::default()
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

/// Apply the same key, color space and format conversion to YTD and YFT assets.
pub(crate) fn prepare_texture(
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
