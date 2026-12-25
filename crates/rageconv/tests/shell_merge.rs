use rageconv::convert::pipeline::{convert_levels, ConvertOptions};

#[test]
#[ignore = "set VOYAGE_IMPORT to an import folder with voyage.yft, voyage_hi.yft, voyage.ytd and voyage_roof.yft"]
fn voyage_roof_shell_merges_and_converts() {
    let dir = std::path::PathBuf::from(std::env::var_os("VOYAGE_IMPORT").unwrap());
    let base = rageconv::gta5::read_yft(dir.join("voyage_hi.yft"))
        .unwrap()
        .fragment;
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

#[test]
#[ignore = "set PHANTOM_IMPORT to the Workshop import with both kit parts"]
fn partial_body_keeps_both_kit_parts_and_their_materials() {
    use rageconv::convert::shell::{attach_shells, find_shells};
    use rageconv::ir::ConversionReport;
    let dir = std::path::PathBuf::from(std::env::var_os("PHANTOM_IMPORT").unwrap());
    let paths = find_shells(&dir, "mansoryphantom8");
    assert_eq!(paths.len(), 2);
    for file in ["mansoryphantom8.yft", "mansoryphantom8_hi.yft"] {
        let src = dir.join(file);
        let mut base = rageconv::gta5::read_yft(&src).unwrap().fragment;
        let shaders = base.drawable.shaders.len();
        let triangles = |f: &rageconv::ir::Fragment| {
            f.drawable.lods[0]
                .as_ref()
                .unwrap()
                .models
                .iter()
                .flat_map(|m| &m.geometries)
                .map(|g| g.indices.size() / 3)
                .sum::<usize>()
        };
        let before = triangles(&base);
        let mut report = ConversionReport::default();
        let records = attach_shells(&mut base, &paths, &src, &mut report);
        assert_eq!(triangles(&base), before + 82_325 + 97_988);
        assert_eq!(records.len(), 11);
        assert_eq!(base.drawable.shaders.len(), shaders + records.len());
        assert!(attach_shells(&mut base, &paths, &src, &mut report).is_empty());
    }
}
