use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use rageconv::ir::Texture;

pub enum Change {
    Apply(Plate),
    Restore,
}

impl Change {
    pub fn design(&self) -> Option<&Plate> {
        match self {
            Self::Apply(plate) => Some(plate),
            Self::Restore => None,
        }
    }
}

pub const FILE: &str = "workshop-plate.json";

#[derive(serde::Deserialize, serde::Serialize, PartialEq)]
pub struct Plate {
    text: String,
    background: String,
    name: String,
    texture: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    layout: Option<Layout>,
}

// Percent of the original font size and offsets from the plate center.
#[derive(serde::Deserialize, serde::Serialize, PartialEq)]
struct Layout {
    size: u8,
    x: i8,
    y: i8,
}

pub fn load(path: &Path) -> Result<Option<Plate>> {
    if !path.try_exists()? {
        return Ok(None);
    }
    install::plain(path)?;
    if fs::metadata(path)?.len() > 8 * 1024 * 1024 {
        return Err("Plate design too large".into());
    }
    let plate: Plate = serde_json::from_slice(&fs::read(path)?)?;
    if plate.layout.as_ref().is_some_and(|l| {
        !(40..=180).contains(&l.size) || l.x.unsigned_abs() > 50 || l.y.unsigned_abs() > 50
    }) || plate.text.len() > 8
        || !plate
            .text
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b' ' || b == b'-')
        || (plate.background != "texas" && !plate.background.starts_with("data:image/png;base64,"))
    {
        return Err("Invalid plate design".into());
    }
    Ok(Some(plate))
}

impl Plate {
    pub fn texture(&self, model: &str) -> Result<Texture> {
        let bytes = STANDARD.decode(
            self.texture
                .strip_prefix("data:image/png;base64,")
                .ok_or("Expected PNG plate")?,
        )?;
        let mut reader = png::Decoder::new(std::io::Cursor::new(bytes)).read_info()?;
        let info = reader.info();
        if (info.width, info.height, info.color_type, info.bit_depth)
            != (1024, 512, png::ColorType::Rgba, png::BitDepth::Eight)
        {
            return Err("Expected 1024 x 512 RGBA plate".into());
        }
        let mut rgba = vec![0; 1024 * 512 * 4];
        reader.next_frame(&mut rgba)?;
        let mut mips = vec![rgba];
        let (mut w, mut height) = (1024, 512);
        while w > 1 {
            let prev = mips.last().unwrap();
            let mut next = Vec::with_capacity(w / 2 * (height / 2).max(1) * 4);
            for y in (0..height).step_by(2) {
                for x in (0..w).step_by(2) {
                    for c in 0..4 {
                        let a = (y * w + x) * 4 + c;
                        let b = a + if height > 1 { w * 4 } else { 0 };
                        next.push(
                            ((prev[a] as u16
                                + prev[a + 4] as u16
                                + prev[b] as u16
                                + prev[b + 4] as u16
                                + 2)
                                / 4) as u8,
                        );
                    }
                }
            }
            mips.push(next);
            w /= 2;
            height = (height / 2).max(1);
        }
        let name = "rvc_plate";
        Ok(Texture {
            name: Some(name.into()),
            width: 1024,
            height: 512,
            dxgi_format: 29,
            depth: 1,
            dimension: 2,
            mip_count: mips.len() as i64,
            mips: mips.into(),
            name_hash: Some(j(name) as i64),
            key64: Some(h(&format!("{model}/{name}").to_lowercase())),
            extras: rageconv::value::Dict::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plate_layout_round_trip() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join(FILE);
        let mut design = serde_json::json!({
            "text":"JOE85", "name":"Texas", "background":"texas", "texture":""
        });
        fs::write(&path, design.to_string())?;
        assert!(load(&path)?.unwrap().layout.is_none());
        design["layout"] = serde_json::json!({"size":115, "x":0, "y":-12});
        fs::write(&path, design.to_string())?;
        assert_eq!(serde_json::to_value(load(&path)?.unwrap())?, design);
        design["layout"]["size"] = 0.into();
        fs::write(&path, design.to_string())?;
        assert!(load(&path).is_err());
        Ok(())
    }

    #[test]
    fn embedded_plate_has_vehicle_specific_key_and_complete_mips() -> Result<()> {
        let mut bytes = vec![];
        let mut encoder = png::Encoder::new(&mut bytes, 1024, 512);
        encoder.set_color(png::ColorType::Rgba);
        encoder
            .write_header()?
            .write_image_data(&vec![255; 1024 * 512 * 4])?;
        let mut plate = Plate {
            layout: None,
            text: "ABC".into(),
            background: "texas".into(),
            name: "Texas".into(),
            texture: format!("data:image/png;base64,{}", STANDARD.encode(bytes)),
        };
        let tx = plate.texture("first")?;
        assert_ne!(tx.key64, plate.texture("second")?.key64);
        assert_eq!(tx.mip_count, 11);
        assert_eq!(tx.mips.last().unwrap(), &[255; 4]);
        assert!(!rageconv::textures::embed::tile_texture(&tx)?.is_empty());
        plate.texture = "data:image/png;base64,bad".into();
        assert!(plate.texture("first").is_err());
        Ok(())
    }
}
