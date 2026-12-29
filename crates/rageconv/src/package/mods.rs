use super::{install, text, Result};
use rageconv::convert::mods::ModAttachment;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;

pub(crate) const FILE: &str = "workshop-mods.json";

pub type Selection = BTreeMap<String, String>;

#[derive(Clone, Debug)]
pub(crate) struct PreviewEntry {
    pub thumb_name: String,
    pub kit_livery: bool,
    pub model_paths: Vec<std::path::PathBuf>,
    pub livery_texture: Option<String>,
    pub extra_bone: Option<String>,
    pub angle: f32,
}

fn preview_angle(mod_type: &str) -> f32 {
    match mod_type {
        "VMT_GRILL" => -20.0,
        "VMT_BUMPER_F" | "VMT_PLTHOLDER" | "VMT_PLTVANITY" => -28.0,
        "VMT_BONNET" | "VMT_ENGINEBAY1" | "VMT_ENGINEBAY2" | "VMT_ENGINEBAY3" => -35.0,
        "VMT_SKIRT" | "VMT_WING_L" | "VMT_DOOR_L" | "VMT_CHASSIS2" => -75.0,
        "VMT_WING_R" | "VMT_DOOR_R" => 75.0,
        "VMT_BUMPER_R" | "VMT_SPOILER" | "VMT_EXHAUST" | "VMT_TRUNK" => -145.0,
        "VMT_SEATS" | "VMT_STEERING" | "VMT_INTERIOR1" | "VMT_INTERIOR2" | "VMT_INTERIOR3"
        | "VMT_INTERIOR4" | "VMT_INTERIOR5" | "VMT_KNOB" | "VMT_PLAQUE" => -155.0,
        _ => -39.0,
    }
}

pub(crate) fn thumb_hash(key: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in key.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

pub(crate) fn preview_entries(source: &Path) -> Result<Vec<PreviewEntry>> {
    let base = source
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("Invalid vehicle folder")?;
    let mut out = Vec::new();
    if let Some(kit) = load_kit(source, base)? {
        for item in kit.visible {
            let mut paths = Vec::with_capacity(1 + item.linked_models.len());
            let main_yft = source.join(format!("{}.yft", item.model_name));
            if main_yft.is_file() {
                paths.push(main_yft);
            }
            for linked in &item.linked_models {
                let p = source.join(format!("{linked}.yft"));
                if p.is_file() {
                    paths.push(p);
                }
            }
            if !paths.is_empty() {
                out.push(PreviewEntry {
                    thumb_name: thumb_hash(&item.key),
                    kit_livery: item.mod_type == "VMT_LIVERY_MOD",
                    model_paths: paths,
                    livery_texture: None,
                    extra_bone: None,
                    angle: preview_angle(&item.mod_type),
                });
            }
        }
    }
    for tex in livery_textures(source)? {
        out.push(PreviewEntry {
            thumb_name: thumb_hash(&tex),
            kit_livery: false,
            model_paths: vec![],
            livery_texture: Some(tex),
            extra_bone: None,
            angle: 0.0,
        });
    }
    for extra in extra_bones(source, base) {
        out.push(PreviewEntry {
            thumb_name: thumb_hash(&extra),
            kit_livery: false,
            model_paths: vec![],
            livery_texture: None,
            extra_bone: Some(extra),
            angle: -39.0,
        });
    }
    Ok(out)
}

#[derive(Clone, Debug)]
struct VisibleMod {
    key: String,
    model_name: String,
    label: String,
    mod_type: String,
    bone: String,
    turn_off_bones: Vec<String>,
    linked_models: Vec<String>,
}

#[derive(Clone, Debug)]
struct LinkMod {
    bone: String,
}

#[derive(Default)]
struct Kit {
    visible: Vec<VisibleMod>,
    links: HashMap<String, LinkMod>,
}

/// Close tags that a hand-edited file left open. The game reads such files too.
fn close_tags(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len() + 64);
    let mut open: Vec<&str> = vec![];
    let mut rest = xml;
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = if rest.starts_with("<!--") { rest.find("-->").map(|n| n + 3) } else { rest.find('>').map(|n| n + 1) };
        let Some(end) = end else { break };
        let tag = &rest[..end];
        rest = &rest[end..];
        if let Some(name) = tag.strip_prefix("</") {
            let name = name.trim_end_matches('>').trim();
            let Some(depth) = open.iter().rposition(|n| *n == name) else { continue };
            for left in open.drain(depth..).rev() {
                out.push_str(&format!("</{left}>"));
            }
            continue;
        }
        if !tag.starts_with("<!") && !tag.starts_with("<?") && !tag.ends_with("/>") {
            open.push(tag[1..tag.len() - 1].split_whitespace().next().unwrap_or(""));
        }
        out.push_str(tag);
    }
    for left in open.into_iter().rev() {
        out.push_str(&format!("</{left}>"));
    }
    out
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OptionSummary {
    key: String,
    model_name: String,
    label: String,
    linked_models: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    has_alpha: Option<bool>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CategorySummary {
    #[serde(rename = "type")]
    mod_type: String,
    options: Vec<OptionSummary>,
}

fn child_texts(node: roxmltree::Node<'_, '_>, container: &str) -> Vec<String> {
    node.children()
        .find(|c| c.has_tag_name(container))
        .map(|list| {
            list.children()
                .filter(|c| c.has_tag_name("Item"))
                .filter_map(|c| c.text())
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

fn variation_kits(source: &Path, base: &str) -> Vec<String> {
    let path = source.join("carvariations.meta");
    let Ok(xml) = fs::read_to_string(path) else {
        return vec![];
    };
    let Ok(doc) = roxmltree::Document::parse(xml.trim_start_matches('\u{feff}')) else {
        return vec![];
    };
    let mut kits = vec![];
    for item in doc.descendants().filter(|n| n.has_tag_name("Item")) {
        if !text(item, "modelName").eq_ignore_ascii_case(base) {
            continue;
        }
        kits.extend(child_texts(item, "kits"));
    }
    kits
}

fn parse_kit(kit_node: roxmltree::Node<'_, '_>, source: &Path) -> Kit {
    let mut kit = Kit::default();
    let mut seen_keys: HashMap<(String, String), usize> = HashMap::new();

    if let Some(vis) = kit_node.descendants().find(|c| c.has_tag_name("visibleMods")) {
        for item in vis.children().filter(|c| c.has_tag_name("Item")) {
            let model_name = text(item, "modelName").to_ascii_lowercase();
            let mod_type = text(item, "type").to_ascii_uppercase();
            if model_name.is_empty() || mod_type.is_empty() {
                continue;
            }
            if !source.join(format!("{model_name}.yft")).is_file() {
                continue;
            }
            let linked_models = child_texts(item, "linkedModels");
            let base_key = if linked_models.is_empty() {
                model_name.clone()
            } else {
                format!("{model_name}+{}", linked_models.join(","))
            };
            let count = seen_keys
                .entry((mod_type.clone(), base_key.clone()))
                .and_modify(|n| *n += 1)
                .or_insert(1);
            let key = if *count == 1 {
                base_key
            } else {
                format!("{base_key}#{count}")
            };
            let label = {
                let raw = text(item, "modShopLabel");
                if raw.is_empty() {
                    model_name.clone()
                } else {
                    raw.to_string()
                }
            };
            let bone = {
                let raw = text(item, "bone").to_ascii_lowercase();
                if raw.is_empty() {
                    "chassis".to_string()
                } else {
                    raw
                }
            };
            let turn_off_bones = child_texts(item, "turnOffBones");
            kit.visible.push(VisibleMod {
                key,
                model_name,
                label,
                mod_type,
                bone,
                turn_off_bones,
                linked_models,
            });
        }
    }

    if let Some(links) = kit_node.descendants().find(|c| c.has_tag_name("linkMods")) {
        for item in links.children().filter(|c| c.has_tag_name("Item")) {
            let model_name = text(item, "modelName").to_ascii_lowercase();
            if model_name.is_empty() {
                continue;
            }
            let bone = {
                let raw = text(item, "bone").to_ascii_lowercase();
                if raw.is_empty() {
                    "chassis".to_string()
                } else {
                    raw
                }
            };
            kit.links.insert(model_name, LinkMod { bone });
        }
    }

    kit
}

fn load_kit(source: &Path, base: &str) -> Result<Option<Kit>> {
    let path = source.join("carcols.meta");
    if !path.is_file() {
        return Ok(None);
    }
    let bytes = fs::read(&path)?;
    let mut xml = String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}').to_owned();
    if roxmltree::Document::parse(&xml).is_err() {
        xml = close_tags(&xml);
    }
    let doc = roxmltree::Document::parse(&xml)?;
    let Some(kits_node) = doc.descendants().find(|n| n.has_tag_name("Kits")) else {
        return Ok(None);
    };
    let kit_nodes: Vec<_> = kits_node
        .children()
        .filter(|n| n.has_tag_name("Item"))
        .collect();
    if kit_nodes.is_empty() {
        return Ok(None);
    }

    let wanted = variation_kits(source, base);
    if !wanted.is_empty() {
        for node in &kit_nodes {
            let kit_name = text(*node, "kitName");
            if wanted.iter().any(|w| w.eq_ignore_ascii_case(kit_name)) {
                let parsed = parse_kit(*node, source);
                return Ok((!parsed.visible.is_empty()).then_some(parsed));
            }
        }
    }

    for node in kit_nodes {
        let parsed = parse_kit(node, source);
        if !parsed.visible.is_empty() {
            return Ok(Some(parsed));
        }
    }
    Ok(None)
}

pub(crate) fn load_selection(path: &Path) -> Result<Selection> {
    if !path.is_file() {
        return Ok(Selection::new());
    }
    install::plain(path)?;
    let raw = fs::read(path)?;
    Ok(serde_json::from_slice(&raw)?)
}

pub(super) fn parse_selection(bytes: &[u8]) -> Result<Selection> {
    let mut map: Selection = serde_json::from_slice(bytes)?;
    map.retain(|k, v| !k.trim().is_empty() && !v.trim().is_empty());
    Ok(map)
}

fn parse_sign_name(name: &str) -> Option<(&str, u32)> {
    let idx = name.rfind("_sign_")?;
    let suffix = &name[idx + 6..];
    if suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let num = suffix.parse::<u32>().ok()?;
    Some((&name[..idx], num))
}

pub(crate) fn livery_textures(source: &Path) -> Result<Vec<String>> {
    let mut by_lower: HashMap<String, String> = HashMap::new();
    let Ok(rd) = fs::read_dir(source) else {
        return Ok(vec![]);
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("ytd")) {
            continue;
        }
        let Ok(ytd) = rageconv::gta5::read_ytd(&p) else {
            continue;
        };
        for tex in ytd.textures.iter().flatten() {
            let Some(name) = tex.name.as_deref() else {
                continue;
            };
            let low = name.to_ascii_lowercase();
            if parse_sign_name(&low).is_some() {
                by_lower.entry(low).or_insert_with(|| name.to_string());
            }
        }
    }
    let mut items: Vec<String> = by_lower.into_values().collect();
    items.sort_by(|a, b| {
        let la = a.to_ascii_lowercase();
        let lb = b.to_ascii_lowercase();
        let ka = parse_sign_name(&la).map(|(p, n)| (p.to_string(), n));
        let kb = parse_sign_name(&lb).map(|(p, n)| (p.to_string(), n));
        ka.cmp(&kb).then_with(|| la.cmp(&lb))
    });
    Ok(items)
}

pub(crate) fn resolve_livery(source: &Path, selection: &Selection) -> Result<Option<String>> {
    let liveries = livery_textures(source)?;
    if liveries.is_empty() {
        return Ok(None);
    }
    if let Some(chosen) = selection.get("WORKSHOP_LIVERY") {
        if chosen.is_empty() {
            return Ok(Some(String::new()));
        }
        if liveries.iter().any(|l| l.eq_ignore_ascii_case(chosen)) {
            return Ok(Some(chosen.clone()));
        }
        return Ok(None);
    }
    if source.join(FILE).is_file() {
        return Ok(Some(String::new()));
    }
    Ok(None)
}

pub(crate) fn resolve_livery_paintable(selection: &Selection) -> Option<bool> {
    match selection.get("WORKSHOP_LIVERY_MODE").map(String::as_str) {
        Some("paintable") => Some(true),
        Some("fixed") => Some(false),
        _ => None,
    }
}

pub(crate) fn resolve_livery_bg(selection: &Selection) -> Option<[u8; 3]> {
    let raw = selection.get("WORKSHOP_LIVERY_BG")?.trim();
    let hex = raw.strip_prefix('#').unwrap_or(raw);
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some([r, g, b])
}

pub(crate) fn resolve_hidden_extras(selection: &Selection) -> std::collections::BTreeSet<String> {
    selection
        .get("WORKSHOP_EXTRA_OFF")
        .map(|raw| {
            raw.split(',')
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

fn is_extra_bone(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    low == "extra_ten"
        || low
            .strip_prefix("extra_")
            .is_some_and(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()))
}

fn extra_bones(source: &Path, base: &str) -> Vec<String> {
    let hi = source.join(format!("{base}_hi.yft"));
    let yft = if hi.is_file() { hi } else { source.join(format!("{base}.yft")) };
    if !yft.is_file() {
        return vec![];
    }
    let Ok(g5) = rageconv::gta5::read_yft(&yft) else {
        return vec![];
    };
    let Some(skel) = g5.fragment.drawable.skeleton.as_ref() else {
        return vec![];
    };
    let mut seen = HashMap::<String, String>::new();
    for b in &skel.bones {
        if is_extra_bone(&b.name) {
            seen.entry(b.name.to_ascii_lowercase()).or_insert_with(|| b.name.clone());
        }
    }
    let mut items: Vec<String> = seen.into_values().collect();
    items.sort_by(|a, b| {
        let key = |s: &str| {
            let low = s.to_ascii_lowercase();
            if low == "extra_ten" {
                (1u8, 10u32, low)
            } else if let Some(n) = low.strip_prefix("extra_").and_then(|d| d.parse::<u32>().ok()) {
                (0u8, n, low)
            } else {
                (2u8, 0u32, low)
            }
        };
        key(a).cmp(&key(b))
    });
    items
}

fn texture_has_alpha(t: &rageconv::ir::Texture) -> bool {
    let Some(mip) = t.mips.first().filter(|m| !m.is_empty()) else {
        return false;
    };
    if t.dxgi_format == 77 {
        // Fast BC3 alpha block scan: each 16-byte block starts with 2 alpha endpoints (a0, a1).
        return mip.chunks_exact(16).any(|blk| blk[0] < 255 || blk[1] < 255);
    }
    rageconv::textures::decode::decode_rgba(mip, t.width as usize, t.height as usize, t.dxgi_format)
        .map(|d| d.data.chunks_exact(4).any(|p| p[3] < 255))
        .unwrap_or(false)
}

fn livery_alpha_map(source: &Path) -> HashMap<String, bool> {
    let mut map = HashMap::new();
    let Ok(rd) = fs::read_dir(source) else {
        return map;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("ytd")) {
            continue;
        }
        let Ok(ytd) = rageconv::gta5::read_ytd(&p) else {
            continue;
        };
        for tex in ytd.textures.iter().flatten() {
            let Some(name) = tex.name.as_deref() else {
                continue;
            };
            let low = name.to_ascii_lowercase();
            if parse_sign_name(&low).is_some() {
                map.entry(low).or_insert_with(|| texture_has_alpha(tex));
            }
        }
    }
    map
}

/// Body parts that conversion adds on its own, without those that the selected mods add or replace.
pub(crate) fn remaining_shells(
    source: &Path,
    base: &str,
    selection: &Selection,
    shells: Vec<std::path::PathBuf>,
) -> Result<Vec<std::path::PathBuf>> {
    if selection.is_empty() || shells.is_empty() {
        return Ok(shells);
    }
    let Some(kit) = load_kit(source, base)? else {
        return Ok(shells);
    };
    let mut taken = std::collections::HashSet::new();
    for (mod_type, key) in selection {
        if !kit.visible.iter().any(|v| v.mod_type == *mod_type && v.key == *key) {
            continue;
        }
        for item in kit.visible.iter().filter(|v| v.mod_type == *mod_type) {
            taken.insert(item.model_name.clone());
            taken.extend(item.linked_models.iter().cloned());
        }
    }
    Ok(shells.into_iter()
        .filter(|p| p.file_stem().and_then(|s| s.to_str()).is_none_or(|s| !taken.contains(&s.to_ascii_lowercase())))
        .collect())
}

pub(super) fn catalog_json(source: &Path) -> Result<serde_json::Value> {
    let base = source
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("Invalid vehicle folder")?;
    let wheels = super::wheels::choice(source)?;

    let mut categories: Vec<CategorySummary> = vec![];
    let mut index_by_type: HashMap<String, usize> = HashMap::new();
    if let Some(kit) = load_kit(source, base)? {
        for item in &kit.visible {
            let idx = if let Some(&idx) = index_by_type.get(&item.mod_type) {
                idx
            } else {
                let idx = categories.len();
                index_by_type.insert(item.mod_type.clone(), idx);
                categories.push(CategorySummary {
                    mod_type: item.mod_type.clone(),
                    options: vec![],
                });
                idx
            };
            categories[idx].options.push(OptionSummary {
                key: item.key.clone(),
                model_name: item.model_name.clone(),
                label: item.label.clone(),
                linked_models: item.linked_models.clone(),
                has_alpha: None,
            });
        }
    }

    let liveries = livery_textures(source)?;
    if !liveries.is_empty() {
        let alpha_map = livery_alpha_map(source);
        let idx = categories.len();
        index_by_type.insert("WORKSHOP_LIVERY".into(), idx);
        let options = liveries
            .into_iter()
            .map(|name| {
                let has_alpha = alpha_map.get(&name.to_ascii_lowercase()).copied();
                OptionSummary {
                    key: name.clone(),
                    model_name: name.clone(),
                    label: name,
                    linked_models: vec![],
                    has_alpha,
                }
            })
            .collect();
        categories.push(CategorySummary {
            mod_type: "WORKSHOP_LIVERY".into(),
            options,
        });
    }

    let extras = extra_bones(source, base);
    if !extras.is_empty() {
        let idx = categories.len();
        index_by_type.insert("WORKSHOP_EXTRA".into(), idx);
        let options = extras
            .into_iter()
            .map(|name| OptionSummary {
                key: name.clone(),
                model_name: name.clone(),
                label: name,
                linked_models: vec![],
                has_alpha: None,
            })
            .collect();
        categories.push(CategorySummary {
            mod_type: "WORKSHOP_EXTRA".into(),
            options,
        });
    }

    let mut selected = load_selection(&source.join(FILE))?;
    selected.retain(|mod_type, key| {
        (mod_type == "WORKSHOP_LIVERY_MODE"
            && index_by_type.contains_key("WORKSHOP_LIVERY")
            && matches!(key.as_str(), "fixed" | "paintable"))
            || (mod_type == "WORKSHOP_LIVERY_BG"
                && index_by_type.contains_key("WORKSHOP_LIVERY")
                && resolve_livery_bg(&BTreeMap::from([(mod_type.clone(), key.clone())])).is_some())
            || (mod_type == "WORKSHOP_EXTRA_OFF"
                && index_by_type.contains_key("WORKSHOP_EXTRA")
                && !key.trim().is_empty())
            || index_by_type
                .get(mod_type)
                .is_some_and(|&i| categories[i].options.iter().any(|o| o.key == *key))
    });

    Ok(serde_json::json!({
        "categories": categories,
        "selected": selected,
        "wheels": wheels
    }))
}

/// Only consider a standalone chassis part that replaces a single hidden
/// assembly. Neither a tuning category nor a part name proves lamp motion.
fn replacement(part: &VisibleMod) -> Option<&str> {
    let [bone] = part.turn_off_bones.as_slice() else { return None };
    (part.bone == "chassis" && part.linked_models.is_empty()
        && (bone.starts_with("misc_") || bone == "light_cover")
        && part.model_name.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')))
        .then_some(bone)
}

pub(super) fn paired_pods(
    source: &Path, base: &str, body: &rageconv::ir::Drawable, beams: [[f32; 3]; 2],
) -> Option<rageconv::convert::popup::Pods> {
    let kit = load_kit(source, base).ok()??;
    let rig = body.skeleton.as_ref()?;
    let mut match_found = None;
    for part in &kit.visible {
        let Some(bone) = replacement(part) else { continue };
        if !rig.bones.iter().any(|b| b.name.eq_ignore_ascii_case(bone) && b.parent == 0) {continue}
        let path = source.join(format!("{}.yft", part.model_name));
        install::plain(&path).ok()?;
        let raised = rageconv::gta5::read_yft(path).ok()?;
        if let Some(plan) = rageconv::convert::popup::detect(body, &raised.fragment.drawable, bone, beams) {
            if match_found.replace(plan).is_some() { return None }
        }
    }
    match_found
}

pub(crate) fn resolve(source: &Path, base: &str, selection: &Selection) -> Result<Vec<ModAttachment>> {
    if selection.is_empty() {
        return Ok(vec![]);
    }
    let Some(kit) = load_kit(source, base)? else {
        return Ok(vec![]);
    };

    let mut attachments = vec![];
    for (mod_type, key) in selection {
        if key.is_empty() {
            continue;
        }
        let Some(opt) = kit
            .visible
            .iter()
            .find(|v| v.mod_type == *mod_type && v.key == *key)
        else {
            continue;
        };
        let yft_path = source.join(format!("{}.yft", opt.model_name));
        if yft_path.is_file() {
            install::plain(&yft_path)?;
            attachments.push(ModAttachment {
                yft_path,
                kit_livery: opt.mod_type == "VMT_LIVERY_MOD",
                bone: opt.bone.clone(),
                turn_off_bones: opt.turn_off_bones.clone(),
            });
        }
        for linked in &opt.linked_models {
            let linked_yft = source.join(format!("{linked}.yft"));
            if !linked_yft.is_file() {
                continue;
            }
            install::plain(&linked_yft)?;
            let bone = kit
                .links
                .get(linked)
                .map(|l| l.bone.clone())
                .unwrap_or_else(|| opt.bone.clone());
            attachments.push(ModAttachment {
                yft_path: linked_yft,
                kit_livery: false,
                bone,
                turn_off_bones: vec![],
            });
        }
    }
    Ok(attachments)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paired_pods_require_one_standalone_replacement() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let src = dir.path();
        let kit = |bone| format!("<root><Kits><Item><kitName>929_70zr1_modkit</kitName>
            <visibleMods><Item><modelName>70zr1_pops</modelName>
            <turnOffBones><Item>{bone}</Item></turnOffBones><type>VMT_BUMPER_F</type>
            </Item></visibleMods></Item></Kits></root>");
        fs::write(src.join("carcols.meta"), kit("misc_a"))?;
        assert!(load_kit(src,"70zr1")?.is_none());
        fs::write(src.join("70zr1_pops.yft"), b"fixture")?;
        assert_eq!(replacement(&load_kit(src,"70zr1")?.unwrap().visible[0]),Some("misc_a"));
        fs::write(src.join("carcols.meta"), kit("bumper_f"))?;
        assert_eq!(replacement(&load_kit(src,"70zr1")?.unwrap().visible[0]),None);
        Ok(())
    }

    #[test]
    fn resolves_visible_and_linked_mods_from_carcols_and_carvariations() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let src = dir.path().join("nisa31");
        fs::create_dir(&src)?;
        fs::write(
            src.join("carvariations.meta"),
            r#"<CVehicleModelInfoVariation><variationData><Item>
                <modelName>nisa31</modelName>
                <kits><Item>8831_nisa31_modkit</Item></kits>
            </Item></variationData></CVehicleModelInfoVariation>"#,
        )?;
        fs::write(
            src.join("carcols.meta"),
            r#"<CVehicleModelInfoVarGlobal><Kits><Item>
                <kitName>8831_nisa31_modkit</kitName>
                <visibleMods>
                    <Item>
                        <modelName>nisa31_spoiler_10</modelName>
                        <modShopLabel>SULTAN_WING4</modShopLabel>
                        <linkedModels><Item>nisa31_spoiler_10_part</Item></linkedModels>
                        <turnOffBones><Item>spoiler</Item></turnOffBones>
                        <type>VMT_SPOILER</type>
                        <bone>boot</bone>
                    </Item>
                </visibleMods>
                <linkMods>
                    <Item>
                        <modelName>nisa31_spoiler_10_part</modelName>
                        <bone>chassis</bone>
                    </Item>
                </linkMods>
            </Item></Kits></CVehicleModelInfoVarGlobal>"#,
        )?;
        fs::write(src.join("nisa31_spoiler_10.yft"), b"main")?;
        fs::write(src.join("nisa31_spoiler_10_part.yft"), b"part")?;

        let cat = catalog_json(&src)?;
        let cats = cat["categories"].as_array().unwrap();
        assert_eq!(cats.len(), 1);
        assert_eq!(cats[0]["type"], "VMT_SPOILER");
        let key = cats[0]["options"][0]["key"].as_str().unwrap().to_string();

        let mut sel = Selection::new();
        sel.insert("VMT_SPOILER".into(), key);
        let atts = resolve(&src, "nisa31", &sel)?;
        assert_eq!(atts.len(), 2);
        assert_eq!(atts[0].bone, "boot");
        assert_eq!(atts[0].turn_off_bones, vec!["spoiler"]);
        assert_eq!(atts[1].bone, "chassis");
        assert!(atts[1].yft_path.ends_with("nisa31_spoiler_10_part.yft"));

        // A part that the user picked is not added a second time.
        let own = src.join("nisa31_spoiler_10.yft");
        let other = src.join("nisa31_roof.yft");
        let shells = vec![own.clone(), other.clone()];
        assert_eq!(remaining_shells(&src, "nisa31", &sel, shells.clone())?, [other]);
        assert_eq!(remaining_shells(&src, "nisa31", &Selection::new(), shells.clone())?, shells);
        Ok(())
    }

    #[test]
    fn reads_kits_with_unclosed_tags() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let src = dir.path().join("car");
        fs::create_dir(&src)?;
        fs::write(src.join("car_hood.yft"), b"part")?;
        for xml in [
            "<R><Kits><Item><kitName>k</kitName><visibleMods><Item><modelName>car_hood</modelName><type>VMT_BONNET</type></Item><linkMods/><statMods><Item/></statMods></Item></Kits><Lights/></R>",
            "<R><Kits><Item><kitName>k</kitName><visibleMods><Item><modelName>car_hood</modelName><type>VMT_BONNET</type></Item></visibleMods></Item></R>",
        ] {
            assert!(roxmltree::Document::parse(xml).is_err());
            fs::write(src.join("carcols.meta"), xml)?;
            let kit = load_kit(&src, "car")?.unwrap();
            assert_eq!(kit.visible.len(), 1);
            assert_eq!(kit.visible[0].mod_type, "VMT_BONNET");
        }
        Ok(())
    }
}
