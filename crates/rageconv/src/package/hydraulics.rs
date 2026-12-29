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

/// A suspension-height pose: the chassis rises while the wheels and hubs
/// counter-translate to stay on the ground. Moving the root keeps every body
/// part rigid, unlike translating individual body bones.
pub(super) fn bounce(dict: &str, rig: &[(String, u32, usize)]) -> Result<Vec<u8>> {
    let chassis = rig.iter().position(|j| j.0 == "chassis").ok_or("Missing chassis joint")?;
    let frames = 13;
    let track = |name: &str, sign: f32| Track {
        bone: rageconv::hashes::joaat(name),
        rotation: false,
        keys: (0..frames)
            .map(|i| {
                let t = i as f32 / 12.;
                [0., 0., sign * 0.12 * (std::f32::consts::TAU * t).sin(), 0.]
            })
            .collect(),
    };
    let mut tracks = vec![track(&rig[chassis].0, 1.)];
    let mut seen = std::collections::HashSet::new();
    seen.insert(tracks[0].bone);
    for j in rig {
        let n = j.0.to_ascii_lowercase();
        if n.starts_with("wheel") || n.starts_with("hub") {
            let bone = rageconv::hashes::joaat(&j.0);
            if seen.insert(bone) {
                tracks.push(track(&j.0, -1.));
            }
        }
    }
    encode(dict, "hydraulics", Motion { duration: 12. / 30., tracks })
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
    let rig = vec![
        ("chassis".to_string(), 0u32, usize::MAX),
        ("bodyshell".to_string(), 0xABCD_1234u32, 0),
        ("wheel_lf".to_string(), 0x1111_2222u32, 0),
    ];
    let bytes = bounce("va_impalass_gta5_hydraulics", &rig).unwrap();
    assert!(!bytes.is_empty());
    for name in ["chassis", "wheel_lf"] {
        let hash = rageconv::hashes::joaat(name);
        assert!(bytes
            .windows(4)
            .any(|w| u32::from_le_bytes(w.try_into().unwrap()) == hash), "{name}");
    }
}
