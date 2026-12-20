//! numpy helpers private to the geometry port: typed row access to `NdArray`s and numpy-exact kernels
//! (float32 sin/cos, BLAS dot-product orders, half-precision rounding) measured on this machine.
use crate::value::{DType, NdArray};

/// Rows of a 2-D array cast to f32 the way `np.asarray(a, np.float32)` does (f64 rounds to nearest).
pub fn rows_f32<const K: usize>(a: &NdArray) -> Vec<[f32; K]> {
    let k = a.shape.get(1).copied().unwrap_or(1);
    assert!(k >= K, "array has {k} columns, need {K}");
    let n = a.shape.first().copied().unwrap_or(0);
    let flat: Vec<f32> = match a.dtype {
        DType::F32 => a.to_f32(),
        _ => a.as_f64_vec().into_iter().map(|x| x as f32).collect(),
    };
    (0..n)
        .map(|i| {
            let mut r = [0f32; K];
            r.copy_from_slice(&flat[i * k..i * k + K]);
            r
        })
        .collect()
}

/// Rows of a 2-D array widened to f64 (`np.asarray(a, np.float64)`), first K columns.
pub fn rows_f64<const K: usize>(a: &NdArray) -> Vec<[f64; K]> {
    let k = a.shape.get(1).copied().unwrap_or(1);
    assert!(k >= K, "array has {k} columns, need {K}");
    let n = a.shape.first().copied().unwrap_or(0);
    let flat = a.as_f64_vec();
    (0..n)
        .map(|i| {
            let mut r = [0f64; K];
            r.copy_from_slice(&flat[i * k..i * k + K]);
            r
        })
        .collect()
}

/// Integer elements as i64 (any integer dtype).
pub fn ints(a: &NdArray) -> Vec<i64> {
    (0..a.size()).map(|i| a.get_int(i) as i64).collect()
}

pub fn ncols(a: &NdArray) -> usize {
    a.shape.get(1).copied().unwrap_or(1)
}

pub fn f32_array<const K: usize>(rows: &[[f32; K]]) -> NdArray {
    let flat: Vec<f32> = rows.iter().flatten().copied().collect();
    NdArray::from_f32(vec![rows.len(), K], &flat)
}

/// `a[order]` along the first axis, keeping dtype and trailing shape.
pub fn take_rows(a: &NdArray, order: &[i64]) -> NdArray {
    let n = a.shape.first().copied().unwrap_or(0);
    let row: usize = a.shape[1..].iter().product::<usize>() * a.dtype.size();
    let mut data = Vec::with_capacity(order.len() * row);
    for &i in order {
        let i = if i < 0 { i + n as i64 } else { i } as usize;
        data.extend_from_slice(&a.data[i * row..(i + 1) * row]);
    }
    let mut shape = a.shape.clone();
    shape[0] = order.len();
    NdArray {
        dtype: a.dtype,
        shape,
        data,
        descr: a.descr.clone(),
    }
}

/// numpy `maximum` (NaN propagates).
pub fn np_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a >= b {
        a
    } else {
        b
    }
}

/// `np.rint` (round half to even).
pub fn rint(x: f64) -> f64 {
    x.round_ties_even()
}

/// `np.clip(x, lo, hi)` (NaN passes through).
pub fn clip(x: f64, lo: f64, hi: f64) -> f64 {
    if x < lo {
        lo
    } else if x > hi {
        hi
    } else {
        x
    }
}

// ------------------------------------------------------------------------------------------- f32 trig
// numpy 2.x float32 sin/cos (numpy/_core/src/umath/loops_trigonometric.dispatch.cpp, Highway SIMD path):
// Cody-Waite reduction with fused multiply-adds and minimax polynomials; |x| beyond the Cody-Waite
// range falls back to libm. Verified bit for bit on the 1024 0x21 frame angles.
const TWO_OVER_PI: u32 = 0x3F22F983;
const PIO2_HI: u32 = 0xBFC90FD8;
const PIO2_MED: u32 = 0xB4A8885A;
const PIO2_LO: u32 = 0xA7C234C4;
const MAGIC: u32 = 0x4B400000;
const C8: u32 = 0x37CC730B;
const C6: u32 = 0xBAB6036E;
const C4: u32 = 0x3D2AAA9E;
const C2: u32 = 0xBF000000;
const S9: u32 = 0x363E9DDE;
const S7: u32 = 0xB95035DD;
const S5: u32 = 0x3C0888CD;
const S3: u32 = 0xBE2AAAAB;

fn f(b: u32) -> f32 {
    f32::from_bits(b)
}

fn np_sincos_f32(x: f32, cos: bool) -> f32 {
    if x.is_nan() {
        return f32::NAN;
    }
    let max = if cos { 71476.0625f32 } else { 117435.992f32 };
    if x.abs() > max {
        return if cos { x.cos() } else { x.sin() };
    }
    let mut q = x * f(TWO_OVER_PI);
    q = q + f(MAGIC);
    q = q - f(MAGIC);
    let mut r = q.mul_add(f(PIO2_HI), x);
    r = q.mul_add(f(PIO2_MED), r);
    r = q.mul_add(f(PIO2_LO), r);
    let r2 = r * r;
    let mut c = f(C8).mul_add(r2, f(C6));
    c = c.mul_add(r2, f(C4));
    c = c.mul_add(r2, f(C2));
    c = c.mul_add(r2, 1.0);
    let mut s = f(S9).mul_add(r2, f(S7));
    s = s.mul_add(r2, f(S5));
    s = s.mul_add(r2, f(S3));
    s = s.mul_add(r2, 0.0);
    s = s.mul_add(r, r);
    let mut iq = q as i32;
    if cos {
        iq += 1;
    }
    let mut res = if iq & 1 == 0 { s } else { c };
    if iq & 2 == 2 {
        res = 0.0 - res;
    }
    res
}

pub fn np_cos_f32(x: f32) -> f32 {
    np_sincos_f32(x, true)
}
pub fn np_sin_f32(x: f32) -> f32 {
    np_sincos_f32(x, false)
}

// ------------------------------------------------------------------------------------------- BLAS dots
// Apple Accelerate evaluation orders measured with tools/rustport/blas_probe-style probes (this machine).

/// `np.linalg.norm(v)` / `v @ v` of a float32 3-vector (sdot): (p0 + p2) + p1.
pub fn norm1d_f32(v: [f32; 3]) -> f32 {
    ((v[0] * v[0] + v[2] * v[2]) + v[1] * v[1]).sqrt()
}

/// `np.linalg.norm(v)` of a float64 3-vector (ddot): (p0 + p1) + p2.
pub fn norm1d_f64(v: [f64; 3]) -> f64 {
    ((v[0] * v[0] + v[1] * v[1]) + v[2] * v[2]).sqrt()
}

/// Row-wise `np.linalg.norm(a, axis=-1)` (sum of squares reduced left to right).
pub fn norm_row_f32(v: [f32; 3]) -> f32 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}
pub fn norm_row_f64(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

/// `X @ y` for X (n,3), y (3,) float32 (sgemv): sequential (p0 + p1) + p2, except n == 1 which numpy
/// treats as a vector dot (sdot order (p0 + p2) + p1).
pub fn matvec3_f32(x: &[[f32; 3]], y: [f32; 3]) -> Vec<f32> {
    if x.len() == 1 {
        let a = x[0];
        return vec![(a[0] * y[0] + a[2] * y[2]) + a[1] * y[1]];
    }
    x.iter()
        .map(|a| (a[0] * y[0] + a[1] * y[1]) + a[2] * y[2])
        .collect()
}

/// `X @ y` for X (n,3), y (3,) float64 (dgemv): sequential for every n.
pub fn matvec3_f64(x: &[[f64; 3]], y: [f64; 3]) -> Vec<f64> {
    x.iter()
        .map(|a| (a[0] * y[0] + a[1] * y[1]) + a[2] * y[2])
        .collect()
}

/// Element (i, j) of `P @ AX.T` (float32 sgemm, P (n,3), AX the 7 bounding-sphere axes of bounds.py).
/// Measured for n = 1..1000: the last row of an odd n is computed sequentially; otherwise column 3 is
/// fma(a2, b2, p0 + p1) and columns 4-6 fma(a2, b2, fma(a1, b1, p0)); columns 0-2 are exact (unit axes).
pub fn axes7_dot(a: [f32; 3], b: [f32; 3], j: usize, last_odd_row: bool) -> f32 {
    if j < 3 {
        return a[j];
    }
    let p0 = a[0] * b[0];
    // The Windows NumPy reference uses the same fused order on all
    // diagonal columns, including the last row of an odd-sized meshlet.
    if cfg!(windows) {
        return a[2].mul_add(b[2], a[1].mul_add(b[1], p0));
    }
    if last_odd_row {
        return (p0 + a[1] * b[1]) + a[2] * b[2];
    }
    if j == 3 {
        a[2].mul_add(b[2], p0 + a[1] * b[1])
    } else {
        a[2].mul_add(b[2], a[1].mul_add(b[1], p0))
    }
}

/// `M4 @ M4` float64 (dgemm): element = fma(a2, b2, p0) + fma(a3, b3, p1).
pub fn matmul4_f64(a: &[[f64; 4]; 4], b: &[[f64; 4]; 4]) -> [[f64; 4]; 4] {
    let mut out = [[0f64; 4]; 4];
    for i in 0..4 {
        for j in 0..4 {
            let p0 = a[i][0] * b[0][j];
            let p1 = a[i][1] * b[1][j];
            out[i][j] = a[i][2].mul_add(b[2][j], p0) + a[i][3].mul_add(b[3][j], p1);
        }
    }
    out
}

// ------------------------------------------------------------------------------------------- float16
/// f64 -> IEEE half bits, round to nearest even (numpy `npy_double_to_half`).
pub fn f64_to_f16_bits(x: f64) -> u16 {
    let b = x.to_bits();
    let sign = ((b >> 48) & 0x8000) as u16;
    let exp = ((b >> 52) & 0x7FF) as i64;
    let mant = b & 0x000F_FFFF_FFFF_FFFF;
    if exp == 0x7FF {
        if mant == 0 {
            return sign | 0x7C00;
        }
        return sign | 0x7E00;
    }
    let e = exp - 1023 + 15;
    if e >= 0x1F {
        return sign | 0x7C00;
    }
    if e <= 0 {
        // subnormal half (or zero)
        if e < -10 {
            return sign;
        }
        let m = mant | (1u64 << 52);
        let shift = (1 - e + 42) as u32; // 52 - 10 + (1 - e)
        let half = m >> shift;
        let rem = m & ((1u64 << shift) - 1);
        let mid = 1u64 << (shift - 1);
        let mut h = half;
        if rem > mid || (rem == mid && (h & 1) == 1) {
            h += 1;
        }
        return sign | h as u16;
    }
    let mut h = ((e as u64) << 10) | (mant >> 42);
    let rem = mant & ((1u64 << 42) - 1);
    let mid = 1u64 << 41;
    if rem > mid || (rem == mid && (h & 1) == 1) {
        h += 1; // may carry into the exponent (and to infinity), as numpy does
    }
    sign | h as u16
}

pub fn f16_bits_to_f64(h: u16) -> f64 {
    crate::value::f16_to_f64(h)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trig_table() {
        let Ok(d) = std::fs::read(std::env::var("TRIG32").unwrap_or_default()) else {
            return;
        };
        let f: Vec<f32> = d
            .chunks(4)
            .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
            .collect();
        let bad = f
            .chunks(3)
            .filter(|r| {
                np_cos_f32(r[0]).to_bits() != r[1].to_bits()
                    || np_sin_f32(r[0]).to_bits() != r[2].to_bits()
            })
            .count();
        assert_eq!((bad, f.len()), (0, 3072));
    }
    #[test]
    fn half_rounding() {
        assert_eq!(f64_to_f16_bits(1.0), 0x3C00);
        assert_eq!(f64_to_f16_bits(65504.0), 0x7BFF);
        assert_eq!(f64_to_f16_bits(0.1), 0x2E66);
        assert_eq!(f16_bits_to_f64(0x2E66), 0.0999755859375);
        assert_eq!(f64_to_f16_bits(1e-7), 0x0002);
    }
}
