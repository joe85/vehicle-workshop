//! Native police equipment. These items are in the common parts catalog, outside
//! the model registry. Keep the car's own body, radio, engine and handling.
use super::*;

const SIREN: (u32, u32) = (0x6bb95519, 0xe98f6ca0);
const EMERGENCY: (u32, u32) = (0x2964c66a, 0xeceabcd5);
const EQUIPMENT: [(u32, u32); 2] = [SIREN, EMERGENCY];
const MONTAGNE_POLICE: u32 = 0x3eb95635;
const MONTAGNE_SETUP: u32 = 0x14eeae16;
const CHOICE: u32 = 0x3aace08d;

// The emergency lightmod supplies the non-roof patterns. The imported
// lightbar is part of the body, so it needs the common roofbar events here.
pub(super) const ROOF_PATTERNS: [u32; 4] = [0x99f3e778, 0x88d44275, 0x4a25766d, 0xbbc2cd26];

pub(super) fn light_types(lamps: &lights::Lamps) -> std::collections::BTreeSet<u32> {
    lamps
        .positions
        .keys()
        .filter(|_| lamps.police)
        .filter_map(|n| rageconv::convert::emergency::light_type(n))
        .collect()
}

/// Only take control of extras enabled by a matching ELS configuration.
/// The native controller supplies the flash patterns and colours.
pub(super) fn els(source: &Path, base: &str) -> Option<Vec<u8>> {
    let file = source.join(format!("{base}.xml"));
    if fs::metadata(&file).ok()?.len() > 1024 * 1024 {
        return None;
    }
    let text = fs::read_to_string(file).ok()?;
    let xml = rageconv::gta5::MetaXml::new(&text);
    let doc = xml.parse().ok()?;
    let root = doc.root_element();
    if !root.has_tag_name("vcfroot") {
        return None;
    }
    let overrides = root.children().find(|n| n.has_tag_name("EOVERRIDE"))?;
    Some(
        overrides
            .children()
            .filter(|n| n.attribute("IsElsControlled") == Some("true"))
            .filter_map(|n| {
                n.tag_name()
                    .name()
                    .strip_prefix("Extra")?
                    .parse::<u8>()
                    .ok()
            })
            .filter(|&n| (1..=12).contains(&n))
            .collect(),
    )
}

/// Replacements often have no vehicles.meta at all. Require evidence from
/// their rig as well as a police identity. Other mods use sirens for effects.
pub(super) fn detect<'a>(base: &str, law: bool, bones: impl Iterator<Item = &'a str>) -> bool {
    let replacement = ["police", "sheriff"].iter().any(|prefix| {
        base.strip_prefix(prefix)
            .is_some_and(|tail| tail.bytes().all(|b| b.is_ascii_digit()))
    });
    let mut numbered = 0;
    let mut extras = 0;
    for bone in bones {
        let name = bone.to_ascii_lowercase();
        let numbered_joint = |prefix| {
            name.strip_prefix(prefix)
                .and_then(|s| s.parse::<u8>().ok())
                .is_some_and(|n| n > 0)
        };
        if numbered_joint("siren") {
            numbered += 1;
        }
        if numbered_joint("extra_") {
            extras += 1;
        }
    }
    (law || replacement) && (numbered >= 2 || extras >= 4)
}

fn extend_ids(d: &mut Doc, row: &mut [u8], at: usize, values: &[u32]) {
    let mut entries = d.ids(row, at);
    for &id in values {
        if !entries.contains(&id) {
            entries.push(id);
        }
    }
    d.replace(row, at, 0x4a, 4, 4, &pack(entries));
}

pub(super) fn equip(d: &mut Doc, group: &mut [u8]) -> Result<Vec<u8>> {
    // Carry over the two fixed, 100% choices including the stock index lists.
    // Their nested arrays are immutable. Only the private variant gains rows.
    let (_, setup) = d
        .rows(0xfc1c7000, 240)
        .find(|(_, r)| u(r, 8) == MONTAGNE_SETUP && u(r, 12) == MONTAGNE_POLICE)
        .ok_or("Missing stock police equipment setup")?;
    let mut choices = vec![];
    for (slot, part) in EQUIPMENT {
        let choice = d
            .array(setup, 48, 64)
            .chunks_exact(64)
            .find(|c| u(c, 0) == slot)
            .ok_or("Missing police equipment slot")?;
        if d.array(choice, 8, 8) != pack([part, 100f32.to_bits()]) || u(choice, 40) != 0 {
            return Err("Unexpected police equipment selection".into());
        }
        choices.extend_from_slice(choice);
    }
    extend_ids(d, group, 40, &EQUIPMENT.map(|(_, item)| item));
    extend_ids(d, group, 168, &EQUIPMENT.map(|(slot, _)| slot));
    extend_ids(d, group, 88, &[j("police"), 0xd21f1e31]);
    Ok(choices)
}

pub(super) fn equip_body_variant(d: &mut Doc, row: &mut [u8], body: u32, choices: &[u8]) {
    let groups = d.array(row, 48, 64);
    if !groups
        .chunks_exact(64)
        .any(|g| d.array(g, 8, 8).chunks_exact(8).any(|w| u(w, 0) == body))
    {
        return;
    }
    let mut own = vec![];
    for group in groups.chunks_exact(64) {
        if !EQUIPMENT.iter().any(|(slot, _)| u(group, 0) == *slot) {
            own.extend_from_slice(group);
        }
    }
    own.extend_from_slice(choices);
    d.replace(row, 48, CHOICE, 64, 16, &own);
}

pub(super) fn equip_profile(d: &mut Doc, row: &mut [u8]) {
    extend_ids(d, row, 32, &EQUIPMENT.map(|(_, item)| item));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn police_identity_and_lighting_rig_are_both_required() {
        let bar = ["siren1", "siren2"];
        assert!(detect("police", false, bar.into_iter()));
        assert!(detect("police2", false, bar.into_iter()));
        assert!(detect("polamggtr", true, bar.into_iter()));
        assert!(!detect("bm66", false, bar.into_iter()));
        assert!(!detect(
            "police",
            false,
            ["siren_glass1", "siren2"].into_iter()
        ));
        assert!(!detect(
            "civilian",
            false,
            ["extra_1", "extra_2", "extra_3", "extra_4"].into_iter()
        ));
    }

    #[test]
    fn only_controlled_extras_from_the_selected_vehicle_are_enabled() -> Result<()> {
        let files = tempfile::tempdir()?;
        fs::write(
            files.path().join("car.xml"),
            r#"<vcfroot><EOVERRIDE>
            <Extra01 IsElsControlled="true"/><Extra02 IsElsControlled="false"/>
            <Extra11 IsElsControlled="true"/><Extra99 IsElsControlled="true"/>
        </EOVERRIDE></vcfroot>"#,
        )?;
        assert_eq!(els(files.path(), "car"), Some(vec![1, 11]));
        assert_eq!(els(files.path(), "other"), None);
        Ok(())
    }

    #[test]
    #[ignore = "requires WORKSHOP_REFERENCE_DIR"]
    fn stock_siren_is_fitted_only_to_private_police_profiles() -> Result<()> {
        let vi = PathBuf::from(std::env::var("WORKSHOP_REFERENCE_DIR")?);
        let mut doc = Doc::stock(fs::read(vi.join(MASTER))?)?;
        let presets = |d: &Doc, parent| -> Vec<_> {
            d.rows(0x51019114, 144)
                .filter(|(_, r)| u(r, 16) == parent)
                .map(|(_, r)| d.ids(r, 32))
                .collect()
        };
        let stock = presets(&doc, MONTAGNE_POLICE);
        for (name, emergency) in [("cop_gta5", true), ("civil_gta5", false)] {
            let lamps = lights::Lamps {
                police: emergency,
                positions: ["roof_siren1", "emg_grill_bar1_siren1"]
                    .map(|n| (n.to_owned(), [0.2, 0.3, 0.4]))
                    .into(),
                ..Default::default()
            };
            register(
                &mut doc,
                &vi,
                name,
                "banshee",
                &layouts()["banshee"],
                false,
                false,
                &lamps,
            )?;
        }
        doc.flush();
        let doc = Doc::new(doc.data, 68, 0)?;
        assert_eq!(presets(&doc, MONTAGNE_POLICE), stock);
        for (name, emergency) in [("cop_gta5", true), ("civil_gta5", false)] {
            let (_, group) = doc
                .rows(0x78814510, 208)
                .find(|(_, r)| q(r, 24) == h(name))
                .unwrap();
            let profiles = presets(&doc, u(group, 8));
            assert!(!profiles.is_empty());
            let lamp = doc
                .rows(0xda592d57, 80)
                .find(|(_, r)| u(r, 8) == j(&format!("{name}_lamp_link")));
            assert_eq!(lamp.is_some(), emergency);
            if let Some((_, link)) = lamp {
                let types = doc.ids(link, 16);
                assert!(types.contains(&0xcc885907) && types.contains(&0x1d33b9e8));
                let events = doc.ids(link, 48);
                assert!(ROOF_PATTERNS.iter().all(|p| events.contains(p)));
            }
            for (slot, item) in EQUIPMENT {
                assert_eq!(doc.ids(group, 168).contains(&slot), emergency);
                assert_eq!(doc.ids(group, 40).contains(&item), emergency);
                assert!(profiles.iter().all(|p| p.contains(&item) == emergency));
                assert_eq!(
                    doc.rows(0xfc1c7000, 240)
                        .filter(|(_, r)| q(r, 24) == h(name))
                        .any(|(_, r)| doc
                            .array(r, 48, 64)
                            .chunks_exact(64)
                            .any(|c| u(c, 0) == slot && u(doc.array(c, 8, 8), 0) == item)),
                    emergency
                );
            }
        }
        Ok(())
    }
}
