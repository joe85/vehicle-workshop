//! Golden tests: rageconv.physics.fragment_translate (translate_fragment_physics, serialize_physics, child_world,
//! mat_to_quat) and rageconv.skeleton.vi_skeleton.bind_worlds.
use rageconv::golden::{assert_same, records, CASES};
use rageconv::ir::{ConversionReport, Fragment};
use rageconv::physics::fragment_translate::{child_world, mat_to_quat, serialize_physics, translate_fragment_physics,
                                            ViPhysicsOut};
use rageconv::physics::vi_fragment::ViPhysics;
use rageconv::pyobj::{FromValue, ToValue};
use rageconv::skeleton::translate::TranslatedSkeleton;
use rageconv::skeleton::vi_skeleton::{bind_worlds, m4_of, m4_value, ViBone};
use rageconv::value::{DiffOptions, NdArray, Value};

fn strict() -> DiffOptions {
    DiffOptions::default()
}

#[test]
fn translate_fragment_physics_matches_python() {
    let mut n = 0;
    for case in CASES {
        for (i, r) in records(case, "rageconv.physics.fragment_translate.translate_fragment_physics").enumerate() {
            let ctx = format!("{case} translate_fragment_physics #{i}");
            let frag = Fragment::from_value(&r.args[0]).unwrap();
            let tsk = TranslatedSkeleton::from_value(&r.args[1]).unwrap();
            let mut rep = ConversionReport::from_value(&r.args[2]).unwrap();
            let out = translate_fragment_physics(&frag, &tsk, Some(&mut rep)).unwrap();
            assert_same(&r.after_args.as_ref().unwrap()[2], &rep.to_value(), &strict(), &format!("{ctx} report"));
            assert_same(&r.result, &out.to_value(), &strict(), &ctx);
            n += 1;
        }
    }
    eprintln!("translate_fragment_physics: {n} records");
}

#[test]
fn serialize_physics_matches_python() {
    let mut n = 0;
    for case in CASES {
        for (i, r) in records(case, "rageconv.physics.fragment_translate.serialize_physics").enumerate() {
            let out = ViPhysicsOut::from_value(&r.args[0]).unwrap();
            let (img, offs) = serialize_physics(&out, None);
            let got = Value::Tuple(vec![img.to_value(), offs.to_value()]);
            assert_same(&r.result, &got, &strict(), &format!("{case} serialize_physics #{i}"));
            n += 1;
        }
    }
    eprintln!("serialize_physics: {n} records");
}

#[test]
fn child_world_and_quat_match_python() {
    let mut n = 0;
    for case in CASES {
        for (i, r) in records(case, "rageconv.physics.fragment_translate.child_world").enumerate() {
            let ph = ViPhysics::from_value(&r.args[0]).unwrap();
            let worlds: Vec<_> = r.args[1].as_seq().unwrap().iter().map(|w| m4_of(w).unwrap()).collect();
            let ci = r.args[2].as_int().unwrap() as usize;
            let m = child_world(&ph, &worlds, ci);
            assert_same(&r.result, &m4_value(&m), &strict(), &format!("{case} child_world #{i}"));
            n += 1;
        }
        for (i, r) in records(case, "rageconv.physics.fragment_translate.mat_to_quat").enumerate() {
            let a = r.args[0].as_nd().unwrap();
            let k = a.shape[1];
            let mut m = [[0.0; 3]; 3];
            for (x, row) in m.iter_mut().enumerate() {
                for (y, v) in row.iter_mut().enumerate() {
                    *v = a.get_f64(x * k + y);
                }
            }
            let q = mat_to_quat(&m);
            assert_same(&r.result, &Value::Nd(NdArray::from_f64(vec![4], &q)), &strict(),
                        &format!("{case} mat_to_quat #{i}"));
            n += 1;
        }
        for (i, r) in records(case, "rageconv.skeleton.vi_skeleton.bind_worlds").enumerate() {
            let seq = r.args[0].as_seq().unwrap();
            let got: Vec<Value> = if seq.first().map(|b| b.kind() == "ViBone").unwrap_or(true) {
                let bones: Vec<ViBone> = seq.iter().map(|b| ViBone::from_value(b).unwrap()).collect();
                bind_worlds(&bones).unwrap().iter().map(m4_value).collect()
            } else {
                let bones: Vec<rageconv::ir::Bone> =
                    seq.iter().map(|b| rageconv::ir::Bone::from_value(b).unwrap()).collect();
                bind_worlds(&bones).unwrap().iter().map(m4_value).collect()
            };
            assert_same(&r.result, &Value::List(got), &strict(), &format!("{case} bind_worlds #{i}"));
            n += 1;
        }
    }
    eprintln!("child_world/mat_to_quat/bind_worlds: {n} records");
}
