//! Native equivalent of tools/delorean/flight_audio.py for the three
//! checksum-verified PCM clips. No recordings ship with the converter.
const RATE: usize = 48000;
const N: usize = 16 * RATE;
// Butterworth SOS coefficients and steady-state initial conditions at 48 kHz.
// The three bandpasses use 90–2600, 48–260 and 90–4600 Hz. Envelope LP is 3 Hz.
const HOVER: &[[f64; 7]] = &[
    [
        0.0032748783536603906,
        0.006549756707320781,
        0.0032748783536603906,
        -1.6341041245022732,
        0.7303835292647435,
        0.13278239627282074,
        -0.09609911407017133,
    ],
    [
        1.0,
        0.0,
        -1.0,
        -1.7121302583711127,
        0.7155997462156307,
        -0.13605727462648218,
        -0.13605727462648043,
    ],
    [
        1.0,
        -2.0,
        1.0,
        -1.9885840405082442,
        0.9887264347950435,
        -0.0,
        0.0,
    ],
];
const IDLE: &[[f64; 7]] = &[
    [
        2.5987513472239113e-06,
        5.1975026944478225e-06,
        2.5987513472239113e-06,
        -1.9724163897968296,
        0.9726273142961755,
        0.04928046424574054,
        -0.04793145445179948,
    ],
    [
        1.0,
        0.0,
        -1.0,
        -1.976193233481005,
        0.9772267458831458,
        -0.04928306299710124,
        -0.04928306299709801,
    ],
    [
        1.0,
        -2.0,
        1.0,
        -1.9952550664740465,
        0.9952987020631294,
        -0.0,
        0.0,
    ],
];
const JET: &[[f64; 7]] = &[
    [
        0.015436215379536555,
        0.03087243075907311,
        0.015436215379536555,
        -1.299300799539267,
        0.5710977590538554,
        0.21173653014498472,
        -0.1143016305076293,
    ],
    [
        1.0,
        0.0,
        -1.0,
        -1.528069816710934,
        0.5336699400195825,
        -0.22717274552451697,
        -0.22717274552452354,
    ],
    [
        1.0,
        -2.0,
        1.0,
        -1.988380917285378,
        0.9885214253229425,
        -0.0,
        0.0,
    ],
];
const ENV: &[[f64; 7]] = &[[
    3.854243922498039e-08,
    7.708487844996078e-08,
    3.854243922498039e-08,
    -1.9994446396469983,
    0.9994447938167552,
    0.9999999607317062,
    -0.9994447545488644,
]];

fn filter(samples: &[f64], sections: &[[f64; 7]]) -> Vec<f64> {
    let pad = 3 * (2 * sections.len() + 1);
    let last = samples.len() - 1;
    let mut y: Vec<_> = (1..=pad)
        .rev()
        .map(|i| 2. * samples[0] - samples[i])
        .chain(samples.iter().copied())
        .chain((1..=pad).map(|i| 2. * samples[last] - samples[last - i]))
        .collect();
    for _ in 0..2 {
        let start = y[0];
        for &[b0, b1, b2, a1, a2, z0, z1] in sections {
            let (mut u, mut v) = (z0 * start, z1 * start);
            for sample in &mut y {
                let x = *sample;
                *sample = b0 * x + u;
                u = b1 * x - a1 * *sample + v;
                v = b2 * x - a2 * *sample;
            }
        }
        y.reverse();
    }
    y[pad..pad + samples.len()].to_vec()
}

// Inputs have already passed the whole-pack digest check.
fn clip(data: &[u8], start: usize, end: usize, sos: &[[f64; 7]]) -> Vec<f64> {
    let channels = u16::from_le_bytes(data[22..24].try_into().unwrap()) as usize;
    let offset = data.windows(4).position(|w| w == b"data").unwrap() + 8;
    let mono: Vec<f64> = data[offset..]
        .chunks_exact(2 * channels)
        .skip(start)
        .take(end - start)
        .map(|frame| {
            frame
                .chunks_exact(2)
                .map(|s| i16::from_le_bytes([s[0], s[1]]) as f64)
                .sum::<f64>()
                / (channels as f64 * 32768.)
        })
        .collect();
    filter(&mono, sos)
}

// Match the prototype's PCG64 sequence (seed 88).
struct Grains(u128);
impl Grains {
    fn range(&mut self, min: f64, max: f64) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(47026247687942121848144207491837523525)
            .wrapping_add(261875033466386648504942444682224995647);
        let x = ((self.0 >> 64) as u64 ^ self.0 as u64).rotate_right((self.0 >> 122) as u32);
        min + (max - min) * ((x >> 11) as f64 / 9007199254740992.)
    }
    fn sustain(&mut self, src: &[f64], pitch: f64) -> Vec<f64> {
        let mut y = vec![0.; N + 2 * RATE];
        for offset in (0..N + RATE).step_by(RATE / 10) {
            let step = pitch * self.range(0.965, 1.035);
            let len = (RATE as f64 * self.range(0.37, 0.59)) as usize;
            let start = self.range(0., src.len() as f64 - len as f64 * step);
            for i in 0..len {
                let at = start + step * i as f64;
                let j = at as usize;
                let sample = src[j] + (src[(j + 1).min(src.len() - 1)] - src[j]) * at.fract();
                y[offset + i] += sample
                    * (0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / (len - 1) as f64).cos());
            }
        }
        let y = &y[RATE..RATE + N];
        let mean = y.iter().sum::<f64>() / N as f64;
        let std = (y.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / N as f64).sqrt();
        y.iter().map(|x| x / std).collect()
    }
}

fn wav(mut a: Vec<f64>, gain: f64, b: Vec<f64>) -> Vec<u8> {
    for (x, y) in a.iter_mut().zip(b) {
        *x += y * gain
    }
    let env = filter(&a.iter().map(|x| x * x).collect::<Vec<_>>(), ENV);
    let mut out = b"RIFF".to_vec();
    out.extend(((36 + 2 * N) as u32).to_le_bytes());
    out.extend(b"WAVEfmt ");
    for word in [16u32, 0x10001, RATE as u32, 2 * RATE as u32, 0x100002] {
        out.extend(word.to_le_bytes())
    }
    out.extend(b"data");
    out.extend(((2 * N) as u32).to_le_bytes());
    for (i, x) in a.iter().enumerate() {
        let ramp = (i.min(N - 1 - i) as f64 / (RATE / 50 - 1) as f64).min(1.);
        let value = 0.79 * (0.17 * x / env[i].max(0.2).sqrt()).tanh() * ramp;
        out.extend(((value * 32768.).floor() as i16).to_le_bytes());
    }
    out
}

pub(super) fn layers(hover: &[u8], idle: &[u8], boost: &[u8]) -> [Vec<u8>; 2] {
    let mut rng = Grains(49966015587289179522078082027661673565);
    let hover = clip(hover, 8640, 66240, HOVER);
    let idle = clip(idle, 2400, 156000, IDLE);
    let jet = clip(boost, 5280, 61440, JET);
    [
        wav(rng.sustain(&hover, 0.84), 0.62, rng.sustain(&idle, 1.14)),
        wav(rng.sustain(&jet, 0.97), 0.68, rng.sustain(&hover, 1.32)),
    ]
}
