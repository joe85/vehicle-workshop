//! Golden tests for the reader area: read_yft / read_ytd must reproduce the Python results exactly.
use rageconv::golden::{assert_same, records, CASES};
use rageconv::pyobj::ToValue;
use rageconv::value::{DiffOptions, Value};

fn path_arg(v: &Value) -> String {
    match v {
        Value::Str(s) => s.clone(),
        Value::Obj(o) => o
            .fields
            .get("_str")
            .and_then(|s| s.as_str())
            .unwrap()
            .to_string(),
        other => panic!("unexpected path arg {}", other.kind()),
    }
}

fn opts() -> DiffOptions {
    // `Res.cache` is the Python memo of parsed structures (not reproduced; everything in it is compared
    // through the fragment itself).
    DiffOptions {
        ignore: vec!["cache".into()],
        ..Default::default()
    }
}

#[test]
fn read_yft_matches_python() {
    for case in CASES {
        for (i, r) in records(case, "rageconv.gta5.read_yft").enumerate() {
            let p = path_arg(&r.args[0]);
            let g = rageconv::gta5::read_yft(&p).unwrap();
            assert_same(
                &r.result,
                &g.to_value(),
                &opts(),
                &format!("{case} read_yft #{i} {p}"),
            );
            eprintln!("ok {case} read_yft #{i}");
        }
    }
}

#[test]
fn read_ytd_matches_python() {
    for case in CASES {
        for (i, r) in records(case, "rageconv.gta5.read_ytd").enumerate() {
            let p = path_arg(&r.args[0]);
            let g = rageconv::gta5::read_ytd(&p).unwrap();
            assert_same(
                &r.result,
                &g.to_value(),
                &opts(),
                &format!("{case} read_ytd #{i} {p}"),
            );
        }
    }
}
