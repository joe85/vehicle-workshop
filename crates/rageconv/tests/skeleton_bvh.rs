//! Golden tests: rageconv.gta6.bvh (quantize, refit, translate). Only m31 has a type-5 BVH bound.
use rageconv::golden::{assert_same, records, CASES};
use rageconv::gta6::bvh::{quantize, refit, translate};
use rageconv::ir::ConversionReport;
use rageconv::pyobj::{FromValue, ToValue};
use rageconv::value::{DiffOptions, NdArray, Value};

fn rows_f32(a: &NdArray) -> Vec<[f32; 3]> {
    (0..a.shape[0]).map(|i| [0, 1, 2].map(|j| a.get_f64(3 * i + j) as f32)).collect()
}
fn v3(v: &Value) -> [f32; 3] {
    let a = v.as_nd().unwrap();
    [0, 1, 2].map(|j| a.get_f64(j) as f32)
}

#[test]
fn quantize_matches_python() {
    let mut n = 0;
    for case in CASES {
        for (i, r) in records(case, "rageconv.gta6.bvh.quantize").enumerate() {
            let got = quantize(&rows_f32(r.args[0].as_nd().unwrap())).unwrap();
            assert_same(&r.result, &got.to_value(), &DiffOptions::default(), &format!("{case} quantize #{i}"));
            n += 1;
        }
    }
    eprintln!("quantize: {n} records");
}

#[test]
fn refit_matches_python() {
    let mut n = 0;
    for case in CASES {
        for (i, r) in records(case, "rageconv.gta6.bvh.refit").enumerate() {
            let t = r.args[1].as_nd().unwrap();
            let tris: Vec<[usize; 3]> = (0..t.shape[0]).map(|k| [0, 1, 2].map(|j| t.get_int(3 * k + j) as usize)).collect();
            let margin = r.args[4].as_nd().unwrap().get_f64(0) as f32;
            let topo: Vec<(i64, i64)> = r.args[5]
                .as_seq()
                .unwrap()
                .iter()
                .map(|p| (p.idx(0).as_int().unwrap() as i64, p.idx(1).as_int().unwrap() as i64))
                .collect();
            let got = refit(&rows_f32(r.args[0].as_nd().unwrap()), &tris, v3(&r.args[2]), v3(&r.args[3]), margin, &topo).unwrap();
            assert_same(&r.result, &Value::Bytes(got), &DiffOptions::default(), &format!("{case} refit #{i}"));
            n += 1;
        }
    }
    eprintln!("refit: {n} records");
}

#[test]
fn refit_rejects_corrupt_topology() {
    let v = [[0f32, 0., 0.], [1., 0., 0.], [0., 1., 0.]];
    let t = [[0, 1, 2], [2, 1, 0]];
    let (lo, hi) = ([-1f32; 3], [2f32; 3]);
    assert!(refit(&v, &t, lo, hi, 0.005, &[(3, 0), (0, 1), (1, 1)]).is_ok());
    assert_eq!(refit(&v, &t, lo, hi, 0.005, &[(3, 0), (0, 1), (0, 1)]).unwrap_err(), "Invalid or overlapping BVH leaf range");
    assert_eq!(refit(&v, &t, lo, hi, 0.005, &[(4, 0), (0, 1), (1, 1)]).unwrap_err(), "Invalid BVH subtree length");
    assert_eq!(refit(&v, &t, lo, hi, 0.005, &[(0, 1)]).unwrap_err(), "Incomplete BVH coverage");
    assert_eq!(refit(&v, &[[0, 1, 3]], lo, hi, 0.005, &[(0, 1)]).unwrap_err(), "BVH polygon vertex outside vertex array");
}

#[test]
fn translate_matches_python() {
    let mut n = 0;
    for case in CASES {
        for (i, r) in records(case, "rageconv.gta6.bvh.translate").enumerate() {
            let after = r.after_args.as_ref().unwrap();
            let mut fields = r.args[1].as_dict().unwrap().clone();
            let mut rep = ConversionReport::from_value(&r.args[3]).unwrap();
            let expected_polys = r.result.at("polygons").clone();
            let x = r.args[0].as_dict().unwrap();
            let nverts = x.get("vertices").unwrap().as_nd().unwrap().shape[0];
            let got = translate(x, &mut fields, |raw, verts, _rep| {
                assert!(std::ptr::eq(raw, x.get("polygons").unwrap().get("raw").unwrap()));
                assert_eq!(verts.len(), nverts);
                Ok(expected_polys.clone())
            }, &mut rep)
            .unwrap();
            let ctx = format!("{case} translate #{i}");
            assert_same(&r.result, &Value::Dict(got), &DiffOptions::default(), &ctx);
            assert_same(&after[1], &Value::Dict(fields), &DiffOptions::default(), &format!("{ctx} fields"));
            // the report after-state also holds what translate_polygons added; compare our own message only
            let msgs: Vec<String> = rep.to_value().at("items").as_seq().unwrap().iter()
                .map(|it| rageconv::value::short(it.at("message"))).collect();
            let exp: Vec<String> = after[3].at("items").as_seq().unwrap().iter()
                .map(|it| rageconv::value::short(it.at("message"))).collect();
            let mine = msgs.last().unwrap();
            assert!(mine.contains("Refitted") && exp.contains(mine), "{ctx}: {mine}");
            n += 1;
        }
    }
    eprintln!("translate: {n} records");
}
