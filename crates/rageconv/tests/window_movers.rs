//! Real-asset checks: synthetic window movers are skipped when the donor is
//! laterally incompatible, and kept (still derived) when it matches.
use rageconv::convert::pipeline::{convert_levels, ConversionResult, ConvertOptions, LevelSpec};

fn derived_mover(result: &ConversionResult, window: &str) -> bool {
    result
        .report
        .items
        .iter()
        .any(|i| i.message.contains(&format!("derived bone {window}_mover")))
}

fn convert(
    dir: &std::path::Path,
    base: &str,
    ytds: &[&str],
    skip: Vec<String>,
) -> Vec<(String, ConversionResult, LevelSpec)> {
    let sources: Vec<String> = [format!("{base}.yft"), format!("{base}_hi.yft")]
        .iter()
        .map(|f| dir.join(f).display().to_string())
        .collect();
    let ytd: Vec<String> = ytds
        .iter()
        .map(|f| dir.join(f).display().to_string())
        .collect();
    let options = ConvertOptions {
        name: Some(format!("{base}_gta5")),
        textures: "embedded".into(),
        recover_physics: true,
        validate: true,
        skip_window_movers: skip,
        ..Default::default()
    };
    convert_levels(&sources, &ytd, false, &options).unwrap()
}

#[test]
#[ignore = "set BLISTA2_DIR to the extracted blista2 folder"]
fn blista2_skips_incompatible_front_window_movers() {
    let dir = std::path::PathBuf::from(std::env::var_os("BLISTA2_DIR").unwrap());
    // Positive control: without the skip set the derivation still creates both.
    let control = convert(&dir, "blista2", &["blista.ytd", "blista2.ytd"], vec![]);
    assert!(
        control
            .iter()
            .any(|(_, r, _)| derived_mover(r, "window_lf") && derived_mover(r, "window_rf")),
        "no mover derived without the skip set"
    );
    let results = convert(
        &dir,
        "blista2",
        &["blista.ytd", "blista2.ytd"],
        vec!["window_lf".into(), "window_rf".into()],
    );
    assert_eq!(results.len(), 3);
    for (level, result, _) in &results {
        assert!(
            result.validation.as_ref().is_some_and(|v| v.passed()),
            "{level}: validation failed"
        );
        assert!(
            !derived_mover(result, "window_lf") && !derived_mover(result, "window_rf"),
            "{level}: skipped mover was still derived"
        );
    }
}

#[test]
#[ignore = "set VOYAGE_DIR to the extracted voyage folder"]
fn voyage_keeps_all_window_movers() {
    let dir = std::path::PathBuf::from(std::env::var_os("VOYAGE_DIR").unwrap());
    let results = convert(&dir, "voyage", &["voyage.ytd"], vec![]);
    for (level, result, _) in &results {
        assert!(
            result.validation.as_ref().is_some_and(|v| v.passed()),
            "{level}: validation failed"
        );
    }
    for window in ["window_lf", "window_rf", "window_lr", "window_rr"] {
        assert!(
            results.iter().any(|(_, r, _)| derived_mover(r, window)),
            "no {window}_mover derived"
        );
    }
}
