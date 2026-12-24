//! Real-asset check: colour-slot textures (lamp atlas and vehicle lights) are emitted as sRGB.
use rageconv::convert::pipeline::{convert_levels, ConvertOptions};

#[test]
#[ignore = "set BLISTA3_DIR to the extracted blista3 folder"]
fn blista3_lamp_atlas_is_emitted_as_srgb() {
    let dir = std::path::PathBuf::from(std::env::var_os("BLISTA3_DIR").unwrap());
    let sources = vec![
        dir.join("blista3.yft").display().to_string(),
        dir.join("blista3_hi.yft").display().to_string(),
    ];
    let ytd = vec![
        dir.join("blista.ytd").display().to_string(),
        dir.join("blista3.ytd").display().to_string(),
    ];
    let options = ConvertOptions {
        name: Some("blista3_gta5".into()),
        textures: "embedded".into(),
        recover_physics: true,
        validate: true,
        ..Default::default()
    };
    let results = convert_levels(&sources, &ytd, false, &options).unwrap();
    let hi = results.iter().find(|(l, _, _)| l == "_hi").unwrap();
    let text: Vec<&str> = hi.1.report.items.iter().map(|i| i.message.as_str()).collect();
    assert!(text.iter().any(|m| m.contains("embedded lanternavoyage") && m.contains("DXGI 91")));
    assert!(text.iter().any(|m| m.contains("embedded vehiclelights128") && m.contains("DXGI 91")));
    for (level, result, _) in &results {
        assert!(result.validation.as_ref().is_some_and(|v| v.passed()), "{level}: validation failed");
    }
}
