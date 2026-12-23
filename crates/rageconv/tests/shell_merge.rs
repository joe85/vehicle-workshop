use rageconv::convert::pipeline::{convert_levels, ConvertOptions};

#[test]
#[ignore = "set VOYAGE_IMPORT to an import folder with voyage.yft, voyage_hi.yft, voyage.ytd and voyage_roof.yft"]
fn voyage_roof_shell_merges_and_converts() {
    let dir = std::path::PathBuf::from(std::env::var_os("VOYAGE_IMPORT").unwrap());
    let base = rageconv::gta5::read_yft(dir.join("voyage_hi.yft")).unwrap().fragment;
    assert!(!rageconv::convert::shell::has_body_shell(&base));
    let shells = rageconv::convert::shell::find_shells(&dir, "voyage");
    assert!(!shells.is_empty());
    let sources = vec![
        dir.join("voyage.yft").display().to_string(),
        dir.join("voyage_hi.yft").display().to_string(),
    ];
    let ytd = vec![dir.join("voyage.ytd").display().to_string()];
    let options = ConvertOptions {
        shells,
        name: Some("voyage_gta5".into()),
        textures: "embedded".into(),
        recover_physics: true,
        validate: true,
        ..Default::default()
    };
    let results = convert_levels(&sources, &ytd, false, &options).unwrap();
    assert!(!results.is_empty());
    for (_, result, _) in &results {
        assert!(result.validation.as_ref().is_some_and(|v| v.passed()));
    }
    assert!(results.iter().any(|(_, result, _)| result
        .report
        .items
        .iter()
        .any(|i| i.message.contains("attached") && i.message.contains("geometries"))));
}
