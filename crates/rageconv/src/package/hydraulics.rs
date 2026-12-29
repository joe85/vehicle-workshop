//! Capability detection for GTA V lowrider hydraulics.
use super::*;
use super::clip::{encode, Motion, Track};

/// Whether the source model asks for the game's lowrider hydraulics.
pub(super) fn detect(source: &Path, base: &str) -> Result<bool> {
    let Ok(xml) = fs::read_to_string(source.join("vehicles.meta")) else {
        return Ok(false);
    };
    let xml = rageconv::gta5::meta_xml(&xml);
    let doc = roxmltree::Document::parse(&xml)?;
    let Some(row) = doc.descendants().find(|n| {
        n.has_tag_name("Item") && text(*n, "modelName").eq_ignore_ascii_case(base)
    }) else {
        return Ok(false);
    };
    Ok(text(row, "flags")
        .split_whitespace()
        .any(|flag| flag == "FLAG_HAS_LOWRIDER_HYDRAULICS"))
}

/// A gentle body-on-wheels bounce for the converted rig.
pub(super) fn bounce(dict: &str, rig: &HashMap<String, (u32, String)>) -> Result<Vec<u8>> {
    rig.get("bodyshell").ok_or("Missing bodyshell joint")?;
    let bone = rageconv::hashes::joaat("bodyshell");
    let frames = 13;
    let keys = (0..frames)
        .map(|i| {
            let t = i as f32 / 12.;
            [0., 0., 0.06 * (std::f32::consts::TAU * t).sin(), 0.]
        })
        .collect();
    encode(
        dict,
        "hydraulics",
        Motion {
            duration: 12. / 30.,
            tracks: vec![Track { bone, rotation: false, keys }],
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_lowrider_flag_enables_hydraulics() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("vehicles.meta"),
            "<root><Item><modelName>impalass</modelName>\
             <flags>FLAG_HAS_LOWRIDER_HYDRAULICS FLAG_POOR_CAR</flags></Item>\
             <Item><modelName>impalass2</modelName><flags>FLAG_POOR_CAR</flags></Item></root>",
        )
        .unwrap();
        assert!(detect(dir.path(), "impalass").unwrap());
        assert!(!detect(dir.path(), "impalass2").unwrap());
        assert!(!detect(dir.path(), "missing").unwrap());
    }
}

#[cfg(test)]
#[test]
fn bounce_targets_the_converted_bodyshell() {
    let rig = HashMap::from([("bodyshell".to_string(), (0xABCD_1234u32, "chassis".to_string()))]);
    let bytes = bounce("va_impalass_gta5_hydraulics", &rig).unwrap();
    assert!(!bytes.is_empty());
    let joint = rageconv::hashes::joaat("bodyshell");
    assert!(bytes
        .windows(4)
        .any(|w| u32::from_le_bytes(w.try_into().unwrap()) == joint));
    assert!(!bytes
        .windows(4)
        .any(|w| u32::from_le_bytes(w.try_into().unwrap()) == 0xABCD_1234));
}
