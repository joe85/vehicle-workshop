//! Port of rageconv/convert/geometry.py: GTA V IR geometry -> native GTA VI vertex/meshlet blocks,
//! with error metrics.
use super::tangents::{derive_tangents, derive_tangents_rows};
use crate::geometry::encode::{decode_geometry, encode_geometry, EncodeOptions, EncodedGeometry};
use crate::geometry::npx::{ints, ncols, np_max, rows_f32, rows_f64, take_rows};
use crate::ir::{ConversionReport, Geometry, VertexData};
use crate::npcompat::pairwise_sum;
use crate::value::{Dict, NdArray, Value};

fn max_nan(v: impl IntoIterator<Item = f64>) -> f64 {
    let mut it = v.into_iter();
    let mut m = it.next().expect("max of empty array");
    for x in it {
        m = np_max(m, x);
    }
    m
}

/// Angular error (deg) per row between two (n,3) float64 sets (each normalised first).
fn ang(a: &[[f64; 3]], b: &[[f64; 3]]) -> Vec<f64> {
    let unit = |v: [f64; 3]| {
        let l = np_max((v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt(), 1e-30);
        [v[0] / l, v[1] / l, v[2] / l]
    };
    a.iter()
        .zip(b)
        .map(|(&x, &y)| {
            let (x, y) = (unit(x), unit(y));
            let c = x[0] * y[0] + x[1] * y[1] + x[2] * y[2];
            crate::geometry::npx::clip(c, -1.0, 1.0).acos() * (180.0 / std::f64::consts::PI)
        })
        .collect()
}

/// V vehicles: weights (255,0,0,0) -> one palette index per vertex ((n,1) u16), None if truly weighted.
fn rigid_single_bone(vd: &VertexData) -> Option<Vec<u16>> {
    let (w, bi) = (vd.blend_weights.as_ref()?, vd.blend_indices.as_ref()?);
    let (kw, kb) = (ncols(w), ncols(bi));
    let n = w.shape[0];
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let row: Vec<i128> = (0..kw).map(|j| w.get_int(i * kw + j)).collect();
        let mx = *row.iter().max()?;
        if mx != 255 {
            return None;
        }
        let am = row.iter().position(|&x| x == mx).unwrap();
        out.push(bi.get_int(i * kb + am) as u16);
    }
    Some(out)
}

fn tris_of(a: &NdArray) -> Vec<[usize; 3]> {
    ints(a)
        .chunks_exact(3)
        .map(|c| [c[0] as usize, c[1] as usize, c[2] as usize])
        .collect()
}

/// Repair source meshes failing the agreement check only when winding is unambiguous.
pub fn repair_mesh_normals(
    v: &VertexData,
    triangles: &NdArray,
    report: &mut ConversionReport,
    where_: &str,
) -> VertexData {
    let mut result = v.clone();
    repair_normals(&mut result, &mut triangles.clone(), true, false, report, where_);
    result
}

/// When the secondary livery becomes the base texture, bring its UV set
/// along. Some models include a dummy all-zero second stream.
pub fn use_livery_uv(v: &mut VertexData) -> bool {
    let Some(Some(uv)) = v.uvs.get(1) else { return false };
    if uv.shape != [v.count(), 2] || v.count() < 3 {
        return false;
    }
    let coords = rows_f32::<2>(uv);
    if !coords.iter().flatten().all(|x| x.is_finite())
        || !(0..2).all(|k| coords.iter().any(|row| row[k] != coords[0][k]))
    {
        return false;
    }
    v.uvs[0] = Some(uv.clone());
    v.tangents = None;
    true
}

/// Use the same surface orientation for gallery lighting and native geometry.
pub fn repair_surface(g: &mut Geometry, smooth: bool, report: &mut ConversionReport, label: &str) {
    repair_normals(&mut g.vertices, &mut g.indices, smooth, true, report, label);
}

fn repair_normals(
    v: &mut VertexData,
    triangles: &mut NdArray,
    smooth: bool,
    repair_inconsistent: bool,
    report: &mut ConversionReport,
    where_: &str,
) {
    let normals = match &v.normals {
        Some(n) if matches!(triangles.shape.as_slice(), [count, 3] if *count >= 8) => n,
        _ => return,
    };
    let p = rows_f32::<3>(&v.positions);
    let n = rows_f32::<3>(normals);
    let tris = tris_of(triangles);
    if n.len() != p.len() || tris.iter().flatten().any(|&i| i >= p.len()) {
        return;
    }
    let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let faces: Vec<[f32; 3]> = tris
        .iter()
        .map(|t| {
            let (a, b) = (sub(p[t[1]], p[t[0]]), sub(p[t[2]], p[t[0]]));
            [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ]
        })
        .collect();
    // Nearly perpendicular normals can change sign when the frame is packed.
    // Require a small cosine margin before counting them as reliable.
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let mut positive = 0;
    let mut reliable = 0;
    for (t, &f) in tris.iter().zip(&faces) {
        let s = std::array::from_fn(|c| n[t[0]][c] + n[t[1]][c] + n[t[2]][c]);
        let d = dot(f, s);
        if d > 0.0 {
            positive += 1;
            if d * d > 0.01_f32.powi(2) * dot(f, f) * dot(s, s) {
                reliable += 1;
            }
        }
    }
    let inconsistent = |count: usize| reliable * 4 < count * 3;
    let mut inconsistent_surface = false;
    if repair_inconsistent && inconsistent(tris.len()) {
        let valid: Vec<i64> = faces.iter().enumerate()
            .filter(|(_, f)| **f != [0.; 3])
            .map(|(i, _)| i as i64).collect();
        if valid.is_empty() {
            return;
        }
        if valid.len() < tris.len() {
            *triangles = take_rows(triangles, &valid);
            report.add("approximation", "geometry",
                format!("{where_}: removed {} zero-area triangles", tris.len() - valid.len()));
        }
        inconsistent_surface = inconsistent(valid.len());
    }
    if !inconsistent_surface && (!smooth || positive != tris.len()) {
        return;
    }
    let mut sums = vec![[0f32; 3]; p.len()];
    for corner in 0..3 {
        for (t, f) in tris.iter().zip(&faces) {
            for c in 0..3 {
                sums[t[corner]][c] += f[c];
            }
        }
    }
    let length: Vec<f32> = sums
        .iter()
        .map(|s| (s[0] * s[0] + s[1] * s[1] + s[2] * s[2]).sqrt())
        .collect();
    let used: Vec<bool> = length.iter().map(|&l| l > 1e-12f32).collect();
    if !used.iter().any(|&u| u) {
        return;
    }
    for i in 0..sums.len() {
        if used[i] {
            for c in 0..3 {
                sums[i][c] /= length[i];
            }
        }
    }
    let agreement: Vec<f32> = (0..sums.len())
        .map(|i| sums[i][0] * n[i][0] + sums[i][1] * n[i][1] + sums[i][2] * n[i][2])
        .collect();
    let mut au: Vec<f32> = (0..sums.len())
        .filter(|&i| used[i])
        .map(|i| agreement[i])
        .collect();
    let median = if au.iter().any(|x| x.is_nan()) {
        f32::NAN
    } else {
        au.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let m = au.len();
        if m % 2 == 1 {
            au[m / 2]
        } else {
            (au[m / 2 - 1] + au[m / 2]) / 2.0
        }
    };
    if median >= 0.6f32 && !inconsistent_surface {
        return;
    }
    let mask: Vec<bool> = (0..sums.len())
        .map(|i| used[i] && agreement[i] < 0.6f32)
        .collect();
    let k = ncols(normals);
    let mut nd = normals.clone();
    let es = nd.dtype.size();
    for i in 0..sums.len() {
        if mask[i] {
            // Preserve the authored smoothing of genuinely inverted normals.
            if inconsistent_surface && agreement[i] <= -0.8 {
                sums[i] = n[i].map(|c| -c);
            }
            for c in 0..3 {
                let at = (i * k + c) * es;
                match nd.dtype {
                    crate::value::DType::F32 => {
                        nd.data[at..at + 4].copy_from_slice(&sums[i][c].to_le_bytes())
                    }
                    crate::value::DType::F64 => {
                        nd.data[at..at + 8].copy_from_slice(&(sums[i][c] as f64).to_le_bytes())
                    }
                    _ => panic!("normals must be float"),
                }
            }
        }
    }
    if let Some(Some(uv0)) = v.uvs.first() {
        let pf: Vec<[f64; 3]> = p.iter().map(|x| x.map(|y| y as f64)).collect();
        let (t, _) = derive_tangents_rows(&pf, &rows_f64::<3>(&nd), &rows_f64::<2>(uv0), &tris);
        let flat: Vec<f32> = t.iter().flatten().copied().collect();
        v.tangents = Some(NdArray::from_f32(vec![t.len(), 4], &flat));
    }
    v.normals = Some(nd);
    let cnt = mask.iter().filter(|&&m| m).count();
    report.add(
        "approximation",
        "geometry",
        format!("{where_}: repaired {cnt} source normals from face areas"),
    );
}

#[test]
fn livery_uv_uses_authored_coordinates_and_ignores_empty_channels() {
    let base = NdArray::from_f32(vec![3, 2], &[0.; 6]);
    let artwork = NdArray::from_f32(vec![3, 2], &[0., 0., 1., 0., 0., 1.]);
    let mut v = VertexData {
        positions: NdArray::from_f32(vec![3, 3], &[0.; 9]),
        uvs: vec![Some(base.clone()), Some(base)],
        ..Default::default()
    };
    assert!(!use_livery_uv(&mut v));
    v.uvs[1] = Some(artwork.clone());
    assert!(use_livery_uv(&mut v));
    assert_eq!(v.uvs[0].as_ref().unwrap().data, artwork.data);
}

#[test]
fn reversed_normals_are_repaired_without_reversing_the_faces() {
    let mut g = Geometry::default();
    g.vertices.positions = NdArray::from_f32(vec![3, 3], &[0., 0., 0., 1., 0., 0., 0., 1., 0.]);
    g.vertices.normals = Some(NdArray::from_f32(vec![3, 3], &[0., 0., -1.].repeat(3)));
    let mut faces = [0, 1, 2].repeat(8);
    faces.extend_from_slice(&[0, 1, 1]);
    g.indices = NdArray::from_u16(vec![9, 3], &faces);
    repair_surface(&mut g, false, &mut ConversionReport::default(), "mesh");
    assert_eq!(tris_of(&g.indices), vec![[0, 1, 2]; 8]);
    assert_eq!(g.vertices.normals.as_ref().unwrap().as_f64_vec(), [0., 0., 1.].repeat(3));
    let mut report = ConversionReport::default();
    repair_surface(&mut g, false, &mut report, "mesh");
    assert!(report.items.is_empty());
}

/// Result of `translate_geometry`: the encoded geometry, `enc.used_bones` (a Python attribute set on the
/// EncodedGeometry outside its dataclass fields) and the metrics dict.
pub struct Translated {
    pub enc: EncodedGeometry,
    pub used_bones: Vec<i64>,
    pub metrics: Dict,
}

/// See convert/geometry.py `translate_geometry`.
#[allow(clippy::too_many_arguments)]
pub fn translate_geometry(
    g: &Geometry,
    palette_count: i64,
    report: &mut ConversionReport,
    where_: &str,
    bone_map: Option<&[i64]>,
    needs_index_stream: bool,
    stream_bones: &[i64],
    isolate_bones: &[i64],
) -> Result<Translated, String> {
    let mut vd = g.vertices.clone();
    if vd.tangents.is_none() && vd.normals.is_some() && matches!(vd.uvs.first(), Some(Some(_))) {
        let (t, st) = derive_tangents(
            &vd.positions,
            vd.normals.as_ref().unwrap(),
            vd.uvs[0].as_ref().unwrap(),
            &g.indices,
        );
        vd.tangents = Some(t);
        report.add(
            "approximation",
            "geometry",
            format!(
                "{where_}: derived {} tangents from uv0 (source has none); {} degenerate fallbacks",
                st.derived, st.degenerate_fallback
            ),
        );
    }
    let n = vd.count();
    let mut single = rigid_single_bone(&vd);
    let mut rigid: Option<i64> = None;
    if let (Some(bm), Some(bi)) = (bone_map, vd.blend_indices.as_ref()) {
        let src: Vec<i64> = match &single {
            Some(s) => s.iter().map(|&x| x as i64).collect(),
            None => ints(bi),
        };
        let mx = src.iter().copied().max().unwrap_or(0);
        if mx >= bm.len() as i64 {
            return Err(format!(
                "{where_}: blend index {mx} outside palette of {}",
                bm.len()
            ));
        }
        let lookup = |x: i64| {
            bm[if x < 0 {
                (x + bm.len() as i64) as usize
            } else {
                x as usize
            }] as u16
        };
        let mapped: Vec<u16> = src.iter().map(|&x| lookup(x)).collect();
        if single.is_some() {
            single = Some(mapped);
        } else {
            vd.blend_indices = Some(NdArray::from_u16(bi.shape.clone(), &mapped));
        }
    }
    if needs_index_stream && vd.blend_indices.is_none() {
        let pal: Vec<i64> = bone_map.map(|b| b.to_vec()).unwrap_or_default();
        if pal.len() == 1 {
            let bone = pal[0];
            single = Some(vec![bone as u16; n]);
            report.add(
                "approximation",
                "geometry",
                format!(
                    "{where_}: source has no blend data; target shader needs blend indices (slot 8): every vertex \
                     bound to its only palette bone {bone}"
                ),
            );
        } else {
            report.add(
                "unsupported",
                "geometry",
                format!(
                    "{where_}: target shader needs blend indices (slot 8) but the source geometry has no blend data \
                     and {} palette bones; left without the stream",
                    pal.len()
                ),
            );
        }
    }
    if let Some(s) = &single {
        let mut u: Vec<u16> = s.clone();
        u.sort_unstable();
        u.dedup();
        if u.len() == 1 && (needs_index_stream || stream_bones.contains(&(u[0] as i64))) {
            vd.blend_indices = Some(NdArray::from_u16(vec![n, 1], s));
            vd.blend_weights = Some(NdArray::from_u8(vec![n, 1], &vec![255u8; n]));
            let reason = if needs_index_stream {
                "the target shader carries slot 8 on every native geometry"
            } else {
                "match the index stream of mixed-bone draws on this panel"
            };
            report.add(
                if needs_index_stream { "info" } else { "approximation" },
                "geometry",
                format!(
                    "{where_}: single-bone geometry keeps a per-vertex index stream (bone {}): {reason}",
                    u[0]
                ),
            );
        } else if u.len() == 1 {
            rigid = Some(u[0] as i64);
            vd.blend_indices = None;
            vd.blend_weights = None;
        } else {
            vd.blend_indices = Some(NdArray::from_u16(vec![n, 1], s));
            vd.blend_weights = Some(NdArray::from_u8(vec![n, 1], &vec![255u8; n]));
        }
    } else if let Some(w) = &vd.blend_weights {
        report.add(
            "info",
            "geometry",
            format!("{where_}: weighted skinning kept ({} influences)", ncols(w)),
        );
    }
    let opts = EncodeOptions {
        palette_count: Some(palette_count),
        rigid_bone: rigid,
        isolate_bones,
        ..Default::default()
    };
    let enc = encode_geometry(&vd, &g.indices, &opts)?;
    let mut used: Vec<i64> = vec![0];
    if let Some(r) = rigid {
        used.push(r);
    }
    if let Some(bi) = &vd.blend_indices {
        used.extend(ints(bi));
    }
    used.sort_unstable();
    used.dedup();
    for r in &enc.report {
        report.add(
            "info",
            "geometry",
            format!("{where_}: {}", r.as_str().unwrap_or_default()),
        );
    }
    let m = metrics(&vd, &g.indices, &enc)?;
    Ok(Translated {
        enc,
        used_bones: used,
        metrics: m,
    })
}

fn sign(x: f32) -> f32 {
    if x.is_nan() {
        f32::NAN
    } else if x > 0.0 {
        1.0
    } else if x < 0.0 {
        -1.0
    } else {
        0.0
    }
}

/// Decode the encoded blocks independently and compare to the source (after remap).
pub fn metrics(
    src_vd: &VertexData,
    src_idx: &NdArray,
    enc: &EncodedGeometry,
) -> Result<Dict, String> {
    let (vd2, tris2) = decode_geometry(
        &enc.vertex_block,
        &enc.meshlet_block,
        Some(&enc.declaration),
    )?;
    let remap = ints(&enc.remap);
    let mut m = Dict::new();
    m.set("vertices", Value::Int(src_vd.count() as i128));
    m.set("triangles", Value::Int(src_idx.shape[0] as i128));
    let p0 = rows_f64::<3>(&take_rows(&src_vd.positions, &remap));
    let p2 = rows_f64::<3>(&vd2.positions);
    let d: Vec<f64> = p0
        .iter()
        .zip(&p2)
        .map(|(a, b)| {
            let e = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
            (e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt() * 1000.0
        })
        .collect();
    m.set("pos_err_mm_max", Value::Float(max_nan(d.iter().copied())));
    m.set(
        "pos_err_mm_mean",
        Value::Float(pairwise_sum(&d) / d.len() as f64),
    );
    if let (Some(n1), Some(n2)) = (&src_vd.normals, &vd2.normals) {
        let a = ang(&rows_f64::<3>(&take_rows(n1, &remap)), &rows_f64::<3>(n2));
        m.set(
            "normal_err_deg_max",
            Value::Float(max_nan(a.iter().copied())),
        );
        m.set(
            "normal_err_deg_mean",
            Value::Float(pairwise_sum(&a) / a.len() as f64),
        );
    }
    if let (Some(t1), Some(t2)) = (&src_vd.tangents, &vd2.tangents) {
        let t1r = take_rows(t1, &remap);
        let a = ang(&rows_f64::<3>(&t1r), &rows_f64::<3>(t2));
        m.set(
            "tangent_err_deg_max",
            Value::Float(max_nan(a.iter().copied())),
        );
        let (k1, k2) = (ncols(&t1r), ncols(t2));
        let mism = (0..t1r.shape[0])
            .filter(|&i| {
                let (a, b) = (
                    sign(t1r.get_f64(i * k1 + 3) as f32),
                    sign(t2.get_f64(i * k2 + 3) as f32),
                );
                a != b || a.is_nan()
            })
            .count();
        m.set("handedness_mismatch", Value::Int(mism as i128));
    }
    for (c, u) in src_vd.uvs.iter().enumerate() {
        let Some(u) = u else { continue };
        let u2 = vd2.uvs.get(c).and_then(|x| x.as_ref());
        let v = match u2 {
            None => Value::None,
            Some(u2) => {
                let a = rows_f32::<2>(&take_rows(u, &remap));
                let b = rows_f32::<2>(u2);
                let diffs = a
                    .iter()
                    .zip(&b)
                    .flat_map(|(x, y)| [(x[0] - y[0]).abs(), (x[1] - y[1]).abs()]);
                Value::Float(max_nan(diffs.map(|x| x as f64)))
            }
        };
        m.set(format!("uv{c}_err_max"), v);
    }
    // topology: same triangle multiset with winding, in source vertex ids (columns sorted independently)
    let canon = |t: &[[i64; 3]]| -> Vec<[i64; 3]> {
        let rolled: Vec<[i64; 3]> = t
            .iter()
            .map(|x| {
                let k = (0..3).fold(0, |b, j| if x[j] < x[b] { j } else { b });
                [x[k], x[(k + 1) % 3], x[(k + 2) % 3]]
            })
            .collect();
        let mut cols: [Vec<i64>; 3] =
            std::array::from_fn(|j| rolled.iter().map(|r| r[j]).collect());
        for c in cols.iter_mut() {
            c.sort_unstable();
        }
        (0..rolled.len())
            .map(|i| [cols[0][i], cols[1][i], cols[2][i]])
            .collect()
    };
    let src: Vec<[i64; 3]> = ints(src_idx)
        .chunks_exact(3)
        .map(|c| [c[0], c[1], c[2]])
        .collect();
    let inv: Vec<[i64; 3]> = tris2.iter().map(|t| t.map(|x| remap[x as usize])).collect();
    m.set(
        "topology_identical",
        Value::Bool(canon(&src) == canon(&inv)),
    );
    Ok(m)
}
