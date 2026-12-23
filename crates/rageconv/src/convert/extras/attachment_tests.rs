use super::{align_engine_frame, restore_paired_lights};
use crate::ir::{Bone, Fragment, Geometry, Lod, Model, Shader, Skeleton, VertexData};
use crate::skeleton::derive::worlds_any;
use crate::value::NdArray;

fn bone(name: &str, parent: i64, pos: [f32; 3]) -> Bone {
    Bone {
        name: name.into(),
        parent,
        translation: NdArray::from_f32(vec![3], &pos),
        rotation: NdArray::from_f32(vec![4], &[0., 0., 0., 1.]),
        scale: NdArray::from_f32(vec![3], &[1.; 3]),
        ..Default::default()
    }
}

fn model(bones: Vec<Bone>, ids: &[u8]) -> Fragment {
    let mut f = Fragment::default();
    let n = ids.len() * 3;
    let tri = [0.3, -2.1, 0., 0.7, -2., 0., 0.5, -1.9, 0.3];
    let vertices = VertexData {
        positions: NdArray::from_f32(vec![n, 3], &tri.repeat(ids.len())),
        blend_indices: Some(NdArray::from_u8(
            vec![n, 1],
            &ids.iter().flat_map(|&i| [i; 3]).collect::<Vec<_>>(),
        )),
        blend_weights: Some(NdArray::from_u8(vec![n, 1], &vec![255; n])),
        ..Default::default()
    };
    let g = Geometry {
        vertices,
        bone_palette: Some((0..bones.len() as i64).collect()),
        indices: NdArray::from_u32(vec![n / 3, 3], &(0..n as u32).collect::<Vec<_>>()),
        ..Default::default()
    };
    f.drawable.skeleton = Some(Skeleton {
        bones,
        ..Default::default()
    });
    f.drawable.lods.push(Some(Lod {
        models: vec![Model {
            geometries: vec![g],
            ..Default::default()
        }],
        ..Default::default()
    }));
    f
}

#[test]
fn only_coincident_emissive_lamps_are_mirrored_and_rewound() {
    let lamp = bone("lights", 0, [0.5, -2., 0.1]);
    let mut f = model(
        vec![bone("chassis", -1, [0.; 3]), lamp.clone(), lamp],
        &[1, 2],
    );
    f.drawable.shaders.push(Shader::default());
    assert!(restore_paired_lights(&mut f).is_none());
    f.drawable.shaders[0].name = Some("vehicle_lightsemissive".into());
    restore_paired_lights(&mut f).unwrap();
    let g = &f.drawable.lods[0].as_ref().unwrap().models[0].geometries[0];
    assert_eq!(g.indices.to_u32(), [0, 2, 1, 3, 4, 5]);
    assert_eq!(
        g.vertices.positions.get_f64(0),
        -g.vertices.positions.get_f64(9)
    );
    assert!(restore_paired_lights(&mut f).is_none());
}

#[test]
fn rebasing_reversed_engine_keeps_scaled_child_world() {
    let mut block = bone("Engineblock", 0, [0., 0.8, 0.]);
    block.rotation = NdArray::from_f32(vec![4], &[0., 0., 1., 0.]);
    block.scale = NdArray::from_f32(vec![3], &[0.99997, 1., 0.99997]);
    let mut f = model(
        vec![
            bone("chassis", -1, [0.; 3]),
            block,
            bone("enginebay", 0, [0.5, -2., 0.1]),
            bone("part", 1, [0., 2., 0.]),
        ],
        &[1],
    );
    let pose = |f: &Fragment| worlds_any(&f.drawable.skeleton.as_ref().unwrap().bones).unwrap();
    let before = pose(&f);
    align_engine_frame(&mut f).unwrap();
    let after = pose(&f);
    assert_eq!(after[1], before[2]);
    assert!(after[3]
        .iter()
        .flatten()
        .zip(before[3].iter().flatten())
        .all(|(a, b)| (a - b).abs() < 1e-5));
    assert!(align_engine_frame(&mut f).is_none());
}
