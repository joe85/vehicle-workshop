//! numpy-compatible numerics where the evaluation order changes the rounded result.
//!
//! Verified empirically against numpy 2.x (tools: see PORTING.md "Numerics"):
//! - `a.sum()` of a contiguous 1-D float32/float64 array == `pairwise_sum` over the whole array (numpy's
//!   pairwise algorithm, blocks of 8, block size 128, seeded with -0.0); no chunking up to 100k elements.
//! - `a.sum(0)` of a C-contiguous (n, k) array == sequential row accumulation (`sum_rows`).
//! - `np.linalg.norm(v)` of a 3-vector == sqrt(v0*v0 + v1*v1 + v2*v2) evaluated left to right.
//! Operations backed by BLAS/LAPACK (`@` on matrices, `np.dot`, `inv`, `svd`, `lstsq`, `eigh`) are NOT
//! covered here: verify each against golden records and document the order that reproduces Python.

pub trait Float: Copy + std::ops::Add<Output = Self> + PartialEq {
    const NEG_ZERO: Self;
}
impl Float for f32 {
    const NEG_ZERO: f32 = -0.0;
}
impl Float for f64 {
    const NEG_ZERO: f64 = -0.0;
}

/// numpy `pairwise_sum` (numpy/_core/src/umath/loops_utils.h.src) for a contiguous 1-D array.
pub fn pairwise_sum<T: Float>(a: &[T]) -> T {
    let n = a.len();
    if n < 8 {
        let mut r = T::NEG_ZERO;
        for &x in a {
            r = r + x;
        }
        r
    } else if n <= 128 {
        let mut r = [a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7]];
        let mut i = 8;
        while i < n - (n % 8) {
            for j in 0..8 {
                r[j] = r[j] + a[i + j];
            }
            i += 8;
        }
        let mut res = ((r[0] + r[1]) + (r[2] + r[3])) + ((r[4] + r[5]) + (r[6] + r[7]));
        while i < n {
            res = res + a[i];
            i += 1;
        }
        res
    } else {
        let mut n2 = n / 2;
        n2 -= n2 % 8;
        pairwise_sum(&a[..n2]) + pairwise_sum(&a[n2..])
    }
}

/// `a.sum(0)` of a C-contiguous (n, K) array: sequential accumulation of rows.
pub fn sum_rows<T: Float, const K: usize>(rows: &[[T; K]]) -> [T; K] {
    let mut acc = [T::NEG_ZERO; K];
    for r in rows {
        for j in 0..K {
            acc[j] = acc[j] + r[j];
        }
    }
    acc
}

/// `np.linalg.norm(v)` for a 3-vector (float64 or float32, computed in the input type).
pub fn norm3_f64(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}
pub fn norm3_f32(v: [f32; 3]) -> f32 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

/// Python `round(x)` / `np.rint` / `np.round(x)`: round half to even.
pub fn round_half_even(x: f64) -> f64 {
    let r = x.round();
    if (x - x.trunc()).abs() == 0.5 {
        2.0 * (x / 2.0).round()
    } else {
        r
    }
}

/// Python / numpy float floor division `a // b` (npy_divmod algorithm).
pub fn py_floordiv(a: f64, b: f64) -> f64 {
    if b == 0.0 {
        return a / b;
    }
    let mut m = a % b; // C fmod
    let mut div = (a - m) / b;
    if m != 0.0 {
        if (b < 0.0) != (m < 0.0) {
            m += b;
            div -= 1.0;
        }
    }
    let _ = m;
    if div != 0.0 {
        let mut f = div.floor();
        if div - f > 0.5 {
            f += 1.0;
        }
        f
    } else {
        (0.0f64).copysign(a / b)
    }
}

/// Python float `repr`/`str` (shortest round-trip, Python formatting rules).
pub fn py_float_repr(x: f64) -> String {
    if x.is_nan() {
        return "nan".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf".into() } else { "-inf".into() };
    }
    if x == 0.0 {
        return if x.is_sign_negative() {
            "-0.0".into()
        } else {
            "0.0".into()
        };
    }
    // Rust `{:e}` gives the shortest round-trip digits; re-layout per Python's repr rules
    // (fixed notation when -4 <= exponent < 16, otherwise scientific with at least 2 exponent digits).
    let s = format!("{:e}", x);
    let (mant, exp) = s.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    let neg = mant.starts_with('-');
    let digits: String = mant.chars().filter(|c| c.is_ascii_digit()).collect();
    let sign = if neg { "-" } else { "" };
    if (-4..16).contains(&exp) {
        let point = exp + 1;
        if point <= 0 {
            format!("{sign}0.{}{}", "0".repeat((-point) as usize), digits)
        } else if point as usize >= digits.len() {
            format!(
                "{sign}{}{}.0",
                digits,
                "0".repeat(point as usize - digits.len())
            )
        } else {
            format!(
                "{sign}{}.{}",
                &digits[..point as usize],
                &digits[point as usize..]
            )
        }
    } else {
        let m = if digits.len() > 1 {
            format!("{}.{}", &digits[..1], &digits[1..])
        } else {
            digits.clone()
        };
        format!(
            "{sign}{m}e{}{:02}",
            if exp < 0 { '-' } else { '+' },
            exp.abs()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repr_matches_python() {
        assert_eq!(py_float_repr(1.0), "1.0");
        assert_eq!(py_float_repr(0.1), "0.1");
        assert_eq!(py_float_repr(1e16), "1e+16");
        assert_eq!(py_float_repr(1.5e-5), "1.5e-05");
        assert_eq!(py_float_repr(123456.789), "123456.789");
        assert_eq!(py_float_repr(-0.0001), "-0.0001");
        assert_eq!(py_float_repr(9998.0), "9998.0");
    }
    #[test]
    fn half_even() {
        assert_eq!(round_half_even(2.5), 2.0);
        assert_eq!(round_half_even(3.5), 4.0);
        assert_eq!(round_half_even(-2.5), -2.0);
        assert_eq!(round_half_even(2.4), 2.0);
    }
    #[test]
    fn pairwise_small() {
        assert_eq!(pairwise_sum(&[1.0f32, 2.0, 3.0]), 6.0);
        let v: Vec<f64> = (0..300).map(|i| i as f64 * 0.1).collect();
        assert!((pairwise_sum(&v) - 4485.0).abs() < 1e-9);
    }
}
