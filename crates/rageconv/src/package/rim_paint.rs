//! Paint and brightness of converted rims.
//!
//! The native rim material does not draw a colour texture. Each vertex names a paint, and the blue channel of
//! the finish map scales how bright that paint is. A part with its own colour therefore gets chrome, darkened
//! by the brightness of its GTA V texture. A colour texture or tint in the material changes nothing in the game.
//! Mod shop wheels keep their hue with the few coloured paints of the game (see `recolour`).
use super::*;
use rageconv::{
    convert::pipeline::texture_key_name,
    ir::{Shader, Texture, VertexData},
    textures::{decode::decode_rgba, formats::mip_dims},
    value::{NdArray, Value as V},
};

/// How GTA V materials mark a part that takes the vehicle's wheel colour. Other parts keep their own colour.
const WHEEL_COLOUR: [f64; 3] = [2., 4., 4.];
/// Red and green of the finish map (metallic, roughness): the satin metal that was checked in game.
const METALLIC: u8 = 255;
const ROUGHNESS: u8 = 100;
/// Least brightness of a rim. Black paint still shines a little, but at zero the game reflects nothing at all.
const BLACK: f32 = 0.08;
const BC7_UNORM: i64 = 98;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum RimPaint {
    /// The vehicle's wheel colour.
    Wheel,
    /// The same chrome on every vehicle, for parts with their own colour.
    Chrome,
    /// One of the game's own coloured paints, and how much brighter than its texture it has to be.
    Fixed(u8, f32),
}

impl RimPaint {
    pub fn of(shader: &Shader) -> Self {
        if let Some(V::List(own)) = shader.extras.get(OWN_PAINT) {
            if let [number, gain] = own.as_slice() {
                return Self::Fixed(number.as_f64().unwrap_or(11.) as u8, gain.as_f64().unwrap_or(1.) as f32);
            }
        }
        let wheel = shader.params.iter().any(|p| {
            matches!(p.name.as_deref(), Some("matDiffuseColor" | "DiffuseColor"))
                && p.value
                    .as_nd()
                    .is_some_and(|v| v.as_f64_vec().starts_with(&WHEEL_COLOUR))
        });
        if wheel {
            Self::Wheel
        } else {
            Self::Chrome
        }
    }
    /// The paint's number in the last byte of the first vertex colour.
    fn number(self) -> u8 {
        match self {
            Self::Wheel => 241,
            Self::Chrome => 11,
            Self::Fixed(number, _) => number,
        }
    }
    /// Chrome under a light grey GTA V texture should come out as bright silver, not half dark.
    fn gain(self) -> f32 {
        match self {
            Self::Wheel => 1.,
            Self::Chrome => 2.,
            Self::Fixed(_, gain) => gain,
        }
    }
    pub fn apply(self, v: &mut VertexData) {
        if let Some(Some(colours)) = v.colors.first_mut() {
            let mut data = colours.to_u8();
            for row in data.chunks_exact_mut(4) {
                row[3] = self.number();
            }
            *colours = NdArray::from_u8(colours.shape.clone(), &data);
        }
    }
    /// The finish map that shows the brightness of a GTA V colour texture on this paint.
    pub fn finish_map(self, model: &str, colour: &Texture) -> Result<Texture> {
        let brightness: Vec<u8> = (0..=u8::MAX)
            .map(|v| ((linear(v) * self.gain()).clamp(BLACK, 1.) * 255.).round() as u8)
            .collect();
        finish_map(
            model,
            colour,
            &match self {
                Self::Fixed(number, gain) => format!("paint{number}_{:.0}", gain * 100.),
                _ => format!("{self:?}"),
            },
            [METALLIC, ROUGHNESS],
            &brightness,
        )
    }
}

/// Where a material keeps the paint that was chosen for it: its number and gain.
const OWN_PAINT: &str = "rim_paint";
/// Coloured paints of the game, read from a chart of all 256 numbers in game 1.0.2.1, as linear colours.
const GOLD: (u8, [f32; 3]) = (28, [0.638, 0.397, 0.061]);
const TAN: (u8, [f32; 3]) = (180, [0.509, 0.397, 0.254]);
const RED: (u8, [f32; 3]) = (148, [0.309, 0.069, 0.061]);
const BLUE: (u8, [f32; 3]) = (26, [0.067, 0.082, 0.227]);
const WHITE: (u8, [f32; 3]) = (24, [0.95, 0.95, 0.95]);
const BLACK_PAINT: (u8, [f32; 3]) = (224, [0.022, 0.02, 0.018]);
/// Linear saturation from which a colour counts as one, and from which a warm one is gold instead of tan.
const TINTED: f32 = 0.5;
const RICH: f32 = 0.7;

/// What a mod shop wheel is painted with.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum RimColour {
    /// The colours of the wheel itself, as close as the game's paints get.
    #[default]
    Original,
    /// The whole rim takes the wheel colour of the car.
    Paintable,
    Chrome,
    Picked(u8, [f32; 3]),
}
impl RimColour {
    pub fn parse(text: &str) -> Result<Self> {
        let picked = |(number, colour)| Self::Picked(number, colour);
        Ok(match text {
            "original" => Self::Original,
            "paintable" => Self::Paintable,
            "chrome" => Self::Chrome,
            "gold" => picked(GOLD),
            "tan" => picked(TAN),
            "red" => picked(RED),
            "blue" => picked(BLUE),
            "white" => picked(WHITE),
            "black" => picked(BLACK_PAINT),
            _ => return Err(format!("Unknown wheel colour {text}").into()),
        })
    }
}
fn brightness_of([r, g, b]: [f32; 3]) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}
/// The coloured paint closest to a linear colour. Greys, and hues the game has no paint for, get none.
fn nearest(colour: [f32; 3]) -> Option<(u8, [f32; 3])> {
    let [r, g, b] = colour;
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    // The hue of something almost black can't be seen.
    if max < 0.02 || (max - min) / max < TINTED {
        return None;
    }
    let hue = 60. * if max == r {
        (g - b) / (max - min)
    } else if max == g {
        2. + (b - r) / (max - min)
    } else {
        4. + (r - g) / (max - min)
    };
    match hue.rem_euclid(360.) {
        h if !(12. ..335.).contains(&h) => Some(RED),
        h if h < 65. => Some(if (max - min) / max >= RICH { GOLD } else { TAN }),
        h if (190. ..265.).contains(&h) => Some(BLUE),
        _ => None,
    }
}
/// Average linear colour of a texture.
fn average(t: &Texture) -> Result<[f32; 3]> {
    let data = pixels(t)?;
    let mut sum = [0f64; 3];
    for p in data.chunks_exact(4) {
        for (sum, &v) in sum.iter_mut().zip(p) {
            *sum += f64::from(linear(v));
        }
    }
    Ok(sum.map(|s| (s / (data.len() / 4).max(1) as f64) as f32))
}
/// The hue of tinted chrome such as gold plating, as bright as it gets. Plain chrome has none.
pub(super) fn plating(shader: &Shader, textures: &[Texture]) -> Result<Option<[f32; 3]>> {
    let find = |names: [&str; 2]| shader.params.iter().find(|p| p.name.as_deref().is_some_and(|n| names.contains(&n)));
    let name = find(["DiffuseSampler", "DiffuseTex"]).and_then(|p| p.value.get("name").and_then(V::as_str));
    let texture = textures.iter().find(|t| t.name.as_deref().zip(name).is_some_and(|(t, n)| t.eq_ignore_ascii_case(n)));
    let Some(texture) = texture else { return Ok(None) };
    let mut colour = average(texture)?;
    let tint = find(["matDiffuseColor", "DiffuseColor"]).and_then(|p| p.value.as_nd()).map(|v| v.as_f64_vec());
    if let Some([r, g, b, ..]) = tint.as_deref().filter(|c| c[0] < 2.) {
        colour = [colour[0] * *r as f32, colour[1] * *g as f32, colour[2] * *b as f32];
    }
    let max = colour.into_iter().fold(0., f32::max);
    Ok(nearest(colour).map(|_| colour.map(|c| c / max)))
}
fn choose(shaders: &mut [Shader], textures: &[Texture], choice: RimColour) -> Result<usize> {
    /// Parts of a wheel that nobody paints.
    const BARE: [&str; 10] =
        ["brake", "rotor", "disc", "disk", "caliper", "logo", "tyre", "tire", "tread", "sidewall"];
    let mut count = 0;
    for s in shaders {
        let find = |names: [&str; 2]| s.params.iter().find(|p| p.name.as_deref().is_some_and(|n| names.contains(&n)));
        let name = find(["DiffuseSampler", "DiffuseTex"])
            .and_then(|p| p.value.get("name").and_then(V::as_str))
            .unwrap_or_default()
            .to_lowercase();
        let texture = textures.iter().find(|t| t.name.as_deref().is_some_and(|t| t.eq_ignore_ascii_case(&name)));
        let mut colour = match texture {
            Some(t) => average(t)?,
            None if name == "white" => [1.; 3],
            // GTA V's own textures are not in the packs. Their names tell the dark ones apart.
            None if name.contains("black") || name.contains("glass") => continue,
            None => [1.; 3],
        };
        let plain = brightness_of(colour);
        // A first value of 2 picks a paint of the car. Anything else is a colour that GTA V multiplies in.
        let selector = find(["matDiffuseColor", "DiffuseColor"]).and_then(|p| p.value.as_nd()).map(|v| v.as_f64_vec());
        if let Some([r, g, b, ..]) = selector.as_deref().filter(|c| c[0] < 2.) {
            colour = [colour[0] * *r as f32, colour[1] * *g as f32, colour[2] * *b as f32];
        }
        let wheel = RimPaint::of(s) == RimPaint::Wheel;
        let (number, gain) = match choice {
            RimColour::Original => {
                let Some((number, paint)) = nearest(colour).filter(|_| !wheel) else { continue };
                // The texture alone sets the brightness later, so the gain holds the multiplied colour as well.
                (number, brightness_of(colour) / plain.max(1e-3) / brightness_of(paint))
            }
            _ if BARE.iter().any(|w| name.contains(w)) || !wheel && brightness_of(colour) < DARK => continue,
            // The whitewall of a tyre. Rims use the same texture, but those parts take the wheel colour.
            _ if name == "white_v" && !wheel => continue,
            RimColour::Paintable => (RimPaint::Wheel.number(), (0.8 / plain.max(1e-3)).clamp(1., 8.)),
            RimColour::Chrome => (RimPaint::Chrome.number(), (0.8 / plain.max(1e-3)).clamp(1., 8.)),
            RimColour::Picked(number, _) => (number, (0.8 / plain.max(1e-3)).clamp(1., 8.)),
        };
        s.extras.set(OWN_PAINT, V::List(vec![V::Float(number.into()), V::Float(gain.into())]));
        count += 1;
    }
    Ok(count)
}
/// Turns the black parts of a wheel white, for the few designs that are black all over and would refuse every colour.
fn blank(shaders: &mut [Shader]) {
    for p in shaders.iter_mut().flat_map(|s| &mut s.params) {
        if matches!(p.name.as_deref(), Some("DiffuseSampler" | "DiffuseTex")) {
            let black = p.value.get("name").and_then(V::as_str).is_some_and(|n| n.to_lowercase().contains("black"));
            if black {
                let mut white = rageconv::value::Dict::new();
                white.set("name", V::Str("white".into()));
                p.value = V::Dict(white);
            }
        }
    }
}
/// Chooses the paint of every material of a mod shop wheel. Returns how many changed.
pub(super) fn recolour(shaders: &mut [Shader], textures: &[Texture], choice: RimColour) -> Result<usize> {
    let count = choose(shaders, textures, choice)?;
    if count > 0 || choice == RimColour::Original {
        return Ok(count);
    }
    blank(shaders);
    choose(shaders, textures, choice)
}
/// For the picture of a wheel: the linear colour that a choice gives each material, and how much brighter than its
/// texture that is. Without the second one the part has no texture left.
pub(super) fn painted(
    shaders: &[Shader],
    textures: &[Texture],
    choice: RimColour,
) -> Result<Vec<Option<([f32; 3], Option<f32>)>>> {
    let paint = match choice {
        RimColour::Original => return Ok(vec![None; shaders.len()]),
        // The mod shop decides, so the picture shows plain silver.
        RimColour::Paintable => [0.45, 0.47, 0.5],
        RimColour::Chrome => [0.62, 0.63, 0.65],
        RimColour::Picked(_, colour) => colour,
    };
    let mut shaders = shaders.to_vec();
    super::assemblies::polish(&mut shaders, textures)?;
    recolour(&mut shaders, textures, choice)?;
    let flat = |s: &Shader| {
        s.params.iter().any(|p| {
            matches!(p.name.as_deref(), Some("DiffuseSampler" | "DiffuseTex"))
                && p.value.get("name").and_then(V::as_str) == Some("white")
        })
    };
    let part = |s: &Shader| match RimPaint::of(s) {
        RimPaint::Fixed(_, gain) => Some((paint, (!flat(s)).then_some(gain))),
        _ => None,
    };
    Ok(shaders.iter().map(part).collect())
}
/// A texel under a paint, as the picture shows it. Both the texel and the result are sRGB.
pub(super) fn tinted(texel: [u8; 3], paint: [f32; 3], gain: f32) -> [u8; 3] {
    let light = (linear(luma(texel)) * gain).clamp(BLACK, 1.);
    paint.map(|c| {
        let v = c * light;
        let v = if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1. / 2.4) - 0.055 };
        (v * 255.).round().clamp(0., 255.) as u8
    })
}
#[test]
fn hues_find_the_paint_of_the_game() {
    let of = |rgb: [u8; 3]| nearest(rgb.map(linear)).map(|(n, _)| n);
    assert_eq!(of([193, 147, 45]), Some(GOLD.0)); // gold wire wheel
    assert_eq!(of([140, 90, 40]), Some(GOLD.0)); // bronze
    assert_eq!(of([190, 170, 135]), Some(TAN.0)); // champagne
    assert_eq!(of([170, 20, 20]), Some(RED.0));
    assert_eq!(of([30, 50, 160]), Some(BLUE.0));
    for grey in [[186, 185, 185], [17, 17, 16], [0, 0, 0], [255, 255, 255], [40, 160, 50]] {
        assert_eq!(of(grey), None, "{grey:?}");
    }
    assert!(RimColour::parse("purple").is_err());
}
#[test]
fn a_choice_paints_the_rim_but_not_its_brakes() -> Result<()> {
    let texture = |name: &str, rgb: [u8; 3]| Texture {
        name: Some(name.into()),
        width: 1,
        height: 1,
        dxgi_format: 28,
        mips: vec![vec![rgb[0], rgb[1], rgb[2], 255]].into(),
        ..Default::default()
    };
    let textures = [texture("gold", [193, 147, 45]), texture("silver", [180; 3]), texture("brake_02", [120; 3]), texture("white_v", [255; 3])];
    let material = |name: &str| {
        let mut value = rageconv::value::Dict::new();
        value.set("name", V::Str(name.into()));
        Shader {
            params: vec![rageconv::ir::ShaderParam {
                name: Some("DiffuseSampler".into()),
                kind: "texture".into(),
                value: V::Dict(value),
                ..Default::default()
            }],
            ..Default::default()
        }
    };
    for (choice, expected) in [("original", [28, 11, 11, 11]), ("paintable", [241, 241, 11, 11]), ("red", [148, 148, 11, 11])] {
        let mut shaders = ["gold", "silver", "brake_02", "white_v"].map(material);
        recolour(&mut shaders, &textures, RimColour::parse(choice)?)?;
        assert_eq!(shaders.each_ref().map(|s| RimPaint::of(s).number()), expected, "{choice}");
    }
    // Textures that only GTA V has, and a wheel without any bright part.
    let mut shaders = ["vehicle_generic_smallspecmap", "dinghyblack"].map(material);
    recolour(&mut shaders, &textures, RimColour::parse("red")?)?;
    assert_eq!(shaders.each_ref().map(|s| RimPaint::of(s).number()), [148, 11]);
    let mut shaders = ["dinghyblack", "brake_02"].map(material);
    recolour(&mut shaders, &textures, RimColour::parse("red")?)?;
    assert_eq!(shaders.each_ref().map(|s| RimPaint::of(s).number()), [148, 11]);
    let shown = painted(&["gold", "white", "brake_02"].map(material), &textures, RimColour::parse("red")?)?;
    assert!(matches!(shown[..], [Some((_, Some(_))), Some((_, None)), None]));
    assert_eq!(tinted([255; 3], RED.1, 1.), [151, 74, 70]);
    Ok(())
}

/// A finish map named after `label`: constant [metallic, roughness], and the brightness each grey level gets.
fn finish_map(
    model: &str,
    colour: &Texture,
    label: &str,
    [metallic, roughness]: [u8; 2],
    brightness: &[u8],
) -> Result<Texture> {
    {
        let source = colour.name.as_deref().unwrap_or_default();
        let name = format!("{source}_{label}").to_lowercase();
        let mut mips = vec![];
        for (level, mip) in colour.mips.iter().enumerate() {
            let (w, h) = mip_dims(colour.width, colour.height, level as u32);
            let (w, h) = (w as usize, h as usize);
            let pixels = decode_rgba(mip, w, h, colour.dxgi_format)
                .map_err(|e| format!("Wheel texture {source}: {e}"))?
                .data;
            let at = |x: usize, y: usize| {
                let p = 4 * (y.min(h - 1) * w + x.min(w - 1));
                brightness[usize::from(luma([pixels[p], pixels[p + 1], pixels[p + 2]]))]
            };
            let mut blocks = Vec::with_capacity(w.div_ceil(4) * h.div_ceil(4) * 16);
            for y in (0..h).step_by(4) {
                for x in (0..w).step_by(4) {
                    blocks.extend(bc7_block(
                        std::array::from_fn(|i| at(x + i % 4, y + i / 4)),
                        [metallic, roughness],
                    ));
                }
            }
            mips.push(blocks);
        }
        Ok(Texture {
            width: colour.width,
            height: colour.height,
            mip_count: mips.len() as i64,
            dxgi_format: BC7_UNORM,
            depth: 1,
            dimension: 2,
            mips: mips.into(),
            key64: Some(h(&texture_key_name(model, &name))),
            name_hash: Some(i64::from(j(&name))),
            name: Some(name),
            ..Default::default()
        })
    }
}

/// Custom finish map for user-edited stock wheel materials.
pub(super) fn custom_finish_map(model: &str, metallic: u8, roughness: u8) -> Result<Texture> {
    let white = rageconv::textures::solid::solid_texture(model, &format!("rvc_wfin_{metallic:02x}{roughness:02x}"), [255; 3]);
    finish_map(
        model,
        &white,
        &format!("custom_{metallic:02x}_{roughness:02x}"),
        [metallic, roughness],
        &[255; 256],
    )
}

/// Tint an existing wheel diffuse texture by an sRGB color.
pub(super) fn custom_tinted_texture(model: &str, colour: &Texture, rgb: [u8; 3]) -> Result<Texture> {
    let source = colour.name.as_deref().unwrap_or("wheel");
    let name = format!("rvc_wtint_{:08x}_{:02x}{:02x}{:02x}", j(source), rgb[0], rgb[1], rgb[2]);
    let mut mips = vec![];
    for (level, mip) in colour.mips.iter().enumerate() {
        let (w, h_dim) = mip_dims(colour.width, colour.height, level as u32);
        let mut data = decode_rgba(mip, w as usize, h_dim as usize, colour.dxgi_format)
            .map_err(|e| format!("Wheel texture {source}: {e}"))?
            .data;
        for px in data.chunks_exact_mut(4) {
            px[0] = ((u16::from(px[0]) * u16::from(rgb[0])) / 255) as u8;
            px[1] = ((u16::from(px[1]) * u16::from(rgb[1])) / 255) as u8;
            px[2] = ((u16::from(px[2]) * u16::from(rgb[2])) / 255) as u8;
        }
        mips.push(data);
    }
    Ok(Texture {
        width: colour.width,
        height: colour.height,
        mip_count: mips.len() as i64,
        dxgi_format: 29,
        depth: 1,
        dimension: 2,
        mips: mips.into(),
        key64: Some(h(&texture_key_name(model, &name))),
        name_hash: Some(i64::from(j(&name))),
        name: Some(name),
        ..Default::default()
    })
}

/// Grey of an sRGB colour, on the same scale.
fn luma([r, g, b]: [u8; 3]) -> u8 {
    (0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b)).round() as u8
}

fn linear(srgb: u8) -> f32 {
    let v = f32::from(srgb) / 255.;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// One BC7 mode 6 block with the given blue values. BC1 has only 32 steps of blue, too coarse for dark rims.
fn bc7_block(blue: [u8; 16], [metallic, roughness]: [u8; 2]) -> [u8; 16] {
    const WEIGHTS: [i32; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];
    // Seven bits per endpoint. The eighth, shared by its channels, is set to keep metallic and alpha at 255.
    let full = |v: u8| i32::from(v >> 1) * 2 + 1;
    let (mut from, mut to) = (
        blue.into_iter().min().unwrap(),
        blue.into_iter().max().unwrap(),
    );
    let mut index = blue.map(|v| {
        let error =
            |w: i32| (((64 - w) * full(from) + w * full(to) + 32) / 64 - i32::from(v)).abs();
        (0..16).min_by_key(|&i| error(WEIGHTS[i])).unwrap() as u128
    });
    // The top bit of the first index is not stored and has to be zero.
    if index[0] >= 8 {
        std::mem::swap(&mut from, &mut to);
        index = index.map(|i| 15 - i);
    }
    let (mut bits, mut used) = (1u128 << 6, 7);
    let mut push = |value: u128, count: u32| {
        bits |= value << used;
        used += count;
    };
    for v in [
        metallic,
        metallic,
        roughness,
        roughness,
        from,
        to,
        u8::MAX,
        u8::MAX,
    ] {
        push(u128::from(v >> 1), 7);
    }
    push(0b11, 2);
    push(index[0], 3);
    index[1..].iter().for_each(|&i| push(i, 4));
    bits.to_le_bytes()
}

#[test]
fn bc7_blocks_decode_to_the_brightness_that_went_in() {
    let ramp: [u8; 16] = std::array::from_fn(|i| 255 - 17 * i as u8);
    let dark: [u8; 16] = std::array::from_fn(|i| 3 + (i % 4) as u8);
    // The sixteen steps of a block are not even, so only a full ramp is off by more than the last bit.
    for (blue, tolerance) in [(ramp, 4), (dark, 1), ([0; 16], 1), ([255; 16], 0)] {
        let pixels = decode_rgba(&bc7_block(blue, [METALLIC, ROUGHNESS]), 4, 4, BC7_UNORM).unwrap().data;
        for (pixel, expected) in pixels.chunks_exact(4).zip(blue) {
            assert_eq!([pixel[0], pixel[3]], [METALLIC, u8::MAX]);
            assert!(pixel[1].abs_diff(ROUGHNESS) <= 1);
            let error = pixel[2].abs_diff(expected);
            assert!(error <= tolerance, "{} for {expected}", pixel[2]);
        }
    }
}

#[test]
fn a_finish_map_keeps_the_size_and_carries_the_brightness() {
    const RGBA8: i64 = 28;
    let grey = |v: u8, pixels: usize| [v, v, v, 0].repeat(pixels);
    let colour = Texture {
        name: Some("Rim".into()),
        width: 8,
        height: 2,
        dxgi_format: RGBA8,
        mips: vec![grey(128, 16), grey(0, 4), grey(255, 2)].into(),
        ..Default::default()
    };
    for (paint, mid) in [(RimPaint::Wheel, 55), (RimPaint::Chrome, 110)] {
        let map = paint.finish_map("car_gta5", &colour).unwrap();
        assert_eq!((map.width, map.height, map.mip_count), (8, 2, 3));
        assert_eq!(
            map.mips.iter().map(Vec::len).collect::<Vec<_>>(),
            [32, 16, 16]
        );
        for (level, (width, expected)) in [(8, mid), (4, 20), (2, 255)].into_iter().enumerate() {
            let pixels = decode_rgba(&map.mips[level], width, 1, BC7_UNORM)
                .unwrap()
                .data;
            assert!(pixels.chunks_exact(4).all(|p| p[2].abs_diff(expected) <= 1));
        }
    }
    let [wheel, chrome] =
        [RimPaint::Wheel, RimPaint::Chrome].map(|p| p.finish_map("car_gta5", &colour).unwrap());
    assert_eq!(chrome.key64, Some(h("car_gta5/rim_chrome")));
    assert_ne!(wheel.key64, chrome.key64);
}

#[test]
fn apply_only_changes_the_paint_number() {
    let mut v = VertexData {
        colors: vec![
            Some(NdArray::from_u8(vec![2, 4], &[1, 2, 3, 241, 5, 6, 7, 244])),
            Some(NdArray::from_u8(vec![2, 4], &[9; 8])),
        ],
        ..Default::default()
    };
    RimPaint::Chrome.apply(&mut v);
    let colours: Vec<_> = v.colors.iter().flatten().map(NdArray::to_u8).collect();
    assert_eq!(colours, [vec![1, 2, 3, 11, 5, 6, 7, 11], vec![9; 8]]);
}

/// What a wheel part is made of, from its GTA V material. Only used for wheels converted whole.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Surface {
    Rubber,
    Chrome,
    Polished,
    Brushed,
    Matte,
    /// Near-black colour without a metal name: black paint, glossy or not as its specular map says.
    Black,
    /// Any other rim colour.
    Metal,
}

/// Linear brightness below which a colour counts as black paint.
const DARK: f32 = 0.05;
/// GTA V specular exponent at a full green channel. Only sets how gloss maps become roughness.
const FULL_GLOSS: f32 = 512.;

impl Surface {
    /// `name` is the colour texture, `mean` its average linear brightness.
    pub fn of(name: &str, mean: f32, tyre: bool) -> Self {
        let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
        if tyre || has(&["tyre", "tire", "rubber", "tread"]) {
            Self::Rubber
        } else if has(&["chrome", "crome", "mirror"]) {
            Self::Chrome
        } else if has(&["brush", "rotor", "rotory", "disc", "disk", "brake"]) {
            Self::Brushed
        } else if has(&["matte", "satin"]) {
            Self::Matte
        } else if mean < DARK {
            Self::Black
        } else if has(&["polish", "alum", "alloy", "steel", "silver"]) {
            Self::Polished
        } else {
            Self::Metal
        }
    }
    /// Metallic and roughness. `gloss` is the average green of the specular map, if the car ships it.
    fn finish(self, gloss: Option<f32>) -> [u8; 2] {
        // Blinn-Phong exponent to perceptual roughness.
        let mapped = |without: u8| {
            gloss.map_or(without, |g| {
                let r = (2. / (g * FULL_GLOSS + 2.)).powf(0.25);
                (r.clamp(0.2, 0.7) * 255.).round() as u8
            })
        };
        match self {
            Self::Rubber => [0, 217],
            Self::Chrome => [METALLIC, 26],
            Self::Polished => [METALLIC, 51],
            Self::Brushed => [METALLIC, 115],
            Self::Matte => [METALLIC, 150],
            Self::Black => [0, mapped(ROUGHNESS)],
            Self::Metal => [METALLIC, mapped(ROUGHNESS)],
        }
    }
    fn brightness(self, paint: RimPaint, brightest: f32) -> Vec<u8> {
        (0..=u8::MAX)
            .map(|v| {
                let x = linear(v);
                let b = match self {
                    // Not metal, so the brightness is the colour itself. It needs no gain and can be dark.
                    Self::Rubber | Self::Black => x.clamp(0.012, 1.),
                    // A GTA V chrome texture is a painted reflection, mostly dark grey. The game reflects the real
                    // surroundings, so the metal itself is bright and the painted streaks stay as a faint tone.
                    Self::Chrome => 0.75 + 0.25 * (x / brightest.max(1e-3)).min(1.),
                    _ => (x * paint.gain()).clamp(BLACK, 1.),
                };
                (b * 255.).round() as u8
            })
            .collect()
    }
    pub fn finish_map(
        self,
        model: &str,
        colour: &Texture,
        paint: RimPaint,
        gloss: Option<f32>,
    ) -> Result<Texture> {
        let [metallic, roughness] = self.finish(gloss);
        finish_map(
            model,
            colour,
            &format!("{paint:?}_{self:?}_{roughness}"),
            [metallic, roughness],
            &self.brightness(paint, tones(colour)?.1),
        )
    }
}

fn pixels(t: &Texture) -> Result<Vec<u8>> {
    let mip = t.mips.first().ok_or("Empty wheel texture")?;
    Ok(
        decode_rgba(mip, t.width as usize, t.height as usize, t.dxgi_format)
            .map_err(|e| format!("Wheel texture: {e}"))?
            .data,
    )
}
/// Average and largest linear brightness of a colour texture.
pub(super) fn tones(t: &Texture) -> Result<(f32, f32)> {
    let data = pixels(t)?;
    let (sum, max) = data.chunks_exact(4).fold((0f64, 0f32), |(sum, max), p| {
        let x = linear(luma([p[0], p[1], p[2]]));
        (sum + f64::from(x), max.max(x))
    });
    Ok(((sum / (data.len() / 4).max(1) as f64) as f32, max))
}
/// Average green (gloss) of a specular map, from 0 to 1.
pub(super) fn gloss(t: &Texture) -> Result<f32> {
    let data = pixels(t)?;
    let sum: f64 = data.chunks_exact(4).map(|p| f64::from(p[1])).sum();
    Ok((sum / (data.len() / 4).max(1) as f64 / 255.) as f32)
}

#[test]
fn surfaces_come_from_the_texture_and_only_chrome_is_a_mirror() {
    for (name, mean, tyre, expected) in [
        ("chrome", 0.15, false, Surface::Chrome),
        ("chrome", 0.15, true, Surface::Rubber),
        ("vehicle_generic_tyrewallblack", 0.01, false, Surface::Rubber),
        ("wheel", 0.0, false, Surface::Black),
        ("rotory", 0.01, false, Surface::Brushed),
        ("brushed aluminum", 0.5, false, Surface::Brushed),
        ("polished_lip", 0.5, false, Surface::Polished),
        ("vehicle_generic_smallspecmap", 1.0, false, Surface::Metal),
    ] {
        assert_eq!(Surface::of(name, mean, tyre), expected, "{name}");
    }
    // Rubber and black paint are not metal, and only chrome is close to a mirror.
    assert_eq!(Surface::Rubber.finish(Some(1.))[0], 0);
    assert_eq!(Surface::Black.finish(None), [0, ROUGHNESS]);
    assert_eq!(Surface::Metal.finish(None), [METALLIC, ROUGHNESS]);
    let shiny = Surface::Metal.finish(Some(0.8))[1];
    assert!(Surface::Chrome.finish(None)[1] < shiny && shiny < Surface::Metal.finish(Some(0.1))[1]);
    let chrome = Surface::Chrome.brightness(RimPaint::Chrome, linear(255));
    assert!(chrome[0] >= 190 && chrome[107] > 190 && chrome[255] == 255);
    // Paint that is not chrome keeps the brightness its texture had before.
    let metal = Surface::Metal.brightness(RimPaint::Wheel, 1.);
    assert_eq!(metal[128], 55);
    let rubber = Surface::Rubber.brightness(RimPaint::Chrome, 1.);
    assert!(rubber[24] < 10 && rubber[255] == 255, "lettering stays white");
    let black = Surface::Black.brightness(RimPaint::Chrome, 0.);
    assert!(black[0] < 5, "black paint is not grey");
}
