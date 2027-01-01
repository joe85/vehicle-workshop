//! Pictures for windows, and for the material of lamp covers and stickers.
//!
//! GTA V blends such a picture over what is behind it: opacity 0.4 hides 40 %. These two materials of GTA VI hide nothing
//! up to opacity 0.3 and everything at 1. They therefore get a copy of the picture that hides as much there.
//!
//! Windows also use the colours of the picture as they are, without the conversion from sRGB that other materials get.
//! It is done in their copy.
use super::decode::decode_rgba;
use super::formats::{info, mip_dims};
use super::material_colour::{copy_name, named_copy};
use super::shared_windows;
use crate::convert::pipeline::texture_key_name;
use crate::hashes::{joaat, name_hash};
use crate::ir::{ConversionReport, Shader, Texture};
use crate::materials::finish;
use crate::value::Dict;
use std::collections::HashSet;

const WINDOW: &str = "standard_vehicle_glass";
/// Material of lamp covers and stickers.
const LAYER: &str = "standard_vehicle_alpha";
const DIFFUSE: &str = "DiffuseTex";
/// What a copy is made for, in its name.
const WINDOW_COPY: &str = "glass";
const LAYER_COPY: &str = "layer";
/// Opacity up to which GTA VI's glass shows nothing of its picture.
const CLEAR: f32 = 0.3;
/// Authors switch parts off with a picture of opacity 3 of 255. Glass would still reflect with it.
pub(crate) const SWITCHED_OFF: u8 = 8;
pub(super) const RGBA8_UNORM: i64 = 28;
pub(super) const RGBA8_UNORM_SRGB: i64 = 29;
/// Bytes of a BC2 or BC3 block, and the first of them, which hold the opacity.
const BLOCK: usize = 16;
const BLOCK_OPACITY: usize = 8;
/// Side of a picture that has the same colour everywhere.
const FLAT: i64 = 4;
/// Differences up to this are compression noise.
const NOISE: u8 = 2;

/// Shader extra with the name of a picture that the car uses and does not ship.
pub(crate) const MISSING_PICTURE: &str = "missing_picture";
/// Stands for the picture of glass that has none.
pub(crate) const NO_PICTURE: &str = "rvc_no_picture";

fn linear(value: u8) -> u8 {
    (finish::linear(value) * 255.).round() as u8
}

/// How much GTA VI's glass hides with a picture of this opacity, from 0 to 1.
pub(crate) fn hidden_by(opacity: f32) -> f32 {
    ((opacity - CLEAR) / (1. - CLEAR)).clamp(0., 1.)
}

/// The opacity with which GTA VI's glass hides as much as GTA V's with `value`.
fn raised(value: u8) -> u8 {
    (255. * CLEAR + f32::from(value) * (1. - CLEAR)).round() as u8
}

fn opacity(value: u8) -> u8 {
    if value <= SWITCHED_OFF {
        0
    } else {
        raised(value)
    }
}

fn converted_pixel([r, g, b, alpha]: [u8; 4]) -> [u8; 4] {
    [linear(r), linear(g), linear(b), opacity(alpha)]
}

/// Raises the opacity of the 16 pixels of a BC2 block, which has 4 bits for each.
fn raise_bc2(block: &mut [u8]) {
    let raised = |bits: u8| (f32::from(opacity(bits * 17)) / 17.).round() as u8;
    block.iter_mut().for_each(|two| *two = raised(*two >> 4) << 4 | raised(*two & 15));
}

/// The opacities that the pixels of a BC3 block can pick: two values and the steps between them. If the first one is not
/// the larger one, there are fewer steps, and the last two picks are clear and solid.
fn bc3_choices([first, second]: [u8; 2]) -> [u8; 8] {
    let more_steps = first > second;
    let steps = if more_steps { 7. } else { 5. };
    std::array::from_fn(|pick| match pick {
        0 => first,
        1 => second,
        6 if !more_steps => 0,
        7 if !more_steps => u8::MAX,
        _ => (f32::from(first) + (f32::from(second) - f32::from(first)) * (pick - 1) as f32 / steps).round() as u8,
    })
}

/// Raises the opacity of the 16 pixels of a BC3 block: two values and a pick of 3 bits for each pixel.
fn raise_bc3(block: &mut [u8]) {
    let &mut [first, second, ref mut picks @ ..] = block else { return };
    let choices = bc3_choices([first, second]);
    let old = picks.iter().rev().fold(0, |all, byte| all << 8 | u64::from(*byte));
    let old: [u8; 16] = std::array::from_fn(|i| choices[(old >> (3 * i) & 7) as usize]);
    let new = old.map(opacity);
    if new == old {
        return;
    }
    // The raised values fit unless there are holes next to a solid part. Those need the order with the clear pick.
    let between = || new.iter().copied().filter(|a| ![0, u8::MAX].contains(a));
    let with_holes = [between().min().unwrap_or(0), between().max().unwrap_or(u8::MAX)];
    let packed = [[first, second].map(raised), with_holes].map(|values| {
        let choices = bc3_choices(values);
        let nearest = |a: u8| (0..choices.len()).min_by_key(|pick| choices[*pick].abs_diff(a)).unwrap_or(0);
        let picks = new.map(nearest);
        let error: u32 = picks.iter().zip(&new).map(|(pick, a)| u32::from(choices[*pick].abs_diff(*a))).sum();
        (error, values, picks)
    });
    let Some((_, values, picks)) = packed.into_iter().min_by_key(|p| p.0) else { return };
    let bits = picks.iter().rev().fold(0, |all, pick| all << 3 | *pick as u64);
    block[..2].copy_from_slice(&values);
    block[2..].copy_from_slice(&bits.to_le_bytes()[..BLOCK_OPACITY - 2]);
}

/// The same look for GTA VI's lamp covers and stickers. None for a picture without see-through parts.
fn layer(picture: &Texture) -> Result<Option<Texture>, String> {
    let mut out = picture.clone();
    let format = info(picture.dxgi_format)?;
    let raise_block = match format.name.trim_end_matches("_SRGB") {
        "BC2_UNORM" => Some(raise_bc2 as fn(&mut [u8])),
        "BC3_UNORM" => Some(raise_bc3 as fn(&mut [u8])),
        _ => None,
    };
    if let Some(raise) = raise_block {
        out.mips.iter_mut().flat_map(|m| m.as_chunks_mut::<BLOCK>().0).for_each(|b| raise(&mut b[..BLOCK_OPACITY]));
        return Ok((out.mips != picture.mips).then_some(out));
    }
    let mut changed = false;
    for (level, mip) in out.mips.iter_mut().enumerate() {
        let (w, h) = mip_dims(picture.width, picture.height, level as u32);
        *mip = decode_rgba(mip, w as usize, h as usize, picture.dxgi_format).map_err(|e| e.to_string())?.data;
        for [.., alpha] in mip.as_chunks_mut::<4>().0 {
            let old = std::mem::replace(alpha, opacity(*alpha));
            changed |= old != *alpha;
        }
    }
    out.dxgi_format = if format.srgb { RGBA8_UNORM_SRGB } else { RGBA8_UNORM };
    Ok(changed.then_some(out))
}

/// The same look for GTA VI's windows.
fn converted(picture: &Texture) -> Result<Texture, String> {
    let mut out = picture.clone();
    for (level, mip) in out.mips.iter_mut().enumerate() {
        let (w, h) = mip_dims(picture.width, picture.height, level as u32);
        let image = decode_rgba(mip, w as usize, h as usize, picture.dxgi_format).map_err(|e| e.to_string())?;
        *mip = image.data;
        mip.as_chunks_mut::<4>().0.iter_mut().for_each(|pixel| *pixel = converted_pixel(*pixel));
    }
    out.dxgi_format = RGBA8_UNORM;
    if let Some(pixels) = out.mips.first().map(|m| m.as_chunks::<4>().0) {
        let same = |a: &[u8; 4], b: &[u8; 4]| a.iter().zip(b).all(|(a, b)| a.abs_diff(*b) <= NOISE);
        if let Some(&pixel) = pixels.first().filter(|first| pixels.iter().all(|p| same(p, first))) {
            out = flat(pixel);
        }
    }
    Ok(out)
}

pub(crate) fn flat(pixel: [u8; 4]) -> Texture {
    Texture {
        width: FLAT,
        height: FLAT,
        mip_count: 1,
        dxgi_format: RGBA8_UNORM,
        depth: 1,
        dimension: 2,
        mips: vec![pixel.repeat((FLAT * FLAT) as usize)].into(),
        extras: Dict::new(),
        ..Default::default()
    }
}

/// Gives windows, lamp covers and stickers a copy of their picture. Everything else keeps the picture itself. Returns the
/// new pictures.
pub(crate) fn convert_glass_pictures(
    shaders: &mut [Shader],
    textures: &[Texture],
    model: &str,
    report: &mut ConversionReport,
) -> Result<Vec<Texture>, String> {
    let mut made: Vec<Texture> = vec![];
    // Pictures of layers that look the same in both games.
    let mut same: HashSet<String> = HashSet::new();
    for shader in shaders {
        let missing = shader.extras.get(MISSING_PICTURE).and_then(|v| v.as_str()).map(str::to_lowercase);
        let Some(mat) = shader.material.as_deref_mut() else { continue };
        let is_window = match mat.schema.name.as_deref() {
            Some(WINDOW) => true,
            Some(LAYER) => false,
            _ => continue,
        };
        let bound = mat.texture(DIFFUSE)?.and_then(|t| t.get("source_texture")?.as_str().map(str::to_lowercase));
        // The game's own pictures are right already, and so is glass that comes from the finest level.
        let purpose = if is_window { WINDOW_COPY } else { LAYER_COPY };
        let Some(source) = bound.or(missing).filter(|n| copy_name(n, purpose) != *n) else { continue };
        let name = copy_name(&source, purpose);
        if same.contains(&name) {
            continue;
        }
        let key = name_hash(&texture_key_name(model, &name));
        let hash = i64::from(joaat(&name));
        if !textures.iter().chain(&made).any(|t| t.key64 == Some(key)) {
            let picture = textures.iter().find(|t| t.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(&source)));
            let copy = match picture {
                Some(picture) if is_window => converted(picture),
                Some(picture) => match layer(picture) {
                    Ok(None) => {
                        same.insert(name);
                        continue;
                    }
                    copy => copy.map(Option::unwrap_or_default),
                },
                // The game has a clear picture of its own for these.
                None if !is_window => continue,
                None if source == shared_windows::NAME => converted(&shared_windows::picture()),
                // The game's own picture does not fit the texture coordinates of the car.
                None => Ok(flat(converted_pixel(shared_windows::CLEAR))),
            };
            let copy = match copy {
                Ok(copy) => copy,
                Err(e) => {
                    report.add("unsupported", "textures", format!("{source}: kept as it is on glass: {e}"));
                    continue;
                }
            };
            report.add("approximation", "textures", format!("{source}: copy with the look of GTA VI glass"));
            made.push(named_copy(copy, model, &name));
        }
        mat.set_texture(DIFFUSE, Some(&format!("{key:016X}")), "glass", Some(hash))?;
        let slot = mat.schema.param(DIFFUSE)?.slot.ok_or("Missing glass picture slot")? as usize;
        mat.textures[slot].as_mut().ok_or("Missing glass picture")?.set("source_texture", name);
    }
    Ok(made)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::materials::registry::ShaderRegistry;
    use crate::textures::material_colour::source_name;

    fn picture(name: &str, pixels: &[[u8; 4]]) -> Texture {
        Texture {
            name: Some(name.into()),
            width: pixels.len() as i64,
            height: 1,
            mip_count: 1,
            dxgi_format: RGBA8_UNORM,
            mips: vec![pixels.concat()].into(),
            ..Default::default()
        }
    }

    fn shader(material: &str, picture: &str) -> Shader {
        let bucket = if [WINDOW, LAYER].contains(&material) { 1 } else { 0 };
        let mut mat = ShaderRegistry::load().unwrap().instantiate(material, Some(bucket)).unwrap();
        let slot = mat.schema.param(DIFFUSE).unwrap().slot.unwrap() as usize;
        let mut texture = Dict::new();
        texture.set("source_texture", picture);
        mat.textures[slot] = Some(texture);
        Shader { material: Some(Box::new(mat)), ..Default::default() }
    }

    fn bound(shader: &Shader) -> String {
        let texture = shader.material.as_ref().unwrap().texture(DIFFUSE).unwrap().unwrap();
        texture.get("source_texture").unwrap().as_str().unwrap().to_string()
    }

    #[test]
    fn glass_hides_as_much_as_in_gta_v() {
        for a in [SWITCHED_OFF + 1, 42, 109, 156, 254, 255] {
            let hidden = hidden_by(f32::from(opacity(a)) / 255.);
            assert!((hidden - f32::from(a) / 255.).abs() < 0.005, "{a}: {hidden}");
        }
        assert_eq!([0, 3].map(opacity), [0; 2]);
        assert_eq!([0, 26, 128, 255].map(linear), [0, 3, 55, 255]);
    }

    #[test]
    fn windows_and_layers_get_a_copy_and_lamps_keep_the_picture() {
        let textures = [picture("Tint", &[[8, 28, 24, 42], [255, 128, 0, 255]]), picture("flat", &[[0, 0, 0, 156]; 9])];
        let lamp = "standard_vehicle_emissive_layer";
        let used = [(WINDOW, "tint"), (lamp, "tint"), (WINDOW, "Tint"), (WINDOW, "flat"), (LAYER, "tint")];
        let mut shaders = used.map(|(m, p)| shader(m, p));
        let run = |shaders: &mut [Shader], textures: &[Texture]| {
            convert_glass_pictures(shaders, textures, "car", &mut Default::default()).unwrap()
        };
        let made = run(&mut shaders, &textures);
        let copies = ["tint_rvc_glass", "tint", "tint_rvc_glass", "flat_rvc_glass", "tint_rvc_layer"];
        assert_eq!(shaders.each_ref().map(bound), copies);
        assert_eq!(source_name("tint_rvc_glass"), "tint");
        assert_eq!(made.len(), 3);
        assert_eq!(made[2].mips[0], [[8, 28, 24, 106], [255, 128, 0, 255]].concat());
        assert_eq!(made[0].mips[0], [[1, 3, 2, 106], [255, 55, 0, 255]].concat());
        assert_eq!((made[1].width, made[1].mips[0].as_slice()), (FLAT, [0, 0, 0, 186].repeat(16).as_slice()));
        // Glass that is converted already stays.
        assert!(run(&mut shaders, &[&textures[..], &made].concat()).is_empty());
    }

    #[test]
    fn layers_keep_their_colours_and_the_format_of_large_pictures() -> Result<(), String> {
        const BC2_UNORM: i64 = 74;
        const BC3_UNORM: i64 = 77;
        // Two opacities, then 16 picks of 3 bits: every mix of them, and in the second order also clear and opaque.
        let picks = 0o7654321076543210u64.to_le_bytes();
        for [a, b] in [[200, 40], [40, 200], [44, 42], [3, 0], [255, 255], [255, 0], [0, 255]] {
            let block = [&[a, b], &picks[..6], &[0xe0, 0x07, 0x1f, 0x00, 0x1b, 0, 0, 0]].concat();
            let large = Texture { width: 4, height: 4, dxgi_format: BC3_UNORM, ..picture("large", &[]) };
            let large = Texture { mips: vec![block].into(), ..large };
            let copy = layer(&large)?;
            let copy = copy.as_ref().unwrap_or(&large);
            assert_eq!(copy.dxgi_format, BC3_UNORM);
            let pixels = |t: &Texture| decode_rgba(&t.mips[0], 4, 4, BC3_UNORM).unwrap().data;
            for (old, new) in pixels(&large).chunks(4).zip(pixels(copy).chunks(4)) {
                assert_eq!(old[..3], new[..3]);
                assert!(new[3].abs_diff(opacity(old[3])) <= NOISE, "{a} {b}: {old:?} {new:?}");
                // Holes would reflect otherwise.
                assert_eq!(new[3] == 0, old[3] <= SWITCHED_OFF);
            }
        }
        let bc2 = Texture { width: 4, height: 4, dxgi_format: BC2_UNORM, ..picture("bc2", &[]) };
        let bc2 = Texture { mips: vec![[0xf0, 0x81, 0, 0, 0, 0, 0, 0].repeat(2)].into(), ..bc2 };
        let copy = layer(&bc2)?.ok_or("no copy")?;
        assert_eq!((copy.dxgi_format, &copy.mips[0][..3]), (BC2_UNORM, [0xf0, 0xa5, 0].as_slice()));
        // Holes and solid parts look the same in both games.
        assert!(layer(&picture("stencil", &[[9, 9, 9, 0], [9, 9, 9, 255]]))?.is_none());
        Ok(())
    }

    #[test]
    fn pictures_nobody_ships_are_made() {
        let missing = ["Vehicle_Generic_Glasswindows2", "forgotten", NO_PICTURE];
        let mut shaders = missing.map(|name| {
            let mat = ShaderRegistry::load().unwrap().instantiate(WINDOW, Some(1)).unwrap();
            let mut shader = Shader { material: Some(Box::new(mat)), ..Default::default() };
            shader.extras.set(MISSING_PICTURE, name);
            shader
        });
        let made = convert_glass_pictures(&mut shaders, &[], "car", &mut Default::default()).unwrap();
        assert_eq!(shaders.each_ref().map(bound), missing.map(|n| format!("{}_rvc_glass", n.to_lowercase())));
        assert!(made[0].width > FLAT && made[0].mips.len() > 1);
        let clear = converted_pixel(shared_windows::CLEAR);
        assert!(made[1..].iter().all(|t| t.width == FLAT && t.mips[0][..4] == clear));
        // The middle of the windscreen on the shared picture is just as clear.
        let (w, h) = (made[0].width as usize, made[0].height as usize);
        assert_eq!(made[0].mips[0][4 * (h / 5 * w + w / 2)..][..4], clear);
    }
}
