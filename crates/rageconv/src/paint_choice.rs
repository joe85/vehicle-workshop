//! The paint that was picked for an imported vehicle in Workshop.
use std::path::Path;

/// Kept beside the import, so that it survives rebuilding and tuning.
pub const FILE: &str = "workshop-paint.json";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PaintChoice {
    /// Automatically select a compatible factory combination.
    #[default]
    Original,
    /// One-based row in the source XML. Keep duplicate pairs with distinct liveries.
    Factory(usize),
    /// Allow the primary paint to be resprayed in the game.
    Unlocked,
    /// The body has this colour.
    Colour([u8; 3]),
}

impl PaintChoice {
    /// Reads `original`, `factory-N`, `unlocked` or `#rrggbb`.
    pub fn parse(text: &str) -> Result<Self, String> {
        match text {
            "original" => return Ok(Self::Original),
            "unlocked" => return Ok(Self::Unlocked),
            _ => {}
        }
        if let Some(row) = text.strip_prefix("factory-") {
            return row.parse::<usize>().ok().filter(|i| *i > 0 && i.to_string() == row)
                .map(Self::Factory).ok_or_else(|| "Invalid factory paint row".into());
        }
        let hex = text.strip_prefix('#').filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()));
        let value = hex.and_then(|h| u32::from_str_radix(h, 16).ok()).ok_or("Invalid paint choice")?;
        let [_, r, g, b] = value.to_be_bytes();
        Ok(Self::Colour([r, g, b]))
    }

    pub fn text(self) -> String {
        match self {
            Self::Original => "original".into(),
            Self::Factory(row) => format!("factory-{row}"),
            Self::Unlocked => "unlocked".into(),
            Self::Colour([r, g, b]) => format!("#{r:02x}{g:02x}{b:02x}"),
        }
    }

    pub fn colour(self) -> Option<[u8; 3]> {
        match self {
            Self::Colour(c) => Some(c),
            _ => None,
        }
    }

    pub fn json(self) -> String {
        serde_json::json!({ "paint": self.text() }).to_string()
    }

    pub fn load(folder: &Path) -> Result<Self, String> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct File {
            paint: String,
        }
        let bytes = match std::fs::read(folder.join(FILE)) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::Original),
            Err(e) => return Err(format!("{FILE}: {e}")),
        };
        let file: File = serde_json::from_slice(&bytes).map_err(|e| format!("{FILE}: {e}"))?;
        Self::parse(&file.paint).map_err(|e| format!("{FILE}: {e}"))
    }
}

#[test]
fn choices_survive_saving_and_mistakes_are_reported() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(PaintChoice::load(dir.path()), Ok(PaintChoice::Original));
    for choice in [PaintChoice::Original, PaintChoice::Factory(3), PaintChoice::Unlocked, PaintChoice::Colour([0, 171, 9])] {
        assert_eq!(PaintChoice::parse(&choice.text()), Ok(choice));
        std::fs::write(dir.path().join(FILE), choice.json()).unwrap();
        assert_eq!(PaintChoice::load(dir.path()), Ok(choice));
    }
    for wrong in ["", "factory-0", "factory-01", "red", "#12345", "#1234567", "#+12345", "123456"] {
        assert!(PaintChoice::parse(wrong).is_err(), "{wrong}");
    }
    std::fs::write(dir.path().join(FILE), r##"{"colour":"#ffffff"}"##).unwrap();
    assert!(PaintChoice::load(dir.path()).unwrap_err().contains(FILE));
}
