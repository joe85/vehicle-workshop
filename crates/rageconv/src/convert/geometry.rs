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
    repair_normals(&mut result, &mut triangles.clone(), false, report, where_);
    result
}

/// Some models include a dummy all-zero second stream.
pub(crate) fn livery_coords(v: &VertexData) -> Option<Vec<[f32; 2]>> {
    let uv = v.uvs.get(1)?.as_ref()?;
    if uv.shape != [v.count(), 2] || v.count() < 3 {
        return None;
    }
    let coords = rows_f32::<2>(uv);
    if !coords.iter().flatten().all(|x| x.is_finite())
        || !(0..2).all(|k| coords.iter().any(|row| row[k] != coords[0][k]))
    {
        return None;
    }
    Some(coords)
}

/// When the secondary livery becomes the base texture, bring its UV set along.
pub fn use_livery_uv(v: &mut VertexData) -> bool {
    if livery_coords(v).is_none() { return false; }
    v.uvs[0] = v.uvs[1].clone();
    v.tangents = None;
    true
}

/// Use the same surface orientation for gallery lighting and native geometry.
pub fn repair_surface(g: &mut Geometry, report: &mut ConversionReport, label: &str) {
    repair_normals(&mut g.vertices, &mut g.indices, true, report, label);
}

fn repair_normals(
    v: &mut VertexData,
    triangles: &mut NdArray,
    repair_inconsistent: bool,
    report: &mut ConversionReport,
    where_: &str,
) {
    let normals = match &v.normals {
        Some(n) if matches!(triangles.shape.as_slice(), [count, 3] if *count >= 8) => n,
        _ => return,
    };
    let p = rows_f32::<3>(&v.positions);
    // The packed frame stores direction only. A dot product against the
    // raw source (often scaled with the object) is not a cosine.
    let n: Vec<_> = rows_f32::<3>(normals).into_iter().map(|v| {
        let len = v[0].hypot(v[1]).hypot(v[2]);
        if len.is_normal() { v.map(|x| x / len) } else { [0.; 3] }
    }).collect();
    let tris = tris_of(triangles);
    if n.len() != p.len() || tris.iter().flatten().any(|&i| i >= p.len()) {
        return;
    }
    let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    // Small triangles can change orientation on the native position grid.
    // Measure the geometry the reader sees, leaving source coordinates intact.
    use crate::geometry::formats::{dequantise, quant_params, quantise};
    let grid = quant_params(&p);
    let packed = dequantise(&quantise(&p, &grid), grid.offset, grid.scale, grid.k);
    let faces: Vec<[f32; 3]> = tris
        .iter()
        .map(|t| {
            let edge = |i| sub(packed[i], packed[t[0]]);
            let (a, b) = (edge(t[1]), edge(t[2]));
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
    // Winding and vertex-normal agreement are independent. Even mostly
    // front-facing triangles can have bad normals on simplified LODs.
    if !repair_inconsistent && positive != tris.len() {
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
        if inconsistent_surface {
            split_conflicting_normals(v, triangles, &tris, &faces, report, where_);
        }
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
    if inconsistent_surface {
        split_conflicting_normals(v, triangles, &tris, &faces, report, where_);
    }
}

// A vertex shared by both sides of a sheet cannot have one normal that
// agrees with both windings. Keep the original triangle order and clone
// only conflicting corners when area-weighted repair was insufficient.
fn split_conflicting_normals(
    v: &mut VertexData,
    triangles: &mut NdArray,
    tris: &[[usize; 3]],
    faces: &[[f32; 3]],
    report: &mut ConversionReport,
    label: &str,
) {
    let n = rows_f32::<3>(v.normals.as_ref().unwrap());
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    // Zero-area triangles were already removed from the output indices.
    let valid = || tris.iter().zip(faces).filter(|(_, f)| **f != [0.; 3]);
    let agrees = |t: &[usize; 3], f: [f32; 3]| {
        let sum = std::array::from_fn(|k| n[t[0]][k] + n[t[1]][k] + n[t[2]][k]);
        let d = dot(f, sum);
        d > 0. && d * d > 0.01_f32.powi(2) * dot(f, f) * dot(sum, sum)
    };
    let count = triangles.shape[0];
    if count < 8 || valid().filter(|(t, f)| agrees(t, **f)).count() * 4 >= count * 3 {
        return;
    }

    let mut order: Vec<i64> = (0..n.len() as i64).collect();
    let mut normals = n.clone();
    let mut flipped = vec![None; n.len()];
    let mut indices = Vec::with_capacity(count * 3);
    for (t, &face) in valid() {
        if agrees(t, face) {
            indices.extend(t.map(|i| i as u32));
            continue;
        }
        let length = dot(face, face).sqrt();
        if !length.is_normal() { return; }
        let unit = face.map(|x| x / length);
        for &i in t {
            let cosine = dot(n[i], unit);
            let index = if cosine > 0.01 {
                i
            } else if cosine < -0.01 {
                // Reuse the opposite smooth normal across adjoining back faces.
                *flipped[i].get_or_insert_with(|| {
                    order.push(i as i64);
                    normals.push(n[i].map(|x| -x));
                    order.len() - 1
                })
            } else {
                // Missing or grazing normals have no reliable sign.
                order.push(i as i64);
                normals.push(unit);
                order.len() - 1
            };
            indices.push(index as u32);
        }
    }
    if order.len() > 65536 || indices.len() != count * 3 {
        return;
    }
    let mut split = crate::geometry::encode::permute_vertexdata(v, &order);
    let normals = NdArray::from_f32(vec![order.len(), 3], &normals.concat());
    *triangles = NdArray::from_u32(vec![count, 3], &indices);
    if let Some(Some(uv)) = split.uvs.first() {
        split.tangents = Some(derive_tangents(&split.positions, &normals, uv, triangles).0);
    }
    split.normals = Some(normals);
    *v = split;
    report.add("approximation", "geometry", format!(
        "{label}: split {} vertices for conflicting face normals", order.len() - n.len()));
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
fn opposing_faces_keep_both_sides_and_vertex_attributes() {
    let mut g = Geometry::default();
    g.vertices.positions = NdArray::from_f32(vec![3, 3], &[0., 0., 0., 1., 0., 0., 0., 1., 0.]);
    g.vertices.normals = Some(NdArray::from_f32(vec![3, 3], &[0., 0., 1.].repeat(3)));
    g.vertices.uvs = vec![Some(NdArray::from_f32(vec![3, 2], &[0., 0., 1., 0., 0., 1.]))];
    g.vertices.blend_indices = Some(NdArray::from_u8(vec![3, 1], &[4, 5, 6]));
    g.vertices.colors = vec![Some(NdArray::from_u8(vec![3, 4], &[13; 12]))];
    let mut faces = [0, 1, 2, 0, 2, 1].repeat(4);
    faces.extend([1, 1, 2]);
    g.indices = NdArray::from_u16(vec![9, 3], &faces);
    let original = g.vertices.clone();
    repair_surface(&mut g, &mut ConversionReport::default(), "panel");
    let t = tris_of(&g.indices);
    assert_eq!(t.len(), 8);
    assert_eq!(g.vertices.count(), 6);
    let order = [0, 1, 2, 0, 2, 1];
    let expected = crate::geometry::encode::permute_vertexdata(&original, &order);
    assert_eq!(g.vertices.positions, expected.positions);
    assert_eq!(g.vertices.uvs, expected.uvs);
    assert_eq!(g.vertices.blend_indices, expected.blend_indices);
    assert_eq!(g.vertices.colors, expected.colors);
    assert_eq!(g.vertices.tangents.as_ref().unwrap().shape, [6, 4]);
    let n = rows_f32::<3>(g.vertices.normals.as_ref().unwrap());
    for pair in t.chunks_exact(2) {
        assert_eq!(pair, [[0, 1, 2], [3, 4, 5]]);
        assert!(pair[0].iter().all(|&i| n[i][2] == 1.));
        assert!(pair[1].iter().all(|&i| n[i][2] == -1.));
    }
    let mut report = ConversionReport::default();
    repair_surface(&mut g, &mut report, "panel");
    assert!(report.items.is_empty());
}

#[test]
fn source_normal_scale_does_not_mask_bad_directions() {
    let mut g = Geometry::default();
    g.vertices.positions = NdArray::from_f32(vec![3, 3], &[0., 0., 0., 1., 0., 0., 0., 1., 0.]);
    g.indices = NdArray::from_u16(vec![8, 3], &[0, 1, 2].repeat(8));
    for scale in [0.25, 1., 100.] {
        g.vertices.normals = Some(NdArray::from_f32(vec![3, 3], &[0.8 * scale, 0., 0.4 * scale].repeat(3)));
        repair_surface(&mut g, &mut ConversionReport::default(), "scaled");
        assert_eq!(g.vertices.normals.as_ref().unwrap().to_f32(), [0., 0., 1.].repeat(3));
    }
}

#[test]
fn low_normal_agreement_is_repaired_even_when_most_faces_wind_correctly() {
    let mut g = Geometry::default();
    g.vertices.positions = NdArray::from_f32(vec![3, 3], &[0., 0., 0., 1., 0., 0., 0., 1., 0.]);
    g.vertices.normals = Some(NdArray::from_f32(vec![3, 3], &[0.8660254, 0., 0.5].repeat(3)));
    let mut faces = [0, 1, 2].repeat(8);
    faces.extend_from_slice(&[0, 2, 1]);
    g.indices = NdArray::from_u16(vec![9, 3], &faces);
    let original = g.indices.clone();
    repair_surface(&mut g, &mut ConversionReport::default(), "simplified");
    assert_eq!(g.indices, original);
    assert_eq!(g.vertices.normals.unwrap().to_f32(), [0., 0., 1.].repeat(3));
}

#[test]
fn reversed_normals_are_repaired_without_reversing_the_faces() {
    let mut g = Geometry::default();
    g.vertices.positions = NdArray::from_f32(vec![3, 3], &[0., 0., 0., 1., 0., 0., 0., 1., 0.]);
    g.vertices.normals = Some(NdArray::from_f32(vec![3, 3], &[0., 0., -1.].repeat(3)));
    let mut faces = [0, 1, 2].repeat(8);
    faces.extend_from_slice(&[0, 1, 1]);
    g.indices = NdArray::from_u16(vec![9, 3], &faces);
    repair_surface(&mut g, &mut ConversionReport::default(), "mesh");
    assert_eq!(tris_of(&g.indices), vec![[0, 1, 2]; 8]);
    assert_eq!(g.vertices.normals.as_ref().unwrap().as_f64_vec(), [0., 0., 1.].repeat(3));
    let mut report = ConversionReport::default();
    repair_surface(&mut g, &mut report, "mesh");
    assert!(report.items.is_empty());
}

/// Result of `translate_geometry`: the encoded geometry, `enc.used_bones` (a Python attribute set on the
/// EncodedGeometry outside its dataclass fields) and the metrics dict.
pub struct Translated {
    pub enc: EncodedGeometry,
    pub used_bones: Vec<i64>,
    pub metrics: Dict,
}

/// See convert/geometry.py `translate_geometry`. `lights` has the lamps with the light of another joint, as (joint of the
/// lamp, joint of the light).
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
    lights: &[(i64, i64)],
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
    let light = |joint: u16| lights.iter().find(|x| x.0 == joint as i64).map(|x| x.1 as u16);
    if let Some(joints) = single.take_if(|s| s.iter().any(|&joint| light(joint).is_some())) {
        // The game takes the light from the first joint, even without weight, and moves the vertex by the weights.
        let pairs = joints.iter().map(|&joint| light(joint).map_or(([joint, 0], [255, 0]), |l| ([l, joint], [0, 255])));
        let (ids, weights): (Vec<[u16; 2]>, Vec<[u8; 2]>) = pairs.unzip();
        vd.blend_indices = Some(NdArray::from_u16(vec![n, 2], &ids.concat()));
        vd.blend_weights = Some(NdArray::from_u8(vec![n, 2], &weights.concat()));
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

#[cfg(test)]
mod tests {
    use super::*;

    /// One triangle per joint in `joints`.
    fn lamp(joints: &[u8]) -> Geometry {
        let n = 3 * joints.len();
        let corners = [0f32, 0., 0., 0.1, 0., 0., 0., 0., 0.1].repeat(joints.len());
        let ids: Vec<u8> = joints.iter().flat_map(|&joint| [joint; 3]).collect();
        Geometry {
            vertices: VertexData {
                positions: NdArray::from_f32(vec![n, 3], &corners),
                blend_indices: Some(NdArray::from_u8(vec![n, 1], &ids)),
                blend_weights: Some(NdArray::from_u8(vec![n, 1], &vec![255; n])),
                ..Default::default()
            },
            indices: NdArray::from_u32(vec![joints.len(), 3], &(0..n as u32).collect::<Vec<_>>()),
            ..Default::default()
        }
    }

    #[test]
    fn a_shared_light_is_the_first_joint_without_weight() -> Result<(), String> {
        let (lamps, palette) = (lamp(&[0, 1]), [20, 30]);
        let translate = |lights: &[(i64, i64)]| {
            translate_geometry(&lamps, 40, &mut Default::default(), "", Some(&palette), true, &[], &[], lights)
        };
        let decode = |t: &Translated| {
            let e = &t.enc;
            decode_geometry(&e.vertex_block, &e.meshlet_block, Some(&e.declaration)).map(|x| x.0)
        };
        // The lamp on joint 30 gets the light of joint 10 and still moves with its own.
        let shared = translate(&[(30, 10)])?;
        assert_eq!(shared.used_bones, [0, 10, 20, 30]);
        let vertices = decode(&shared)?;
        let rows = |a: &Option<NdArray>| rows_f32::<4>(a.as_ref().unwrap());
        assert_eq!(rows(&vertices.blend_indices), [[[20., 0., 0., 0.]; 3], [[10., 30., 0., 0.]; 3]].concat());
        assert_eq!(rows(&vertices.blend_weights), [[[255., 0., 0., 0.]; 3], [[0., 255., 0., 0.]; 3]].concat());
        // Other lamps keep one joint per vertex.
        let own = translate(&[(35, 10)])?;
        assert_eq!(own.used_bones, [0, 20, 30]);
        assert_eq!(ints(decode(&own)?.blend_indices.as_ref().unwrap()), [[20; 3], [30; 3]].concat());
        Ok(())
    }
}
