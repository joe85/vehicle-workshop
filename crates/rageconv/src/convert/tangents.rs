//! Port of rageconv/convert/tangents.py: derive per-vertex tangents (Lengyel UV-gradient accumulation,
//! Gram-Schmidt against the normal, handedness from the accumulated bitangent). float64 throughout,
//! accumulation in np.add.at order (all first corners, then second, then third).
use crate::geometry::npx::{ints, rows_f64};
use crate::value::{Dict, NdArray, Value};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TangentStats {
    pub derived: usize,
    pub degenerate_fallback: usize,
    pub degenerate_uv_triangles: usize,
}

impl TangentStats {
    pub fn to_dict(&self) -> Dict {
        let mut d = Dict::new();
        d.set("derived", Value::Int(self.derived as i128));
        d.set(
            "degenerate_fallback",
            Value::Int(self.degenerate_fallback as i128),
        );
        d.set(
            "degenerate_uv_triangles",
            Value::Int(self.degenerate_uv_triangles as i128),
        );
        d
    }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// -> ((n, 4) float32 tangents with w = handedness, stats)
pub fn derive_tangents_rows(
    pos: &[[f64; 3]],
    nrm: &[[f64; 3]],
    uv: &[[f64; 2]],
    tris: &[[usize; 3]],
) -> (Vec<[f32; 4]>, TangentStats) {
    let n = pos.len();
    let nt = tris.len();
    let mut sdir = Vec::with_capacity(nt);
    let mut tdir = Vec::with_capacity(nt);
    let mut nbad_uv = 0;
    for t in tris {
        let (i0, i1, i2) = (t[0], t[1], t[2]);
        let e1 = [
            pos[i1][0] - pos[i0][0],
            pos[i1][1] - pos[i0][1],
            pos[i1][2] - pos[i0][2],
        ];
        let e2 = [
            pos[i2][0] - pos[i0][0],
            pos[i2][1] - pos[i0][1],
            pos[i2][2] - pos[i0][2],
        ];
        let d1 = [uv[i1][0] - uv[i0][0], uv[i1][1] - uv[i0][1]];
        let d2 = [uv[i2][0] - uv[i0][0], uv[i2][1] - uv[i0][1]];
        let det = d1[0] * d2[1] - d2[0] * d1[1];
        let ok = det.abs() > 1e-20;
        if !ok {
            nbad_uv += 1;
        }
        let r = if ok { 1.0 / det } else { 0.0 };
        sdir.push(std::array::from_fn::<f64, 3, _>(|c| {
            (e1[c] * d2[1] - e2[c] * d1[1]) * r
        }));
        tdir.push(std::array::from_fn::<f64, 3, _>(|c| {
            (e2[c] * d1[0] - e1[c] * d2[0]) * r
        }));
    }
    let mut tt = vec![[0f64; 3]; n];
    let mut bb = vec![[0f64; 3]; n];
    for corner in 0..3 {
        for (k, t) in tris.iter().enumerate() {
            let v = t[corner];
            for c in 0..3 {
                tt[v][c] += sdir[k][c];
            }
        }
        for (k, t) in tris.iter().enumerate() {
            let v = t[corner];
            for c in 0..3 {
                bb[v][c] += tdir[k][c];
            }
        }
    }
    let mut out = Vec::with_capacity(n);
    let mut nbad = 0;
    for i in 0..n {
        let nr = nrm[i];
        let d = dot(nr, tt[i]);
        let mut t = [
            tt[i][0] - nr[0] * d,
            tt[i][1] - nr[1] * d,
            tt[i][2] - nr[2] * d,
        ];
        let mut ln = dot(t, t).sqrt();
        if ln < 1e-12 {
            nbad += 1;
            let a = if nr[0].abs() < 0.9 {
                [1.0, 0.0, 0.0]
            } else {
                [0.0, 1.0, 0.0]
            };
            let d = dot(nr, a);
            t = [a[0] - nr[0] * d, a[1] - nr[1] * d, a[2] - nr[2] * d];
            ln = dot(t, t).sqrt();
        }
        let t = [t[0] / ln, t[1] / ln, t[2] / ln];
        let cr = [
            nr[1] * t[2] - nr[2] * t[1],
            nr[2] * t[0] - nr[0] * t[2],
            nr[0] * t[1] - nr[1] * t[0],
        ];
        let w = if dot(cr, bb[i]) < 0.0 { -1.0 } else { 1.0 };
        out.push([t[0] as f32, t[1] as f32, t[2] as f32, w as f32]);
    }
    (
        out,
        TangentStats {
            derived: n,
            degenerate_fallback: nbad,
            degenerate_uv_triangles: nbad_uv,
        },
    )
}

/// `derive_tangents(pos, nrm, uv, tris)` on arrays: nrm may have more than 3 columns (first 3 used).
pub fn derive_tangents(
    pos: &NdArray,
    nrm: &NdArray,
    uv: &NdArray,
    tris: &NdArray,
) -> (NdArray, TangentStats) {
    let t: Vec<[usize; 3]> = ints(tris)
        .chunks_exact(3)
        .map(|c| [c[0] as usize, c[1] as usize, c[2] as usize])
        .collect();
    let (out, st) = derive_tangents_rows(
        &rows_f64::<3>(pos),
        &rows_f64::<3>(nrm),
        &rows_f64::<2>(uv),
        &t,
    );
    let flat: Vec<f32> = out.iter().flatten().copied().collect();
    (NdArray::from_f32(vec![out.len(), 4], &flat), st)
}
