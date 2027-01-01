//! The three streaming slots of one asset, in registry order. File names
//! always come from the package's own stem, never from manifest paths.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lod {
    Hi,
    Mid,
    Base,
}

impl Lod {
    pub fn suffix(self) -> &'static str {
        match self {
            Self::Hi => "_hi",
            Self::Mid => "_mid",
            Self::Base => "",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "[Lod; 3]")]
pub struct LodMap([Lod; 3]);

impl TryFrom<[Lod; 3]> for LodMap {
    type Error = &'static str;

    fn try_from(slots: [Lod; 3]) -> Result<Self, Self::Error> {
        // Every reference must point directly to a physical file.
        if slots.iter().any(|&target| slots[target as usize] != target) {
            return Err("Cyclic or indirect LOD mapping");
        }
        Ok(Self(slots))
    }
}

impl LodMap {
    pub const DISTINCT: Self = Self([Lod::Hi, Lod::Mid, Lod::Base]);

    pub fn slots(self) -> [&'static str; 3] {
        self.0.map(Lod::suffix)
    }

    pub fn physical(self) -> impl Iterator<Item = &'static str> {
        Self::DISTINCT
            .0
            .into_iter()
            .filter(move |&slot| self.0[slot as usize] == slot)
            .map(Lod::suffix)
    }

    pub fn body(ini: &str) -> Result<Self, &'static str> {
        let mut entries = ini
            .lines()
            .filter_map(|l| l.split_once('='))
            .filter(|(k, _)| k.trim() == "body_lods");
        let Some((_, value)) = entries.next() else {
            return Ok(Self::DISTINCT);
        };
        let map: Self =
            serde_json::from_str(value.trim()).map_err(|_| "Invalid body LOD mapping")?;
        // Older shared packages used only _hi. New ones use the base model.
        if entries.next().is_some() || map.0[0] == Lod::Mid {
            return Err("Invalid body LOD mapping");
        }
        Ok(map)
    }

    pub fn wheel(resource: &serde_json::Value) -> Result<Self, &'static str> {
        let Some(value) = resource.get("lods") else {
            return Ok(Self::DISTINCT);
        };
        serde_json::from_value(value.clone()).map_err(|_| "Invalid wheel LOD mapping")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_packages_have_three_files_and_shared_slots_are_direct() {
        assert_eq!(LodMap::body("[package]").unwrap(), LodMap::DISTINCT);
        let ini = r#"body_lods = ["hi","hi","hi"]"#;
        let map = LodMap::body(ini).unwrap();
        assert_eq!(map.physical().collect::<Vec<_>>(), ["_hi"]);
        assert_eq!(map.slots(), ["_hi"; 3]);
        assert_eq!(serde_json::to_string(&map).unwrap(), r#"["hi","hi","hi"]"#);
        assert!(LodMap::body(&format!("{ini}\n{ini}")).is_err());
        let shared = LodMap::body(r#"body_lods = ["base","base","base"]"#).unwrap();
        assert_eq!(shared.slots(), [""; 3]);
        assert_eq!(shared.physical().collect::<Vec<_>>(), [""]);
        for bad in [
            r#"["mid","mid","base"]"#,
            r#"["hi","base","mid"]"#,
            r#"["hi","hi","mid"]"#,
            r#"["hi","../bad","base"]"#,
            r#"["hi"]"#,
            "null",
        ] {
            assert!(LodMap::body(&format!("body_lods = {bad}")).is_err());
        }
    }
}
