//! Optional checks against local Workshop imports. No source assets are published.
use rageconv::{convert::plates, gta5::read_yft};
use std::path::PathBuf;

#[test]
#[ignore = "Set WORKSHOP_PLATE_IMPORTS to a copy of the four Workshop imports"]
fn plate_coverage_at_every_source_lod() {
    let library = PathBuf::from(std::env::var_os("WORKSHOP_PLATE_IMPORTS").unwrap());
    for (model, high, base) in [
        ("95stang", vec![8], vec![vec![8], vec![], vec![], vec![]]),
        ("fk8", vec![4, 4], vec![vec![4, 4]]),
        ("silvia666", vec![12; 4], vec![vec![12; 4]]),
        (
            "93mustang",
            vec![16],
            vec![vec![4], vec![4], vec![4], vec![2]],
        ),
    ] {
        let sources = ["", "_hi"].map(|suffix| {
            library.join(model).join(format!("{model}{suffix}.yft")).display().to_string()
        });
        assert!(rageconv::convert::pipeline::supports_plate(&sources).unwrap());
        for (suffix, expected) in [("_hi", vec![high]), ("", base)] {
            let file = library.join(model).join(format!("{model}{suffix}.yft"));
            let mut d = read_yft(&file).unwrap().fragment.drawable;
            let indices = |d: &rageconv::ir::Drawable| {
                d.lods
                    .iter()
                    .flatten()
                    .flat_map(|l| &l.models)
                    .flat_map(|m| &m.geometries)
                    .map(|g| g.indices.size())
                    .sum::<usize>()
            };
            let before = indices(&d);
            let slots: Vec<_> = (0..d.lods.len()).collect();
            let found = plates::select(&mut d, &slots).unwrap();
            assert_eq!(indices(&d), before);
            for (i, patches) in found.iter().enumerate() {
                let counts: Vec<_> = patches.iter().map(|p| p.triangles).collect();
                assert_eq!(
                    counts,
                    expected.get(i).cloned().unwrap_or_default(),
                    "{file:?} LOD {i}"
                );
            }
        }
    }
}

#[test]
#[ignore = "Set WORKSHOP_RUINER_IMPORT to the Ruiner import folder"]
fn plate_light_and_bumper_recess_do_not_enable_design() {
    let dir = PathBuf::from(std::env::var_os("WORKSHOP_RUINER_IMPORT").unwrap());
    let sources = ["ruiner.yft", "ruiner_hi.yft"].map(|name| dir.join(name).display().to_string());
    assert!(!rageconv::convert::pipeline::supports_plate(&sources).unwrap());
}
