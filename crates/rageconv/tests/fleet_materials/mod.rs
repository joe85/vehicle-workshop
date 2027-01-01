//! Compare Workshop's emitted material bindings independently of package stamps.
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::Path,
};

fn rows<'a>(audit: &'a Value, stem: &str) -> BTreeMap<u64, &'a Value> {
    let materials = audit[stem]["materials"]
        .as_array()
        .filter(|rows| !rows.is_empty())
        .unwrap_or_else(|| panic!("{stem}: missing or empty material audit"));
    let mut result = BTreeMap::new();
    for row in materials {
        let id = row["shader"]
            .as_u64()
            .unwrap_or_else(|| panic!("{stem}: missing shader ID"));
        assert!(
            result.insert(id, row).is_none(),
            "{stem}: duplicate shader {id}"
        );
    }
    result
}

fn changes(stem: &str, before: &Value, after: &Value) -> Vec<String> {
    let old = rows(before, stem);
    let new = rows(after, stem);
    let mut lines = Vec::new();
    for id in old.keys().chain(new.keys()).collect::<BTreeSet<_>>() {
        let description = match (old.get(id), new.get(id)) {
            (Some(a), Some(b)) if a == b => continue,
            (Some(a), Some(b)) => {
                let fields = a
                    .as_object()
                    .unwrap()
                    .keys()
                    .chain(b.as_object().unwrap().keys())
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .filter(|&k| a.get(k) != b.get(k))
                    .map(|k| match k.as_str() {
                        "target" | "diffuse" | "normal" | "specular" | "source" | "bucket" => {
                            format!("{k} {} -> {}", a[k], b[k])
                        }
                        _ => k.clone(),
                    })
                    .collect::<Vec<_>>();
                fields.join(", ")
            }
            (Some(a), None) => format!("removed {}", a["source"]),
            (None, Some(b)) => format!("added {}", b["source"]),
            _ => unreachable!(),
        };
        lines.push(format!("{stem} shader {id}: {description}"));
    }
    lines
}

fn model_hash(path: &Path) -> [u8; 32] {
    let mut file = fs::File::open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut digest = Sha256::new();
    let mut buf = [0; 65536];
    loop {
        let n = file.read(&mut buf).unwrap();
        if n == 0 {
            break;
        }
        digest.update(&buf[..n]);
    }
    digest.finalize().into()
}

pub fn compare(name: &str, before: &Path, after: &Path, audit: &Value) -> Vec<String> {
    let baseline =
        serde_json::from_slice(&fs::read(before.join("rvr-materials.json")).unwrap()).unwrap();
    let mut differences = Vec::new();
    let mapping = |folder: &Path| {
        let ini = fs::read_to_string(folder.join("rvr-package.ini")).unwrap();
        rageconv::lod::LodMap::body(&ini).unwrap()
    };
    let (old, new) = (mapping(before), mapping(after));
    for (i, suffix) in new.slots().into_iter().enumerate() {
        if old.slots()[i] != suffix {
            differences.push(format!("{name} slot {i}: {} -> {suffix}", old.slots()[i]));
        }
    }
    for suffix in new.physical() {
        let stem = format!("{name}{suffix}");
        if !old.physical().any(|s| s == suffix) {
            rows(audit, &stem);
            differences.push(format!("added {stem}.zft"));
            continue;
        }
        let mut level = changes(&stem, &baseline, audit);
        // Texture contents can change under the same binding. Geometry can also
        // change the bytes, so don't attribute a binary-only change to paint.
        let file = format!("addon/{stem}.zft");
        if level.is_empty() && model_hash(&before.join(&file)) != model_hash(&after.join(&file)) {
            level.push(format!(
                "{file}: model bytes changed with identical material rows"
            ));
        }
        differences.extend(level);
    }
    differences
}

#[test]
fn compares_by_shader_and_ignores_report_notes() {
    use serde_json::json;
    let a = json!({"car":{"materials":[{"shader":1,"diffuse":"base"},{"shader":2}]}});
    let mut b =
        json!({"car":{"materials":[{"shader":2},{"shader":1,"diffuse":"base"}],"notes":["info"]}});
    assert!(changes("car", &a, &b).is_empty());
    b["car"]["materials"][1]["diffuse"] = json!("stripe");
    b["car"]["materials"][0]["shader"] = json!(3);
    let diff = changes("car", &a, &b);
    assert_eq!(diff.len(), 3);
    assert!(diff[0].contains(r#"diffuse "base" -> "stripe""#));
    assert!(diff[1].contains("removed"));
    assert!(diff[2].contains("added"));
}

#[test]
#[should_panic(expected = "car_mid: missing or empty material audit")]
fn missing_levels_cannot_pass_as_unchanged() {
    changes("car_mid", &Value::Null, &Value::Null);
}

#[test]
fn detects_binary_only_changes_at_any_level() {
    use serde_json::json;
    let old = tempfile::tempdir().unwrap();
    let new = tempfile::tempdir().unwrap();
    let mut audit = json!({});
    for stem in ["car", "car_mid", "car_hi"] {
        audit[stem] = json!({"materials":[{"shader":0,"diffuse":"paint"}]});
    }
    fs::write(old.path().join("rvr-materials.json"), audit.to_string()).unwrap();
    for dir in [old.path(), new.path()] {
        fs::write(dir.join("rvr-package.ini"), "[package]\n").unwrap();
        fs::create_dir(dir.join("addon")).unwrap();
        for stem in audit.as_object().unwrap().keys() {
            fs::write(dir.join(format!("addon/{stem}.zft")), b"old").unwrap();
        }
    }
    let diff = || compare("car", old.path(), new.path(), &audit);
    assert!(diff().is_empty());
    for stem in audit.as_object().unwrap().keys() {
        let path = new.path().join(format!("addon/{stem}.zft"));
        fs::write(&path, b"new").unwrap();
        let changes = diff();
        assert_eq!(changes.len(), 1);
        assert!(changes[0].contains(&format!("{stem}.zft")));
        fs::write(&path, b"old").unwrap();
    }
}
