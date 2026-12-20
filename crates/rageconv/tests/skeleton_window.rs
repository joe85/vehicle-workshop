//! Golden tests: rageconv.gta6.window_collision (window_collisions, fit_pane).
//! fit_pane uses np.linalg.lstsq (LAPACK dgelsd), reproduced by a Householder QR solve: results agree to a few ulps,
//! so floats are compared with a 1e-9 relative tolerance and the number of bit-exact mismatches is reported;
//! integer outputs (quantized vertices) and float32 roundings must match exactly.
use rageconv::golden::{assert_same, records, CASES};
use rageconv::gta6::window_collision::{fit_pane, window_collisions};
use rageconv::ir::{ConversionReport, Fragment};
use rageconv::pyobj::{FromValue, ToValue};
use rageconv::skeleton::vi_skeleton::m4_of;
use rageconv::value::{DType, DiffOptions, Value};

/// Tolerant walk: returns (hard differences, float values not bit-identical).
fn close(e: &Value, a: &Value, path: &str, hard: &mut Vec<String>, soft: &mut usize) {
    let tol = |x: f64, y: f64| (x - y).abs() <= 1e-9 * x.abs().max(1.0);
    match (e, a) {
        (Value::Float(x), Value::Float(y)) => {
            if x.to_bits() != y.to_bits() {
                if tol(*x, *y) { *soft += 1 } else { hard.push(format!("{path}: {x} vs {y}")) }
            }
        }
        (Value::Np(x), Value::Np(y)) | (Value::Nd(x), Value::Nd(y)) => {
            if x.dtype != y.dtype || x.shape != y.shape {
                hard.push(format!("{path}: dtype/shape"));
            } else if matches!(x.dtype, DType::F64 | DType::F32) {
                for i in 0..x.size() {
                    let (p, q) = (x.get_f64(i), y.get_f64(i));
                    if p.to_bits() != q.to_bits() {
                        if tol(p, q) { *soft += 1 } else { hard.push(format!("{path}[{i}]: {p} vs {q}")) }
                    }
                }
            } else if x.data != y.data {
                let n = (0..x.size()).filter(|&i| x.get_int(i) != y.get_int(i)).count();
                hard.push(format!("{path}: {n} integer elements differ"));
            }
        }
        (Value::List(x), Value::List(y)) | (Value::Tuple(x), Value::Tuple(y)) => {
            if x.len() != y.len() { hard.push(format!("{path}: len")); return; }
            for (i, (p, q)) in x.iter().zip(y).enumerate() { close(p, q, &format!("{path}/{i}"), hard, soft); }
        }
        (Value::Dict(x), Value::Dict(y)) => {
            let kx: Vec<_> = x.iter().map(|(k, _)| k.clone()).collect();
            let ky: Vec<_> = y.iter().map(|(k, _)| k.clone()).collect();
            if kx != ky { hard.push(format!("{path}: keys")); return; }
            for ((k, p), (_, q)) in x.iter().zip(y.iter()) { close(p, q, &format!("{path}/{}", rageconv::value::short(k)), hard, soft); }
        }
        (Value::Obj(x), Value::Obj(y)) => close(&Value::Dict(x.fields.clone()), &Value::Dict(y.fields.clone()), path, hard, soft),
        _ => {
            let d = rageconv::value::diff(e, a, &DiffOptions::default());
            for m in d { hard.push(format!("{path}{m}")); }
        }
    }
}

#[test]
fn fit_pane_close_to_python() {
    let (mut n, mut soft_total) = (0, 0);
    for case in CASES {
        for (i, r) in records(case, "rageconv.gta6.window_collision.fit_pane").enumerate() {
            let x = r.args[0].as_dict().unwrap();
            let pts = r.args[1].as_nd().unwrap();
            let points: Vec<[f64; 3]> = (0..pts.shape[0]).map(|k| [0, 1, 2].map(|j| pts.get_f64(3 * k + j))).collect();
            let t = m4_of(&r.args[2]).unwrap();
            let got = fit_pane(x, &points, &t).map(Value::Dict).unwrap_or(Value::None);
            let (mut hard, mut soft) = (vec![], 0);
            close(&r.result, &got, "", &mut hard, &mut soft);
            assert!(hard.is_empty(), "{case} fit_pane #{i}: {hard:?}");
            soft_total += soft;
            n += 1;
        }
    }
    eprintln!("fit_pane: {n} records, {soft_total} float values within tolerance but not bit-exact");
}

#[test]
fn window_collisions_close_to_python() {
    let (mut n, mut soft_total) = (0, 0);
    for case in CASES {
        for (i, r) in records(case, "rageconv.gta6.window_collision.window_collisions").enumerate() {
            let frag = Fragment::from_value(&r.args[0]).unwrap();
            let mut rep = ConversionReport::from_value(&r.args[1]).unwrap();
            let out = window_collisions(&frag, &mut rep).unwrap();
            assert_same(&r.after_args.as_ref().unwrap()[1], &rep.to_value(), &DiffOptions::default(),
                        &format!("{case} window_collisions #{i} report"));
            let (mut hard, mut soft) = (vec![], 0);
            close(&r.result.at("bound").clone(), &out.to_value().at("bound").clone(), "/bound", &mut hard, &mut soft);
            assert!(hard.is_empty(), "{case} window_collisions #{i}: {:?}", &hard[..hard.len().min(20)]);
            soft_total += soft;
            n += 1;
        }
    }
    eprintln!("window_collisions: {n} records, {soft_total} float values within tolerance but not bit-exact");
}
