//! Native layout coverage. The red channel selects base paint (128) or
//! full-colour artwork (254). Blue selects the paint channel for the shop.
use super::*;
use rageconv::{
    ir::Texture,
    textures::{decode::decode_rgba, tiling},
};

pub(crate) fn supported(tex: &Texture) -> bool {
    if texture::supported(tex) {
        return true;
    }
    let Some(top) = decal_source(tex) else {
        return false;
    };
    // A blank variant corresponds to the shop's existing Remove action.
    // BC3 has two endpoints and a 3-bit selector per pixel. Avoid
    // allocating a decoded image just to populate Workshop's menu.
    top.chunks_exact(16).any(|block| {
        let (a, b) = (block[0] as u32, block[1] as u32);
        let codes = q(block, 0) >> 16;
        if codes == 0 {
            return a != 0;
        }
        let n = if a > b { 7 } else { 5 };
        (0..16).any(|i| match ((codes >> (i * 3)) & 7) as u32 {
            0 => a != 0,
            1 => b != 0,
            6 if a <= b => false,
            7 if a <= b => true,
            k => (n + 1 - k) * a + (k - 1) * b >= n,
        })
    })
}

fn decal_source(tex: &Texture) -> Option<&[u8]> {
    let side = tex.width as usize;
    if !matches!(tex.dxgi_format, 77 | 78)
        || tex.width != tex.height
        || !matches!(side, 512 | 1024 | 2048 | 4096)
    {
        return None;
    }
    tex.mips
        .first()
        .filter(|m| m.len() == side * side)
        .map(Vec::as_slice)
}

#[derive(PartialEq)]
pub(super) struct Encoded {
    pub pixels: Vec<u8>,
    pub tintable: bool,
}

// A black stencil matches the first (black) swatch. Count only visible
// pixels, allowing for isolated BC3 edge artefacts. Keep coloured ink and
// opaque wraps in the full-colour path, even if their background is black.
fn stencil(rgba: &[u8]) -> bool {
    let mut visible = 0;
    let mut other = 0;
    let mut clear = false;
    for p in rgba.chunks_exact(4) {
        if p[3] == 0 {
            clear = true;
            continue;
        }
        visible += 1;
        if p[..3] != [0, 0, 0] {
            other += 1;
        }
    }
    clear && visible > 0 && other <= visible / 1000
}

pub(super) fn encode(tex: &Texture) -> Result<Option<Encoded>> {
    if texture::supported(tex) {
        return Ok(Some(Encoded {
            pixels: texture::encode(tex)?,
            tintable: false,
        }));
    }
    let mut side = tex.width as usize;
    let Some(top) = decal_source(tex) else {
        return Ok(None);
    };
    let mut rgba = decode_rgba(top, side, side, tex.dxgi_format)
        .map_err(|e| e.to_string())?
        .data;
    if !rgba.chunks_exact(4).any(|p| p[3] != 0) {
        return Ok(None); // blank means no livery
    }
    let tintable = stencil(&rgba);
    let mut pixels = vec![0; 3 * texture::SIZE];
    let (rgb, coverage) = pixels.split_at_mut(texture::SIZE);
    let tile = tiling::tile_of(16, true);
    // 64, 16, 4 and 1 full tiles, then the packed tail.
    for level in 0..10 {
        let size = 2048 >> level;
        rgba = mips::resize(rgba, side, size);
        side = size;
        let width = side / 4;
        let mut blocks = Vec::with_capacity(width * width * 16);
        for y in 0..width {
            for x in 0..width {
                let at = texture::address(level, x, y);
                rgb[at..at + 8].copy_from_slice(&mips::block(&rgba, side, x, y));
                let alpha =
                    std::array::from_fn(|i| rgba[((4 * y + i / 4) * side + 4 * x + i % 4) * 4 + 3]);
                blocks.extend(block(alpha, tintable));
            }
        }
        let at = if level < 4 {
            [22, 6, 2, 1][level] * tile.bytes()
        } else {
            tile.slots[level - 4]
        };
        tiling::place(coverage, at, width as i64, width as i64, &blocks, &tile)?;
    }
    Ok(Some(Encoded { pixels, tintable }))
}

// BC7 mode 6. Texel zero is the three-bit anchor,
// so reverse the endpoints if its selector would require four bits.
fn block(alpha: [u8; 16], tintable: bool) -> [u8; 16] {
    let flip = alpha[0] >= 128;
    let (a, b) = if flip { (127u128, 64u128) } else { (64, 127) };
    // Native channel centres 8 and 24. Keep the ordinary red coverage
    // intact so spawn and Restore Original Paint still use the source RGB.
    let ink = if tintable { 12u128 } else { 4 };
    let (blue_a, blue_b) = if flip { (ink, 4) } else { (4, ink) };
    let mut bits = 0x40
        | (a << 7)
        | (b << 14)
        | (64 << 21)
        | (64 << 28)
        | (blue_a << 35)
        | (blue_b << 42)
        | (127 << 49)
        | (127 << 56);
    for (i, v) in alpha.into_iter().enumerate() {
        let idx = (v as u128 * 15 + 127) / 255;
        bits |= (if flip { 15 - idx } else { idx }) << (if i == 0 { 65 } else { 64 + i * 4 });
    }
    bits.to_le_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn blank_is_removal_and_partial_alpha_is_a_design() {
        let mut t = Texture {
            width: 512,
            height: 512,
            dxgi_format: 77,
            mip_count: 1,
            mips: vec![vec![0; 512 * 512]].into(),
            ..Default::default()
        };
        assert!(!supported(&t));
        t.mips[0][2] = 6;
        assert!(!supported(&t));
        t.mips[0][2] = 7;
        assert!(supported(&t));
    }
    #[test]
    fn paint_and_ink_match_native_channels_in_either_order() -> Result<()> {
        for first in [0, 255] {
            let alpha = std::array::from_fn(|i| if i % 2 == 0 { first } else { 255 - first });
            let raw = decode_rgba(&block(alpha, false), 4, 4, 98)
                .map_err(|e| e.to_string())?
                .data;
            for (p, a) in raw.chunks_exact(4).zip(alpha) {
                assert_eq!(p, [if a == 0 { 128 } else { 254 }, 128, 8, 254]);
            }
            let raw = decode_rgba(&block(alpha, true), 4, 4, 98)
                .map_err(|e| e.to_string())?
                .data;
            for (p, a) in raw.chunks_exact(4).zip(alpha) {
                assert_eq!(
                    p,
                    if a == 0 {
                        [128, 128, 8, 254]
                    } else {
                        [254, 128, 24, 254]
                    }
                );
            }
        }
        Ok(())
    }
    #[test]
    fn only_black_stencils_use_the_swatch_as_ink() {
        assert!(stencil(&[255, 255, 255, 0, 0, 0, 0, 255]));
        assert!(!stencil(&[0, 0, 0, 255, 0, 0, 0, 255]));
        assert!(!stencil(&[0, 0, 0, 0, 255, 255, 255, 255]));
        assert!(!stencil(&[0, 0, 0, 0, 0, 0, 0, 255, 255, 0, 0, 255]));
        assert!(!stencil(&[0, 0, 0, 0]));
    }
}
