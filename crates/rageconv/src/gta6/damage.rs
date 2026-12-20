//! Fragment +0x38. These small bone-local volumes are independent of
//! the archetype's physics children and of the deformation lattice.
use crate::{
    hashes::joaat,
    ir::Drawable,
    skeleton::{
        derive::GeomView,
        la::{try_inv4, M4},
    },
    value::Value,
};
use std::collections::BTreeMap;

type Point = [f32; 3];
type Face = [Point; 3];

fn panel(name: &str) -> bool {
    matches!(
        name,
        "chassis" | "bodyshell" | "bonnet" | "boot" | "roof" | "interior"
    ) || [
        "wing_",
        "door_",
        "bumper_",
        "mirror_",
        "window_",
        "windscreen",
    ]
    .iter()
    .any(|s| name.starts_with(s))
}

fn local(m: &M4, p: Point) -> Point {
    std::array::from_fn(|i| (m[i][3] + (0..3).map(|j| m[i][j] * p[j] as f64).sum::<f64>()) as f32)
}

// Clip triangles crossing a split plane instead of assigning the entire
// triangle to both halves. Long thin strips otherwise span the cabin.
pub(super) fn clip(face: Face, axis: usize, pivot: f32, left: bool, out: &mut Vec<Face>) {
    let mut poly = [[0.; 3]; 4];
    let mut n = 0;
    let mut a = face[2];
    let inside = |p: Point| {
        if left {
            p[axis] <= pivot
        } else {
            p[axis] > pivot
        }
    };
    for b in face {
        if inside(a) != inside(b) {
            let t = (pivot - a[axis]) / (b[axis] - a[axis]);
            poly[n] = std::array::from_fn(|i| a[i] + t * (b[i] - a[i]));
            poly[n][axis] = pivot;
            n += 1;
        }
        if inside(b) {
            poly[n] = b;
            n += 1;
        }
        a = b;
    }
    for i in 2..n {
        out.push([poly[0], poly[i - 1], poly[i]]);
    }
}

pub(super) fn partition(faces: &[Face], depth: u8, out: &mut Vec<(Point, Point)>) {
    if faces.is_empty() {
        return;
    }
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    for p in faces.iter().flatten() {
        for i in 0..3 {
            lo[i] = lo[i].min(p[i]);
            hi[i] = hi[i].max(p[i]);
        }
    }
    let size: Point = std::array::from_fn(|i| hi[i] - lo[i]);
    let axis = (0..3).max_by(|&a, &b| size[a].total_cmp(&size[b])).unwrap();
    if depth > 0 && size[axis] > 0.55 {
        let pivot = (lo[axis] + hi[axis]) * 0.5;
        for left in [true, false] {
            let mut group = Vec::new();
            for &f in faces {
                clip(f, axis, pivot, left, &mut group);
            }
            partition(&group, depth - 1, out);
        }
    } else if size[axis] > 0.001 {
        out.push((
            std::array::from_fn(|i| (lo[i] + hi[i]) * 0.5),
            size.map(|s| (s * 0.5).max(0.01)),
        ));
    }
}

pub(super) fn derive(src: &Drawable, dst: &Drawable, remap: &[i64], worlds: &[M4]) -> Vec<Value> {
    let (Some(lod), Some(sk)) = (src.lods.iter().flatten().next(), dst.skeleton.as_ref()) else {
        return vec![];
    };
    let frames: Vec<_> = sk
        .bones
        .iter()
        .zip(worlds)
        .map(|(bone, w)| {
            let n = bone.name.to_lowercase();
            if !panel(&n) {
                return None;
            }
            Some((joaat(&n), try_inv4(w).ok()?))
        })
        .collect();
    let mut by_bone = BTreeMap::<usize, Vec<Face>>::new();
    for g in lod.models.iter().flat_map(|m| &m.geometries) {
        let Some(v) = GeomView::new(g) else { continue };
        if v.k == 0 || v.bi.len() < v.count() * v.k || v.bw.len() < v.count() * v.k {
            continue;
        }
        let index = |i: usize| -> Option<usize> {
            if i >= v.count() || v.max_weight(i) != 255 {
                return None;
            }
            let old = *v.palette.get(v.dominant(i) as usize)?;
            Some(*remap.get(old as usize)? as usize)
        };
        for &[a, b, c] in &v.faces {
            let Some(id) = index(a) else { continue };
            let Some(Some((_, m))) = frames.get(id) else {
                continue;
            };
            if index(b) != Some(id) || index(c) != Some(id) {
                continue;
            }
            let tri = [a, b, c].map(|i| local(m, v.positions[i]));
            if tri.iter().flatten().all(|x| x.abs() < 1000.) {
                by_bone.entry(id).or_default().push(tri);
            }
        }
    }
    let mut result = vec![];
    for (id, faces) in by_bone {
        let (hash, _) = frames[id].as_ref().unwrap();
        let mut boxes = vec![];
        partition(&faces, 7, &mut boxes);
        if result.len() + boxes.len() > 512 {
            return vec![];
        }
        for (center, half) in boxes {
            let mut data = hash.to_le_bytes().to_vec();
            for x in center.into_iter().chain(half) {
                data.extend(x.to_le_bytes());
            }
            result.push(Value::Bytes(data));
        }
    }
    result
}

fn put(b: &mut [u8], at: usize, x: u32) {
    b[at..at + 4].copy_from_slice(&x.to_le_bytes())
}
fn xyz(b: &mut [u8], at: usize, p: Point) {
    for (i, x) in p.into_iter().enumerate() {
        put(b, at + 4 * i, x.to_bits());
    }
}

// Native type 13 corner box, centered in the local frame of its entry.
// The caller owns the relocation at entry +0x20.
pub(super) fn encode(data: &[u8], key: u32) -> Result<([u8; 64], Vec<u8>), String> {
    if data.len() != 28 {
        return Err("invalid bone box record".into());
    }
    let read = |i: usize| f32::from_le_bytes(data[i..i + 4].try_into().unwrap());
    let center = [4, 8, 12].map(read);
    let half = [16, 20, 24].map(read);
    if !center.iter().all(|v| v.abs() < 1000.) || !half.iter().all(|v| *v > 0. && *v < 1000.) {
        return Err("invalid bone box extent".into());
    }
    let mut entry = [0; 64];
    put(&mut entry, 12, 1f32.to_bits());
    xyz(&mut entry, 16, center);
    put(&mut entry, 44, 16);
    put(&mut entry, 48, 0x03e00000);
    entry[56..60].copy_from_slice(&data[..4]);
    let mut b = vec![0; 256];
    let [x, y, z] = half;
    put(&mut b, 16, 0x10d);
    put(&mut b, 20, (x * x + y * y + z * z).sqrt().to_bits());
    put(&mut b, 24, key);
    xyz(&mut b, 32, half);
    xyz(&mut b, 48, half.map(|v| -v));
    put(&mut b, 60, 1);
    put(&mut b, 76, 0x317b);
    xyz(
        &mut b,
        96,
        [
            (y * y + z * z) / 3.,
            (x * x + z * z) / 3.,
            (x * x + y * y) / 3.,
        ],
    );
    put(&mut b, 108, (8. * x * y * z).to_bits());
    for (i, p) in [
        [-x, y, -z],
        [-x, y, z],
        [x, y, z],
        [x, y, -z],
        [-x, -y, -z],
        [-x, -y, z],
        [x, -y, z],
        [x, -y, -z],
    ]
    .into_iter()
    .enumerate()
    {
        xyz(&mut b, 112 + 16 * i, p);
        if matches!(i, 0 | 2 | 5 | 7) {
            put(&mut b, 124 + 16 * i, 0x80000000)
        }
    }
    Ok((entry, b))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_long_panels_without_filling_the_cabin() {
        let tri = [[-1., -2., 0.], [1., -2., 0.], [1., 2., 0.]];
        let mut boxes = vec![];
        partition(&[tri], 7, &mut boxes);
        assert!(boxes.len() > 1);
        for (center, h) in &boxes {
            assert!(h.iter().all(|s| *s <= 0.28));
            assert_eq!(h[2], 0.01);
            assert_eq!(center[2], 0.);
        }
        for p in tri.into_iter().chain([[0., 0., 0.], [0.5, 0.2, 0.]]) {
            assert!(boxes
                .iter()
                .any(|(c, h)| (0..3).all(|i| (p[i] - c[i]).abs() <= h[i] + 1e-5)));
        }
    }
    #[test]
    fn box_record_has_local_pose_and_native_corner_order() {
        let mut data = 0x12345678u32.to_le_bytes().to_vec();
        for x in [-1f32, 2., 3., 0.5, 0.25, 0.125] {
            data.extend(x.to_le_bytes());
        }
        let (entry, shape) = encode(&data, 123).unwrap();
        assert_eq!(&entry[16..28], &data[4..16]);
        assert_eq!(&entry[56..60], &data[..4]);
        assert_eq!(&entry[32..40], &[0; 8]);
        assert_eq!(shape.len(), 256);
        assert_eq!(&shape[16..20], &269u32.to_le_bytes());
        assert_eq!(&shape[108..112], &0.125f32.to_le_bytes());
        assert_eq!(&shape[112..116], &(-0.5f32).to_le_bytes());
        assert_eq!(&shape[116..120], &0.25f32.to_le_bytes());
        assert_eq!(&shape[120..124], &(-0.125f32).to_le_bytes());
        data[16..20].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(encode(&data, 0).is_err());
    }
}
