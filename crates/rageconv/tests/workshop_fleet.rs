//! Exercise real imports without touching Workshop's cache or the live game.
//! Set WORKSHOP_IMPORTS and WORKSHOP_REFERENCE_DIR and run
//! cargo test --release --test workshop_fleet -- --ignored --nocapture
//!
//! For a before/after check, set WORKSHOP_BASELINE_EXE to a previous rageconv
//! executable. WORKSHOP_FIXTURES accepts space-separated import folder names
//! or * for every import. WORKSHOP_EXPECTED_CHANGES lists the exact set of
//! models expected to change (default empty). See docs/fleet-materials.md.
use std::{
    collections::BTreeSet,
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

mod fleet_materials;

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
        // Two authored ranges plus two fallback slots filled from the far level.
        assert_eq!(word(table + 0x18), 4, "expected four body streaming ranges");
    }
    let mut first = 0;
    for slot in 0..4 {
        if middle {
            assert_eq!(f32::from_bits(dword(drawable + 0x70 + slot * 4)), [30.0, 9998.0, 9998.0, 9998.0][slot]);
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

fn prepare(exe: &Path, work: &Path, model: &str, refs: &Path) -> Option<PathBuf> {
    let root = work.join("mods/stream/vehicles");
    fs::create_dir_all(&root).unwrap();
    let name = format!("{model}_gta5");
    let status = Command::new(exe)
        .arg("workshop")
        .arg(&root)
        .arg(work.join("imports"))
        .args([&name, "prepare"])
        .arg(refs)
        .env_remove("RAGECONV_CANCEL_PIPE")
        .status()
        .unwrap_or_else(|e| panic!("Cannot run {}: {e}", exe.display()));
    if !status.success() {
        eprintln!("{model} failed to convert with {} ({status})", exe.display());
        return None;
    }
    Some(work.join("prepared").join(name).join("rust-ready"))
}

fn fixtures(imports: &Path) -> BTreeSet<String> {
    let cases = env::var("WORKSHOP_FIXTURES")
        .unwrap_or_else(|_| "bmfgt3tt ghost24 a80 fmgt romero bell47 falcon".into());
    if cases.trim() == "*" {
        return fs::read_dir(imports)
            .unwrap()
            .map(|e| e.unwrap())
            .filter(|e| e.file_type().unwrap().is_dir())
            .map(|e| e.file_name().into_string().unwrap())
            .collect();
    }
    cases.split_whitespace().map(str::to_owned).collect()
}

// The writer gives separate meshes their own shader copies. Count authored
// materials by ID for fixture checks, verifying that every copy still agrees.
// The baseline comparison above these checks always sees the full audit.
fn source_bindings<'a>(
    stem: &str,
    rows: impl Iterator<Item = &'a serde_json::Value>,
) -> Vec<&'a serde_json::Value> {
    let mut bindings = std::collections::BTreeMap::new();
    for row in rows {
        let id = row["source_material"]["id"]
            .as_u64()
            .expect("source material ID");
        if let Some(first) = bindings.insert(id, row) {
            for field in [
                "source", "target", "bucket", "outputs", "diffuse", "normal", "specular", "finish",
            ] {
                assert_eq!(
                    first[field], row[field],
                    "{stem}: inconsistent {field} for source {id}"
                );
            }
        }
    }
    bindings.into_values().collect()
}

#[test]
fn copies_and_distinct_sources_with_the_same_texture() {
    use serde_json::json;
    let a = json!({"shader":1, "source_material":{"id":1}, "diffuse":"metal"});
    let b = json!({"shader":2, "source_material":{"id":2}, "diffuse":"metal"});
    let copy = json!({"shader":3, "source_material":{"id":1}, "diffuse":"metal"});
    assert_eq!(source_bindings("car", [a, b, copy].iter()).len(), 2);
}

#[test]
#[should_panic(expected = "inconsistent diffuse")]
fn rejects_conflicting_shader_copies() {
    use serde_json::json;
    let a = json!({"shader":1, "source_material":{"id":1}, "diffuse":"metal"});
    let b = json!({"shader":2, "source_material":{"id":1}, "diffuse":"plastic"});
    source_bindings("car", [a, b].iter());
}

#[test]
#[ignore = "requires local Workshop imports and game references"]
fn rebuild_vehicle_fixtures() {
    let imports = PathBuf::from(env::var_os("WORKSHOP_IMPORTS").unwrap());
    let refs = PathBuf::from(env::var_os("WORKSHOP_REFERENCE_DIR").unwrap());
    let baseline = env::var_os("WORKSHOP_BASELINE_EXE").map(PathBuf::from);
    let cases = fixtures(&imports);
    assert!(!cases.is_empty(), "No Workshop imports selected");
    let expected: BTreeSet<_> = env::var("WORKSHOP_EXPECTED_CHANGES")
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    assert!(
        expected.is_empty() || baseline.is_some(),
        "Set WORKSHOP_BASELINE_EXE to compare materials"
    );
    assert!(
        expected.is_subset(&cases),
        "Unselected expected changes: {:?}",
        &expected - &cases
    );
    let mut changed = BTreeSet::new();
    let mut failed = BTreeSet::new();
    for model in cases.iter().map(String::as_str) {
        assert!(model.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
        let temp = tempfile::tempdir().unwrap();
        let dst = temp.path().join("imports").join(model);
        fs::create_dir_all(&dst).unwrap();
        // Separate package caches prevent a hit from masking a regression.
        let before = temp.path().join("before");
        let input = before.join("imports").join(model);
        if baseline.is_some() {
            fs::create_dir_all(&input).unwrap();
        }
        for entry in fs::read_dir(imports.join(model)).unwrap() {
            let file = entry.unwrap().path();
            if matches!(
                file.extension().and_then(|s| s.to_str()),
                Some("yft" | "ytd" | "meta")
            ) || (baseline.is_some()
                && matches!(
                    file.file_name().and_then(|s| s.to_str()),
                    Some("workshop-plate.json" | "workshop-tune.json")
                ))
            {
                let filename = file.file_name().unwrap();
                fs::copy(&file, dst.join(filename)).unwrap();
                if baseline.is_some() {
                    fs::copy(dst.join(filename), input.join(filename)).unwrap();
                }
            }
        }
        let name = format!("{model}_gta5");
        let current = prepare(
            Path::new(env!("CARGO_BIN_EXE_rageconv")),
            temp.path(),
            model,
            &refs,
        );
        // Run both sides even for unsupported imports. Never classify a
        // missing package as an unchanged vehicle or an expected change.
        let old = baseline
            .as_deref()
            .and_then(|exe| prepare(exe, &before, model, &refs));
        let Some(pkg) = current.filter(|_| baseline.is_none() || old.is_some()) else {
            failed.insert(model);
            continue;
        };
        let audit: serde_json::Value =
            serde_json::from_slice(&fs::read(pkg.join("rvr-materials.json")).unwrap()).unwrap();
        if let Some(old) = old {
            let differences = fleet_materials::compare(&name, &old, &pkg, &audit);
            if !differences.is_empty() {
                let label = if expected.contains(model) {
                    "expected"
                } else {
                    "UNEXPECTED"
                };
                eprintln!("{model} ({label}):\n  {}", differences.join("\n  "));
                changed.insert(model.to_owned());
            }
        }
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
                // The source list includes only default materials with a
                // diffuse sampler. Untextured ones use the layered shader.
                let bindings = source_bindings(&stem, rows.iter().filter(|r| {
                    r["source"] == "default" && r["target"] == "standard_vehicle"
                }));
                let mut actual: Vec<_> = bindings
                    .iter()
                    .map(|r| {
                        r["diffuse"]
                            .as_str()
                            .expect("legacy diffuse")
                            .to_lowercase()
                    })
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
                let mut paints = source_bindings(
                    &stem,
                    rows.iter().filter(|r| r["source"] == "vehicle_paint1"),
                );
                assert_eq!(paints.len(), 2, "{stem}");
                paints.sort_by_key(|r| r["finish"]["SpecularColor"][0].as_f64().unwrap().to_bits());
                let [weak, strong] = paints[..] else {
                    unreachable!()
                };
                for paint in &paints {
                    let finish = &paint["finish"];
                    assert_eq!(paint["specular"], finish["binding"], "{stem}");
                }
                assert_ne!(weak["diffuse"], strong["diffuse"]);
                assert_ne!(weak["specular"], strong["specular"]);
                // The pearl shader stores the same highlight width as linear
                // roughness, while the solid finish stores its complement.
                let smooth = weak["finish"]["smoothness"].as_f64().unwrap();
                let rough = strong["finish"]["roughness"].as_f64().unwrap();
                assert!(
                    smooth > 0.0 && rough > 0.0 && (smooth + rough - 1.0).abs() < 1e-6,
                    "{stem}"
                );
                assert!(
                    weak["finish"]["intensity"].as_f64().unwrap()
                        < strong["finish"]["intensity"].as_f64().unwrap()
                );
                let trim = source_bindings(&stem, rows.iter().filter(|r| r["diffuse"] == "dz53"));
                assert_eq!(trim.len(), 2, "{stem} is missing reflective trim");
                for material in trim {
                    assert_eq!(material["target"], "standard_vehicle", "{stem}");
                    let finish = &material["finish"];
                    assert_eq!(finish["SpecularTex"], "amg_metal1", "{stem}");
                    assert_eq!(finish["method"], "mesh gloss to roughness", "{stem}");
                    assert_eq!(material["specular"], finish["binding"], "{stem}");
                    assert_eq!(
                        material["specular"],
                        format!("rvc_rough_{:08x}", rageconv::hashes::joaat("amg_metal1")),
                        "{stem}"
                    );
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
    if baseline.is_some() {
        eprintln!(
            "Compared {} of {} vehicles. Changed: {changed:?}",
            cases.len() - failed.len(),
            cases.len()
        );
    }
    assert!(
        failed.is_empty() && changed == expected,
        "Failed to build: {failed:?}. Unexpected: {:?}, missing: {:?}",
        &changed - &expected,
        &expected - &changed
    );
}
