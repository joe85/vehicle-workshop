//! The typed IR must load golden Python objects and write them back unchanged.
use rageconv::golden::{assert_same, records};
use rageconv::ir::Fragment;
use rageconv::pyobj::{FromValue, ToValue};
use rageconv::value::DiffOptions;

fn roundtrip(func: &str, pick: impl Fn(&rageconv::value::Value) -> &rageconv::value::Value) {
    let opts = DiffOptions {
        ignore: vec!["_by_hash".into(), "_by_label".into()],
        ..Default::default()
    };
    for case in rageconv::golden::CASES {
        for (i, r) in records(case, func).enumerate() {
            let v = pick(&r.result);
            let frag =
                Fragment::from_value(v).unwrap_or_else(|e| panic!("{case} {func} #{i}: {e}"));
            assert_same(v, &frag.to_value(), &opts, &format!("{case} {func} #{i}"));
        }
    }
}

#[test]
fn gta5_fragment_roundtrip() {
    roundtrip("rageconv.gta5.read_yft", |v| v.at("fragment"));
}

#[test]
fn prepared_fragment_roundtrip() {
    roundtrip("rageconv.gta6.from_v.prepare_from_gta5", |v| v);
}
