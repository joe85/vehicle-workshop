//! Port of rageconv/gta6/panel_returns.py: close missing returns between separate door skins and back
//! one-sided dashboards on imported vehicles.
//!
//! float32 arithmetic follows numpy exactly (Python float scalars are weak and do not upcast float32;
//! np.float64 scalars from the bone frames do). `_boundary`'s `np.unique(axis=0)` merges rows that compare
//! equal (-0.0 == 0.0); the representative kept here is the first occurrence (numpy's quicksort may keep
//! another one; only the sign of a zero coordinate could differ).
use super::lamp_lenses::{_subset, rows3_f32, tris};
use crate::ir::{Bone, ConversionReport, Drawable, Geometry, VertexData};
use crate::pyobj::StrMap;
use crate::value::{Dict, NdArray};
use std::cmp::Ordering;

type V3 = [f32; 3];

fn cross(u: V3, w: V3) -> V3 {
    // numpy cross: cp0 = a1*b2 - a2*b1, cp1 = a2*b0 - a0*b2, cp2 = a0*b1 - a1*b0 (separate f32 ops)
    [
        u[1] * w[2] - u[2] * w[1],
        u[2] * w[0] - u[0] * w[2],
        u[0] * w[1] - u[1] * w[0],
    ]
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn quat_to_matrix(q: [f64; 4]) -> [[f64; 3]; 3] {
    let [x, y, z, w] = q;
    [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y - z * w),
            2.0 * (x * z + y * w),
        ],
        [
            2.0 * (x * y + z * w),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z - x * w),
        ],
        [
            2.0 * (x * z - y * w),
            2.0 * (y * z + x * w),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ]
}

/// float64 M4 @ M4 as numpy/Accelerate computes it: fma(a2,b2,a0*b0) + fma(a3,b3,a1*b1).
fn matmul4(a: &[[f64; 4]; 4], b: &[[f64; 4]; 4]) -> [[f64; 4]; 4] {
    let mut o = [[0.0; 4]; 4];
    for i in 0..4 {
        for j in 0..4 {
            let p0 = a[i][0] * b[0][j];
            let p1 = a[i][1] * b[1][j];
            o[i][j] = a[i][2].mul_add(b[2][j], p0) + a[i][3].mul_add(b[3][j], p1);
        }
    }
    o
}

/// Private copy of rageconv.skeleton.derive._worlds (skeleton area): bind worlds for any bone order.
pub(crate) fn _worlds(bones: &[Bone]) -> Result<Vec<[[f64; 4]; 4]>, String> {
    let mut out: Vec<Option<[[f64; 4]; 4]>> = vec![None; bones.len()];
    fn get(
        i: usize,
        depth: usize,
        bones: &[Bone],
        out: &mut Vec<Option<[[f64; 4]; 4]>>,
    ) -> Result<[[f64; 4]; 4], String> {
        if let Some(m) = out[i] {
            return Ok(m);
        }
        if depth > bones.len() {
            return Err("bone hierarchy has a cycle".into());
        }
        let b = &bones[i];
        let r = b.rotation.as_f64_vec();
        let s = b.scale.as_f64_vec();
        let t = b.translation.as_f64_vec();
        let q = quat_to_matrix([r[0], r[1], r[2], r[3]]);
        let mut m = [[0.0; 4]; 4];
        for (row, qr) in q.iter().enumerate() {
            for c in 0..3 {
                m[row][c] = qr[c] * s[c];
            }
            m[row][3] = t[row];
        }
        m[3][3] = 1.0;
        let w = if b.parent < 0 {
            m
        } else {
            let p = get(b.parent as usize, depth + 1, bones, out)?;
            matmul4(&p, &m)
        };
        out[i] = Some(w);
        Ok(w)
    }
    for i in 0..bones.len() {
        get(i, 0, bones, &mut out)?;
    }
    Ok(out.into_iter().map(|m| m.unwrap()).collect())
}

fn bones_of(d: &Drawable) -> &[Bone] {
    d.skeleton
        .as_ref()
        .map(|s| s.bones.as_slice())
        .unwrap_or(&[])
}

fn shader_name(d: &Drawable, i: i64) -> String {
    d.shaders[i as usize].name.clone().unwrap_or_default()
}

/// `((blend_indices == slot) & (blend_weights == 255)).any(1)`
fn rigid_to(v: &VertexData, slot: usize) -> Vec<bool> {
    let bi = v.blend_indices.as_ref().unwrap();
    let bw = v.blend_weights.as_ref().unwrap();
    let k = bi.shape[1];
    (0..v.count())
        .map(|i| {
            (0..k).any(|j| bi.get_int(i * k + j) == slot as i128 && bw.get_int(i * k + j) == 255)
        })
        .collect()
}

/// Python `dash_backs(geos, drawable, report)`: engine-facing backs for one-sided dashboards.
pub fn dash_backs(
    geos: &[Geometry],
    drawable: &Drawable,
    report: &mut ConversionReport,
) -> Result<Vec<Geometry>, String> {
    let mut out = vec![];
    let bl = bones_of(drawable);
    let find = |n: &str| bl.iter().rposition(|b| b.name.to_lowercase() == n);
    let (ws, bonnet, chassis) = match (find("windscreen"), find("bonnet"), find("chassis")) {
        (Some(a), Some(b), Some(c)) => (a, b, c),
        _ => return Ok(out),
    };
    let frames = _worlds(bl)?;
    let (y, z) = (frames[ws][1][3], frames[ws][2][3]);
    let (hinge, top) = (frames[bonnet][1][3], frames[bonnet][2][3]);
    if !(0.0 < y && y < hinge && hinge < y + 0.8 && top < z) {
        return Ok(out);
    }
    // Test projected coverage across materials. A large dash is often split
    // across several atlases, none of which covers the full opening alone.
    let mut candidates = Vec::new();
    let mut cabin_area = 0.0f64;
    let mut bay_area = 0.0f64;
    for g in geos {
        let v = &g.vertices;
        let shader = shader_name(drawable, g.shader_index);
        if !(shader.starts_with("vehicle_detail")
            || shader.starts_with("vehicle_interior")
            || shader == "vehicle_mesh")
            || v.blend_indices.is_none()
            || v.blend_weights.is_none()
            || v.normals.is_none()
        {
            continue;
        }
        let Some(palette) = g.bone_palette.as_ref() else {
            continue;
        };
        let mut fixed = vec![false; v.count()];
        for (slot, &idx) in palette.iter().enumerate() {
            if idx == chassis as i64
                || bl.get(idx as usize).is_some_and(|b| {
                    matches!(
                        b.name.to_ascii_lowercase().as_str(),
                        "bodyshell" | "interior" | "dashboard"
                    )
                })
            {
                for (ok, rigid) in fixed.iter_mut().zip(rigid_to(v, slot)) {
                    *ok |= rigid;
                }
            }
        }
        if !fixed.iter().any(|&x| x) {
            continue;
        }
        let pos = rows3_f32(&v.positions);
        let normals = rows3_f32(v.normals.as_ref().unwrap());
        let mask: Vec<_> = tris(&g.indices)
            .iter()
            .map(|f| {
                if !f.iter().all(|&i| fixed[i]) {
                    return false;
                }
                let [a, b, c] = f.map(|i| pos[i]);
                let geometric = cross(sub(b, a), sub(c, a));
                let face = geometric[1];
                if !dash_overlap([a, b, c], y as f32, hinge as f32, top as f32) {
                    return false;
                }
                if face < 0. {
                    cabin_area -= face as f64;
                } else {
                    bay_area += face as f64;
                }
                // Some LODs already include reversed faces with the original
                // normals. Duplicating these produces invalid isolated meshes.
                face < -1e-8
                    && (0..3)
                        .map(|k| geometric[k] * f.iter().map(|&i| normals[i][k]).sum::<f32>())
                        .sum::<f32>()
                        > 0.0
            })
            .collect();
        if mask.iter().any(|&x| x) {
            candidates.push((g, mask));
        }
    }
    if cabin_area < 0.4 || bay_area >= cabin_area * 0.85 {
        return Ok(out);
    }
    for (g, mask) in candidates {
        let mut back = _subset(g, &mask);
        let bt = tris(&back.indices);
        let flipped: Vec<u32> = bt
            .iter()
            .flat_map(|f| [f[2] as u32, f[1] as u32, f[0] as u32])
            .collect();
        back.indices = NdArray::from_u32(vec![bt.len(), 3], &flipped);
        let nrm: Vec<f32> = back
            .vertices
            .normals
            .as_ref()
            .unwrap()
            .to_f32()
            .iter()
            .map(|x| x * -1.0)
            .collect();
        let shape = back.vertices.normals.as_ref().unwrap().shape.clone();
        back.vertices.normals = Some(NdArray::from_f32(shape, &nrm));
        if let Some(tg) = back.vertices.tangents.as_mut() {
            let k = tg.shape[1];
            let mut d = tg.to_f32();
            for r in 0..d.len() / k {
                d[r * k + 3] *= -1.0;
            }
            *tg = NdArray::from_f32(tg.shape.clone(), &d);
        }
        report.add(
            "approximation",
            "geometry",
            "Added engine-facing backs to one-sided dashboard",
        );
        out.push(back);
    }
    Ok(out)
}

fn cmp_row(a: &V3, b: &V3) -> Ordering {
    for c in 0..3 {
        match a[c].partial_cmp(&b[c]) {
            Some(Ordering::Equal) | None => continue,
            Some(o) => return o,
        }
    }
    Ordering::Equal
}

/// numpy float32 `x.round(4)`: rint(x * 1e4) / 1e4 in float32.
fn round4(x: f32) -> f32 {
    let y = x * 10000.0f32;
    let r = y.round_ties_even();
    r / 10000.0f32
}

/// Python `_boundary(tris)`: (m, 2, 3) open edges (used once) of a triangle soup, in sorted-edge order.
fn _boundary(tri: &[[V3; 3]]) -> Vec<[V3; 2]> {
    let pts: Vec<V3> = tri
        .iter()
        .flatten()
        .map(|p| [round4(p[0]), round4(p[1]), round4(p[2])])
        .collect();
    // np.unique(axis=0, return_inverse=True)
    let mut order: Vec<usize> = (0..pts.len()).collect();
    order.sort_by(|&a, &b| cmp_row(&pts[a], &pts[b]));
    let mut points: Vec<V3> = vec![];
    let mut ids = vec![0usize; pts.len()];
    for &i in &order {
        if points
            .last()
            .map_or(true, |l| cmp_row(l, &pts[i]) != Ordering::Equal)
        {
            points.push(pts[i]);
        }
        ids[i] = points.len() - 1;
    }
    let mut edges: Vec<[usize; 2]> = vec![];
    for t in 0..tri.len() {
        for k in 0..3 {
            edges.push([ids[3 * t + k], ids[3 * t + (k + 1) % 3]]);
        }
    }
    // np.unique(np.sort(edges, axis=1), axis=0, return_index=True, return_counts=True) (stable)
    let sorted: Vec<[usize; 2]> = edges
        .iter()
        .map(|e| [e[0].min(e[1]), e[0].max(e[1])])
        .collect();
    let mut eo: Vec<usize> = (0..sorted.len()).collect();
    eo.sort_by(|&a, &b| sorted[a].cmp(&sorted[b]));
    let mut out = vec![];
    let mut i = 0;
    while i < eo.len() {
        let mut j = i + 1;
        while j < eo.len() && sorted[eo[j]] == sorted[eo[i]] {
            j += 1;
        }
        if j - i == 1 {
            let e = edges[eo[i]];
            out.push([points[e[0]], points[e[1]]]);
        }
        i = j;
    }
    out
}

fn _rail(edges: &[[V3; 2]], z: f32) -> Option<V3> {
    let mut best: Option<V3> = None;
    for e in edges {
        let (a, b) = (e[0], e[1]);
        if !(a[2].min(b[2]) <= z && a[2].max(b[2]) > z) {
            continue;
        }
        let t = (z - a[2]) / (b[2] - a[2]);
        let p = [
            a[0] + (b[0] - a[0]) * t,
            a[1] + (b[1] - a[1]) * t,
            a[2] + (b[2] - a[2]) * t,
        ];
        if best.map_or(true, |q| p[1] < q[1]) {
            best = Some(p);
        }
    }
    best
}

/// numpy `np.linspace(start, stop, num)` for float32 scalars (float32 result).
fn linspace_f32(start: f32, stop: f32, num: usize) -> Vec<f32> {
    let div = (num - 1) as f32;
    let delta = stop - start;
    let step = delta / div;
    let mut y: Vec<f32> = (0..num)
        .map(|k| {
            if step == 0.0 {
                (k as f32 / div) * delta
            } else {
                k as f32 * step
            }
        })
        .map(|v| v + start)
        .collect();
    if num > 1 {
        y[num - 1] = stop;
    }
    y
}

fn min_axis(t: &[[V3; 3]], c: usize) -> f32 {
    t.iter()
        .flatten()
        .map(|p| p[c])
        .fold(f32::INFINITY, f32::min)
}
fn min_edges(e: &[[V3; 2]], c: usize) -> f32 {
    e.iter()
        .flatten()
        .map(|p| p[c])
        .fold(f32::INFINITY, f32::min)
}
fn max_edges(e: &[[V3; 2]], c: usize) -> f32 {
    e.iter()
        .flatten()
        .map(|p| p[c])
        .fold(f32::NEG_INFINITY, f32::max)
}

fn _return_strip(shell: &[[V3; 3]], trim: &[[V3; 3]], side: f32) -> Option<Vec<[V3; 2]>> {
    let (outer, inner) = (_boundary(shell), _boundary(trim));
    if outer.is_empty() || inner.is_empty() {
        return None;
    }
    let (lo_o, lo_i) = (min_edges(&outer, 2), min_edges(&inner, 2));
    let low = if lo_i > lo_o { lo_i } else { lo_o };
    let (hi_o, hi_i) = (max_edges(&outer, 2), max_edges(&inner, 2));
    let high = if hi_i < hi_o { hi_i } else { hi_o };
    if high - low < 0.35f32 {
        return None;
    }
    let ymin = min_axis(shell, 1);
    let mut rows: Vec<[V3; 2]> = vec![];
    for z in linspace_f32(low + 0.001f32, high - 0.001f32, 65) {
        let (a, b) = (_rail(&outer, z), _rail(&inner, z));
        let ok = match (a, b) {
            (Some(a), Some(b)) => {
                let dx = side * (a[0] - b[0]);
                let dy = b[1] - a[1];
                0.035f32 < dx
                    && dx < 0.24f32
                    && -0.04f32 < dy
                    && dy < 0.23f32
                    && !(a[1] > ymin + 0.35f32)
            }
            _ => false,
        };
        if !ok {
            if rows.len() >= 40 {
                break;
            }
            rows.clear();
            continue;
        }
        rows.push([a.unwrap(), b.unwrap()]);
    }
    if rows.len() < 40 || rows[rows.len() - 1][0][2] - rows[0][0][2] < 0.35f32 {
        return None;
    }
    let mut mx = f32::NEG_INFINITY;
    for w in rows.windows(2) {
        for s in 0..2 {
            for c in 0..3 {
                let d = (w[1][s][c] - w[0][s][c]).abs();
                if d > mx || d.is_nan() {
                    mx = d;
                }
            }
        }
    }
    if mx > 0.045f32 {
        return None;
    }
    Some(rows)
}

/// Python `door_returns(geos, drawable, report)`: bridge open paint/trim edges on the front doors.
pub fn door_returns(
    geos: &[Geometry],
    drawable: &Drawable,
    report: &mut ConversionReport,
) -> Result<Vec<Geometry>, String> {
    let mut out = vec![];
    for (bone, joint) in bones_of(drawable).iter().enumerate() {
        let jn = joint.name.to_lowercase();
        if jn != "door_dside_f" && jn != "door_pside_f" {
            continue;
        }
        let mut shell: Vec<(i64, Vec<[V3; 3]>)> = vec![];
        let mut trim: Vec<[V3; 3]> = vec![];
        for g in geos {
            let v = &g.vertices;
            let palette = g.bone_palette.clone().unwrap_or_default();
            if palette.is_empty()
                || !palette.contains(&(bone as i64))
                || v.blend_indices.is_none()
                || v.blend_weights.is_none()
            {
                continue;
            }
            let slot = palette.iter().position(|&b| b == bone as i64).unwrap();
            let rigid = rigid_to(v, slot);
            let t = tris(&g.indices);
            let pos = rows3_f32(&v.positions);
            let faces: Vec<[V3; 3]> = t
                .iter()
                .filter(|f| f.iter().all(|&i| rigid[i]))
                .map(|f| [pos[f[0]], pos[f[1]], pos[f[2]]])
                .collect();
            if faces.is_empty() {
                continue;
            }
            let shader = shader_name(drawable, g.shader_index);
            if shader.starts_with("vehicle_paint") {
                shell.push((g.shader_index, faces));
            } else if shader.starts_with("vehicle_detail") || shader.starts_with("vehicle_interior")
            {
                trim.extend(faces);
            }
        }
        if trim.is_empty() || shell.is_empty() || shell.iter().any(|(i, _)| *i != shell[0].0) {
            continue;
        }
        let side: f32 = if jn.contains("dside") { -1.0 } else { 1.0 };
        let all_shell: Vec<[V3; 3]> = shell.iter().flat_map(|(_, f)| f.iter().copied()).collect();
        let strip = match _return_strip(&all_shell, &trim, side) {
            Some(s) => s,
            None => continue,
        };
        let points: Vec<V3> = strip.iter().flatten().copied().collect();
        let n = points.len();
        let mut faces: Vec<[u32; 3]> = vec![];
        let mut s = 0usize;
        while s + 2 < n {
            let q = [s, s + 1, s + 2, s + 2, s + 1, s + 3].map(|x| x as u32);
            faces.push([q[0], q[1], q[2]]);
            faces.push([q[3], q[4], q[5]]);
            s += 2;
        }
        if side > 0.0 {
            for f in faces.iter_mut() {
                f.reverse();
            }
        }
        let mut normals = vec![[0.0f32; 3]; n];
        let crosses: Vec<V3> = faces
            .iter()
            .map(|f| {
                let (a, b, c) = (
                    points[f[0] as usize],
                    points[f[1] as usize],
                    points[f[2] as usize],
                );
                cross(sub(b, a), sub(c, a))
            })
            .collect();
        for col in 0..3 {
            for (f, cr) in faces.iter().zip(&crosses) {
                let nn = &mut normals[f[col] as usize];
                for c in 0..3 {
                    nn[c] += cr[c];
                }
            }
        }
        for nn in normals.iter_mut() {
            let l = (nn[0] * nn[0] + nn[1] * nn[1] + nn[2] * nn[2]).sqrt();
            let d = if l > 1e-8f32 || l.is_nan() {
                l
            } else {
                1e-8f32
            };
            for c in 0..3 {
                nn[c] /= d;
            }
        }
        let flat = |rows: &[V3]| -> Vec<f32> { rows.iter().flatten().copied().collect() };
        let uv: Vec<f32> = points.iter().flat_map(|p| [p[0], p[2]]).collect();
        let mut w = vec![0u8; n * 4];
        for i in 0..n {
            w[4 * i] = 255;
        }
        let v = VertexData {
            positions: NdArray::from_f32(vec![n, 3], &flat(&points)),
            normals: Some(NdArray::from_f32(vec![n, 3], &flat(&normals))),
            tangents: None,
            extra_tangents: StrMap(vec![]),
            uvs: vec![Some(NdArray::from_f32(vec![n, 2], &uv))],
            colors: vec![],
            blend_indices: Some(NdArray::from_u16(vec![n, 4], &vec![0u16; n * 4])),
            blend_weights: Some(NdArray::from_u8(vec![n, 4], &w)),
            extra_streams: StrMap(vec![]),
        };
        report.add(
            "approximation",
            "geometry",
            format!("Bridged open paint and trim edges on {}", joint.name),
        );
        let fl: Vec<u32> = faces.iter().flatten().copied().collect();
        out.push(Geometry {
            vertices: v,
            indices: NdArray::from_u32(vec![faces.len(), 3], &fl),
            shader_index: shell[0].0,
            bone_palette: Some(vec![bone as i64]),
            aabb_min: None,
            aabb_max: None,
            encoded: None,
            extras: Dict::new(),
        });
    }
    Ok(out)
}

// Keep crossing triangles intact. Reject distant surfaces even if a
// single vertex touches the dashboard region.
fn dash_overlap(tri: [V3; 3], ws: f32, hinge: f32, top: f32) -> bool {
    let y = tri.map(|p| p[1]).iter().sum::<f32>() / 3.;
    let z = tri.map(|p| p[2]).iter().sum::<f32>() / 3.;
    y >= ws - 0.25
        && y <= hinge + 0.10
        && z >= top - 0.60
        && z <= top + 0.04
        && tri
            .iter()
            .all(|p| p[1] >= ws - 0.55 && p[1] <= hinge + 0.30 && p[2] <= top + 0.16)
}

#[test]
fn split_dashboard_adds_only_fixed_engine_facing_backs() {
    use crate::ir::{Shader, Skeleton};
    let bone = |name: &str, y, z| Bone {
        name: name.into(),
        parent: -1,
        translation: NdArray::from_f32(vec![3], &[0., y, z]),
        rotation: NdArray::from_f32(vec![4], &[0., 0., 0., 1.]),
        scale: NdArray::from_f32(vec![3], &[1.; 3]),
        ..Default::default()
    };
    let d = Drawable {
        skeleton: Some(Skeleton {
            bones: vec![
                bone("chassis", 0., 0.),
                bone("windscreen", 0.5, 0.75),
                bone("bonnet", 0.85, 0.4),
            ],
            ..Default::default()
        }),
        shaders: ["vehicle_mesh", "vehicle_interior"]
            .map(|name| Shader {
                name: Some(name.into()),
                ..Default::default()
            })
            .to_vec(),
        ..Default::default()
    };
    let panel = |x, shader_index, slot| Geometry {
        shader_index,
        bone_palette: Some(vec![slot]),
        indices: NdArray::from_u32(vec![1, 3], &[0, 1, 2]),
        vertices: VertexData {
            positions: NdArray::from_f32(vec![3, 3], &[x, 0.6, 0., x + 0.7, 0.6, 0., x, 0.6, 0.35]),
            normals: Some(NdArray::from_f32(vec![3, 3], &[0., -1., 0.].repeat(3))),
            blend_indices: Some(NdArray::from_u32(vec![3, 1], &[0; 3])),
            blend_weights: Some(NdArray::from_u32(vec![3, 1], &[255; 3])),
            ..Default::default()
        },
        ..Default::default()
    };
    let input = [panel(-0.7, 0, 0), panel(0., 1, 0), panel(0., 1, 2)];
    let mut report = ConversionReport::default();
    assert!(dash_backs(&input[..1], &d, &mut report).unwrap().is_empty());
    let backs = dash_backs(&input, &d, &mut report).unwrap();
    assert_eq!(backs.len(), 2);
    for back in backs {
        assert_eq!(tris(&back.indices), vec![[2, 1, 0]]);
        assert_eq!(back.vertices.normals.unwrap().to_f32()[1], 1.);
    }
}

#[test]
fn backs_include_straddling_dash_but_exclude_engine_and_roof() {
    let inside = [[0., 0.42, 0.3], [0.6, 0.66, 0.32], [0.4, 0.91, 0.20]];
    assert!(dash_overlap(inside, 0.5, 0.85, 0.38));
    assert!(!dash_overlap(
        inside.map(|[x, y, z]| [x, y + 0.8, z]),
        0.5,
        0.85,
        0.38
    ));
    assert!(!dash_overlap(
        inside.map(|[x, y, z]| [x, y, z + 0.5]),
        0.5,
        0.85,
        0.38
    ));
}
