//! Small dense linear algebra reproducing numpy (Apple Accelerate BLAS/LAPACK) bit for bit on this machine.
//!
//! Measured evaluation orders (float64; p_k = a_k * b_k rounded, fma = `mul_add`):
//! - `M4 @ M4`, `(n,4) @ M4`: fma(a2, b2, p0) + fma(a3, b3, p1)              (lead's blas_probe)
//! - `M3 @ M3`, `v3 @ M3`, `(n,3) @ M3`: fma(a2, b2, fma(a1, b1, p0))        (lead's blas_probe)
//! - `M3 @ v3`, `v3 @ v3`: (p0 + p1) + p2                                    (lead's blas_probe)
//! - `v4 @ v4`, `M4 @ v4`: (p0 + p2) + (p1 + p3)                             (lead's blas_probe)
//! - Signed zeros: every BLAS dot starts from +0.0 (an all-zero product chain with a -0 first product gives +0);
//!   verified with matrices of {0, -0, +-1, .5} entries for all shapes above (`p0 + 0.0`).
//! - `np.linalg.inv` = LAPACK dgesv(A, I) in Accelerate. Reproduced exactly (300/300 random and rigid 4x4, checked
//!   against Accelerate's dgetrf/dgesv via ctypes) by:
//!   * dgetrf2 recursion (split n1 = min(m,n)/2), pivot = first max |a|, column scaled by the reciprocal of the pivot;
//!   * the unit-lower trsm on A12 without fma (a - l*u); the trailing update A22 -= A21 @ A12 as
//!     `c - p0` for k = 1 written as fma(-a0, b0, c), and `c - fma(a1, b1, a0*b0)` for k = 2;
//!   * dgetrs: rows of I permuted, then per column forward (unit L) and backward (U) substitution, column oriented,
//!     each update fma(-x_k, a_ik, x_i), never skipped for x_k == 0 (signed zeros prove it), x_k scaled by the reciprocal of u_kk.
//! - `np.linalg.norm(v)` (no axis) = sqrt(v @ v) with the dot orders above.
pub type M4 = [[f64; 4]; 4];
pub type M3 = [[f64; 3]; 3];

pub const EYE4: M4 = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

/// Dot product of two 4-vectors in the `M4 @ M4` order.
#[inline]
pub fn dot4_mm(a: [f64; 4], b: [f64; 4]) -> f64 {
    let p0 = a[0] * b[0] + 0.0;
    if cfg!(windows) {
        // Windows NumPy accumulates four columns in sequence.
        return a[3].mul_add(b[3], a[2].mul_add(b[2], a[1].mul_add(b[1], p0)));
    }
    let p1 = a[1] * b[1] + 0.0;
    a[2].mul_add(b[2], p0) + a[3].mul_add(b[3], p1)
}

/// Dot product of two 3-vectors in the `M3 @ M3` (fma forward) order.
#[inline]
pub fn dot3_fma(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[2].mul_add(b[2], a[1].mul_add(b[1], a[0] * b[0] + 0.0))
}

/// Dot product of two 3-vectors in the `M3 @ v3` / `v3 @ v3` (sequential) order.
#[inline]
pub fn dot3_seq(a: [f64; 3], b: [f64; 3]) -> f64 {
    (a[0] * b[0] + 0.0) + a[1] * b[1] + a[2] * b[2]
}

/// `v4 @ v4` order.
#[inline]
pub fn dot4_vv(a: [f64; 4], b: [f64; 4]) -> f64 {
    (a[0] * b[0] + a[2] * b[2]) + (a[1] * b[1] + a[3] * b[3])
}

pub fn col4(m: &M4, j: usize) -> [f64; 4] {
    [m[0][j], m[1][j], m[2][j], m[3][j]]
}

/// numpy `A @ B` for float64 4x4 matrices.
pub fn matmul4(a: &M4, b: &M4) -> M4 {
    let mut c = [[0.0; 4]; 4];
    for j in 0..4 {
        let bc = col4(b, j);
        for i in 0..4 {
            c[i][j] = dot4_mm(a[i], bc);
        }
    }
    c
}

/// numpy `A @ B` for float64 3x3 matrices.
pub fn matmul3(a: &M3, b: &M3) -> M3 {
    let mut c = [[0.0; 3]; 3];
    for j in 0..3 {
        let bc = [b[0][j], b[1][j], b[2][j]];
        for i in 0..3 {
            c[i][j] = dot3_fma(a[i], bc);
        }
    }
    c
}

/// numpy `M3 @ v3` (float64).
pub fn matvec3(a: &M3, v: [f64; 3]) -> [f64; 3] {
    [dot3_seq(a[0], v), dot3_seq(a[1], v), dot3_seq(a[2], v)]
}

/// numpy `v3 @ M3` / row of `(n,3) @ M3` (float64).
pub fn vecmat3(v: [f64; 3], a: &M3) -> [f64; 3] {
    let mut out = [0.0; 3];
    for (j, o) in out.iter_mut().enumerate() {
        *o = dot3_fma(v, [a[0][j], a[1][j], a[2][j]]);
    }
    out
}

pub fn rot3(m: &M4) -> M3 {
    [
        [m[0][0], m[0][1], m[0][2]],
        [m[1][0], m[1][1], m[1][2]],
        [m[2][0], m[2][1], m[2][2]],
    ]
}

pub fn transpose3(m: &M3) -> M3 {
    let mut t = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            t[i][j] = m[j][i];
        }
    }
    t
}

pub fn transpose4(m: &M4) -> M4 {
    let mut t = [[0.0; 4]; 4];
    for i in 0..4 {
        for j in 0..4 {
            t[i][j] = m[j][i];
        }
    }
    t
}

pub fn trans(m: &M4) -> [f64; 3] {
    [m[0][3], m[1][3], m[2][3]]
}

/// `np.linalg.norm(v)` for a 3-vector.
pub fn norm3(v: [f64; 3]) -> f64 {
    dot3_seq(v, v).sqrt()
}

/// `np.linalg.norm(v)` for a 4-vector.
pub fn norm4(v: [f64; 4]) -> f64 {
    dot4_vv(v, v).sqrt()
}

/// LAPACK dgetrf (Accelerate's recursive dgetrf2 order) on an n x n row-major matrix, n <= 4.
/// Returns the packed LU factors and the pivot row chosen at each step. Err on an exact zero pivot (singular).
pub fn getrf(a: &[Vec<f64>]) -> Result<(Vec<Vec<f64>>, Vec<usize>), String> {
    let n = a.len();
    let mut m: Vec<Vec<f64>> = a.to_vec();
    let mut piv = Vec::with_capacity(n);
    let mut singular = false;
    rec_getrf(&mut m, 0, 0, n, n, &mut piv, &mut singular);
    if singular {
        return Err("Singular matrix".into());
    }
    Ok((m, piv))
}

fn rec_getrf(
    a: &mut [Vec<f64>],
    r0: usize,
    c0: usize,
    m: usize,
    n: usize,
    piv: &mut Vec<usize>,
    singular: &mut bool,
) {
    if n == 1 {
        let mut p = 0;
        for i in 0..m {
            if a[r0 + i][c0].abs() > a[r0 + p][c0].abs() {
                p = i;
            }
        }
        piv.push(r0 + p);
        if p != 0 {
            a.swap(r0, r0 + p);
        }
        if a[r0][c0] == 0.0 {
            *singular = true;
            return;
        }
        let r = 1.0 / a[r0][c0];
        for i in 1..m {
            a[r0 + i][c0] *= r;
        }
        return;
    }
    let n1 = m.min(n) / 2;
    let n2 = n - n1;
    rec_getrf(a, r0, c0, m, n1, piv, singular);
    // A12 := L11^-1 A12 (unit lower, no fma)
    for j in 0..n2 {
        for k in 0..n1 {
            for i in k + 1..n1 {
                let v = a[r0 + i][c0 + n1 + j] - a[r0 + i][c0 + k] * a[r0 + k][c0 + n1 + j];
                a[r0 + i][c0 + n1 + j] = v;
            }
        }
    }
    // A22 -= A21 A12
    for i in n1..m {
        for j in 0..n2 {
            let c = a[r0 + i][c0 + n1 + j];
            let v = match n1 {
                1 => (-a[r0 + i][c0]).mul_add(a[r0][c0 + n1 + j], c),
                2 => {
                    let p0 = a[r0 + i][c0] * a[r0][c0 + n1 + j];
                    c - a[r0 + i][c0 + 1].mul_add(a[r0 + 1][c0 + n1 + j], p0)
                }
                _ => {
                    // not reached for n <= 4 (n1 = 3 needs n >= 6); sequential fallback
                    let mut s = a[r0 + i][c0] * a[r0][c0 + n1 + j];
                    for k in 1..n1 {
                        s = a[r0 + i][c0 + k].mul_add(a[r0 + k][c0 + n1 + j], s);
                    }
                    c - s
                }
            };
            a[r0 + i][c0 + n1 + j] = v;
        }
    }
    rec_getrf(a, r0 + n1, c0 + n1, m - n1, n2, piv, singular);
}

/// `np.linalg.inv` of a float64 n x n matrix (n <= 4), bit-exact with Accelerate dgesv.
pub fn inv_n(a: &[Vec<f64>]) -> Result<Vec<Vec<f64>>, String> {
    let n = a.len();
    let (lu, piv) = getrf(a)?;
    let mut x: Vec<Vec<f64>> = (0..n)
        .map(|i| (0..n).map(|j| if i == j { 1.0 } else { 0.0 }).collect())
        .collect();
    for (k, &p) in piv.iter().enumerate() {
        x.swap(k, p);
    }
    for j in 0..n {
        for k in 0..n {
            let xk = x[k][j];
            for i in k + 1..n {
                x[i][j] = (-xk).mul_add(lu[i][k], x[i][j]);
            }
        }
        for k in (0..n).rev() {
            x[k][j] *= 1.0 / lu[k][k];
            let xk = x[k][j];
            for i in 0..k {
                x[i][j] = (-xk).mul_add(lu[i][k], x[i][j]);
            }
        }
    }
    Ok(x)
}

pub fn inv4(m: &M4) -> M4 {
    let v: Vec<Vec<f64>> = m.iter().map(|r| r.to_vec()).collect();
    let r = inv_n(&v).expect("Singular matrix");
    let mut out = [[0.0; 4]; 4];
    for i in 0..4 {
        for j in 0..4 {
            out[i][j] = r[i][j];
        }
    }
    out
}

pub fn try_inv4(m: &M4) -> Result<M4, String> {
    let v: Vec<Vec<f64>> = m.iter().map(|r| r.to_vec()).collect();
    let r = inv_n(&v)?;
    let mut out = [[0.0; 4]; 4];
    for i in 0..4 {
        for j in 0..4 {
            out[i][j] = r[i][j];
        }
    }
    Ok(out)
}

/// `np.linalg.det` of a 3x3 (dgetrf, product of the diagonal with the permutation sign). Used for sign tests only.
pub fn det3(m: &M3) -> f64 {
    let v: Vec<Vec<f64>> = m.iter().map(|r| r.to_vec()).collect();
    match getrf(&v) {
        Err(_) => 0.0,
        Ok((lu, piv)) => {
            let mut d = 1.0;
            for (k, &p) in piv.iter().enumerate() {
                if p != k {
                    d = -d;
                }
            }
            for (k, row) in lu.iter().enumerate() {
                d *= row[k];
            }
            d
        }
    }
}

/// numpy `isclose(a, b, rtol=1e-5, atol)` for scalars.
pub fn isclose(a: f64, b: f64, atol: f64) -> bool {
    (a - b).abs() <= atol + 1e-5 * b.abs()
}

/// numpy `np.round(x, decimals)` (decimals > 0): rint(x * 10**d) / 10**d.
pub fn np_round(x: f64, decimals: i32) -> f64 {
    let p = 10f64.powi(decimals);
    crate::npcompat::round_half_even(x * p) / p
}

/// Python `round(x, ndigits)` (correctly rounded decimal).
pub fn py_round(x: f64, ndigits: usize) -> f64 {
    if !x.is_finite() {
        return x;
    }
    let s = format!("{:.*}", ndigits, x);
    let r: f64 = s.parse().unwrap();
    if r == 0.0 && x.is_sign_negative() {
        -0.0
    } else {
        r
    }
}

/// Python `f"{x:.{p}e}"` (two-digit minimum exponent).
pub fn py_fmt_e(x: f64, p: usize) -> String {
    let s = format!("{:.*e}", p, x);
    let (m, e) = s.split_once('e').unwrap();
    let e: i32 = e.parse().unwrap();
    format!("{m}e{}{:02}", if e < 0 { '-' } else { '+' }, e.abs())
}

/// One-sided Jacobi SVD of an (n, 3) float64 matrix: singular values (descending) and right singular vectors as
/// rows (`np.linalg.svd(a, full_matrices=False)[1:]`). Not bit-exact with LAPACK dgesdd (callers round).
pub fn svd_n3(a: &[[f64; 3]]) -> ([f64; 3], M3) {
    let mut u: Vec<[f64; 3]> = a.to_vec();
    let mut v: M3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for _sweep in 0..60 {
        let mut off = 0.0f64;
        for p in 0..2 {
            for q in p + 1..3 {
                let (mut alpha, mut beta, mut gamma) = (0.0, 0.0, 0.0);
                for r in u.iter() {
                    alpha += r[p] * r[p];
                    beta += r[q] * r[q];
                    gamma += r[p] * r[q];
                }
                if gamma == 0.0 {
                    continue;
                }
                let c0 = gamma.abs() / (alpha * beta).sqrt();
                off = off.max(c0);
                if c0 < 1e-17 {
                    continue;
                }
                let zeta = (beta - alpha) / (2.0 * gamma);
                let t = zeta.signum() / (zeta.abs() + (1.0 + zeta * zeta).sqrt());
                let t = if zeta == 0.0 { 1.0 } else { t };
                let c = 1.0 / (1.0 + t * t).sqrt();
                let s = c * t;
                for r in u.iter_mut() {
                    let (x, y) = (r[p], r[q]);
                    r[p] = c * x - s * y;
                    r[q] = s * x + c * y;
                }
                for r in v.iter_mut() {
                    let (x, y) = (r[p], r[q]);
                    r[p] = c * x - s * y;
                    r[q] = s * x + c * y;
                }
            }
        }
        if off < 1e-16 {
            break;
        }
    }
    let mut sv = [0.0; 3];
    for (j, s) in sv.iter_mut().enumerate() {
        *s = u.iter().map(|r| r[j] * r[j]).sum::<f64>().sqrt();
    }
    let mut idx = [0usize, 1, 2];
    idx.sort_by(|&i, &j| sv[j].partial_cmp(&sv[i]).unwrap());
    let mut s_out = [0.0; 3];
    let mut vt = [[0.0; 3]; 3];
    for (k, &j) in idx.iter().enumerate() {
        s_out[k] = sv[j];
        for i in 0..3 {
            vt[k][i] = v[i][j];
        }
    }
    (s_out, vt)
}

/// `np.linalg.lstsq(a, b, rcond=None)` for an (n, 3) system: (solution, rank). Householder QR with column norms
/// (not bit-exact with LAPACK dgelsd; see report).
pub fn lstsq_n3(a: &[[f64; 3]], b: &[f64]) -> ([f64; 3], usize) {
    let n = a.len();
    // rank via singular values (numpy: rcond = eps * max(m, n))
    let (sv, _) = svd_n3(a);
    let tol = sv[0] * f64::EPSILON * (n.max(3) as f64);
    let rank = sv.iter().filter(|&&s| s > tol).count();
    let mut r: Vec<[f64; 3]> = a.to_vec();
    let mut y: Vec<f64> = b.to_vec();
    for k in 0..3 {
        let norm = r[k..].iter().map(|row| row[k] * row[k]).sum::<f64>().sqrt();
        if norm == 0.0 {
            continue;
        }
        let alpha = if r[k][k] > 0.0 { -norm } else { norm };
        let mut vk: Vec<f64> = r[k..].iter().map(|row| row[k]).collect();
        vk[0] -= alpha;
        let vnorm2: f64 = vk.iter().map(|x| x * x).sum();
        if vnorm2 == 0.0 {
            continue;
        }
        for j in k..3 {
            let d: f64 = vk.iter().zip(&r[k..]).map(|(v, row)| v * row[j]).sum();
            let f = 2.0 * d / vnorm2;
            for (v, row) in vk.iter().zip(r[k..].iter_mut()) {
                row[j] -= f * v;
            }
        }
        let d: f64 = vk.iter().zip(&y[k..]).map(|(v, x)| v * x).sum();
        let f = 2.0 * d / vnorm2;
        for (v, x) in vk.iter().zip(y[k..].iter_mut()) {
            *x -= f * v;
        }
    }
    let mut x = [0.0; 3];
    for k in (0..3).rev() {
        let mut s = y[k];
        for j in k + 1..3 {
            s -= r[k][j] * x[j];
        }
        x[k] = if r[k][k] != 0.0 { s / r[k][k] } else { 0.0 };
    }
    (x, rank)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inv_identity_and_rigid() {
        let m: M4 = [
            [0.0, -1.0, 0.0, 1.0],
            [1.0, 0.0, 0.0, 2.0],
            [0.0, 0.0, 1.0, 3.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let i = inv4(&m);
        let p = matmul4(&m, &i);
        for r in 0..4 {
            for c in 0..4 {
                assert!((p[r][c] - EYE4[r][c]).abs() < 1e-12);
            }
        }
    }
    #[test]
    fn fmt_e() {
        assert_eq!(py_fmt_e(1.234e-5, 2), "1.23e-05");
        assert_eq!(py_fmt_e(0.0, 2), "0.00e+00");
    }
}
