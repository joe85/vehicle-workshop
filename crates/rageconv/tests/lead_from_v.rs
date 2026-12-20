//! Golden tests for the lead-owned parts of gta6::from_v.
use rageconv::golden::{assert_same, records, CASES};
use rageconv::gta6::from_v;
use rageconv::ir::{Bound, ConversionReport};
use rageconv::pyobj::{FromValue, ToValue};
use rageconv::value::{DiffOptions, Value};

fn f64s(v: &Value) -> Vec<f64> {
    v.as_nd().unwrap().as_f64_vec()
}

#[test]
fn edge_codes_and_polygons() {
    let mut n = 0;
    for case in CASES {
        for r in records(case, "rageconv.gta6.from_v.translate_polygons") {
            let raw = r.args[0].as_nd().unwrap().data.clone();
            let v = f64s(&r.args[1]);
            let mut rep = ConversionReport::default();
            let out = from_v::translate_polygons(&raw, &v, &mut rep);
            assert_same(&r.result, &Value::Bytes(out), &DiffOptions::default(), case);
            n += 1;
        }
    }
    eprintln!("translate_polygons: {n} calls identical");
}

#[test]
fn bounds() {
    let mut n = 0;
    for case in CASES {
        for (i, r) in records(case, "rageconv.gta6.from_v._bound").enumerate() {
            let b = Bound::from_value(&r.args[0]).unwrap();
            if b.kind == "bvh" {
                continue; // needs gta6::bvh (skeleton area); covered after integration
            }
            let idx = r.args[1].as_int().unwrap() as i64;
            let tank = r
                .arg(3, "tank_part")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let mut rep = ConversionReport::default();
            let out = from_v::bound(&b, idx, &mut rep, &tank).unwrap();
            assert_same(
                &r.result,
                &out.to_value(),
                &DiffOptions::default(),
                &format!("{case} #{i}"),
            );
            n += 1;
        }
    }
    eprintln!("bound: {n} calls identical");
}
