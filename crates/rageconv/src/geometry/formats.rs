//! Port of rageconv/geometry/formats.py: GTA VI vertex attribute codecs (decoders and exact inverse encoders).
//!
//! Numerics follow numpy exactly: float32 steps are f32 operations without contraction, float64 steps f64;
//! row reductions are left to right; `np.cos`/`np.sin` on float32 use numpy's SIMD kernels (npx).
use super::npx::{clip, norm_row_f32, norm_row_f64, np_cos_f32, np_max, np_sin_f32, rint};

pub const TAU: f64 = 2.0 * std::f64::consts::PI;

/// format byte -> DXGI code used in the CPU vertex declaration
pub fn fmt_dxgi(fmt: u8) -> Option<u8> {
    Some(match fmt {
        0x21 => 0x29,
        0x25 => 0x1E,
        0x26 => 0x1C,
        0x27 => 0x18,
        0x28 => 0x26,
        0x42 => 0x10,
        0x4A => 0x0C,
        0x4B => 0x0A,
        0x63 => 0x06,
        0x84 => 0x02,
        0x8C => 0x03,
        _ => return None,
    })
}
pub const FMT0_U8: u8 = 0x3E;
pub const FMT0_U16: u8 = 0x39;

pub fn elem_size(fmt: u8, wide: bool) -> usize {
    if fmt == 0 {
        return if wide { 2 } else { 1 };
    }
    (fmt as usize >> 5) * 4
}

// ------------------------------------------------------------------------------------------- positions
pub const LANE_BITS: [u32; 3] = [24, 24, 16];
pub const LANE_AXES: [[usize; 3]; 3] = [[2, 1, 0], [2, 0, 1], [0, 1, 2]];

pub fn unpack_q(raw: &[u8], n: usize) -> Vec<[u32; 3]> {
    (0..n)
        .map(|i| {
            let w0 = u32::from_le_bytes(raw[8 * i..8 * i + 4].try_into().unwrap());
            let w1 = u32::from_le_bytes(raw[8 * i + 4..8 * i + 8].try_into().unwrap());
            [w0 >> 8, (w0 & 0xFF) | ((w1 & 0xFFFF) << 8), w1 >> 16]
        })
        .collect()
}

pub fn pack_q(q: &[[u32; 3]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 * q.len());
    for r in q {
        let w0 = (r[0] << 8) | (r[1] & 0xFF);
        let w1 = (r[1] >> 8) | (r[2] << 16);
        out.extend_from_slice(&w0.to_le_bytes());
        out.extend_from_slice(&w1.to_le_bytes());
    }
    out
}

pub fn dequantise(q: &[[u32; 3]], offset: [f32; 3], scale: [f32; 3], k: usize) -> Vec<[f32; 3]> {
    q.iter()
        .map(|r| {
            let mut p = [0f32; 3];
            for (lane, &axis) in LANE_AXES[k].iter().enumerate() {
                p[axis] = r[lane] as f32 * scale[lane] + offset[lane];
            }
            p
        })
        .collect()
}

/// Quantisation parameters: (offset, scale, k, extent in lane order (f64)).
#[derive(Clone, Debug, PartialEq)]
pub struct Quant {
    pub offset: [f32; 3],
    pub scale: [f32; 3],
    pub k: usize,
    pub extent: Option<[f64; 3]>,
}

fn f32_min(a: f32, b: f32) -> f32 {
    if a.is_nan() || b.is_nan() {
        f32::NAN
    } else if b < a {
        b
    } else {
        a
    }
}
fn f32_max(a: f32, b: f32) -> f32 {
    if a.is_nan() || b.is_nan() {
        f32::NAN
    } else if b > a {
        b
    } else {
        a
    }
}

pub fn quant_params(positions: &[[f32; 3]]) -> Quant {
    let mut lo = positions[0];
    let mut hi = positions[0];
    for p in &positions[1..] {
        for a in 0..3 {
            lo[a] = f32_min(lo[a], p[a]);
            hi[a] = f32_max(hi[a], p[a]);
        }
    }
    let ext = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
    let mut k = 0;
    for a in [1, 2] {
        if ext[a] < ext[k] {
            k = a;
        }
    }
    let axes = LANE_AXES[k];
    let mut offset = [0f32; 3];
    let mut scale = [0f32; 3];
    let mut extent = [0f64; 3];
    for l in 0..3 {
        let a = axes[l];
        offset[l] = lo[a];
        scale[l] = ext[a] * ((1.0 / ((1u64 << LANE_BITS[l]) - 1) as f64) as f32);
        extent[l] = hi[a] as f64 - lo[a] as f64;
    }
    Quant {
        offset,
        scale,
        k,
        extent: Some(extent),
    }
}

pub fn quantise(positions: &[[f32; 3]], quant: &Quant) -> Vec<[u32; 3]> {
    let mut q = vec![[0u32; 3]; positions.len()];
    for (lane, &axis) in LANE_AXES[quant.k].iter().enumerate() {
        let top = ((1u64 << LANE_BITS[lane]) - 1) as f64;
        let o = quant.offset[lane] as f64;
        let e = match quant.extent {
            Some(x) => x[lane],
            None => quant.scale[lane] as f64 * top,
        };
        if e == 0.0 {
            continue;
        }
        for (i, p) in positions.iter().enumerate() {
            q[i][lane] = clip(rint((p[axis] as f64 - o) / e * top), 0.0, top) as u32;
        }
    }
    q
}

// ------------------------------------------------------------------------------------ 0x21 normal frame
pub fn unorm_dec(v: u32, bits: u32) -> f32 {
    let d = ((((1u64 << bits) - 1) as f64) / 2.0) as f32;
    v as f32 / d - 1.0f32
}

/// u, v in [-1,1] (float32) -> unit normal (float32).
pub fn oct_decode(u: f32, v: f32) -> [f32; 3] {
    let z = 1.0f32 - u.abs() - v.abs();
    let (x, y) = if z < 0.0 {
        (
            (1.0f32 - v.abs()) * if u >= 0.0 { 1.0 } else { -1.0 },
            (1.0f32 - u.abs()) * if v >= 0.0 { 1.0 } else { -1.0 },
        )
    } else {
        (u, v)
    };
    let n = [x, y, z];
    let l = norm_row_f32(n);
    [n[0] / l, n[1] / l, n[2] / l]
}

pub fn oct_encode(n: [f64; 3]) -> (f64, f64) {
    let mut s = n[0].abs() + n[1].abs() + n[2].abs();
    if s == 0.0 {
        s = 1.0;
    }
    let p = [n[0] / s, n[1] / s, n[2] / s];
    if p[2] < 0.0 {
        (
            (1.0 - p[1].abs()) * 1f64.copysign(p[0]),
            (1.0 - p[0].abs()) * 1f64.copysign(p[1]),
        )
    } else {
        (p[0], p[1])
    }
}

pub const PRECISE_EPS: f64 = 1e-13;

fn dist2(a: [f32; 3], b: [f64; 3]) -> f64 {
    let d0 = a[0] as f64 - b[0];
    let d1 = a[1] as f64 - b[1];
    let d2 = a[2] as f64 - b[2];
    d0 * d0 + d1 * d1 + d2 * d2
}

/// Best octahedral code pair for a vector (see formats.py).
pub fn oct_codes(n: [f64; 3], bits: u32) -> (u32, u32) {
    let (u, v) = oct_encode(n);
    let m = ((1u64 << bits) - 1) as f64;
    let fu = (u + 1.0) * (m / 2.0);
    let fv = (v + 1.0) * (m / 2.0);
    let l = np_max(norm_row_f64(n), 1e-30);
    let nn = [n[0] / l, n[1] / l, n[2] / l];
    let dec = |cu: u32, cv: u32| oct_decode(unorm_dec(cu, bits), unorm_dec(cv, bits));
    let mut bu = clip(rint(fu), 0.0, m) as u32;
    let mut bv = clip(rint(fv), 0.0, m) as u32;
    let mut bestd = dist2(dec(bu, bv), nn);
    for cu in [fu.floor(), fu.ceil()] {
        for cv in [fv.floor(), fv.ceil()] {
            let cu_ = clip(cu, 0.0, m) as u32;
            let cv_ = clip(cv, 0.0, m) as u32;
            let d = dist2(dec(cu_, cv_), nn);
            if d < bestd - PRECISE_EPS {
                bu = cu_;
                bv = cv_;
                bestd = d;
            }
        }
    }
    (bu, bv)
}

pub fn duff_basis(n: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let s: f32 = if n[2] >= 0.0 { 1.0 } else { -1.0 };
    let a = -1.0f32 / (s + n[2]);
    let b = n[0] * n[1] * a;
    let b1 = [1.0f32 + s * (n[0] * n[0]) * a, s * b, -s * n[0]];
    let b2 = [b, s + (n[1] * n[1]) * a, -n[1]];
    (b1, b2)
}

pub const ANGLE_BIAS: f64 = 0.5;

/// 0x21 word -> (normal, tangent xyz + w sign).
pub fn frame_decode(w: u32) -> ([f32; 3], [f32; 4]) {
    let (n, t) = if w >> 31 == 1 {
        let na = oct_decode(unorm_dec(w & 0x3FF, 10), unorm_dec((w >> 10) & 0x3FF, 10));
        let th = (((w >> 20) & 0x3FF) as f32 + ANGLE_BIAS as f32) * ((TAU / 1024.0) as f32);
        let (b1, b2) = duff_basis(na);
        let c = np_cos_f32(th);
        let s = np_sin_f32(th);
        (
            na,
            [
                c * b1[0] - s * b2[0],
                c * b1[1] - s * b2[1],
                c * b1[2] - s * b2[2],
            ],
        )
    } else {
        (
            oct_decode(unorm_dec(w & 0xFF, 8), unorm_dec((w >> 8) & 0xFF, 8)),
            oct_decode(
                unorm_dec((w >> 16) & 0x7F, 7),
                unorm_dec((w >> 23) & 0x7F, 7),
            ),
        )
    };
    let sign = if (w >> 30) & 1 == 1 { 1.0f32 } else { -1.0 };
    (n, [t[0], t[1], t[2], sign])
}

fn sign_bit(s: f64) -> u32 {
    ((s > 0.0) as u32) << 30
}

pub fn frame_encode_angle(n: [f64; 3], t: [f64; 3], sign: f64) -> u32 {
    let (cu, cv) = oct_codes(n, 10);
    let base = cu | (cv << 10) | (1u32 << 31);
    let nq = oct_decode(
        unorm_dec(base & 0x3FF, 10),
        unorm_dec((base >> 10) & 0x3FF, 10),
    );
    let (b1, b2) = duff_basis(nq);
    let y = -(t[0] * b2[0] as f64 + t[1] * b2[1] as f64 + t[2] * b2[2] as f64);
    let x = t[0] * b1[0] as f64 + t[1] * b1[1] as f64 + t[2] * b1[2] as f64;
    let th = y.atan2(x);
    let a = (th * 1024.0 / TAU - ANGLE_BIAS + 0.5).floor() as i64;
    let a = a.rem_euclid(1024) as u32;
    base | (a << 20) | sign_bit(sign)
}

pub fn frame_encode_explicit(n: [f64; 3], t: [f64; 3], sign: f64) -> u32 {
    let (nu, nv) = oct_codes(n, 8);
    let (tu, tv) = oct_codes(t, 7);
    nu | nv << 8 | tu << 16 | tv << 23 | sign_bit(sign)
}

/// Inverse of frame_decode. `form`: None = per-vertex choice (choose_frame_form), else true = angle form.
pub fn frame_encode(
    normals: &[[f64; 3]],
    tangents: &[[f64; 3]],
    sign: &[f64],
    form: Option<&[bool]>,
) -> Vec<u32> {
    let chosen;
    let form = match form {
        Some(f) => f,
        None => {
            chosen = choose_frame_form(normals, tangents);
            &chosen[..]
        }
    };
    (0..normals.len())
        .map(|i| {
            if form[i] {
                frame_encode_angle(normals[i], tangents[i], sign[i])
            } else {
                frame_encode_explicit(normals[i], tangents[i], sign[i])
            }
        })
        .collect()
}

pub fn angle_deg(a: [f64; 3], b: [f64; 3]) -> f64 {
    let na = norm_row_f64(a);
    let nb = norm_row_f64(b);
    let c = (a[0] * b[0] + a[1] * b[1] + a[2] * b[2]) / np_max(na * nb, 1e-30);
    (clip(c, -1.0, 1.0).acos()) * (180.0 / std::f64::consts::PI)
}

fn f64v<const K: usize>(a: [f32; K]) -> [f64; K] {
    a.map(|x| x as f64)
}

/// Per-vertex angular errors (deg): ((angle n, angle t), (explicit n, explicit t)).
pub fn frame_angle_error(n: [f64; 3], t: [f64; 3]) -> ((f64, f64), (f64, f64)) {
    let (dn, dt) = frame_decode(frame_encode_angle(n, t, 1.0));
    let a = (
        angle_deg(n, f64v(dn)),
        angle_deg(t, [dt[0] as f64, dt[1] as f64, dt[2] as f64]),
    );
    let (dn, dt) = frame_decode(frame_encode_explicit(n, t, 1.0));
    let e = (
        angle_deg(n, f64v(dn)),
        angle_deg(t, [dt[0] as f64, dt[1] as f64, dt[2] as f64]),
    );
    (a, e)
}

pub fn choose_frame_form(normals: &[[f64; 3]], tangents: &[[f64; 3]]) -> Vec<bool> {
    normals
        .iter()
        .zip(tangents)
        .map(|(&n, &t)| {
            let ((an, at), (en, et)) = frame_angle_error(n, t);
            np_max(an, at) <= np_max(en, et)
        })
        .collect()
}

// ------------------------------------------------------------------------------------------ 0x27 10:10:10:2
pub fn unorm10_decode(w: u32) -> ([f32; 3], u8) {
    let v = [
        unorm_dec(w & 0x3FF, 10),
        unorm_dec((w >> 10) & 0x3FF, 10),
        unorm_dec((w >> 20) & 0x3FF, 10),
    ];
    let mut l = norm_row_f32(v);
    if l == 0.0 {
        l = 1.0;
    }
    ([v[0] / l, v[1] / l, v[2] / l], (w >> 30) as u8)
}

pub fn unorm10_encode(v: [f64; 3], w2: u32) -> u32 {
    let hi = (w2 & 3) << 30;
    let f = [
        (v[0] + 1.0) * 511.5,
        (v[1] + 1.0) * 511.5,
        (v[2] + 1.0) * 511.5,
    ];
    let l = np_max(norm_row_f64(v), 1e-30);
    let vn = [v[0] / l, v[1] / l, v[2] / l];
    let code = |c: [f64; 3]| {
        let c = c.map(|x| clip(x, 0.0, 1023.0) as u32);
        c[0] | c[1] << 10 | c[2] << 20
    };
    let mut best = code([rint(f[0]), rint(f[1]), rint(f[2])]);
    let mut bestd = dist2(unorm10_decode(best).0, vn);
    for mask in 0..8 {
        let c: [f64; 3] = std::array::from_fn(|i| {
            if (mask >> i) & 1 == 0 {
                f[i].floor()
            } else {
                f[i].ceil()
            }
        });
        let cd = code(c);
        let d = dist2(unorm10_decode(cd).0, vn);
        if d < bestd - PRECISE_EPS {
            best = cd;
            bestd = d;
        }
    }
    best | hi
}

// ------------------------------------------------------------------------------------------ uv formats
pub fn uv28_decode(raw: &[u8], n: usize) -> Vec<[f32; 2]> {
    (0..n)
        .map(|i| {
            let a = i16::from_le_bytes([raw[4 * i], raw[4 * i + 1]]);
            let b = i16::from_le_bytes([raw[4 * i + 2], raw[4 * i + 3]]);
            [a as f32 / 8192.0f32, b as f32 / 8192.0f32]
        })
        .collect()
}

pub fn uv28_fits(uv: &[[f32; 2]]) -> bool {
    uv.iter().flatten().all(|&x| {
        let q = rint(x as f64 * 8192.0);
        (-32768.0..=32767.0).contains(&q)
    })
}

pub fn uv28_encode(uv: &[[f32; 2]]) -> Result<Vec<u8>, String> {
    if !uv28_fits(uv) {
        return Err("uv outside int16/8192 range; use format 0x42".into());
    }
    let mut out = Vec::with_capacity(4 * uv.len());
    for &x in uv.iter().flatten() {
        out.extend_from_slice(&(rint(x as f64 * 8192.0) as i16).to_le_bytes());
    }
    Ok(out)
}

pub fn f32_decode(raw: &[u8], n: usize, c: usize) -> Vec<f32> {
    raw[..4 * n * c]
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
        .collect()
}
