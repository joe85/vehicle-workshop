//! Real-asset check: lattice emissive lamp geometries that share the vehiclelights atlas have a blank
//! UV1 filled from their UV0 so the atlas is sampled at the authored coordinates.
use rageconv::convert::pipeline::{convert_levels, ConvertOptions};

#[test]
#[ignore = "set BLISTA2_DIR to the extracted blista2 folder"]
fn blista2_shared_atlas_lamp_uvs_are_repaired() {
    let dir = std::path::PathBuf::from(std::env::var_os("BLISTA2_DIR").unwrap());
    let sources = vec![
        dir.join("blista2.yft").display().to_string(),
        dir.join("blista2_hi.yft").display().to_string(),
    ];
    let ytd = vec![
        dir.join("blista.ytd").display().to_string(),
        dir.join("blista2.ytd").display().to_string(),
    ];
    let options = ConvertOptions {
        name: Some("blista2_gta5".into()),
        textures: "embedded".into(),
        recover_physics: true,
        validate: true,
        ..Default::default()
    };
    let results = convert_levels(&sources, &ytd, false, &options).unwrap();
    assert_eq!(results.len(), 3);
    let repaired = |level: &str| {
        results
            .iter()
            .find(|(l, _, _)| l == level)
            .unwrap()
            .1
            .report
            .items
            .iter()
            .filter(|i| i.message.contains("filled blank UV1 from shared emissive atlas"))
            .count()
    };
    assert!(repaired("_hi") >= 6, "_hi repaired {} geometries", repaired("_hi"));
    for (level, result, _) in &results {
        assert!(
            result.validation.as_ref().is_some_and(|v| v.passed()),
            "{level}: validation failed"
        );
    }
}
