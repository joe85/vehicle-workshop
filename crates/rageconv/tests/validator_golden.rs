//! Validator port vs golden records of rageconv.validate.structural.validate_bytes / keys.default_keyset.
use rageconv::golden::{self, CASES};
use rageconv::validate::{keys, registry, structural};
use rageconv::value::{DiffOptions, Value};
use std::collections::HashSet;

fn keyset_of(v: &Value) -> Option<HashSet<u64>> {
    match v {
        Value::None => None,
        other => Some(
            other
                .as_seq()
                .expect("keyset set")
                .iter()
                .map(|k| k.as_int().unwrap() as u64)
                .collect(),
        ),
    }
}

#[test]
fn default_keyset_matches_python() {
    for case in CASES {
        for rec in golden::records(case, "rageconv.validate.keys.default_keyset") {
            let root = rec.arg(0, "root").unwrap().as_str().unwrap().to_string();
            let got = keys::default_keyset(std::path::Path::new(&root));
            assert_eq!(got, keyset_of(&rec.result), "{case}");
        }
    }
}

#[test]
fn shipped_keys_equal_manifest_keys() {
    let root = rageconv::paths::root();
    let shipped = keys::from_file(&root.join(keys::SHIPPED)).unwrap();
    let manifest = root.join("work/complete/manifest.json");
    if manifest.exists() {
        assert_eq!(keys::from_manifest(&manifest).unwrap(), shipped);
    }
}

#[test]
fn validate_bytes_matches_python_all_levels() {
    let reg = registry::load().expect("shipped registry");
    let opts = DiffOptions {
        ignore: vec!["seconds".into()],
        ..Default::default()
    };
    let mut n = 0;
    for case in CASES {
        for (i, rec) in
            golden::records(case, "rageconv.validate.structural.validate_bytes").enumerate()
        {
            let data = rec.arg(0, "data").unwrap().as_bytes().unwrap().to_vec();
            let ks = keyset_of(rec.kwargs.get("keyset").unwrap_or(&Value::None));
            let name = rec
                .kwargs
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("<bytes>")
                .to_string();
            let rep = structural::validate_bytes(&data, ks.as_ref(), Some(&reg), &name);
            golden::assert_same(
                &rec.result,
                &rep.to_value(),
                &opts,
                &format!("{case} call {i}"),
            );
            n += 1;
        }
    }
    eprintln!("compared {n} validate_bytes reports");
}
