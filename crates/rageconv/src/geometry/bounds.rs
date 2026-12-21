//! Port of rageconv/geometry/bounds.py: meshlet culling words (A high half, C, D).
//!
//! The bounding-sphere and cone axis algorithm is a port of zeux/meshoptimizer computeBoundingSphere /
//! meshopt_computeMeshletBounds (MIT licence, Copyright (c) 2016-2026 Arseny Kapoulkine), via the Python.
//! Evaluation orders reproduce numpy on this machine: `points @ axes.T` (Accelerate sgemm, npx::axes7_dot),
//! 1-D `np.linalg.norm` (sdot / ddot orders), row reductions left to right.
use super::npx::{
    axes7_dot, f16_bits_to_f64, f64_to_f16_bits, matvec3_f32, matvec3_f64, norm1d_f32, norm1d_f64,
    norm_row_f32, rint,
};

const S3: f32 = 0.57735026;
const AXES7: [[f32; 3]; 7] = [
    [1.0, 0.0, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, 0.0, 1.0],
    [S3, S3, S3],
    [-S3, S3, S3],
    [S3, -S3, S3],
    [S3, S3, -S3],
];
pub const CONE_MIN_DP: f64 = 0.1;
pub const CENTRE_BIAS: f64 = 2047.5;

fn sub3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// Port of meshoptimizer computeBoundingSphere (radii 0), float32. -> (centre, radius as f64)
pub fn bounding_sphere(p: &[[f32; 3]], naxes: usize) -> ([f32; 3], f64) {
    let n = p.len();
    let mut pmin = [0usize; 7];
    let mut pmax = [0usize; 7];
    let mut tmin = [f32::NAN; 7];
    let mut tmax = [f32::NAN; 7];
    for (i, &q) in p.iter().enumerate() {
        let last_odd = n % 2 == 1 && i == n - 1;
        for j in 0..naxes {
            let t = if naxes == 7 {
                axes7_dot(q, AXES7[j], j, last_odd)
            } else {
                q[j]
            };
            // np.argmin / np.argmax: first extreme (NaN wins, first NaN)
            if i == 0 {
                tmin[j] = t;
                tmax[j] = t;
                continue;
            }
            if !tmin[j].is_nan() && (t < tmin[j] || t.is_nan()) {
                tmin[j] = t;
                pmin[j] = i;
            }
            if !tmax[j].is_nan() && (t > tmax[j] || t.is_nan()) {
                tmax[j] = t;
                pmax[j] = i;
            }
        }
    }
    let mut paxis = 0;
    let mut dbest = f32::NAN;
    let mut any_pos = false;
    for j in 0..naxes {
        let d = norm_row_f32(sub3(p[pmax[j]], p[pmin[j]]));
        if d > 0.0 {
            any_pos = true;
        }
        if j == 0 || (!dbest.is_nan() && (d > dbest || d.is_nan())) {
            dbest = d;
            paxis = j;
        }
    }
    if !any_pos {
        paxis = 0;
    }
    let p1 = p[pmin[paxis]];
    let p2 = p[pmax[paxis]];
    let dd = norm1d_f32(sub3(p2, p1));
    let k: f32 = if dd > 0.0 { 0.5 } else { 0.0 };
    let d21 = sub3(p2, p1);
    let mut c = [p1[0] + d21[0] * k, p1[1] + d21[1] * k, p1[2] + d21[2] * k];
    let mut r = dd / 2.0;
    for &q in p {
        let e = sub3(q, c);
        let dq = (e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt();
        if dq > r {
            let kk = if dq > 0.0 { (dq - r) / (2.0 * dq) } else { 0.0 };
            c = [c[0] + kk * e[0], c[1] + kk * e[1], c[2] + kk * e[2]];
            r = (r + dq) / 2.0;
        }
    }
    (c, r as f64)
}

/// Unit triangle normals (float32) of the non-degenerate triangles.
pub fn triangle_normals(p: &[[f32; 3]], tris: &[[usize; 3]]) -> Vec<[f32; 3]> {
    let mut out = Vec::with_capacity(tris.len());
    for t in tris {
        let a = sub3(p[t[1]], p[t[0]]);
        let b = sub3(p[t[2]], p[t[0]]);
        let n = [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ];
        let l = norm_row_f32(n);
        if l > 0.0 {
            out.push([n[0] / l, n[1] / l, n[2] / l]);
        }
    }
    out
}

/// -> (centre, radius, axis or None, mindp)
pub fn cluster_bounds(
    p: &[[f32; 3]],
    tris: &[[usize; 3]],
) -> ([f32; 3], f64, Option<[f32; 3]>, f64) {
    let corners: Vec<[f32; 3]> = tris.iter().flatten().map(|&i| p[i]).collect();
    let (c, r) = bounding_sphere(&corners, 7);
    let nrm = triangle_normals(p, tris);
    if nrm.is_empty() {
        return (c, r, None, -1.0);
    }
    let (mut a, _) = bounding_sphere(&nrm, 3);
    let l = norm1d_f32(a);
    if l > 0.0 {
        a = [a[0] / l, a[1] / l, a[2] / l];
    }
    let dots = matvec3_f32(&nrm, a);
    let mut mindp = dots[0];
    for &d in &dots[1..] {
        if !mindp.is_nan() && (d < mindp || d.is_nan()) {
            mindp = d;
        }
    }
    (c, r, Some(a), mindp as f64)
}

pub fn f16_up(x: f64) -> Result<u16, String> {
    let mut h = f64_to_f16_bits(x) as u32;
    while f16_bits_to_f64(h as u16) < x {
        h += 1;
    }
    if h >= 0x7C00 {
        return Err("radius exceeds f16 range".into());
    }
    Ok(h as u16)
}

/// -> (A high half, C, D low 12 bits)
pub fn encode_sphere(
    centre: [f32; 3],
    radius: f64,
    points: Option<&[[f64; 3]]>,
) -> Result<(u32, u32, u32), String> {
    let c = centre.map(|x| x as f64);
    if !c.iter().all(|x| x.is_finite()) || !radius.is_finite() || radius < 0.0 {
        return Err("invalid meshlet sphere".into());
    }
    // Keep the verified e=0 representation for large models. Only the culling
    // centre is clamped. The radius below covers the full displacement and
    // every vertex, so geometry outside the centre grid remains visible.
    let f = c.map(|x| (rint(x * 16.0) + 2047.0).clamp(0.0, 4095.0));
    let fi = f.map(|x| x as i64);
    let cd = f.map(|x| (x - CENTRE_BIAS) / 16.0);
    let mut r = radius + norm1d_f64([c[0] - cd[0], c[1] - cd[1], c[2] - cd[2]]);
    if let Some(pts) = points {
        if !pts.is_empty() {
            let mut m = f64::NAN;
            for (i, q) in pts.iter().enumerate() {
                let d = [q[0] - cd[0], q[1] - cd[1], q[2] - cd[2]];
                let v = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                if i == 0 || (!m.is_nan() && (v > m || v.is_nan())) {
                    m = v;
                }
            }
            // Python max(r, m): r unless m > r
            if m > r {
                r = m;
            }
        }
    }
    Ok((
        (f16_up(r)? as u32) << 16,
        (fi[0] | fi[1] << 12) as u32,
        fi[2] as u32,
    ))
}

fn oct_dec(u: f64, v: f64) -> [f64; 3] {
    let z = 1.0 - u.abs() - v.abs();
    let (x, y) = if z < 0.0 {
        (
            (1.0 - v.abs()) * 1f64.copysign(u),
            (1.0 - u.abs()) * 1f64.copysign(v),
        )
    } else {
        (u, v)
    };
    let a = [x, y, z];
    let l = norm1d_f64(a);
    [a[0] / l, a[1] / l, a[2] / l]
}

/// -> (axis, cutoff) or None for 'no cone'.
pub fn decode_cone(d: u32) -> Option<([f64; 3], f64)> {
    if d >> 12 == 0 {
        return None;
    }
    let (u6, v6, c6) = ((d >> 14) & 63, (d >> 20) & 63, (d >> 26) & 63);
    Some((
        oct_dec(
            (u6 as f64 + 0.5) / 31.5 - 1.0,
            (v6 as f64 + 0.5) / 31.5 - 1.0,
        ),
        1.0 - c6 as f64 / 32.0,
    ))
}

pub fn decode_sphere(a: u32, c: u32, d: u32) -> ([f64; 3], f64) {
    let e = (c >> 28) & 0xF;
    let s = 2f64.powi(e as i32 - 4);
    let f = [
        (c & 0xFFF) as f64,
        ((c >> 12) & 0xFFF) as f64,
        (d & 0xFFF) as f64,
    ];
    (
        f.map(|x| (x - CENTRE_BIAS) * s),
        f16_bits_to_f64((a >> 16) as u16),
    )
}

#[test]
fn oversized_meshlets_keep_their_vertices_inside_the_encoded_sphere() {
    for x in [-310., 285.] {
        let (a, c, d) = encode_sphere([x, 0., 0.], 4., None).unwrap();
        let (decoded, radius) = decode_sphere(a, c, d);
        assert_eq!(c >> 28, 0);
        assert!(radius >= (decoded[0] - x as f64).abs() + 4.);
    }
    assert!(encode_sphere([f32::INFINITY, 0., 0.], 1., None).is_err());
}

/// D bits 12-31 for a cone around unit triangle normals (conservative), 0 = no cone.
pub fn encode_cone(axis: Option<[f32; 3]>, normals: &[[f32; 3]]) -> u32 {
    let axis = match axis {
        Some(a) if !normals.is_empty() => a,
        _ => return 0,
    };
    let a = axis.map(|x| x as f64);
    let s = a[0].abs() + a[1].abs() + a[2].abs();
    if s == 0.0 {
        return 0;
    }
    let p = [a[0] / s, a[1] / s, a[2] / s];
    let (u, v) = if p[2] < 0.0 {
        (
            (1.0 - p[1].abs()) * 1f64.copysign(p[0]),
            (1.0 - p[0].abs()) * 1f64.copysign(p[1]),
        )
    } else {
        (p[0], p[1])
    };
    let u6 = ((u + 1.0) * 31.5).floor().max(0.0).min(63.0) as u32;
    let v6 = ((v + 1.0) * 31.5).floor().max(0.0).min(63.0) as u32;
    let ad = oct_dec(
        (u6 as f64 + 0.5) / 31.5 - 1.0,
        (v6 as f64 + 0.5) / 31.5 - 1.0,
    );
    let nf: Vec<[f64; 3]> = normals.iter().map(|n| n.map(|x| x as f64)).collect();
    let dots = matvec3_f64(&nf, ad);
    let mut mindp = dots[0];
    for &d in &dots[1..] {
        if !mindp.is_nan() && (d < mindp || d.is_nan()) {
            mindp = d;
        }
    }
    if mindp <= CONE_MIN_DP {
        return 0;
    }
    let cut = (1.0 - mindp * mindp).sqrt();
    let c6 = ((1.0 - cut) * 32.0).floor() as i64;
    if c6 <= 0 {
        return 0;
    }
    let c6 = c6.min(63) as u32;
    (u6 << 2 | v6 << 8 | c6 << 14) << 12
}

/// (A high half, C, D) for a meshlet given its global triangles and vertex list.
pub fn meshlet_words(
    p: &[[f32; 3]],
    tris: &[[usize; 3]],
    vertices: &[usize],
) -> Result<(u32, u32, u32), String> {
    let (c, r, axis, mindp) = cluster_bounds(p, tris);
    let pts: Vec<[f64; 3]> = vertices.iter().map(|&v| p[v].map(|x| x as f64)).collect();
    let (a_hi, cw, mut d) = encode_sphere(c, r, Some(&pts))?;
    if axis.is_some() && mindp > CONE_MIN_DP {
        d |= encode_cone(axis, &triangle_normals(p, tris));
    }
    Ok((a_hi, cw, d))
}
