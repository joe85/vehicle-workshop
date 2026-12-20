//! Golden tests: _panel_defaults, MaterialInstance.set_value, opaque_liveries, primary_paint_skin.
use rageconv::golden::{assert_same, records, CASES};
use rageconv::ir::{Shader, Texture};
use rageconv::materials::mapping::{_panel_defaults, opaque_liveries, primary_paint_skin};
use rageconv::materials::registry::MaterialInstance;
use rageconv::materials::shadergroup::ShaderRecord;
use rageconv::pyobj::{FromValue, ToValue};
use rageconv::value::{DiffOptions, Value};
use std::collections::HashMap;

fn opts() -> DiffOptions {
    DiffOptions {
        ignore: vec!["_by_hash".into(), "_by_label".into()],
        ..Default::default()
    }
}

/// decode_rgba is never reached in the fixture conversions (no golden decode_rgba calls); reaching it
/// here would mean the port takes a path Python did not.
fn no_decode(_: &[u8], _: i64, _: i64, _: i64) -> Result<Vec<u8>, String> {
    panic!("decode_rgba reached")
}

fn assets(v: &Value) -> HashMap<String, Texture> {
    v.as_dict()
        .unwrap()
        .iter()
        .map(|(k, t)| {
            (
                k.as_str().unwrap().to_string(),
                Texture::from_value(t).unwrap(),
            )
        })
        .collect()
}

#[test]
fn mapping_panel_defaults() {
    let mut n = 0;
    for case in CASES {
        for (i, r) in records(case, "rageconv.materials.mapping._panel_defaults").enumerate() {
            let mut m = MaterialInstance::from_value(&r.args[0]).unwrap();
            _panel_defaults(&mut m).unwrap();
            assert_same(
                &r.after_args.as_ref().unwrap()[0],
                &m.to_value(),
                &opts(),
                &format!("{case} _panel_defaults #{i}"),
            );
            n += 1;
        }
    }
    eprintln!("_panel_defaults: {n} records");
}

#[test]
fn registry_set_value() {
    let mut n = 0;
    for case in CASES {
        for (i, r) in records(
            case,
            "rageconv.materials.registry.MaterialInstance.set_value",
        )
        .enumerate()
        {
            let mut m = MaterialInstance::from_value(&r.args[0]).unwrap();
            let prov = r.arg(3, "provenance").unwrap().as_str().unwrap();
            let key = r.arg(1, "key").unwrap();
            let vals = r.arg(2, "values").unwrap();
            let res = match (key, vals) {
                (Value::Str(k), Value::Bytes(b)) => m.set_value_bytes(k.as_str(), b, prov),
                (Value::Int(k), Value::Bytes(b)) => m.set_value_bytes(*k as i64, b, prov),
                (k, v) => {
                    let f: Vec<f64> = v
                        .as_seq()
                        .unwrap()
                        .iter()
                        .map(|x| x.as_f64().unwrap())
                        .collect();
                    match k {
                        Value::Str(k) => m.set_value(k.as_str(), &f, prov),
                        Value::Int(k) => m.set_value(*k as i64, &f, prov),
                        o => panic!("key {o:?}"),
                    }
                }
            };
            match &r.raises {
                Some(e) => assert_eq!(e, &format!("RegistryError: {}", res.unwrap_err())),
                None => {
                    res.unwrap();
                    assert_same(
                        &r.after_args.as_ref().unwrap()[0],
                        &m.to_value(),
                        &opts(),
                        &format!("{case} set_value #{i}"),
                    );
                }
            }
            n += 1;
        }
    }
    eprintln!("set_value: {n} records");
}

#[test]
fn mapping_liveries_and_skins() {
    let (mut n1, mut n2) = (0, 0);
    for case in CASES {
        let mut first_assets: Option<HashMap<String, Texture>> = None;
        for (i, r) in records(case, "rageconv.materials.mapping.opaque_liveries").enumerate() {
            let recs = Vec::<ShaderRecord>::from_value(&r.args[0]).unwrap();
            let a = if r.args[1].is_none() {
                None
            } else {
                Some(assets(&r.args[1]))
            };
            let got = opaque_liveries(&recs, a.as_ref(), &no_decode);
            let mut got: Vec<String> = got.into_iter().collect();
            got.sort();
            let mut exp: Vec<String> = r
                .result
                .as_seq()
                .unwrap()
                .iter()
                .map(|x| x.as_str().unwrap().to_string())
                .collect();
            exp.sort();
            assert_eq!(exp, got, "{case} opaque_liveries #{i}");
            if first_assets.is_none() {
                first_assets = a;
            }
            n1 += 1;
        }
        for (i, r) in records(case, "rageconv.materials.mapping.primary_paint_skin").enumerate() {
            let sh = Shader::from_value(&r.args[0]).unwrap();
            let got = primary_paint_skin(&sh, first_assets.as_ref(), &no_decode);
            assert_same(
                &r.result,
                &got.to_value(),
                &DiffOptions::default(),
                &format!("{case} primary_paint_skin #{i}"),
            );
            n2 += 1;
        }
    }
    eprintln!("opaque_liveries: {n1}, primary_paint_skin: {n2} records");
}
