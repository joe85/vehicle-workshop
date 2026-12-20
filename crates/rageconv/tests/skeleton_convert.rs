//! Golden tests: rageconv.convert.tank and rageconv.convert.gunship.
//! The parity fixtures exercise only tank_source / pilot_slots / fit_sockets (all negative); the "synthetic" case
//! (tools/rustport/probe_tank_gunship.py: hand-built tank and helicopter skeletons, a closed hull, generated
//! vehicles.meta / handling.meta) covers the positive paths. Comparisons are exact, including after-states.
use std::path::Path;

use rageconv::convert::{gunship, tank};
use rageconv::golden::{assert_same, records};
use rageconv::ir::{Fragment, Skeleton};
use rageconv::pyobj::{FromValue, ToValue};
use rageconv::skeleton::translate::TranslatedSkeleton;
use rageconv::value::{Dict, DiffOptions, Value};

const ALL: [&str; 4] = ["banshee", "sleighmas", "m31", "synthetic"];

fn golden_required() -> bool {
    std::env::var("RAGECONV_REQUIRE_GOLDEN").as_deref() == Ok("1")
}

fn same(e: &Value, a: &Value, ctx: &str) {
    assert_same(e, a, &DiffOptions::default(), ctx);
}

fn slots_value(s: &[(usize, String)]) -> Value {
    let mut d = Dict::new();
    for (k, v) in s {
        d.set(Value::Int(*k as i128), Value::Str(v.clone()));
    }
    Value::Dict(d)
}

fn slots_of(v: &Value) -> Vec<(usize, String)> {
    v.as_dict()
        .unwrap()
        .iter()
        .map(|(k, r)| (k.as_int().unwrap() as usize, r.as_str().unwrap().to_string()))
        .collect()
}

fn path(v: &Value) -> &Path {
    Path::new(v.as_str().unwrap())
}

#[test]
fn tank_source_and_pilot_slots_match_python() {
    let mut n = 0;
    for case in ALL {
        for (i, r) in records(case, "rageconv.convert.tank.tank_source").enumerate() {
            same(&r.result, &Value::Bool(tank::tank_source(path(&r.args[0]))), &format!("{case} tank_source #{i}"));
            n += 1;
        }
        for (i, r) in records(case, "rageconv.convert.gunship.pilot_slots").enumerate() {
            same(&r.result, &slots_value(&gunship::pilot_slots(path(&r.args[0]))), &format!("{case} pilot_slots #{i}"));
            n += 1;
        }
    }
    assert!(n == 0 && !golden_required() || n >= 18 + 11, "{n}");
}

#[test]
fn fit_sockets_matches_python() {
    let mut n = 0;
    for case in ALL {
        for (i, r) in records(case, "rageconv.convert.gunship.fit_sockets").enumerate() {
            let ctx = format!("{case} fit_sockets #{i}");
            let mut frag = Fragment::from_value(&r.args[0]).unwrap();
            let got = gunship::fit_sockets(&mut frag, &slots_of(&r.args[1])).unwrap();
            let got = match got {
                None => Value::None,
                Some(s) => {
                    let mut d = Dict::new();
                    for (k, v) in s {
                        d.set(k.as_str(), v.as_str());
                    }
                    Value::Dict(d)
                }
            };
            same(&r.result, &got, &ctx);
            if let Some(after) = &r.after_args {
                same(&after[0], &frag.to_value(), &format!("{ctx} fragment"));
            }
            n += 1;
        }
    }
    assert!(n == 0 && !golden_required() || n >= 9 + 6, "{n}");
}

#[test]
fn tank_skeleton_functions_match_python() {
    let s = "synthetic";
    let mut n = 0;
    for (i, r) in records(s, "rageconv.convert.tank.gunner_markers").enumerate() {
        let sk = Skeleton::from_value(&r.args[0]).unwrap();
        same(&r.result, &tank::gunner_markers(&sk).unwrap().to_value(), &format!("gunner_markers #{i}"));
        n += 1;
    }
    for (name, f) in [
        ("align_primary", tank::align_primary as fn(&mut TranslatedSkeleton) -> Result<bool, String>),
        ("align_gunner", tank::align_gunner),
    ] {
        for (i, r) in records(s, &format!("rageconv.convert.tank.{name}")).enumerate() {
            let mut tsk = TranslatedSkeleton::from_value(&r.args[0]).unwrap();
            same(&r.result, &Value::Bool(f(&mut tsk).unwrap()), &format!("{name} #{i}"));
            same(&r.after_args.as_ref().unwrap()[0], &tsk.to_value(), &format!("{name} #{i} after"));
            n += 1;
        }
    }
    for (i, r) in records(s, "rageconv.convert.tank.fit_driver").enumerate() {
        let mut tsk = TranslatedSkeleton::from_value(&r.args[0]).unwrap();
        let frag = Fragment::from_value(&r.args[1]).unwrap();
        same(&r.result, &Value::Float(tank::fit_driver(&mut tsk, &frag).unwrap()), &format!("fit_driver #{i}"));
        same(&r.after_args.as_ref().unwrap()[0], &tsk.to_value(), &format!("fit_driver #{i} after"));
        n += 1;
    }
    for (i, r) in records(s, "rageconv.convert.tank.hull_material").enumerate() {
        let got = tank::hull_material(r.args[0].as_str().unwrap(), r.args[1].as_dict().unwrap(), r.args[2].as_int().unwrap() as i64);
        same(&r.result, &Value::Int(got as i128), &format!("hull_material #{i}"));
        n += 1;
    }
    assert!(n == 0 && !golden_required() || n >= 21, "{n}");
}

#[test]
fn driver_drop_needs_closed_hull() {
    // an open (single) triangle is not a closed hull
    let v = [[-1.0, -1.0, -0.5], [1.0, -1.0, -0.5], [0.0, 1.0, -0.5]];
    assert_eq!(tank::driver_drop(&v, &[[0, 1, 2]], [0.0, 0.0, 0.0]).unwrap(), 0.0);
    assert!(tank::driver_drop(&v, &[[0, 1, 3]], [0.0, 0.0, 0.0]).is_err());
}
