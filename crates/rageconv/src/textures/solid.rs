//! Plain pictures that GTA V cars use without shipping them.

use crate::hashes::{joaat, name_hash};
use crate::ir::Texture;

/// Name and colour. All of them are opaque.
pub const SOLID_TEXTURES: [(&str, [u8; 3]); 4] = [
    ("black", [0, 0, 0]),
    ("white", [255, 255, 255]),
    ("grey", [128, 128, 128]),
    ("gray", [128, 128, 128]),
];

/// Colour of the plain picture with this name.
pub(crate) fn solid_colour(name: &str) -> Option<[u8; 3]> {
    let known = |(n, _): &&(&str, [u8; 3])| n.eq_ignore_ascii_case(name);
    SOLID_TEXTURES.iter().find(known).map(|(_, rgb)| *rgb)
}

/// A 4x4 single-colour sRGB texture in the add-on's texture namespace.
pub fn solid_texture(model: &str, texture: &str, [r, g, b]: [u8; 3]) -> Texture {
    const BC1_SRGB: i64 = 72;
    let quantize = |v: u8, max: u16| (u16::from(v) * max + 127) / 255;
    let colour = quantize(r, 31) << 11 | quantize(g, 63) << 5 | quantize(b, 31);
    let mut block = vec![0; 8];
    block[..2].copy_from_slice(&colour.to_le_bytes());
    Texture {
        name: Some(texture.into()),
        width: 4,
        height: 4,
        mip_count: 1,
        dxgi_format: BC1_SRGB,
        depth: 1,
        dimension: 2,
        mips: vec![block].into(),
        key64: Some(name_hash(&crate::convert::pipeline::texture_key_name(
            model, texture,
        ))),
        name_hash: Some(i64::from(joaat(texture))),
        ..Default::default()
    }
}
