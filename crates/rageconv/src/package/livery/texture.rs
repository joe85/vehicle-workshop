//! VISE DGTX v2 ADD for the 1.0.2.1 vehicle BC1-sRGB pool.
//! This layout is specific to the 2048 square, ten-level stock wrap.
//! Keep every supplied RGB block at the target resolution and below.
//! Generate missing levels from the original artwork, never the compressed output.
use super::*;
use rageconv::ir::Texture;

const TILE: usize = 65536;
const HEADER: usize = 512;
const POOL: &[u8] = br"data\ttdb\vehicles\ttdb_vehicles_loose_0_1.ttpf";
const LAST: u64 = 0xfff560641ae27aac;
const PIECES: [u32; 4] = [1, 2, 8, 32];
pub(super) const SIZE: usize = TILE * 43;
const MASK_POOL: &[u8] = br"data\ttdb\vehicles\ttdb_vehicles_loose_1_1.ttpf";

// An ADD must sort past all stock records and match the pool's shard.
pub(super) fn key(stem: &str) -> Result<u64> {
    pool_key(stem, 0)
}

pub(super) fn pool_key(stem: &str, shard: u64) -> Result<u64> {
    (0..1_000_000)
        .map(|i| h(&format!("rvc/{stem}/ink_{i}")))
        .find(|k| *k > LAST && k & 1 == shard)
        .ok_or_else(|| "No free livery texture key".into())
}

pub(super) fn address(level: usize, x: usize, y: usize) -> usize {
    // The first three mips occupy complete 128 x 64 block tiles.
    // The other seven share the first tile, in its packed mip tail.
    let (tile, x, y) = if level < 3 {
        let tile = [11, 3, 1][level] + (y / 64) * (4 >> level) + x / 128;
        (tile, x % 128, y % 64)
    } else {
        let (tx, ty) = [(64, 0), (0, 32), (32, 0), (0, 16), (16, 0), (8, 8), (0, 12)][level - 3];
        (0, x + tx, y + ty)
    };
    let mut at = tile * TILE;
    for (axis, bits) in [
        (x, &[3, 5, 6, 9, 11, 13, 15][..]),
        (y, &[4, 7, 8, 10, 12, 14][..]),
    ] {
        for (i, bit) in bits.iter().enumerate() {
            at |= ((axis >> i) & 1) << bit;
        }
    }
    at
}

pub(crate) fn opaque_bc3(block: &[u8]) -> bool {
    // BC3 uses an explicit 255 entry at selector 7 when a0 <= a1.
    // Endpoints alone say nothing about which alpha values are used.
    let (a, b) = (block[0], block[1]);
    let selectors = q(block, 0) >> 16;
    if selectors == 0 {
        return a == 255;
    }
    if selectors == (1 << 48) - 1 {
        return a <= b;
    }
    (0..16).all(|i| match (selectors >> (3 * i)) & 7 {
        0 => a == 255,
        1 => b == 255,
        2..=5 => a == 255 && b == 255,
        7 => a <= b,
        _ => false,
    })
}

fn opaque_rgb(block: &[u8]) -> Result<[u8; 8]> {
    // BC3 always uses four colour entries. BC1 uses three if c0 <= c1.
    // Swap the endpoints and remap 0 <-> 1, 2 <-> 3 in that case.
    if !opaque_bc3(block) {
        return Err(
            "Selectable wrap requires opaque DXT5. Use the original finish for decals".into(),
        );
    }
    let mut rgb: [u8; 8] = block[8..].try_into()?;
    match u16at(&rgb, 0).cmp(&u16at(&rgb, 2)) {
        std::cmp::Ordering::Less => {
            rgb.swap(0, 2);
            rgb.swap(1, 3);
            for v in &mut rgb[4..] {
                *v ^= 0x55;
            }
        }
        std::cmp::Ordering::Equal => rgb[4..].fill(0),
        _ => {}
    }
    Ok(rgb)
}

fn opaque_bc1(block: &[u8]) -> bool {
    u16at(block, 0) > u16at(block, 2) || block[4..].iter().all(|x| (x & (x >> 1) & 0x55) == 0)
}

pub(crate) fn supported(tex: &Texture) -> bool {
    let (bytes, opaque): (usize, fn(&[u8]) -> bool) = match tex.dxgi_format {
        77 | 78 => (16, opaque_bc3),
        71 | 72 => (8, opaque_bc1),
        _ => return false,
    };
    tex.width == tex.height
        && matches!(tex.width, 512 | 1024 | 2048 | 4096)
        && !tex.mips.is_empty()
        && tex.mips.len() <= tex.width.ilog2() as usize + 1
        && tex.mips.iter().enumerate().all(|(i, level)| {
            let side = (tex.width as usize >> (i + 2)).max(1);
            level.len() == side * side * bytes && level.chunks_exact(bytes).all(opaque)
        })
}

pub(super) fn encode(tex: &Texture) -> Result<Vec<u8>> {
    if !supported(tex) {
        return Err("Native wrap needs an opaque square BC1 or BC3 sign from 512 to 4096 pixels in powers of two".into());
    }
    let mut data = vec![0; SIZE];
    let bytes = if matches!(tex.dxgi_format, 71 | 72) {
        8
    } else {
        16
    };
    let mut image = None;
    for i in 0..10 {
        let size = 2048usize >> i;
        let source = (tex.width.ilog2() as usize).checked_sub(size.ilog2() as usize);
        let width = size / 4;
        if let Some(level) = source.and_then(|j| tex.mips.get(j)) {
            for (p, block) in level.chunks_exact(bytes).enumerate() {
                let at = address(i, p % width, p / width);
                if bytes == 8 {
                    data[at..at + 8].copy_from_slice(block);
                } else {
                    data[at..at + 8].copy_from_slice(&opaque_rgb(block)?);
                }
            }
            image = None;
        } else {
            let index = if size > tex.width as usize {
                0
            } else {
                tex.mips.len() - 1
            };
            let from = (tex.width as usize) >> index;
            let (original, side) = match image.take() {
                Some(pair) => pair,
                None => (
                    rageconv::textures::decode::decode_rgba(
                        &tex.mips[index],
                        from,
                        from,
                        tex.dxgi_format,
                    )
                    .map_err(|e| e.to_string())?
                    .data,
                    from,
                ),
            };
            // Magnification repeats texels. Smaller levels use a linear-light box filter.
            let rgba = mips::resize(original, side, size);
            for y in 0..width {
                for x in 0..width {
                    let at = address(i, x, y);
                    data[at..at + 8].copy_from_slice(&mips::block(&rgba, size, x, y));
                }
            }
            image = Some((rgba, size));
        }
    }
    Ok(data)
}

// Only the tiled colour bytes come from the package. The installer owns
// the ADD header, destination pool, record geometry and chunk boundaries.
pub(super) fn stream(key: u64, pixels: &[u8]) -> Result<Vec<u8>> {
    let (pool, format, scale) = if key & 1 == 0 {
        (POOL, 0x0020024371ffc7ff, 1)
    } else {
        (MASK_POOL, 0x0020031371ffc7ff, 2)
    };
    if pixels.len() != SIZE * scale || key <= LAST {
        return Err("Invalid native wrap data".into());
    }
    let mut out = vec![0; HEADER];
    out[..4].copy_from_slice(b"DGTX");
    put(&mut out, 4, 2);
    put(&mut out, 8, 2);
    put(&mut out, 12, TILE as u32);
    set(&mut out, 16, key);
    // BC1-sRGB colour or BC7 coverage, 2048 square, 10 levels.
    set(&mut out, 24, format);
    put(&mut out, 40, pixels.len() as u32);
    put(&mut out, 44, PIECES.len() as u32);
    for (i, n) in PIECES.iter().enumerate() {
        put(&mut out, 48 + 4 * i, *n * (TILE * scale) as u32);
    }
    out[176..178].copy_from_slice(&(pool.len() as u16).to_le_bytes());
    out[178..178 + pool.len()].copy_from_slice(pool);
    out.extend_from_slice(pixels);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_tile_or_mip_aliases() {
        let mut seen = vec![false; SIZE / 8];
        for i in 0..10 {
            for y in 0..512 >> i {
                for x in 0..512 >> i {
                    let p = address(i, x, y);
                    assert_eq!(p % 8, 0);
                    assert!(!std::mem::replace(&mut seen[p / 8], true));
                }
            }
        }
        assert_eq!(address(0, 0, 0), 720896);
        assert_eq!(address(9, 0, 0), 1280);
    }
    #[test]
    fn preserve_four_colour_bc3_and_reject_alpha() {
        let mut b = [
            255, 255, 0, 0, 0, 0, 0, 0, 1, 0, 2, 0, 0xe4, 0xe4, 0xe4, 0xe4,
        ];
        assert_eq!(
            opaque_rgb(&b).unwrap(),
            [2, 0, 1, 0, 0xb1, 0xb1, 0xb1, 0xb1]
        );
        b[8] = 2;
        assert_eq!(&opaque_rgb(&b).unwrap()[4..], &[0; 4]);
        b[0] = 0;
        assert!(opaque_rgb(&b).is_err());
    }

    #[test]
    fn only_referenced_alpha_codes_matter() {
        let mut block = [255; 16];
        block[..2].copy_from_slice(&[0, 5]); // explicit opaque selector throughout
        assert!(opaque_bc3(&block));
        block[2] &= !1; // first texel is now explicit zero
        assert!(!opaque_bc3(&block));
        block.fill(0);
        block[0] = 255;
        assert!(opaque_bc3(&block));
        block[2] = 2;
        assert!(!opaque_bc3(&block));
        assert!(!opaque_bc1(&[0, 0, 1, 0, 0, 3, 0, 0]));
        assert!(opaque_bc1(&[1, 0, 0, 0, 0, 3, 0, 0]));
    }

    #[test]
    fn a_single_colour_level_fills_the_whole_native_chain() -> Result<()> {
        let mut block = [255; 16];
        block[..2].copy_from_slice(&[0, 5]);
        block[8..].copy_from_slice(&[0, 248, 0, 0, 0, 0, 0, 0]);
        let mut tex = Texture {
            width: 2048,
            height: 2048,
            dxgi_format: 77,
            mip_count: 1,
            mips: vec![block.repeat(512 * 512)].into(),
            ..Default::default()
        };
        let result = encode(&tex)?;
        for i in 0..10 {
            let end = (512 >> i) - 1;
            let at = address(i, end, end);
            assert_eq!(u16at(&result, at), 0xf800);
            assert!(opaque_bc1(&result[at..at + 8]));
        }
        assert_eq!(&result[address(0, 0, 0)..][..8], &block[8..]);
        tex.mips[0][2] = 0;
        assert!(!supported(&tex));
        Ok(())
    }
}
