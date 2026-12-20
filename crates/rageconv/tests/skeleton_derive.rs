//! Golden tests: rageconv.skeleton.derive.derive_skeleton and rageconv.skeleton.translate.translate_skeleton.
use rageconv::golden::{assert_same, records, CASES};
use rageconv::ir::{ConversionReport, Drawable, Skeleton};
use rageconv::pyobj::{FromValue, ToValue};
use rageconv::skeleton::derive::derive_skeleton;
use rageconv::skeleton::translate::translate_skeleton;
use rageconv::value::{DiffOptions, Value};

fn strict() -> DiffOptions {
    DiffOptions::default()
}

#[test]
fn derive_skeleton_matches_python() {
    let mut n = 0;
    for case in CASES {
        for (i, r) in records(case, "rageconv.skeleton.derive.derive_skeleton").enumerate() {
            let ctx = format!("{case} derive_skeleton #{i}");
            let src = Skeleton::from_value(&r.args[0]).unwrap();
            let mode = r.args[1].as_str().unwrap().to_string();
            let d = Drawable::from_value(&r.args[2]).unwrap();
            let mut rep = ConversionReport::from_value(&r.args[3]).unwrap();
            let (sk, plan) = derive_skeleton(&src, &mode, Some(&d), Some(&mut rep)).unwrap();
            assert_same(&r.after_args.as_ref().unwrap()[3], &rep.to_value(), &strict(), &format!("{ctx} report"));
            let got = Value::Tuple(vec![sk.to_value(), plan.to_value()]);
            assert_same(&r.result, &got, &strict(), &ctx);
            n += 1;
        }
    }
    eprintln!("derive_skeleton: {n} records");
}

#[test]
fn translate_skeleton_matches_python() {
    let mut n = 0;
    for case in CASES {
        for (i, r) in records(case, "rageconv.skeleton.translate.translate_skeleton").enumerate() {
            let ctx = format!("{case} translate_skeleton #{i}");
            let src = Skeleton::from_value(&r.args[0]).unwrap();
            let joints = r.arg(1, "joints").cloned();
            let mut rep = ConversionReport::from_value(r.arg(2, "report").unwrap()).unwrap();
            let tsk = translate_skeleton(&src, joints.as_ref(), Some(&mut rep)).unwrap();
            let after = r.after_args.as_ref().unwrap();
            assert_same(&after[2], &rep.to_value(), &strict(), &format!("{ctx} report"));
            assert_same(&r.result, &tsk.to_value(), &strict(), &ctx);
            n += 1;
        }
    }
    eprintln!("translate_skeleton: {n} records");
}
