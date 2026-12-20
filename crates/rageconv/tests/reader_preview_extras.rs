//! Golden tests for preview_style and convert::extras (reader area).
use rageconv::golden::{assert_same, records, CASES};
use rageconv::preview_style as ps;
use rageconv::pyobj::ToValue;
use rageconv::value::{DiffOptions, Value};
use std::path::PathBuf;

fn path_arg(v: &Value) -> PathBuf {
    match v {
        Value::Str(s) => PathBuf::from(s),
        Value::Obj(o) => PathBuf::from(o.fields.get("_str").and_then(|s| s.as_str()).unwrap()),
        other => panic!("unexpected path arg {}", other.kind()),
    }
}

fn bones(v: Option<&Value>) -> Vec<String> {
    v.and_then(|b| b.as_seq())
        .map(|s| s.iter().map(|x| x.as_str().unwrap().to_string()).collect())
        .unwrap_or_default()
}

fn rgb(v: Option<(u8, u8, u8)>) -> Value {
    v.map(|(r, g, b)| Value::Tuple(vec![r.into(), g.into(), b.into()]))
        .unwrap_or(Value::None)
}

/// Records of `func` for `case` when that record file exists (probe/conversion sets differ per function).
fn recs(case: &str, func: &str) -> Box<dyn Iterator<Item = rageconv::golden::Record>> {
    if rageconv::golden::dir()
        .join(case)
        .join(format!("{func}.jsonl"))
        .is_file()
    {
        records(case, func)
    } else {
        Box::new(std::iter::empty())
    }
}

fn strict() -> DiffOptions {
    DiffOptions::default()
}

#[test]
fn preview_style_matches_python() {
    let mut n = 0;
    for case in ["banshee", "sleighmas", "m31", "probe"] {
        for f in ["watercraft", "motorcycle", "aircraft"] {
            for (i, r) in recs(case, &format!("rageconv.preview_style.{f}")).enumerate() {
                let (folder, model, b) = (
                    path_arg(&r.args[0]),
                    r.args[1].as_str().unwrap(),
                    bones(r.arg(2, "bones")),
                );
                let got = match f {
                    "watercraft" => ps::watercraft(&folder, model, &b),
                    "motorcycle" => ps::motorcycle(&folder, model, &b),
                    _ => ps::aircraft(&folder, model, &b),
                };
                assert_same(
                    &r.result,
                    &Value::Bool(got),
                    &strict(),
                    &format!("{case} {f} #{i}"),
                );
                n += 1;
            }
        }
        for (i, r) in recs(case, "rageconv.preview_style.single_car_paint").enumerate() {
            let bs = r
                .kwargs
                .get("boat_secondary")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let got = ps::single_car_paint(&path_arg(&r.args[0]), r.args[1].as_str().unwrap(), bs);
            assert_same(
                &r.result,
                &rgb(got),
                &strict(),
                &format!("{case} single_car_paint #{i}"),
            );
            n += 1;
        }
        for (i, r) in recs(case, "rageconv.preview_style.preview_dirt").enumerate() {
            let got = ps::preview_dirt(&path_arg(&r.args[0]), r.args[1].as_str().unwrap());
            assert_same(
                &r.result,
                &Value::Float(got),
                &strict(),
                &format!("{case} preview_dirt #{i}"),
            );
            n += 1;
        }
        for (i, r) in recs(case, "rageconv.preview_style.paints").enumerate() {
            let o = r.args[2].as_str();
            let (a, b) = ps::paints(
                &path_arg(&r.args[0]),
                r.args[1].as_str().unwrap(),
                o,
                &bones(r.args.get(3)),
            );
            let got = Value::Tuple(vec![a.into(), b.into()]);
            assert_same(&r.result, &got, &strict(), &format!("{case} paints #{i}"));
            n += 1;
        }
    }
    eprintln!("preview_style: {n} calls compared");
}

#[test]
fn omit_grounded_extras_matches_python() {
    let mut n = 0;
    for case in CASES {
        for (i, r) in records(case, "rageconv.convert.extras.omit_grounded_extras").enumerate() {
            let src = path_arg(&r.args[1]);
            let mut g = rageconv::gta5::read_yft(&src).unwrap();
            let before = g.fragment.to_value();
            let got =
                rageconv::convert::extras::omit_grounded_extras(&mut g.fragment, &src).unwrap();
            let got = Value::List(got.into_iter().map(Value::Str).collect());
            assert_same(
                &r.result,
                &got,
                &strict(),
                &format!("{case} omit_grounded_extras #{i}"),
            );
            if r.result.as_seq().map(|s| s.is_empty()).unwrap_or(false) {
                assert_same(
                    &before,
                    &g.fragment.to_value(),
                    &strict(),
                    "fragment must be unchanged",
                );
            }
            n += 1;
        }
    }
    eprintln!("omit_grounded_extras: {n} calls compared");
}

/// Positive path on a synthetic bike (tools: work/rustport/golden-reader/probe; banshee.yft next to a vehicles.meta
/// declaring it a VEHICLE_TYPE_BIKE with FLAG_EXTRAS_SCRIPT, wheel_lr child given wheel_lf's drawable, wheel hubs
/// lifted by `lift` metres).
#[test]
fn omit_grounded_extras_positive_path() {
    let mut n = 0;
    for (i, r) in records("probe", "rageconv.convert.extras.omit_grounded_extras").enumerate() {
        let src = path_arg(&r.args[0]);
        if !src.exists() {
            eprintln!("skip: {} missing", src.display());
            continue;
        }
        let lift = r.args[1].as_f64().unwrap() as f32;
        let mut g = rageconv::gta5::read_yft(&src).unwrap();
        let f = &mut g.fragment;
        let tag_of = |name: &str| {
            f.drawable
                .skeleton
                .as_ref()
                .unwrap()
                .bones
                .iter()
                .find(|b| b.name.to_lowercase() == name)
                .unwrap()
                .tag
        };
        let (tlf, tlr) = (tag_of("wheel_lf"), tag_of("wheel_lr"));
        let d = f
            .children
            .iter()
            .find(|c| c.bone_tag == tlf)
            .unwrap()
            .drawable
            .clone();
        f.children
            .iter_mut()
            .find(|c| c.bone_tag == tlr)
            .unwrap()
            .drawable = d;
        for b in f.drawable.skeleton.as_mut().unwrap().bones.iter_mut() {
            if ["wheel_lf", "wheel_lr"].contains(&b.name.to_lowercase().as_str()) {
                let mut t = b.translation.to_f32();
                t[2] += lift;
                b.translation = rageconv::value::NdArray::from_f32(vec![3], &t);
            }
        }
        let got = rageconv::convert::extras::omit_grounded_extras(f, &src).unwrap();
        let got = Value::List(got.into_iter().map(Value::Str).collect());
        assert_same(
            &r.result,
            &got,
            &strict(),
            &format!("probe omit_grounded_extras #{i}"),
        );
        let after = &r.after_args.as_ref().unwrap()[0];
        assert_same(
            after,
            &f.drawable.to_value(),
            &strict(),
            &format!("probe omit_grounded_extras drawable #{i}"),
        );
        n += 1;
    }
    eprintln!("omit_grounded_extras positive: {n} calls compared");
}
