//! Run against an extracted vehicle, without touching the installed game or prepared cache.
use rageconv::container::rsc8::Rsc8;
use rageconv::convert::{bodies::BodySources, pipeline};
use serde_json::Value;
use std::{env, fs, path::PathBuf};

#[test]
#[ignore = "set WORKSHOP_LEVEL_IMPORT to one vehicle's import directory"]
fn workshop_pages_match_stored_levels() {
    let dir = PathBuf::from(env::var_os("WORKSHOP_LEVEL_IMPORT").unwrap());
    let base = dir.file_name().unwrap().to_str().unwrap();
    let name = format!("{base}_gta5");
    let sources = ["", "_hi", "_mid"]
        .iter()
        .map(|suffix| dir.join(format!("{base}{suffix}.yft")))
        .filter(|p| p.is_file())
        .map(|p| p.display().to_string())
        .collect();
    let mut ytd: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|s| s == "ytd"))
        .map(|p| p.display().to_string())
        .collect();
    ytd.sort();
    let temp = tempfile::tempdir().unwrap();
    let mut args = pipeline::ConvertArgs::workshop(&name, sources, ytd).unwrap();
    args.out = temp.path().display().to_string();

    let bodies = BodySources::new(&args.sources);
    let (mapping, mut levels) = pipeline::workshop_levels(&args, vec![], bodies).unwrap();
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 0);
    assert_eq!(pipeline::convert_command(&args).unwrap(), 0);
    for suffix in mapping.physical() {
        let stem = temp.path().join(format!("{name}{suffix}"));
        let bytes = fs::read(stem.with_extension("#ft")).unwrap();
        let stored = Rsc8::parse(&bytes).unwrap();
        let mut level = levels.remove(suffix).unwrap();
        assert!(
            level.cpu == stored.virtual_(),
            "CPU mismatch on {name}{suffix}"
        );
        assert!(
            level.gpu == stored.physical(),
            "GPU mismatch on {name}{suffix}"
        );

        let bytes = fs::read(stem.with_extension("report.json")).unwrap();
        let mut report: Value = serde_json::from_slice(&bytes).unwrap();
        // Only the CLI records file sizes and timings in a summary. The
        // wrapper metadata also differs, but the entire graph audit must agree.
        report.as_object_mut().unwrap().remove("summary");
        for r in [&mut report, &mut level.report] {
            let audit = r["validation"].as_object_mut().unwrap();
            audit.remove("seconds");
            audit.remove("file");
            let container = audit["container"].as_object_mut().unwrap();
            container.remove("streams");
            container.remove("prefix");
        }
        assert_eq!(report, level.report, "Report mismatch on {name}{suffix}");
    }
    assert!(levels.is_empty());
}
