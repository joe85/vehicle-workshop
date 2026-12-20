//! Bit-exact model of the dot product numpy's `np.dot(X, X.T)` gets from Apple Accelerate (dgemm, f64) for one
//! output element: `np.cov` in synth.oriented_box goes through it, and the eigenvector signs (and zero signs)
//! depend on the last bit of the covariance.
//!
//! Derived by probing Accelerate (macOS, numpy 2.x with BLAS=accelerate), not from any source code:
//! - k < 46: one fused chain from +0: `s = fma(a[i], b[i], s)`, s0 = +0.
//! - k >= 46: 32-element blocks, each reduced by the fixed tree `BLOCK`; block results are added left to right,
//!   then the k % 32 tail, reduced by `TAILS[k % 32]`.
//! A tree is a stack program: `P(i)` pushes the rounded product a[i]*b[i] (+0, so a -0 product becomes +0),
//! `F(i)` replaces the top with fma(a[i], b[i], top), `A` adds the top two (lower + upper).
//! Trees came from a cancellation oracle (±2^60 pairs plus a 1: r survives iff it lies outside the subtree where
//! p and q meet), fused leaves from a second oracle (1+2^-30 squared against -(1+2^-29)). The model matches
//! np.dot bit for bit (sign of zero included) on random data for k = 1..100003.
//! A different BLAS (OpenBLAS on Windows/Linux) reduces in another order; the Python reference then differs too.
#[derive(Clone, Copy)]
pub(super) enum Op {
    P(u8),
    F(u8),
    A,
}
use Op::{A, F, P};

const BLOCK: &[Op] = &[P(0), F(6), F(14), F(22), P(2), F(10), F(18), A, F(26), P(4), F(12), F(20), P(30), F(8), F(16), F(24), A, F(28), A, P(1), F(7), F(15), F(23), P(3), F(11), F(19), A, F(27), P(5), F(13), F(21), P(31), F(9), F(17), F(25), A, F(29), A, A];
const TAILS: [&[Op]; 32] = [
    &[],
    &[P(0)],
    &[P(0), P(1), A],
    &[P(0), P(1), A, P(2), A],
    &[P(0), P(2), A, P(1), P(3), A, A],
    &[P(0), F(2), P(1), F(3), P(4), A, A],
    &[P(0), F(2), P(4), A, P(1), F(3), P(5), A, A],
    &[P(0), F(2), P(4), A, P(1), F(3), P(6), F(5), A, A],
    &[P(0), F(2), P(6), F(4), A, P(1), F(3), P(7), F(5), A, A],
    &[P(0), F(2), F(6), P(4), A, P(1), F(3), F(7), P(8), F(5), A, A],
    &[P(0), F(2), F(6), P(8), F(4), A, P(1), F(3), F(7), P(9), F(5), A, A],
    &[P(0), F(6), P(2), A, P(4), P(8), A, A, P(1), F(7), P(3), A, P(5), P(10), F(9), A, A, A],
    &[P(0), F(6), P(2), A, P(4), P(10), F(8), A, A, P(1), F(7), P(3), A, P(5), P(11), F(9), A, A, A],
    &[P(0), F(6), P(2), A, F(10), P(4), P(8), A, A, P(1), F(7), P(3), A, F(11), P(5), P(12), F(9), A, A, A],
    &[P(0), F(6), P(2), A, F(10), P(4), P(12), F(8), A, A, P(1), F(7), P(3), A, F(11), P(5), P(13), F(9), A, A, A],
    &[P(0), F(6), P(2), A, F(10), P(4), P(8), A, F(12), A, P(1), F(7), P(3), A, F(11), P(5), P(14), F(9), A, F(13), A, A],
    &[P(0), F(6), P(2), A, F(10), P(4), P(14), F(8), A, F(12), A, P(1), F(7), P(3), A, F(11), P(5), P(15), F(9), A, F(13), A, A],
    &[P(0), F(6), P(2), A, F(10), F(14), P(4), P(8), A, F(12), A, P(1), F(7), P(3), A, F(11), F(15), P(5), P(16), F(9), A, F(13), A, A],
    &[P(0), F(6), P(2), A, F(10), F(14), P(4), P(16), F(8), A, F(12), A, P(1), F(7), P(3), A, F(11), F(15), P(5), P(17), F(9), A, F(13), A, A],
    &[P(0), F(6), F(14), P(2), F(10), A, P(4), F(12), P(8), F(16), A, A, P(1), F(7), F(15), P(3), F(11), A, P(5), F(13), P(18), F(9), F(17), A, A, A],
    &[P(0), F(6), F(14), P(2), F(10), A, P(4), F(12), P(18), F(8), F(16), A, A, P(1), F(7), F(15), P(3), F(11), A, P(5), F(13), P(19), F(9), F(17), A, A, A],
    &[P(0), F(6), F(14), P(2), F(10), A, F(18), P(4), F(12), P(8), F(16), A, A, P(1), F(7), F(15), P(3), F(11), A, F(19), P(5), F(13), P(20), F(9), F(17), A, A, A],
    &[P(0), F(6), F(14), P(2), F(10), A, F(18), P(4), F(12), P(20), F(8), F(16), A, A, P(1), F(7), F(15), P(3), F(11), A, F(19), P(5), F(13), P(21), F(9), F(17), A, A, A],
    &[P(0), F(6), F(14), P(2), F(10), A, F(18), P(4), F(12), P(8), F(16), A, F(20), A, P(1), F(7), F(15), P(3), F(11), A, F(19), P(5), F(13), P(22), F(9), F(17), A, F(21), A, A],
    &[P(0), F(6), F(14), P(2), F(10), A, F(18), P(4), F(12), P(22), F(8), F(16), A, F(20), A, P(1), F(7), F(15), P(3), F(11), A, F(19), P(5), F(13), P(23), F(9), F(17), A, F(21), A, A],
    &[P(0), F(6), F(14), P(2), F(10), A, F(18), F(22), P(4), F(12), P(8), F(16), A, F(20), A, P(1), F(7), F(15), P(3), F(11), A, F(19), F(23), P(5), F(13), P(24), F(9), F(17), A, F(21), A, A],
    &[P(0), F(6), F(14), P(2), F(10), A, F(18), F(22), P(4), F(12), P(24), F(8), F(16), A, F(20), A, P(1), F(7), F(15), P(3), F(11), A, F(19), F(23), P(5), F(13), P(25), F(9), F(17), A, F(21), A, A],
    &[P(0), F(6), F(14), F(22), P(2), F(10), F(18), A, P(4), F(12), F(20), P(8), F(16), F(24), A, A, P(1), F(7), F(15), F(23), P(3), F(11), F(19), A, P(5), F(13), F(21), P(26), F(9), F(17), F(25), A, A, A],
    &[P(0), F(6), F(14), F(22), P(2), F(10), F(18), A, P(4), F(12), F(20), P(26), F(8), F(16), F(24), A, A, P(1), F(7), F(15), F(23), P(3), F(11), F(19), A, P(5), F(13), F(21), P(27), F(9), F(17), F(25), A, A, A],
    &[P(0), F(6), F(14), F(22), P(2), F(10), F(18), A, F(26), P(4), F(12), F(20), P(8), F(16), F(24), A, A, P(1), F(7), F(15), F(23), P(3), F(11), F(19), A, F(27), P(5), F(13), F(21), P(28), F(9), F(17), F(25), A, A, A],
    &[P(0), F(6), F(14), F(22), P(2), F(10), F(18), A, F(26), P(4), F(12), F(20), P(28), F(8), F(16), F(24), A, A, P(1), F(7), F(15), F(23), P(3), F(11), F(19), A, F(27), P(5), F(13), F(21), P(29), F(9), F(17), F(25), A, A, A],
    &[P(0), F(6), F(14), F(22), P(2), F(10), F(18), A, F(26), P(4), F(12), F(20), P(8), F(16), F(24), A, F(28), A, P(1), F(7), F(15), F(23), P(3), F(11), F(19), A, F(27), P(5), F(13), F(21), P(30), F(9), F(17), F(25), A, F(29), A, A],
];

fn run(prog: &[Op], a: &[f64], b: &[f64]) -> f64 {
    let mut st = [0.0f64; 32];
    let mut sp = 0;
    for op in prog {
        match *op {
            P(i) => {
                st[sp] = a[i as usize] * b[i as usize] + 0.0;
                sp += 1;
            }
            F(i) => st[sp - 1] = a[i as usize].mul_add(b[i as usize], st[sp - 1]),
            A => {
                sp -= 1;
                st[sp - 1] += st[sp];
            }
        }
    }
    debug_assert_eq!(sp, 1);
    st[0]
}

/// sum(a[i] * b[i]) as Accelerate's dgemm computes one element of A @ B (k = a.len()).
pub fn dot(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len();
    assert_eq!(n, b.len());
    if n < 46 {
        let mut s = 0.0f64;
        for i in 0..n {
            s = a[i].mul_add(b[i], s);
        }
        return s;
    }
    let mut tot: Option<f64> = None;
    let full = n / 32;
    for k in 0..full {
        let v = run(BLOCK, &a[32 * k..32 * k + 32], &b[32 * k..32 * k + 32]);
        tot = Some(match tot {
            None => v,
            Some(t) => t + v,
        });
    }
    let t = n % 32;
    let mut s = tot.unwrap();
    if t > 0 {
        s += run(TAILS[t], &a[n - t..], &b[n - t..]);
    }
    s
}
