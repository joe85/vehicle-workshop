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

type BoneShape = ([u8; 64], Vec<u8>);

// The two-hand hold follows the cylinder. The one-hand turn follows the
// capsule ring instead. Both use wheel-local Y as the shaft.
pub(super) fn steering(data: &Value) -> Result<Vec<BoneShape>, String> {
    let Value::Nd(v) = data else {
        return Err("invalid steering bound".into());
    };
    if v.size() != 3 {
        return Err("invalid steering bound length".into());
    }
    let [depth, r, h] = [0, 1, 2].map(|i| v.get_f64(i) as f32);
    if !(0.0 < r && r < 1. && 0.0 < h && h < r && depth.abs() < r) {
        return Err("invalid steering cylinder".into());
    }
    // Shape +24 is a semantic identifier. The skeleton name on the entry
    // alone does not enable grip. These slots are shared by all 14 stock
    // rigs, starting at +Z and progressing towards +X in the wheel frame.
    const SLOTS: [u32; 12] = [
        0x303b5da8, 0x6952712d, 0x50c76a06, 0xe30172e1, 0x5a28313a, 0x2303597d, 0x7d87befd,
        0x5f234ef9, 0x61f834a2, 0x43116709, 0xb429d5a2, 0x615e4305,
    ];
    const DISK: u32 = 0x99773e46;
    const N: usize = SLOTS.len();
    let mut shapes = Vec::with_capacity(N + 1);
    let centre = r - h;
    // Each tangent spans a chord. The round end caps overlap the next span.
    let half = centre * (std::f32::consts::PI / N as f32).sin();
    for (i, key) in SLOTS.into_iter().enumerate() {
        let angle = std::f32::consts::TAU * i as f32 / N as f32;
        let (x, z) = angle.sin_cos();
        let mut entry = bone_entry(joaat("steeringwheel"), [centre * x, depth, centre * z]);
        // Ry(angle) * Rz(-pi/2) maps the capsule's long axis onto the tangent.
        let (s, c) = (angle * 0.5).sin_cos();
        for (j, v) in [-s, s, -c, c].into_iter().enumerate() {
            put(
                &mut entry,
                j * 4,
                (v * std::f32::consts::FRAC_1_SQRT_2).to_bits(),
            );
        }
        shapes.push((entry, capsule(key, h, half)));
    }
    // The stock cylinder extends about 2% beyond the outside edge (14 cars).
    shapes.push(cylinder(DISK, depth, 1.02 * r, h));
    Ok(shapes)
}

fn capsule(key: u32, r: f32, half: f32) -> Vec<u8> {
    let mut b = vec![0; 0x80];
    let extent = half + r;
    put(&mut b, 16, 0x101);
    put(&mut b, 20, extent.to_bits());
    put(&mut b, 24, key);
    xyz(&mut b, 32, [r, extent, r]);
    put(&mut b, 44, r.to_bits());
    xyz(&mut b, 48, [-r, -extent, -r]);
    put(&mut b, 60, 1);
    put(&mut b, 76, 0x317b);
    // Volume-weighted unit inertia of the straight part and two hemispheres.
    let rr = r * r;
    let hh = half * half;
    let straight = std::f32::consts::TAU * rr * half;
    let caps = 4. * std::f32::consts::PI * rr * r / 3.;
    let volume = straight + caps;
    let axial = (straight * 0.5 + caps * 0.4) * rr / volume;
    let transverse =
        (straight * (0.25 * rr + hh / 3.) + caps * (0.4 * rr + hh + 0.75 * half * r)) / volume;
    xyz(&mut b, 96, [transverse, axial, transverse]);
    put(&mut b, 108, volume.to_bits());
    b
}

fn cylinder(key: u32, depth: f32, r: f32, h: f32) -> BoneShape {
    let entry = bone_entry(joaat("steeringwheel"), [0., depth, 0.]);
    let mut b = vec![0; 0x80];
    put(&mut b, 16, 0x109);
    put(&mut b, 20, r.hypot(h).to_bits());
    put(&mut b, 24, key);
    xyz(&mut b, 32, [r, h, r]);
    xyz(&mut b, 48, [-r, -h, -r]);
    put(&mut b, 60, 1);
    put(&mut b, 76, 0x317b);
    put(&mut b, 92, 1);
    let transverse = r * r / 4. + h * h / 3.;
    xyz(&mut b, 96, [transverse, r * r / 2., transverse]);
    put(&mut b, 108, (std::f32::consts::TAU * r * r * h).to_bits());
    (entry, b)
}

fn bone_entry(hash: u32, center: Point) -> [u8; 64] {
    let mut entry = [0; 64];
    put(&mut entry, 12, 1f32.to_bits());
    xyz(&mut entry, 16, center);
    put(&mut entry, 44, 16);
    put(&mut entry, 48, 0x03e00000);
    put(&mut entry, 56, hash);
    entry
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
    let entry = bone_entry(u32::from_le_bytes(data[..4].try_into().unwrap()), center);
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
    fn wheel_bound_is_a_shaft_aligned_native_cylinder() {
        let input = |v: &[f32]| Value::Nd(crate::value::NdArray::from_f32(vec![v.len()], v));
        let (entry, shape) = cylinder(123, -0.04, 0.19, 0.018);
        let word = |b: &[u8], i| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        let f = |i| f32::from_bits(word(&shape, i));
        assert_eq!(word(&entry, 56), joaat("steeringwheel"));
        assert_eq!(word(&entry, 20), (-0.04f32).to_bits());
        assert_eq!(word(&entry, 12), 1f32.to_bits());
        assert_eq!(shape.len(), 128);
        assert_eq!(word(&shape, 16), 0x109);
        assert_eq!(word(&shape, 24), 123);
        assert_eq!([f(32), f(36), f(40)], [0.19, 0.018, 0.19]);
        assert_eq!([f(48), f(52), f(56)], [-0.19, -0.018, -0.19]);
        assert!((f(108) - 0.19 * 0.19 * 0.036 * std::f32::consts::PI).abs() < 1e-7);
        assert!(steering(&input(&[0., 0., 0.])).is_err());
        assert!(steering(&input(&[f32::NAN, 0.19, 0.01])).is_err());
        let ring = steering(&input(&[-0.04, 0.19, 0.018])).unwrap();
        assert_eq!(ring.len(), 13);
        assert_eq!(word(&ring[12].1, 16), 0x109);
        assert_eq!(word(&ring[12].1, 24), 0x99773e46);
        assert_eq!(word(&ring[0].1, 24), 0x303b5da8);
        assert_eq!(word(&ring[3].1, 24), 0xe30172e1);
        assert_eq!(word(&ring[6].1, 24), 0x7d87befd);
        assert_eq!(word(&ring[9].1, 24), 0x43116709);
        for (e, b) in &ring[..12] {
            assert_eq!(word(b, 16), 0x101);
            assert_eq!(word(b, 44), 0.018f32.to_bits());
            let f = |at| f32::from_bits(word(e, at));
            let (x, y, z, w) = (f(0), f(4), f(8), f(12));
            assert!((x * x + y * y + z * z + w * w - 1.).abs() < 1e-6);
            assert_eq!(f(20), -0.04);
            assert!((f(16).hypot(f(24)) - 0.172).abs() < 1e-6);
            assert!((1. - 2. * (x * x + z * z)).abs() < 1e-6);
            assert!(((x * y - w * z) * f(16) + (y * z + w * x) * f(24)).abs() < 1e-6);
        }
    }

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

// A stock type 14 sleeve uses the full length for its bounding radius and
// two equal end radii. The last 16 bytes must be allocated even at page ends.
fn sleeve(key: u32, radius: f32, half: f32) -> Vec<u8> {
    let (_, mut shape) = cylinder(key, 0., radius, half);
    shape.resize(0x90, 0);
    put(&mut shape, 16, 0x10e);
    put(&mut shape, 20, radius.hypot(2. * half).to_bits());
    put(&mut shape, 92, 0);
    xyz(&mut shape, 112, [radius, radius, 2. * half]);
    put(&mut shape, 124, 1f32.to_bits());
    put(&mut shape, 128, 1f32.to_bits());
    shape
}

#[test]
fn grip_has_the_full_native_sleeve_record() {
    let b = sleeve(0x424a3ef4, 0.019, 0.065);
    let word = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
    assert_eq!(b.len(), 144);
    assert_eq!(word(16), 0x10e);
    assert_eq!(word(24), 0x424a3ef4);
    assert_eq!(word(92), 0);
    assert_eq!(
        [112, 116, 120, 124, 128].map(|i| f32::from_bits(word(i))),
        [0.019, 0.019, 0.130, 1., 1.]
    );
    assert_eq!(&b[132..], &[0; 12]);
}

/// Semantic rider volumes. Shape keys are read independently of the joint
/// named by the entry. The grips turn with the bars, supports stay on the frame.
pub(super) fn rider(
    fit: crate::convert::rider::Contacts,
    d: &Drawable,
    worlds: &[M4],
) -> Result<Vec<Value>, String> {
    use crate::skeleton::{derive::matrix_to_quat, la};
    let bones = &d.skeleton.as_ref().ok_or("missing motorcycle rig")?.bones;
    let frame = |name: &str| {
        let i = bones
            .iter()
            .position(|b| b.name.eq_ignore_ascii_case(name))?;
        try_inv4(worlds.get(i)?).ok()
    };
    let (Some(bars), Some(body)) = (frame("handlebars"), frame("chassis")) else {
        return Ok(vec![]);
    };
    let mut out = Vec::new();
    let mut add = |joint: &str,
                   inv: &M4,
                   point: [f64; 3],
                   rotation: la::M3,
                   half: Point,
                   key: u32,
                   grip: bool|
     -> Result<(), String> {
        let pos = local(inv, point.map(|x| x as f32));
        let quat = matrix_to_quat(&la::matmul3(&la::rot3(inv), &rotation));
        let hash = joaat(joint);
        let (mut entry, shape) = if grip {
            (bone_entry(hash, pos), sleeve(key, half[0], half[1]))
        } else {
            let mut data = [0; 28];
            put(&mut data, 0, hash);
            xyz(&mut data, 4, pos);
            xyz(&mut data, 16, half);
            encode(&data, key)?
        };
        for (i, x) in quat.into_iter().enumerate() {
            put(&mut entry, 4 * i, (x as f32).to_bits())
        }
        let mut row = entry.to_vec();
        row.extend(shape);
        out.push(Value::Bytes(row));
        Ok(())
    };
    for ((p, v), key) in fit.grips.into_iter().zip([0x424a3ef4, 0xb922103e]) {
        // Local Y points out along the sleeve, Z towards the top.
        let [a, b, c] = v.map(|x| x / la::norm3(v));
        let h = a.hypot(b);
        let rot = [[b / h, a, -a * c / h], [-a / h, b, -b * c / h], [0., c, h]];
        add(
            "handlebars",
            &bars,
            p,
            rot,
            [0.019, 0.062, 0.019],
            key,
            true,
        )?;
    }
    let rx = |angle: f64| {
        let (s, c) = angle.sin_cos();
        [[1., 0., 0.], [0., c, -s], [0., s, c]]
    };
    if let Some([x, y, z]) = fit.saddle {
        // As on the stock bikes the thin Y dimension points up. Its top
        // meets the visible surface. The game supplies the pelvis offset.
        add(
            "chassis",
            &body,
            [x, y, z - 0.04],
            rx(std::f64::consts::FRAC_PI_2),
            [0.11, 0.04, 0.115],
            0xffc709c9,
            false,
        )?;
    }
    if let Some((pair, pitch)) = fit.pegs {
        for (p, key) in pair.into_iter().zip([0x5c014d14, 0x195cc590]) {
            add(
                "chassis",
                &body,
                p,
                rx(pitch),
                [0.05, 0.016, 0.014],
                key,
                false,
            )?;
        }
    }
    Ok(out)
}
