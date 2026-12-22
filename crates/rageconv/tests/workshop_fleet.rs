//! Exercise real imports without touching Workshop's cache or the live game.
//! Set WORKSHOP_IMPORTS and WORKSHOP_REFERENCE_DIR and run
//! cargo test --release --test workshop_fleet -- --ignored --nocapture
use std::{env, fs, path::PathBuf, process::Command};

// Inspect the loose file that VISE reads, independently of the conversion report.
// An existing _mid file with just one drawable still leaves a gap in-game.
fn check_body(bytes: &[u8], middle: bool, check_skids: bool) {
    assert_eq!(&bytes[..4], b"RSC8");
    let cpu = &bytes[16..];
    let word = |at: usize| u16::from_le_bytes(cpu[at..at + 2].try_into().unwrap()) as usize;
    let dword = |at: usize| u32::from_le_bytes(cpu[at..at + 4].try_into().unwrap());
    let ptr = |at: usize| {
        let address = u64::from_le_bytes(cpu[at..at + 8].try_into().unwrap());
        assert!((0x50000000..0x60000000).contains(&address), "missing pointer at {at:#x}");
        (address - 0x50000000) as usize
    };
    let drawable = ptr(0x18);
    let shell = check_skids.then(|| {
        let skeleton = ptr(drawable + 0x18);
        let bones = ptr(skeleton + 0x28);
        (0..word(skeleton + 0x6c)).find(|i| {
            let name = ptr(bones + i * 0x50 + 0x30);
            cpu[name..].starts_with(b"bodyshell\0")
        }).expect("missing fixed skid attachment")
    });
    let gpu = &cpu[(u32::from_le_bytes(bytes[8..12].try_into().unwrap()) & !15) as usize..];
    let table = middle.then(|| ptr(drawable + 0xb0));
    if let Some(table) = table {
        assert_eq!(word(table + 0x18), 2, "expected two streaming ranges");
    }
    let mut first = 0;
    for slot in 0..4 {
        if middle && slot < 2 {
            assert_eq!(f32::from_bits(dword(drawable + 0x70 + slot * 4)), [30.0, 9998.0][slot]);
        } else if dword(drawable + 0x50 + slot * 8) == 0 {
            continue;
        }
        assert_ne!(dword(drawable + 0x80 + slot * 4) & 0xff, 0);
        let lod = ptr(drawable + 0x50 + slot * 8);
        let count = word(lod + 8);
        assert!(count > 0);
        if let Some(table) = table {
            let ranges = ptr(table + 0x10);
            assert_eq!(word(ranges + slot * 4), first);
            first += count;
            assert_eq!(word(ranges + slot * 4 + 2), first);
        }
        let mut rails = [0; 2];
        let mut supports = [0; 2];
        for i in 0..count {
            let model = ptr(ptr(lod) + i * 8);
            let geometries = word(model + 0x10);
            assert!(geometries > 0);
            for j in 0..geometries {
                let geometry = ptr(ptr(model + 8) + j * 8);
                assert!(dword(ptr(geometry + 8) + 8) > 0, "empty vertex buffer");
                let buffer = ptr(ptr(geometry + 0x40));
                let start = (dword(buffer + 24) - 0x60000000) as usize;
                let data = &gpu[start..start + dword(buffer + 8) as usize * 4];
                let block = rageconv::geometry::meshlets::parse(data).unwrap();
                if block.head & (1 << 29) != 0 {
                    let joint = ((block.head >> 17) & 0xfff) as u16;
                    assert_eq!(block.head & (1 << 16), 0);
                    assert_eq!(block.per_meshlet.as_deref().unwrap(), vec![joint; block.count()],
                        "rigid joint mismatch at LOD {slot}, model {i}, draw {j}");
                }
                // The fixed-skid fixture has two rails at z=-1.55, outside the cabin.
                // Check indexed triangles and their joints in every emitted range.
                if let Some(shell) = shell {
                    let vb = ptr(geometry + 8);
                    let decl = ptr(vb + 0x40);
                    let at = (dword(vb + 24) - 0x60000000) as usize;
                    let (v, tris) = rageconv::geometry::encode::decode_geometry(
                        &gpu[at..at + dword(vb + 8) as usize * 4], data,
                        Some(&cpu[decl..decl + 0x140]),
                    ).unwrap();
                    for tri in tris {
                        let [x, _, z]: [f64; 3] = std::array::from_fn(|axis| {
                            tri.iter().map(|&n| v.positions.get_f64(3 * n as usize + axis)).sum::<f64>() / 3.
                        });
                        if x.abs() < 0.95 || z > -0.97 {
                            continue;
                        }
                        for n in tri {
                            let joint = match &v.blend_indices {
                                Some(b) => b.get_int(n as usize * b.shape[1]) as usize,
                                None => ((block.head >> 17) & 0xfff) as usize,
                            };
                            assert_eq!(joint, shell, "skid attachment at LOD {slot}, draw {j}");
                        }
                        let counts = if z < -1.49 { &mut rails } else { &mut supports };
                        counts[usize::from(x > 0.)] += 1;
                    }
                }
            }
        }
        if check_skids {
            assert!(rails.iter().all(|&n| n >= 950), "incomplete skid rails at LOD {slot}: {rails:?}");
            assert!(supports.iter().all(|&n| n >= 1000), "incomplete supports at LOD {slot}: {supports:?}");
        }
    }
    if let Some(table) = table {
        assert_eq!(word(table + 0x28), first);
    }
}

#[test]
#[ignore = "requires local Workshop imports and game references"]
fn rebuild_vehicle_fixtures() {
    let imports = PathBuf::from(env::var_os("WORKSHOP_IMPORTS").unwrap());
    let refs = env::var_os("WORKSHOP_REFERENCE_DIR").unwrap();
    let cases =
        env::var("WORKSHOP_FIXTURES").unwrap_or_else(|_| "bmfgt3tt ghost24 a80 fmgt romero bell47 falcon".into());
    assert!(!cases.trim().is_empty());
    for model in cases.split_whitespace() {
        assert!(model.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
        let temp = tempfile::tempdir().unwrap();
        let library = temp.path().join("imports");
        let root = temp.path().join("mods/stream/vehicles");
        let dst = library.join(model);
        fs::create_dir_all(&dst).unwrap();
        fs::create_dir_all(&root).unwrap();
        for entry in fs::read_dir(imports.join(model)).unwrap() {
            let file = entry.unwrap().path();
            if matches!(
                file.extension().and_then(|s| s.to_str()),
                Some("yft" | "ytd" | "meta")
            ) {
                fs::copy(&file, dst.join(file.file_name().unwrap())).unwrap();
            }
        }
        let name = format!("{model}_gta5");
        let status = Command::new(env!("CARGO_BIN_EXE_rageconv"))
            .arg("workshop")
            .arg(&root)
            .arg(&library)
            .args([&name, "prepare"])
            .arg(&refs)
            .env_remove("RAGECONV_CANCEL_PIPE")
            .status()
            .unwrap();
        assert!(status.success(), "{model} failed to convert");
        let pkg = temp.path().join("prepared").join(&name).join("rust-ready");
        let audit: serde_json::Value =
            serde_json::from_slice(&fs::read(pkg.join("rvr-materials.json")).unwrap()).unwrap();
        let custom = pkg.join("rvr-wheels.txt").exists();
        // Compare assigned textures with the source, not just the number of
        // exported materials. Multiple surfaces can reference the same map.
        let defaults = if model == "falcon" {
            let source = rageconv::gta5::read_yft(dst.join(format!("{model}_hi.yft"))).unwrap();
            let mut names: Vec<_> = source.fragment.drawable.shaders.iter()
                .filter(|s| s.name.as_deref() == Some("default"))
                .filter_map(|s| s.params.iter().find(|p| p.name.as_deref() == Some("DiffuseSampler"))?
                    .value.get("name")?.as_str().map(str::to_lowercase))
                .collect();
            names.sort();
            assert_eq!(names.len(), 51);
            Some(names)
        } else {
            None
        };
        eprintln!("{model}: custom wheel files = {custom}");
        if model == "ghost24" {
            assert!(
                !custom,
                "retain native wheels for the missing wheel diffuse"
            );
        }
        for suffix in ["_hi", "_mid", ""] {
            let stem = format!("{name}{suffix}");
            let body = fs::read(pkg.join(format!("addon/{stem}.zft"))).unwrap();
            check_body(&body, suffix == "_mid", model == "bell47");
            let rows = audit[&stem]["materials"].as_array().unwrap();
            if let Some(expected) = &defaults {
                let mut actual: Vec<_> = rows.iter()
                    .filter(|r| r["source"] == "default" && r["target"] == "standard_vehicle")
                    .filter_map(|r| r["diffuse"].as_str().map(str::to_lowercase))
                    .collect();
                actual.sort();
                assert_eq!(&actual, expected, "legacy diffuse bindings in {stem}");
            }
            let bound = rows.iter().filter(|r| r["diffuse"].is_string()).count();
            eprintln!(
                "{stem}: {bound}/{} materials with source diffuse",
                rows.len()
            );
            assert!(rows
                .iter()
                .any(|r| r["draws"].as_array().is_some_and(|d| !d.is_empty())));
            if matches!(model, "ghost24" | "a80") {
                // Read the emitted HWGV directory. Each retained damage record
                // must point at the outer glass, even if an inner draw shares its bone.
                let cpu = &body[16..];
                let dword = |at: usize| u32::from_le_bytes(cpu[at..at + 4].try_into().unwrap()) as usize;
                let word = |at: usize| u16::from_le_bytes(cpu[at..at + 2].try_into().unwrap()) as usize;
                let glass = dword(0xf0).checked_sub(0x50000000).expect("missing glass");
                assert_eq!(&cpu[glass..glass + 4], b"HWGV");
                let count = word(glass + 6);
                let mut projected = 0;
                for i in 0..count {
                    let record = glass + dword(glass + 16 + i * 8);
                    let geometry = word(record + 70);
                    if word(record + 76) > 0 {
                        projected += 1;
                    }
                    assert!(rows.iter().any(|r| r["source"] == "vehicle_vehglass"
                        && r["draws"].as_array().is_some_and(|draws| draws.iter().any(|draw|
                            draw["lod"] == 0 && draw["model"] == 0 && draw["geometry"] == geometry
                        ))), "{stem} pane {i} does not target outer glass");
                }
                assert_eq!(projected, 6, "{stem} should have six projected shatter maps");
            }
            if model == "ghost24" {
                let mut paints: Vec<_> = rows
                    .iter()
                    .filter(|r| r["source"] == "vehicle_paint1")
                    .collect();
                assert_eq!(paints.len(), 2, "{stem}");
                paints.sort_by_key(|r| r["finish"]["SpecularColor"][0].as_f64().unwrap().to_bits());
                let [weak, strong] = paints[..] else {
                    unreachable!()
                };
                for paint in &paints {
                    let finish = &paint["finish"];
                    assert_eq!(paint["specular"], finish["binding"], "{stem}");
                    assert!(finish["smoothness"].as_f64().unwrap() > 0.0);
                }
                assert_ne!(weak["diffuse"], strong["diffuse"]);
                assert_ne!(weak["specular"], strong["specular"]);
                assert_eq!(weak["finish"]["smoothness"], strong["finish"]["smoothness"]);
                assert!(
                    weak["finish"]["intensity"].as_f64().unwrap()
                        < strong["finish"]["intensity"].as_f64().unwrap()
                );
                let trim: Vec<_> = rows.iter().filter(|r| r["diffuse"] == "dz53").collect();
                assert_eq!(trim.len(), 2, "{stem} is missing reflective trim");
                for material in trim {
                    assert_eq!(material["target"], "standard_vehicle", "{stem}");
                    assert_eq!(material["specular"], "amg_metal1", "{stem}");
                    assert_eq!(material["normal"], "native:AD54F974B44DD962", "{stem}");
                }
            }
            if model == "bell47" {
                let glass = rows.iter().find(|r| r["source"] == "vehicle_vehglass").unwrap();
                assert_eq!(glass["target"], "standard_vehicle_glass");
                assert_eq!(glass["diffuse"], "generic_glass");
                assert!(glass["partial_alpha"].as_u64().unwrap() > 0);
                assert!(rows.iter().any(|r| r["diffuse"] == "Dashboard_Interior_Base_Color"));
                let paints: std::collections::HashSet<_> = rows.iter()
                    .filter(|r| r["source"] == "vehicle_paint1")
                    .filter_map(|r| r["diffuse"].as_str())
                    .collect();
                assert_eq!(paints.len(), 2, "separate cabin and frame paint");
            }
            if model == "bmfgt3tt" {
                for (texture, target) in [
                    ("por_911gt3rs_23_livery_001_diff", "standard_vehicle_alpha"),
                    ("black", "standard_vehicle"),
                ] {
                    assert!(
                        rows.iter().any(|r| {
                            r["diffuse"] == texture
                                && r["target"] == target
                                && r["draws"].as_array().is_some_and(|d| !d.is_empty())
                        }),
                        "{stem} is missing {texture} or contains only the plate"
                    );
                }
            }
        }
    }
}
