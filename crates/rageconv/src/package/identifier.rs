//! Imported display text is independent of the model, handling and spawn keys.
use super::*;
use vehicle_labels::{valid, Labels};

pub const FILE: &str = "workshop-identifier.json";
pub const PACKAGE: &str = "rvr-identifier.json";

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Identifier {
    make: String,
    model: String,
}

impl Identifier {
    pub fn parse(data: &[u8]) -> Result<Self> {
        let mut id: Self = serde_json::from_slice(data)?;
        for field in [&mut id.make, &mut id.model] {
            *field = field.trim().to_string();
            if !field.is_empty() && !valid(field) {
                return Err(
                    "Car identifiers must be printable and at most 255 UTF-8 bytes per line".into(),
                );
            }
        }
        Ok(id)
    }

    pub fn load(path: &Path) -> Result<Option<Self>> {
        if !path.try_exists()? {
            return Ok(None);
        }
        install::plain(path)?;
        if fs::metadata(path)?.len() > 4096 {
            return Err("Oversized car identifier".into());
        }
        Ok(Some(Self::parse(&fs::read(path)?)?))
    }

    pub fn original(src: &Path) -> Self {
        let Some(base) = src.file_name().and_then(|s| s.to_str()) else {
            return Self::default();
        };
        let Some(row) = rageconv::preview_style::model_entry(src, "vehicles.meta", base) else {
            return Self::default();
        };
        let field = |tag| {
            let value = row.findtext(tag, "").trim().to_owned();
            if valid(&value) && !value.eq_ignore_ascii_case("null") {
                value
            } else {
                String::new()
            }
        };
        let mut id = Self {
            make: field("vehicleMakeName"),
            model: field("gameName"),
        };
        // The original tokens are still useful for older imports without GXT2.
        // Prefer American English, then unqualified tables, then other locales.
        let mut files: Vec<_> = fs::read_dir(src)
            .into_iter()
            .flatten()
            .flatten()
            .map(|f| f.path())
            .filter(|p| p.extension().is_some_and(|ext| ext == "gxt2"))
            .collect();
        files.sort();
        let mut make = None;
        let mut model = None;
        for file in files {
            if install::plain(&file).is_err()
                || !fs::metadata(&file).is_ok_and(|m| m.is_file() && m.len() <= 16 << 20)
            {
                continue;
            }
            let Ok(bytes) = fs::read(file) else { continue };
            make = make.or_else(|| lookup(&bytes, &id.make));
            model = model.or_else(|| lookup(&bytes, &id.model));
            if (make.is_some() || id.make.is_empty()) && (model.is_some() || id.model.is_empty()) {
                break;
            }
        }
        id.make = make.unwrap_or(id.make);
        id.model = model.unwrap_or(id.model);
        id
    }

    pub fn current(src: &Path) -> Result<Self> {
        Ok(Self::load(&src.join(FILE))?.unwrap_or_else(|| Self::original(src)))
    }

    pub fn register(&self, d: &mut Doc, name: &str, labels: &mut Labels) -> Result<()> {
        let (i, row) = d.model(name).ok_or("Missing registered vehicle")?;
        let key = q(row, 8);
        let row = d.blocks[i]
            .1
            .chunks_exact_mut(1152)
            .find(|r| q(r, 8) == key)
            .ok_or("Missing vehicle record")?;
        for (offset, text) in [(176, &self.model), (180, &self.make)] {
            if text.is_empty() {
                continue;
            }
            let id = j(&format!("vehicle_workshop_{name}_{offset}"));
            if id == 0 || labels.insert(id, text.clone()).is_some() {
                return Err("Conflicting vehicle label keys".into());
            }
            put(row, offset, id);
        }
        if !self.model.is_empty() {
            // Some donors have an explicit family gameName. Zero inherits
            // the model's name and should continue to do so.
            let game_name = u(row, 176);
            let model_hash = h(name);
            let (block, _) = d
                .rows(0x78814510, 208)
                .find(|(_, r)| q(r, 24) == model_hash)
                .ok_or("Missing vehicle family")?;
            let family = d.blocks[block]
                .1
                .chunks_exact_mut(208)
                .find(|r| q(r, 24) == model_hash)
                .ok_or("Missing vehicle family record")?;
            if u(family, 12) != 0 {
                put(family, 12, game_name);
            }
        }
        Ok(())
    }
}

// GTA V GXT2 offsets are absolute. Bound each optional lookup to the
// declared string area so a malformed table cannot break a vehicle import.
fn lookup(bytes: &[u8], token: &str) -> Option<String> {
    if token.is_empty() || bytes.get(..4)? != b"2TXG" || bytes.len() < 16 {
        return None;
    }
    let table = 8usize.checked_add((u(bytes, 4) as usize).checked_mul(8)?)?;
    if bytes.get(table..table.checked_add(8)?)?.get(..4)? != b"2TXG" {
        return None;
    }
    let end = u(bytes, table + 4) as usize;
    let strings = bytes.get(table + 8..end)?;
    let key = j(token);
    let record = bytes[8..table].chunks_exact(8).find(|r| u(r, 0) == key)?;
    let tail = strings.get((u(record, 4) as usize).checked_sub(table + 8)?..)?;
    let len = tail.iter().take(256).position(|&b| b == 0)?;
    let text = std::str::from_utf8(&tail[..len]).ok()?.trim();
    valid(text).then(|| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dlc_name_is_read_for_the_matching_vehicle_and_can_be_overridden() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let src = tmp.path().join("forgt50020");
        fs::create_dir(&src)?;
        fs::write(src.join("vehicles.meta"), "<root><Item><modelName>other</modelName><gameName>Wrong</gameName></Item><Item><modelName>FORGT50020</modelName><vehicleMakeName>FORD</vehicleMakeName><gameName>forgt50020</gameName></Item></root>")?;
        assert_eq!(Identifier::original(&src).make, "FORD");
        let bytes = b"2TXG\x02\0\0\0L\xd3yy \0\0\0uv\xa0\xa4%\0\0\0"
            .iter()
            .chain(b"2TXGC\0\0\0Ford\0Ford Mustang Shelby GT500 '20\0")
            .copied()
            .collect::<Vec<_>>();
        for i in 0..bytes.len() {
            assert_eq!(lookup(&bytes[..i], "FORD"), None);
        }
        fs::write(src.join("labels-0-0001.gxt2"), bytes)?;
        let original = Identifier::original(&src);
        assert_eq!(original.make, "Ford");
        assert_eq!(original.model, "Ford Mustang Shelby GT500 '20");
        fs::write(src.join(FILE), r#"{"make":"My Ford","model":"GT500"}"#)?;
        assert_eq!(Identifier::current(&src)?.model, "GT500");
        assert_eq!(Identifier::original(&src), original);
        Ok(())
    }
}
