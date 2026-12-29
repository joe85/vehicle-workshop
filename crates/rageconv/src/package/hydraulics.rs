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

