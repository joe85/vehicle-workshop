//! Missing full-colour wrap levels. Average uncompressed source pixels
//! in linear light and quantize each level separately to opaque BC1.
pub(super) fn resize(mut pixels: Vec<u8>, mut side: usize, target: usize) -> Vec<u8> {
    if target > side {
        let scale = target / side;
        let mut out = vec![255; target * target * 4];
        for (p, dst) in out.chunks_exact_mut(4).enumerate() {
            let i = ((p / target / scale) * side + (p % target) / scale) * 4;
            dst.copy_from_slice(&pixels[i..i + 4]);
        }
        return out;
    }
    let linear: [f32; 256] = std::array::from_fn(|v| {
        let c = v as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    });
    while side > target {
        let mut out = vec![255; side * side];
        for (i, dst) in out.chunks_exact_mut(4).enumerate() {
            let p = 8 * ((i / (side / 2)) * side + i % (side / 2));
            let offsets = [p, p + 4, p + side * 4, p + side * 4 + 4];
            let alpha = offsets.map(|at| pixels[at + 3] as u32);
            let coverage = alpha.iter().sum::<u32>();
            dst[3] = ((coverage + 2) / 4) as u8;
            if coverage == 0 {
                dst.fill(0);
                continue;
            }
            for c in 0..3 {
                let read = |i: usize| linear[pixels[offsets[i] + c] as usize] * alpha[i] as f32;
                let v = (read(0) + read(1) + read(2) + read(3)) / coverage as f32;
                let s = if v <= 0.0031308 {
                    12.92 * v
                } else {
                    1.055 * v.powf(1.0 / 2.4) - 0.055
                };
                dst[c] = (s * 255.).round() as u8;
            }
        }
        pixels = out;
        side /= 2;
    }
    pixels
}

type Rgb = [i32; 3];
fn rgb565([r, g, b]: Rgb) -> u16 {
    (((r * 31 + 127) / 255) << 11 | ((g * 63 + 127) / 255) << 5 | (b * 31 + 127) / 255) as u16
}
fn expand(v: u16) -> Rgb {
    let c = v as i32;
    let five = |x: i32| x << 3 | x >> 2;
    let g = c >> 5 & 63;
    [five(c >> 11), g << 2 | g >> 4, five(c & 31)]
}
fn distance(a: Rgb, b: Rgb) -> i32 {
    (0..3).map(|i| (a[i] - b[i]).pow(2)).sum()
}

pub(super) fn block(rgba: &[u8], side: usize, x: usize, y: usize) -> [u8; 8] {
    let mut pixels: [Rgb; 16] = std::array::from_fn(|i| {
        let at = ((y * 4 + i / 4) * side + x * 4 + i % 4) * 4;
        std::array::from_fn(|c| rgba[at + c] as i32)
    });
    // Don't fit a transparent background into the colour palette.
    let alpha = |i: usize| rgba[((y * 4 + i / 4) * side + x * 4 + i % 4) * 4 + 3];
    let Some(first) = (0..16).find(|&i| alpha(i) != 0) else {
        return [0; 8];
    };
    for i in 0..16 {
        if alpha(i) == 0 {
            pixels[i] = pixels[first];
        }
    }
    // Choose real endpoints along the largest colour separation. A channel
    // bounding box can turn red and blue lettering into a purple gradient.
    let mut ends = [pixels[0]; 2];
    let mut longest = 0;
    if !pixels.iter().all(|p| p == &pixels[0]) {
        for (i, &a) in pixels.iter().enumerate() {
            for &b in &pixels[..i] {
                let d = distance(a, b);
                if d > longest {
                    longest = d;
                    ends = [a, b];
                }
            }
        }
    }
    let mut words = ends.map(rgb565);
    words.sort_unstable_by(|a, b| b.cmp(a));
    let mut out = [0; 8];
    out[..2].copy_from_slice(&words[0].to_le_bytes());
    out[2..4].copy_from_slice(&words[1].to_le_bytes());
    if words[0] == words[1] {
        return out;
    }
    let [a, b] = words.map(expand);
    let mix = |s: Rgb, t: Rgb| std::array::from_fn(|c| (2 * s[c] + t[c]) / 3);
    let colors = [a, b, mix(a, b), mix(b, a)];
    for (i, p) in pixels.into_iter().enumerate() {
        let index = (0..4).min_by_key(|&j| distance(p, colors[j])).unwrap();
        out[4 + i / 4] |= (index as u8) << (2 * (i % 4));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn half_black_and_half_white_mix_in_linear_light() {
        let pixels = [0, 0, 0, 255, 255, 255, 255, 255].repeat(2);
        assert_eq!(resize(pixels, 2, 1), [188, 188, 188, 255]);
    }
    #[test]
    fn opposite_colours_survive_an_opaque_block() {
        let pixels = [255, 0, 0, 255, 0, 0, 255, 255].repeat(8);
        let raw = block(&pixels, 4, 0, 0);
        let decoded = rageconv::textures::decode::decode_rgba(&raw, 4, 4, 71).unwrap();
        assert_eq!(decoded.data, pixels);
    }
}
