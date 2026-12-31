//! A base-colour/metallic pair on a body-sized lamp draw needs a different
//! finish from a native specular map. Keep the original bindings for other draws.
use super::*;

fn rgb(code: u16) -> [u16; 3] {
    [
        (code >> 11) * 255 / 31,
        (code >> 5 & 63) * 255 / 63,
        (code & 31) * 255 / 31,
    ]
}

// Only approximate the gallery's cool reflection if the dark metal already
// leans blue. Avoid adding a colour cast to neutral or warm vehicle skins.
fn cool_metal(base: &Texture, mask: &Texture) -> bool {
    let mut total = [0i64; 3];
    let mut n = 0;
    let Some(data) = base.mips.first() else {
        return false;
    };
    for (i, block) in data.chunks_exact(16).enumerate() {
        if metal_at(mask, base, i, 0) < 0.7 {
            continue;
        }
        for pair in block[8..12].chunks_exact(2) {
            let [r, g, b] = rgb(u16::from_le_bytes([pair[0], pair[1]]));
            let peak = r.max(g).max(b);
            if (8..84).contains(&peak) && peak - r.min(g).min(b) <= 24 {
                total[0] += i64::from(r);
                total[1] += i64::from(g);
                total[2] += i64::from(b);
                n += 1;
            }
        }
    }
    let [red, green, blue] = total;
    n > data.len() as i64 / 40 && blue > red + 2 * n && blue >= green && green >= red
}

// Read the mean metallic strength of the corresponding BC3 block. Matching
// by UV lets the colour texture be larger than the metallic mask.
fn metal_at(mask: &Texture, base: &Texture, index: usize, level: usize) -> f32 {
    let grid = |t: &Texture, level: usize| {
        [t.width, t.height].map(|v| ((v as usize) >> level).max(1).div_ceil(4))
    };
    let [w, h] = grid(base, level);
    let mip = level.min(mask.mips.len() - 1);
    let [mw, mh] = grid(mask, mip);
    let x = (2 * (index % w) + 1) * mw / (2 * w);
    let y = (2 * (index / w) + 1) * mh / (2 * h);
    let start = (x + y * mw) * 16;
    let Some(block) = mask.mips[mip].get(start..start + 16) else {
        return 0.;
    };
    let a = (block[9] >> 3) as u32;
    let b = (block[11] >> 3) as u32;
    let selectors = u32::from_le_bytes(block[12..].try_into().unwrap());
    let sum: u32 = (0..16)
        .map(|i| {
            let weight = [0, 3, 1, 2][((selectors >> (2 * i)) & 3) as usize];
            (3 - weight) * a + weight * b
        })
        .sum();
    sum as f32 / (16. * 3. * 31.)
}

// BC3 always interpolates four colours. Changing only its RGB565 endpoints
// preserves the source alpha block, pixel selectors, dimensions and mip chain.
fn pearl(code: u16, metal: f32) -> u16 {
    let [r, g, b] = rgb(code);
    let peak = r.max(g).max(b);
    let span = peak - r.min(g).min(b);
    if peak >= 112 || span >= 36 || metal <= 0.5 || peak == 0 {
        return code;
    }
    let fade = |x: f32| x.clamp(0., 1.);
    let amount = fade((metal - 0.5) * 2.)
        * fade(peak as f32 / 20.)
        * fade((112 - peak) as f32 / 64.)
        * fade((36 - span) as f32 / 20.);
    // Approximate the studio sheen in the diffuse layer. The game shader
    // has one specular intensity mask and no validated RGB sheen control.
    let channel = |v: u16, tint: f32, max: f32| {
        let linear = (v as f32 / 255.).powf(2.2) + 0.12 * tint * amount;
        (linear.powf(1. / 2.2) * max).round() as u16
    };
    channel(r, 0.06, 31.) << 11 | channel(g, 0.22, 63.) << 5 | channel(b, 0.65, 31.)
}

fn bake(base: &Texture, mask: &Texture) -> Option<(Texture, Texture)> {
    if [base, mask].iter().any(|t| {
        !matches!(t.dxgi_format, 77 | 78)
            || t.mips.is_empty()
            || t.mips.len() > 32
            || !(1..=16384).contains(&t.width)
            || !(1..=16384).contains(&t.height)
            || t.mips.iter().enumerate().any(|(level, data)| {
                let blocks = |v: usize| (v >> level).max(1).div_ceil(4);
                data.len() != 16 * blocks(t.width as usize) * blocks(t.height as usize)
            })
    }) || !cool_metal(base, mask)
    {
        return None;
    }
    let mut colour = base.clone();
    colour.dxgi_format = 78; // BC3 sRGB even when the YTD marks the role DEFAULT.
    for (level, data) in colour.mips.iter_mut().enumerate() {
        for (i, block) in data.chunks_exact_mut(16).enumerate() {
            let metal = metal_at(mask, base, i, level);
            for pair in block[8..12].chunks_exact_mut(2) {
                let code = u16::from_le_bytes([pair[0], pair[1]]);
                pair.copy_from_slice(&pearl(code, metal).to_le_bytes());
            }
        }
    }
    let mut spec = mask.clone();
    spec.dxgi_format = 77; // Linear intensity and smoothness, like the finish swatches.
    for block in spec.mips.iter_mut().flat_map(|m| m.chunks_exact_mut(16)) {
        for pair in block[8..12].chunks_exact_mut(2) {
            let metal = (pair[1] >> 3) as f32 / 31.;
            let intensity = (0.55 * metal * 31.).round() as u16;
            let smoothness = ((0.5 + 0.28 * metal) * 63.).round() as u16;
            pair.copy_from_slice(&(intensity << 11 | smoothness << 5).to_le_bytes());
        }
    }
    Some((colour, spec))
}

pub(super) fn bind(
    mat: &mut MaterialInstance,
    namespace: &str,
    assets: &HashMap<String, Texture>,
    generated: &mut Vec<Texture>,
    source: &str,
) -> Result<Option<String>, String> {
    let Some(base) = mat
        .texture("DiffuseTex")?
        .and_then(|t| t.get("source_texture"))
        .and_then(Value::as_str)
        .and_then(|n| assets.get(&n.to_lowercase()))
    else {
        return Ok(None);
    };
    let Some((mut colour, mut spec)) = bake(base, &assets[source]) else {
        return Ok(None);
    };
    let register = |tex: &mut Texture, role: &str| -> Result<String, String> {
        let name = format!("rvc_{role}_{:08x}", joaat(source));
        let hash = joaat(&name) as i64;
        let key = name_hash(&format!("{namespace}/{name}").to_lowercase());
        if assets.contains_key(&name)
            || assets
                .values()
                .chain(generated.iter())
                .any(|t| t.name_hash == Some(hash) || t.key64 == Some(key))
        {
            return Err(format!("Generated body texture conflicts with {name}"));
        }
        tex.name = Some(name.clone());
        tex.name_hash = Some(hash);
        tex.key64 = Some(key);
        Ok(name)
    };
    let diffuse = register(&mut colour, "pearl")?;
    let binding = register(&mut spec, "spec")?;
    mat.set_texture(
        "DiffuseTex",
        Some(&format!("{:016X}", colour.key64.unwrap())),
        "body colour with cool sheen",
        colour.name_hash,
    )?;
    let slot = mat
        .schema
        .param("DiffuseTex")?
        .slot
        .ok_or("Missing body texture slot")? as usize;
    mat.textures[slot]
        .as_mut()
        .ok_or("Unbound body texture")?
        .set("source_texture", diffuse);
    generated.extend([colour, spec]);
    Ok(Some(binding))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bc3(code: u16) -> Vec<u8> {
        let mut block = vec![0x55; 16];
        block[8..12].copy_from_slice(&code.to_le_bytes().repeat(2));
        block
    }

    fn texture(codes: &[u16]) -> Texture {
        Texture {
            width: 4 * codes.len() as i64,
            height: 4,
            depth: 1,
            dimension: 2,
            dxgi_format: 77,
            mip_count: 1,
            mips: vec![codes.iter().copied().flat_map(bc3).collect()].into(),
            name: None,
            name_hash: None,
            key64: None,
            extras: Dict::new(),
        }
    }

    const COOL: u16 = (2 << 11) | (6 << 5) | 4;

    #[test]
    fn changes_only_dark_metal_and_preserves_alpha_selectors_and_mips() {
        let mut src = texture(&[COOL, 0xffff, 0xf800, COOL]);
        src.mip_count = 2;
        src.mips.push(bc3(COOL).repeat(2));
        let mask = texture(&[0xffff, 0]);
        let (base, spec) = bake(&src, &mask).unwrap();
        assert_eq!((base.dxgi_format, spec.dxgi_format), (78, 77));
        assert_eq!(&base.mips[0][16..], &src.mips[0][16..]);
        for mip in &base.mips {
            assert_eq!(&mip[..8], &[0x55; 8]);
            assert_eq!(&mip[12..16], &[0x55; 4]);
            let [r, g, b] = rgb(u16::from_le_bytes([mip[8], mip[9]]));
            assert!(b > 50 && b > g && g > r);
        }
        assert_eq!(
            rgb(u16::from_le_bytes([spec.mips[0][8], spec.mips[0][9]])),
            [139, 198, 0]
        );
        assert_eq!(src.mips[0][..16], bc3(COOL));
        assert_eq!(mask.mips[0][..16], bc3(0xffff));
    }

    #[test]
    fn neutral_warm_nonmetal_and_unsupported_maps_keep_source_bindings() {
        let metal = texture(&[0xffff]);
        for code in [0, (3 << 11) | (6 << 5) | 3, (4 << 11) | (6 << 5) | 2] {
            assert!(bake(&texture(&[code]), &metal).is_none());
        }
        let mut base = texture(&[COOL]);
        assert!(bake(&base, &texture(&[0])).is_none());
        base.dxgi_format = 71;
        assert!(bake(&base, &metal).is_none());
    }
}
