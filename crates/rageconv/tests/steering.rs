//! Follow a tilted wheel through preorder remapping, serialization and skinning.
use rageconv::convert::geometry::translate_geometry;
use rageconv::geometry::encode::decode_geometry;
use rageconv::hashes::bone_tag;
use rageconv::ir::{Bone, ConversionReport, Geometry, Skeleton, VertexData};
use rageconv::skeleton::{
    derive::{derive_skeleton, worlds_any},
    la::{self, M4},
    translate::{serialize_skeleton, translate_skeleton},
    vi_skeleton as vi,
};
use rageconv::value::NdArray;

fn bone(name: &str, parent: i64, t: [f32; 3]) -> Bone {
    Bone {
        name: name.into(),
        tag: if parent < 0 { 0 } else { bone_tag(name) as i64 },
        parent,
        translation: NdArray::from_f32(vec![3], &t),
        rotation: NdArray::from_f32(vec![4], &[0., 0., 0., 1.]),
        scale: NdArray::from_f32(vec![3], &[1.; 3]),
        flags: 7,
        ..Default::default()
    }
}

fn car() -> Skeleton {
    let mut bones = vec![
        bone("chassis", -1, [0., 0., 0.1]),
        bone("steeringwheel", 0, [-0.35, 0.4, 0.42]),
        bone("dials", 0, [-0.35, 0.6, 0.5]),
        bone("wheel_lf", 0, [-0.7, 1.1, -0.3]),
        bone("wheel_rf", 0, [0.7, 1.1, -0.3]),
    ];
    let (s, c) = (-0.19f32).sin_cos();
    bones[1].rotation = NdArray::from_f32(vec![4], &[s, 0., 0., c]);
    let inverse = la::inv4(&worlds_any(&bones).unwrap()[1]);
    bones[1].inverse_bind = Some(NdArray::from_f64(vec![4, 4], &inverse.concat()));
    Skeleton {
        bones,
        ..Default::default()
    }
}

fn point(m: &M4, [x, y, z]: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|i| la::dot4_vv(m[i], [x, y, z, 1.]))
}

fn close(a: [f64; 3], b: [f64; 3]) {
    assert!(
        a.iter().zip(b).all(|(&x, y)| (x - y).abs() < 2e-5),
        "{a:?} != {b:?}"
    );
}

#[test]
fn steering_derivation_leaves_existing_rigs_and_non_native_modes_alone() {
    let unchanged = |s: &Skeleton, mode| {
        let (out, plan) = derive_skeleton(s, mode, None, None).unwrap();
        assert!(!plan.bones.iter().any(|b| b.name == "steeringcolumn"));
        assert_eq!(out.bones[1].parent, s.bones[1].parent);
        assert_eq!(
            vi::local_affine(&out.bones[1]),
            vi::local_affine(&s.bones[1])
        );
    };
    unchanged(&car(), "off");
    unchanged(&car(), "keep-hierarchy");
    let mut authored = car();
    authored
        .bones
        .push(bone("SteeringColumn", 0, [0., 0.2, 0.]));
    authored.bones[1].parent = 5;
    unchanged(&authored, "native");
    authored.bones[1].parent = 0;
    unchanged(&authored, "native");
    let mut missing = car();
    missing.bones.remove(1);
    unchanged(&missing, "native");
    let mut scaled = car();
    scaled.bones[1].scale = NdArray::from_f32(vec![3], &[1., 2., 1.]);
    unchanged(&scaled, "native");
    let mut complex = car();
    complex.bones[2].parent = 1;
    unchanged(&complex, "native");
    let mut single_front = car();
    single_front.bones.pop();
    unchanged(&single_front, "native");
    let mut limited = car();
    limited.bones[1].flags |= 8;
    unchanged(&limited, "native");
}

#[test]
fn native_steering_preserves_the_rim_plane_and_fixed_vertices_in_a_shared_draw() {
    let src = car();
    let bind = worlds_any(&src.bones).unwrap()[1];
    let (derived, _) = derive_skeleton(&src, "native", None, None).unwrap();
    let mapped = translate_skeleton(&derived, None, None).unwrap();
    let (image, at) = serialize_skeleton(&mapped.skeleton, None);
    let sk = vi::read_vi_skeleton(&image.buf, at).unwrap();
    assert_eq!(vi::check(&sk, 1e-5), Vec::<String>::new());
    let wheel = mapped.bone_remap[1];
    assert_ne!(wheel, 1);
    let b = &sk.bones[wheel];
    assert_eq!(b.name, "steeringwheel");
    assert_eq!((b.tag, b.name_hash), (0x4f3d, 0x4efa9c74));
    for key in [b.tag, b.name_hash] {
        assert_eq!(
            vi::lookup_tag_map(&sk.tag_map, key as u32),
            Some(wheel as u32)
        );
    }
    let parent = b.parent as usize;
    assert_eq!(sk.bones[parent].name, "steeringcolumn");
    assert_eq!(sk.bones[parent].parent, 0);
    assert_eq!((sk.bones[parent].flags, b.flags), (0x3d007, 0x3c007));
    let worlds = vi::bind_worlds(&sk.bones).unwrap();
    let local = vi::decode_matrix(b.local_raw.as_ref().unwrap());
    let inverse = b.inverse_bind.unwrap();
    // A single material has rim, dashboard and chassis triangles. The zero-weight
    // lanes also name the wheel, so palette membership alone would overcount.
    let rim = [[0.18, 0.02, 0.], [0., 0.02, 0.18], [-0.18, 0.02, 0.]];
    let mut points = rim.map(|p| point(&bind, p)).to_vec();
    points.extend([
        [0., 0.5, 0.5],
        [0.2, 0.5, 0.5],
        [0., 0.5, 0.6],
        [0., 0., 0.],
        [1., 0., 0.],
        [0., 1., 0.],
    ]);
    let ids = [0u8, 0, 0, 1, 1, 1, 2, 2, 2];
    let g = Geometry {
        vertices: VertexData {
            positions: NdArray::from_f32(
                vec![9, 3],
                &points
                    .concat()
                    .iter()
                    .map(|&x| x as f32)
                    .collect::<Vec<_>>(),
            ),
            blend_indices: Some(NdArray::from_u8(
                vec![9, 4],
                &ids.map(|i| [i, 0, 0, 0]).concat(),
            )),
            blend_weights: Some(NdArray::from_u8(vec![9, 4], &[255, 0, 0, 0].repeat(9))),
            ..Default::default()
        },
        indices: NdArray::from_u32(vec![3, 3], &[0, 1, 2, 3, 4, 5, 6, 7, 8]),
        ..Default::default()
    };
    let palette = [1, 2, 0].map(|i| mapped.bone_remap[i] as i64);
    let moving = [wheel as i64];
    let encoded = translate_geometry(
        &g,
        sk.bones.len() as i64,
        &mut ConversionReport::default(),
        "cabin",
        Some(&palette),
        false,
        &moving,
        &moving,
        &[],
    )
    .unwrap()
    .enc;
    let (v, _) = decode_geometry(
        &encoded.vertex_block,
        &encoded.meshlet_block,
        Some(&encoded.declaration),
    )
    .unwrap();
    assert_eq!(v.count(), points.len());
    for i in 0..v.count() {
        let original = encoded.remap.get_int(i) as usize;
        let joint = v.blend_indices.as_ref().unwrap().get_int(i) as usize;
        assert_eq!(joint, palette[ids[original] as usize] as usize);
        let p = [0, 1, 2].map(|j| v.positions.get_f64(3 * i + j));
        close(p, points[original]);
        for angle in [0.0f64, -1.3, 0.45, 2.1] {
            // Spin in the parent frame, including the serialized bind local.
            let (s, c) = angle.sin_cos();
            let turn = [
                [c, 0., s, 0.],
                [0., 1., 0., 0.],
                [-s, 0., c, 0.],
                [0., 0., 0., 1.],
            ];
            let skin = if joint == wheel {
                let spin = la::matmul4(&turn, &local);
                la::matmul4(&la::matmul4(&worlds[parent], &spin), &inverse)
            } else {
                la::matmul4(&worlds[joint], &sk.bones[joint].inverse_bind.unwrap())
            };
            let actual = point(&skin, p);
            if original < rim.len() {
                let [x, y, z] = rim[original];
                close(actual, point(&bind, [c * x + s * z, y, c * z - s * x]));
                close(point(&skin, la::trans(&bind)), la::trans(&bind));
            } else {
                close(actual, p);
            }
        }
    }
}
