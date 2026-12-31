//! See-through glass for lamps that would otherwise stay hidden.
//!
//! GTA V draws the glow of a lamp over the glass in front of it, so authors put solid pictures of the unlit lamp right
//! on top of it. GTA VI hides a lamp behind solid glass. Such glass keeps its average colour and gets a low opacity.
use super::lamp_lenses::Pixels;
use crate::hashes::{joaat, name_hash};
use crate::ir::Texture;
use crate::materials::registry::MaterialInstance;
use crate::textures::decode::decode_rgba;
use crate::textures::glass_picture::SWITCHED_OFF;
use crate::value::Dict;
use std::collections::HashMap;

/// Glass from this opacity on lets less than a tenth of the light through.
const SOLID: u8 = 230;
/// Opacity of the glass that replaces it. The cars with the best looking lamps have 43 to 82.
const SEE_THROUGH: u8 = 80;
/// Average colour of GTA V's shared picture for lamp glass, `vehicle_generic_glasswindows2`.
pub(super) const SHARED_GLASS: [u8; 3] = [7, 15, 12];
/// Differences up to this are compression noise.
const NOISE: u8 = 12;
const BC3_UNORM: i64 = 77;

/// A spot of a picture (texture coordinates) and the surface that shows it.
pub(super) type Place = ([f32; 2], f32);

#[derive(Default)]
pub(super) struct LensGlass<'a> {
    textures: Option<&'a HashMap<String, Texture>>,
    /// Name of the add-on car, which its texture keys start with.
    namespace: Option<&'a str>,
    decoded: HashMap<String, Option<Pixels>>,
    generated: Vec<Texture>,
}

impl<'a> LensGlass<'a> {
    pub(super) fn new(textures: Option<&'a HashMap<String, Texture>>, namespace: Option<&'a str>) -> Self {
        Self { textures, namespace, ..Default::default() }
    }

    fn pixels(&mut self, picture: &str) -> Option<&Pixels> {
        let (name, textures) = (picture.to_lowercase(), self.textures?);
        self.decoded.entry(name.clone()).or_insert_with(|| textures.get(&name).and_then(Pixels::decode)).as_ref()
    }

    /// Average colour of the parts of `picture` at these places, when it is solid on most of them.
    pub(super) fn solid_colour(&mut self, picture: &str, places: &[Place]) -> Option<[u8; 3]> {
        let (colour, share) = average(self.pixels(picture)?, places, SOLID)?;
        (share >= 0.5).then_some(colour)
    }

    /// Average colour of `picture` at these places.
    pub(super) fn colour(&mut self, picture: &str, places: &[Place]) -> Option<[u8; 3]> {
        average(self.pixels(picture)?, places, 0).map(|(colour, _)| colour)
    }

    /// Whether an author switched glass off with a picture that is clear everywhere.
    pub(super) fn is_switched_off(&mut self, picture: &str) -> bool {
        self.pixels(picture).is_some_and(|p| *p.opacity().end() <= SWITCHED_OFF)
    }

    /// Gives a lens see-through glass of this colour. Returns false when the car has no textures of its own.
    pub(super) fn apply(&mut self, lens: &mut MaterialInstance, colour: [u8; 3]) -> Result<bool, String> {
        let Some(namespace) = self.namespace else { return Ok(false) };
        let [r, g, b] = colour;
        let name = format!("rvc_lens_{r:02x}{g:02x}{b:02x}");
        if !self.generated.iter().any(|t| t.name.as_ref() == Some(&name)) {
            self.generated.push(flat_glass(&name, namespace, colour, SEE_THROUGH));
        }
        let key = format!("{:016X}", name_hash(&format!("{namespace}/{name}").to_lowercase()));
        lens.set_texture("DiffuseTex", Some(&key), "see-through lamp glass", Some(joaat(&name) as i64))?;
        let slot = lens.schema.param("DiffuseTex")?.slot.ok_or("Missing diffuse slot")? as usize;
        lens.textures[slot].as_mut().ok_or("Missing lens texture")?.set("source_texture", name.as_str());
        Ok(true)
    }

    pub(super) fn into_textures(self) -> Vec<Texture> {
        self.generated
    }
}

/// Average colour of a picture at the places with at least this opacity, and their share of the surface.
fn average(pixels: &Pixels, places: &[Place], least: u8) -> Option<([u8; 3], f32)> {
    let (mut total, mut counted, mut sum) = (0., 0., [0.; 3]);
    for &(uv, area) in places {
        let [colour @ .., alpha] = pixels.at(uv);
        total += area;
        if alpha >= least {
            counted += area;
            sum.iter_mut().zip(colour).for_each(|(s, c)| *s += area * f32::from(c));
        }
    }
    (counted > 0.).then(|| (sum.map(|s| (s / counted).round() as u8), counted / total))
}

/// Whether glass has a red or orange colour, which has little blue. Grey, black and greenish glass counts as clear.
pub(super) fn is_red_or_orange([red, _, blue]: [u8; 3]) -> bool {
    blue < red / 2 && red - blue > NOISE
}

/// Whether this is the joint of a window.
pub(super) fn is_pane(bone: &str) -> bool {
    let bone = bone.to_ascii_lowercase();
    ["window_", "windscreen", "sunroof"].iter().any(|p| bone.starts_with(p))
}

/// Whether glass on this joint is a window and not the cover of a front lamp.
pub(super) fn is_window(bone: &str) -> bool {
    is_pane(bone) || bone.to_ascii_lowercase().starts_with("door_")
}

/// Whether a picture hides what is behind it everywhere.
pub(super) fn is_solid(tex: &Texture) -> bool {
    Pixels::decode(tex).is_some_and(|p| *p.opacity().start() >= SOLID)
}

/// Whether a texture shows nothing but one colourless shade with one opacity.
pub(super) fn is_plain(tex: &Texture) -> bool {
    let Some(data) = tex.mips.first() else { return false };
    let Ok(image) = decode_rgba(data, tex.width as usize, tex.height as usize, tex.dxgi_format) else { return false };
    let mut range = [[u8::MAX, u8::MIN]; 4];
    for pixel in image.data.chunks_exact(4) {
        for (r, &v) in range.iter_mut().zip(pixel) {
            *r = [r[0].min(v), r[1].max(v)];
        }
    }
    let [r, g, b, alpha] = range;
    let (low, high) = (r[0].min(g[0]).min(b[0]), r[1].max(g[1]).max(b[1]));
    low <= high && high - low <= NOISE && alpha[1] - alpha[0] <= NOISE
}

/// A small texture of one colour and opacity.
pub(super) fn flat_glass(name: &str, namespace: &str, rgb: [u8; 3], alpha: u8) -> Texture {
    let [r, g, b] = rgb.map(u16::from);
    let colour = (r >> 3) << 11 | (g >> 2) << 5 | b >> 3;
    let mut block = vec![0; 16];
    block[..2].fill(alpha);
    block[8..10].copy_from_slice(&colour.to_le_bytes());
    block[10..12].copy_from_slice(&colour.to_le_bytes());
    Texture {
        name: Some(name.into()),
        width: 4,
        height: 4,
        mip_count: 1,
        dxgi_format: BC3_UNORM,
        depth: 1,
        dimension: 2,
        mips: vec![block].into(),
        key64: Some(name_hash(&format!("{namespace}/{name}").to_lowercase())),
        name_hash: Some(joaat(name) as i64),
        extras: Dict::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::materials::registry::ShaderRegistry;

    /// Left half solid red, right half clear green.
    fn textures() -> HashMap<String, Texture> {
        let mips = vec![[200, 10, 10, 255, 10, 200, 10, 60].repeat(2)];
        HashMap::from([("lamp".into(), Texture { width: 2, height: 2, dxgi_format: 28, mips: mips.into(), ..Default::default() })])
    }

    #[test]
    fn only_solid_pictures_have_a_colour() {
        let textures = textures();
        let mut glass = LensGlass::new(Some(&textures), Some("car"));
        let (solid, clear) = ([0.25, 0.5], [0.75, 0.5]);
        assert_eq!(glass.solid_colour("Lamp", &[(solid, 1.)]), Some([200, 10, 10]));
        assert_eq!(glass.solid_colour("lamp", &[(solid, 3.), (clear, 1.)]), Some([200, 10, 10]));
        assert_eq!(glass.solid_colour("lamp", &[(solid, 1.), (clear, 3.)]), None);
        assert_eq!(glass.solid_colour("lamp", &[]), None);
        assert_eq!(glass.solid_colour("unknown", &[(solid, 1.)]), None);
    }

    #[test]
    fn the_colour_of_glass_counts_all_of_its_surface() {
        let textures = textures();
        let mut glass = LensGlass::new(Some(&textures), Some("car"));
        let (red, green) = ([0.25, 0.5], [0.75, 0.5]);
        assert_eq!(glass.colour("Lamp", &[(green, 1.)]), Some([10, 200, 10]));
        assert_eq!(glass.colour("lamp", &[(red, 3.), (green, 1.)]), Some([153, 58, 10]));
        assert_eq!(glass.colour("lamp", &[]), None);
        assert_eq!(glass.colour("unknown", &[(red, 1.)]), None);
    }

    #[test]
    fn dark_and_grey_glass_is_neither_red_nor_orange() {
        for glass in [[50, 0, 0], [181, 0, 0], [64, 17, 26], [92, 8, 0], [255, 140, 0]] {
            assert!(is_red_or_orange(glass), "{glass:?}");
        }
        for glass in [[0; 3], SHARED_GLASS, [8, 28, 24], [28, 22, 21], [172, 167, 168], [10, 0, 0], [0, 0, 120]] {
            assert!(!is_red_or_orange(glass), "{glass:?}");
        }
    }

    #[test]
    fn lenses_of_one_colour_share_a_see_through_picture() -> Result<(), String> {
        let mut glass = LensGlass::new(None, Some("Car"));
        let mut lens = ShaderRegistry::load()?.instantiate("standard_vehicle_alpha", Some(1))?;
        assert!(glass.apply(&mut lens, [74, 76, 74])? && glass.apply(&mut lens, [74, 76, 74])?);
        let bound = lens.texture("DiffuseTex")?.and_then(|d| d.get("key64")).and_then(|k| k.as_str()).map(String::from);
        let made = glass.into_textures();
        assert_eq!(made.len(), 1);
        assert_eq!(bound, made[0].key64.map(|k| format!("{k:016X}")));
        let pixel = Pixels::decode(&made[0]).ok_or("unreadable")?.at([0.5, 0.5]);
        assert!(pixel[..3].iter().all(|c| c.abs_diff(75) < 8), "{pixel:?}");
        assert_eq!(pixel[3], SEE_THROUGH);
        assert!(!LensGlass::default().apply(&mut lens, SHARED_GLASS)?);
        Ok(())
    }
}
