//! Mono XMA2 for engine grains. Four short transforms per frame, uniform
//! scale factors, no frame spanning packets. Each packet is a seek point.
use std::{f64::consts::PI, sync::OnceLock};

pub(super) const PACKET: usize = 2048;
const FRAME: usize = 512;
const PRE_ROLL: usize = FRAME - 128;
pub(super) struct Track {
    pub data: Vec<u8>,
    pub seek: Vec<u32>,
    pub samples: u32,
}

// XMA vector codewords. The high set bit marks the length and is omitted.
// Only small vectors are needed. Larger levels use the escape codes.
const VEC4: [u16; 16] = [
    57, 103, 113, 112, 111, 121, 119, 105, 102, 117, 120, 107, 109, 106, 104, 96,
];
const VEC2: [u16; 64] = [
    213, 92, 90, 107, 168, 231, 395, 569, 91, 30, 32, 48, 82, 118, 200, 332, 89, 31, 34, 52, 87,
    134, 221, 340, 108, 47, 51, 70, 111, 172, 232, 375, 167, 81, 88, 109, 143, 202, 320, 407, 230,
    117, 133, 171, 201, 265, 373, 459, 394, 199, 224, 238, 285, 372, 452, 542, 568, 322, 339, 374,
    424, 458, 642, 784,
];
const VEC1: [u16; 101] = [
    154, 67, 55, 48, 44, 41, 37, 32, 29, 26, 25, 28, 31, 34, 36, 39, 43, 47, 60, 70, 80, 85, 92,
    98, 123, 142, 153, 163, 180, 182, 186, 199, 264, 266, 286, 305, 311, 336, 339, 363, 367, 396,
    488, 490, 491, 534, 574, 575, 620, 649, 650, 675, 676, 724, 733, 748, 750, 794, 978, 1060,
    1061, 1070, 1063, 1218, 1216, 1242, 1243, 1297, 1348, 1302, 1354, 1349, 1464, 1451, 1498, 1502,
    1499, 1503, 1590, 1591, 1958, 1959, 2125, 2124, 2142, 2143, 2435, 2434, 2438, 2593, 2439, 2592,
    2606, 2607, 2710, 2900, 2711, 2901, 2930, 2931, 54,
];

#[derive(Default)]
struct Bits(Vec<u8>);
impl Bits {
    fn push(&mut self, v: usize, n: usize) {
        self.0.extend((0..n).rev().map(|i| ((v >> i) & 1) as u8));
    }
    fn code(&mut self, word: u16) {
        self.push(word as usize, word.ilog2() as usize);
    }
    fn level(&mut self, v: usize) {
        self.code(VEC1[v.min(100)]);
        if v >= 100 {
            let extra = v - 100;
            if extra < 256 {
                self.push(extra, 9);
            } else {
                self.push(0b10, 2);
                self.push(extra, 16);
            }
        }
    }
    fn pair(&mut self, x: usize, y: usize) {
        if x < 8 && y < 8 {
            self.code(VEC2[8 * x + y]);
        } else {
            self.push(1, 3);
            self.level(x);
            self.level(y);
        }
    }
    fn quad(&mut self, v: [i32; 4]) {
        let [a, b, c, d] = v.map(|x| x.unsigned_abs() as usize);
        if (a | b | c | d) <= 1 {
            self.code(VEC4[8 * a + 4 * b + 2 * c + d]);
        } else {
            self.push(0, 1);
            self.pair(a, b);
            self.pair(c, d);
        }
        for x in v {
            if x != 0 {
                self.0.push((x > 0) as u8);
            }
        }
    }
    fn frame(
        &mut self,
        co: &[f32; FRAME],
        bands: usize,
        index: usize,
        count: usize,
        end_trim: usize,
        quant: usize,
    ) {
        self.0.clear();
        self.push(0, 15); // Length filled after entropy coding.
        self.push(0x7f, 7);
        self.push(0, 8); // No dynamic range adjustment.
        if index == 0 {
            self.push(0b11, 2);
            self.push(FRAME, 10);
            self.push(0, 1);
        } else if index + 1 == count {
            self.push(0b101, 3);
            self.push(end_trim, 10);
        } else {
            self.push(0, 1);
        }
        let scale = 10f32.powf(-(quant as f32) / 20.);
        for (i, block) in co.chunks_exact(128).enumerate() {
            self.push(0b0011, 4);
            self.push(32, 6); // All 32 vectors explicitly coded.
            if quant <= 58 {
                self.push(32, 6);
                self.push(58 - quant, 5);
            } else {
                self.push(quant - 26, 6); // Signed six-bit delta from 90.
            }
            if i == 0 {
                self.push(0, 2);
                self.push((1 << bands) - 1, bands);
            } else {
                self.push(0, 1);
            } // Reuse scale factors.
            self.push(0, 1);
            for group in block.chunks_exact(4) {
                self.quad(std::array::from_fn(|j| (group[j] * scale).round() as i32));
            }
        }
        self.push(0b11, 2);
        let size = self.0.len();
        for i in 0..15 {
            self.0[i] = ((size >> (14 - i)) & 1) as u8;
        }
    }
}

// Sine-windowed MDCT, 50% overlap, with XMA's coefficient polarity.
fn transform(input: &[f32]) -> [f32; FRAME] {
    static BASIS: OnceLock<Vec<[f32; 256]>> = OnceLock::new();
    let basis = BASIS.get_or_init(|| {
        (0..128)
            .map(|k| {
                std::array::from_fn(|n| {
                    let t = n as f64 + 0.5;
                    (-(PI * t / 256.).sin() * (PI / 128. * (t + 64.) * (k as f64 + 0.5)).cos())
                        as f32
                })
            })
            .collect()
    });
    std::array::from_fn(|i| {
        let start = (i / 128) * 128;
        let window = &input[start..start + 256];
        let row = &basis[i % 128];
        let mut lanes = [0f32; 8];
        for j in (0..256).step_by(8) {
            for k in 0..8 {
                lanes[k] += row[j + k] * window[j + k];
            }
        }
        lanes.iter().sum()
    })
}

fn finish(packet: &mut [u8], frames: u32, end: usize) {
    packet[..4].copy_from_slice(&((frames << 26) | 0x100).to_be_bytes());
    // Clear the last frame's "more frames" bit. Unused bits remain set.
    packet[(end - 1) / 8] &= !(0x80 >> ((end - 1) % 8));
}

pub(super) fn encode(pcm: &[u8], rate: usize) -> Option<Track> {
    let samples = pcm.len() / 2;
    let count = (samples + PRE_ROLL).div_ceil(FRAME);
    let end_trim = count * FRAME - PRE_ROLL - samples;
    let mut input = vec![0f32; PRE_ROLL];
    input.extend(
        pcm.chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32),
    );
    input.resize(count * FRAME + 128, 0.);
    let bands = if rate <= 32000 { 15 } else { 14 };
    let mut out = Track {
        data: Vec::new(),
        seek: Vec::new(),
        samples: (count * FRAME) as u32,
    };
    let mut bits = Bits::default();
    let mut packet = [0xff; PACKET];
    let mut used = 32;
    let mut frames = 0;
    for index in 0..count {
        let co = transform(&input[index * FRAME..]);
        // Target at least four complete frames per packet, retaining finer
        // quantization for quiet passages.
        for quant in (51..=87).step_by(3) {
            bits.frame(&co, bands, index, count, end_trim, quant);
            if bits.0.len() <= (PACKET * 8 - 48) / 4 {
                break;
            }
        }
        if bits.0.len() > PACKET * 8 - 48 {
            return None;
        }
        if used + bits.0.len() > PACKET * 8 - 16 {
            finish(&mut packet, frames, used);
            out.data.extend_from_slice(&packet);
            packet.fill(0xff);
            frames = 0;
            used = 32;
        }
        if frames == 0 {
            if out.seek.len() >= u16::MAX as usize {
                return None;
            }
            out.seek.push((index * FRAME) as u32);
        }
        for &bit in &bits.0 {
            if bit == 0 {
                packet[used / 8] &= !(0x80 >> (used % 8));
            }
            used += 1;
        }
        frames += 1;
    }
    finish(&mut packet, frames, used);
    out.data.extend_from_slice(&packet);
    Some(out)
}
