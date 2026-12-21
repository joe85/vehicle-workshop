//! Golden tests for the lead-owned parts of convert::pipeline.
use rageconv::convert::pipeline::{plan_levels, rename_texture_refs};
use rageconv::golden::{assert_same, records, CASES};
use rageconv::ir::{ConversionReport, Fragment};
use rageconv::pyobj::{FromValue, ToValue};
use rageconv::value::{Dict, DiffOptions, Value};

#[test]
fn middle_resource_has_both_streaming_slots() {
    let plan = |sources: &[(&str, &[usize])]| {
        let paths = sources.iter().map(|(path, _)| path.to_string()).collect::<Vec<_>>();
        plan_levels(&paths, false, &mut |path| {
            Ok(sources.iter().find(|(p, _)| *p == path).unwrap().1.to_vec())
        })
    };
    for (sources, expected) in [
        (vec![("body.yft", &[0][..])], [0, 0]),
        (vec![("body_hi.yft", &[1][..])], [1, 1]),
        (vec![("body.yft", &[0, 2][..])], [0, 0]),
        (vec![("body_mid.yft", &[2][..])], [2, 2]),
        (vec![("body.yft", &[0, 1, 3][..])], [0, 1]),
        (vec![("body_mid.yft", &[0, 2][..])], [0, 2]),
        (vec![("body_mid.yft", &[][..]), ("body_hi.yft", &[0][..])], [0, 0]),
    ] {
        let levels = plan(&sources).unwrap();
        assert_eq!(levels[1].lods, expected);
        assert_eq!(levels[1].distances, [30.0, 9998.0]);
        assert_eq!(levels[0].lods.len(), 1);
        assert_eq!(levels[2].lods.len(), 1);
    }
    assert!(plan(&[("body.yft", &[])]).is_err());
}

#[test]
fn level_plans() {
    for case in CASES {
        let lods: Vec<(String, Vec<usize>)> =
            records(case, "rageconv.convert.pipeline._present_lods")
                .map(|r| {
                    let p = r.args[0].as_str().unwrap().to_string();
                    (
                        p,
                        r.result
                            .as_seq()
                            .unwrap()
                            .iter()
                            .map(|x| x.as_int().unwrap() as usize)
                            .collect(),
                    )
                })
                .collect();
        for r in records(case, "rageconv.convert.pipeline.plan_levels") {
            let srcs: Vec<String> = r.args[0]
                .as_seq()
                .unwrap()
                .iter()
                .map(|x| x.as_str().unwrap().into())
                .collect();
            let keep = r
                .arg(1, "keep_unmapped_lods")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let mut pl = |p: &str| Ok(lods.iter().find(|(q, _)| q == p).unwrap().1.clone());
            let out = plan_levels(&srcs, keep, &mut pl).unwrap();
            let got = Value::List(out.iter().map(|s| s.to_value()).collect());
            assert_same(&r.result, &got, &DiffOptions::default(), case);
        }
    }
}

#[test]
fn texture_refs() {
    let opts = DiffOptions {
        ignore: vec!["_by_hash".into(), "_by_label".into()],
        ..Default::default()
    };
    for case in CASES {
        for (i, r) in records(case, "rageconv.convert.pipeline._rename_texture_refs").enumerate() {
            let mut frag = Fragment::from_value(&r.args[0]).unwrap();
            let keys: Vec<(String, u64)> = r.args[1]
                .as_dict()
                .unwrap()
                .iter()
                .map(|(k, v)| (k.as_str().unwrap().to_string(), v.as_int().unwrap() as u64))
                .collect();
            let mut rep = ConversionReport::default();
            let missing = rename_texture_refs(&mut frag, &keys, &mut rep);
            let mut d = Dict::new();
            for (k, v) in missing {
                d.set(k, v);
            }
            let ctx = format!("{case} #{i}");
            assert_same(&r.result, &Value::Dict(d), &opts, &ctx);
            let after = &r.after_args.as_ref().unwrap()[0];
            assert_same(after, &frag.to_value(), &opts, &ctx);
        }
    }
}
