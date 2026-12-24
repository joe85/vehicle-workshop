//! Paint and brightness of converted rims.
//!
//! The native rim material does not draw a colour texture. Each vertex names a paint, and the blue channel of
//! the finish map scales how bright that paint is. A part with its own colour therefore gets chrome, darkened
//! by the brightness of its GTA V texture. Hues are lost.
use super::*;
use rageconv::{
    convert::pipeline::texture_key_name,
    ir::{Shader, Texture, VertexData},
    textures::{decode::decode_rgba, formats::mip_dims},
    value::NdArray,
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
}

impl RimPaint {
    pub fn of(shader: &Shader) -> Self {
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
        }
    }
    /// Chrome under a light grey GTA V texture should come out as bright silver, not half dark.
    fn gain(self) -> f32 {
        match self {
            Self::Wheel => 1.,
            Self::Chrome => 2.,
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
        let source = colour.name.as_deref().unwrap_or_default();
        let name = format!("{source}_{self:?}").to_lowercase();
        let brightness: Vec<u8> = (0..=u8::MAX)
            .map(|v| ((linear(v) * self.gain()).clamp(BLACK, 1.) * 255.).round() as u8)
            .collect();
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
                    blocks.extend(bc7_block(std::array::from_fn(|i| at(x + i % 4, y + i / 4))));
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
            mips,
            key64: Some(h(&texture_key_name(model, &name))),
            name_hash: Some(i64::from(j(&name))),
            name: Some(name),
            ..Default::default()
        })
    }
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
fn bc7_block(blue: [u8; 16]) -> [u8; 16] {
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
        METALLIC,
        METALLIC,
        ROUGHNESS,
        ROUGHNESS,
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
        let pixels = decode_rgba(&bc7_block(blue), 4, 4, BC7_UNORM).unwrap().data;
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
        mips: vec![grey(128, 16), grey(0, 4), grey(255, 2)],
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
