//! Corrupted resources: the Rust validator must report exactly what Python's validate_bytes reports.
//! Corpus: tools/rustport/validator_negative.py -> $RAGECONV_GOLDEN/negative/<name>.{bin,json}.
use rageconv::golden;
use rageconv::validate::{registry, structural};
use rageconv::value::{DiffOptions, Value};
use std::collections::HashSet;

#[test]
fn negative_corpus_matches_python() {
    let dir = golden::dir().join("negative");
    let Ok(rd) = std::fs::read_dir(&dir) else {
        if std::env::var("RAGECONV_REQUIRE_GOLDEN").as_deref() == Ok("1") {
            panic!("missing {}", dir.display());
        }
        eprintln!("golden: {} not found, skipping", dir.display());
        return;
    };
    let reg = registry::load().expect("shipped registry");
    let mut names: Vec<String> = rd
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            e.file_name()
                .to_str()
                .and_then(|n| n.strip_suffix(".json"))
                .map(String::from)
        })
        .collect();
    names.sort();
    let opts = DiffOptions {
        ignore: vec!["seconds".into()],
        ..Default::default()
    };
    let mut failures = vec![];
    for name in &names {
        let data = std::fs::read(dir.join(format!("{name}.bin"))).unwrap();
        let j: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(dir.join(format!("{name}.json"))).unwrap(),
        )
        .unwrap();
        let ks: Option<HashSet<u64>> = j["keyset"].as_array().map(|a| {
            a.iter()
                .map(|k| u64::from_str_radix(k.as_str().unwrap(), 16).unwrap())
                .collect()
        });
        let expected = Value::from_json(&j["report"]).unwrap();
        let rep = structural::validate_bytes(&data, ks.as_ref(), Some(&reg), "<bytes>");
        let d = rageconv::value::diff(&expected, &rep.to_value(), &opts);
        if !d.is_empty() {
            failures.push(format!(
                "{name}: {}",
                d.iter().take(4).cloned().collect::<Vec<_>>().join("\n    ")
            ));
        }
    }
    eprintln!(
        "{} negative cases, {} mismatches",
        names.len(),
        failures.len()
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
