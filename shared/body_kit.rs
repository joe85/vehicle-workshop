//! Select unambiguous chassis-mounted body parts using the pack's own kit links.
//! File and archive prefixes need not match the vehicle model.
use std::collections::{BTreeMap, BTreeSet};

fn field<'a>(row: roxmltree::Node<'a, '_>, tag: &str) -> &'a str {
    row.children()
        .find(|n| n.has_tag_name(tag))
        .and_then(|n| n.text())
        .unwrap_or("")
        .trim()
}

pub fn body_parts(model: &str, variations: &[u8], carcols: &[u8]) -> BTreeSet<String> {
    fn parse(data: &[u8]) -> Option<roxmltree::Document<'_>> {
        roxmltree::Document::parse(std::str::from_utf8(data).ok()?).ok()
    }
    let (Some(cars), Some(kits)) = (parse(variations), parse(carcols)) else {
        return BTreeSet::new();
    };
    let names: BTreeSet<_> = cars
        .descendants()
        .filter(|r| r.has_tag_name("Item") && field(*r, "modelName").eq_ignore_ascii_case(model))
        .flat_map(|r| r.children().filter(|n| n.has_tag_name("kits")))
        .flat_map(|r| r.children().filter(|n| n.has_tag_name("Item")))
        .filter_map(|n| n.text())
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    let mut slots: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
    for list in kits.descendants().filter(|n| n.has_tag_name("visibleMods")) {
        let Some(kit) = list.parent() else { continue };
        if !names.contains(&field(kit, "kitName").to_ascii_lowercase()) {
            continue;
        }
        for row in list.children().filter(|n| n.has_tag_name("Item")) {
            let slot = field(row, "type").to_ascii_uppercase();
            if !matches!(
                slot.as_str(),
                "VMT_ROOF"
                    | "VMT_SKIRT"
                    | "VMT_BUMPER_F"
                    | "VMT_BUMPER_R"
                    | "VMT_WING_L"
                    | "VMT_WING_R"
            ) || !field(row, "bone").eq_ignore_ascii_case("chassis")
            {
                continue;
            }
            let part = field(row, "modelName");
            // Match existing basenames only. Never use XML as a filesystem path.
            if !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-+".contains(&b))
            {
                slots
                    .entry(slot)
                    .or_default()
                    .insert(format!("{}.yft", part.to_ascii_lowercase()));
            }
        }
    }
    slots
        .into_values()
        .filter(|s| s.len() == 1)
        .flatten()
        .collect()
}
