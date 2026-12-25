# Body Shell Attachments (mods.rpf) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make Workshop import a vehicle's optional body-shell YFT from `<model>_mods.rpf` and rigidly merge it into the base model before preview and conversion, so the Voyage (and similarly packaged cars) renders and converts as a complete car.

**Architecture:** The Tauri importer keeps `_mods.rpf` YFTs as attachments of their base model instead of skipping the archive or listing them as separate vehicles; the published import folder contains them next to the base files. In `rageconv`, a new `convert::shell` helper discovers `<model>_*.yft` attachments, detects that the base has no chassis/bodyshell-bound geometry, and appends the attachment's geometries to the base drawable with their palette rebound to `chassis`. The preview and the conversion call the same helper, so both show the same merged model.

**Tech Stack:** Rust 2021 (`rageconv` library/CLI), Tauri 2 app (`workshop/src-tauri`), RPF7/RSC7 parsing already present, `cargo test`, Windows x64.

**Spec:** This document's Context and Requirements sections (the diagnosis that produced them is in the conversation; the key evidence is repeated below).

---

## Context

The Voyage archive (`18025d-voyage.rar`) converts cleanly, but its base `voyage.yft` / `voyage_hi.yft` contains only movable parts (doors, bonnet, boot lid, lamps, wheels, suspension, interior) and **no fixed body shell**: no geometry has a dominant weight on `chassis` or `bodyshell`, and the fender/roof/bumper volumes contain only wheels and suspension. The complete painted body lives in `voyage_mods.rpf/voyage_roof.yft`, the modkit's `VMT_ROOF` "Painted Roof" part (rendered in the diagnosis, it matches the reference image, same plate). `workshop/src-tauri/src/archive.rs` deliberately skips `*_mods.rpf` (`// Optional tuning parts are separate vehicles as far as a flat YFT scan is concerned.`), so the shell never reaches the import folder, the preview, or the conversion.

## Requirements

1. Importing a vehicle from an archive that contains `<model>_mods.rpf` copies that RPF's `.yft` files whose stem starts with `<model>_` into the selected model's import folder (e.g. `voyage_roof.yft`) without listing them as separate selectable models.
2. `rageconv` discovers `<model>_*.yft` attachments in the import folder, ignoring `<model>.yft`, `<model>_hi.yft`, `<model>_mid.yft`, `<model>_lo.yft`.
3. If the base model has a body shell (any geometry predominantly bound to `chassis` or `bodyshell`), merging is a no-op; complete vehicles must convert exactly as they do today.
4. If the base has no shell, the preferred attachment (`*_roof.yft`, else the first candidate) is appended to the base drawable's first non-empty LOD: vertices keep their model-space positions, palette becomes `[chassis]`, blend weights become 255 on the first joint and 0 elsewhere, and shaders/embedded textures are carried over with remapped shader indices.
5. Geometry that coincides with existing base geometry (doors, bonnet, glass already present in the base) is skipped to avoid duplicate/z-fighting surfaces.
6. Preview (`rageconv gallery`) and conversion (`rageconv convert` / `workshop`) use the same merge helper and produce the same model.
7. Attachment problems (unreadable file, no skeleton, wrong bounds) are reported and do not fail the conversion or the gallery; the base still converts/renders.

## Global Constraints

- No new crate dependencies.
- Windows x64; keep the portable layout (`vehicle-workshop.exe` + `rageconv.exe` + `rageconv/` data + `cycles/`).
- `cargo test -p rageconv` and `cargo test --manifest-path workshop/src-tauri/Cargo.toml` stay green.
- Do not commit binary fixtures; real-asset checks are `#[ignore]` tests gated by env vars.
- No version bump; release metadata stays at 0.1.4 for this local build.
- Complete vehicles must produce the same geometry as before the change (merge no-op path).
- Attachment file names pass the existing `safe()` rules and the 1 GiB/file-count import limits.

## Review Focus

- A complete car that binds its shell to a name other than `chassis`/`bodyshell` could be misdetected as shell-less and have an optional part merged in. Pinned by `complete_base_ignores_attachments`.
- A shell-less base with several mod parts (roof + rollcage) could merge the wrong one; `find_shells` prefers `_roof`, and merging stops at the first attachment that contributes geometry. Pinned by `find_shells_prefers_roof_and_skips_levels`.
- The shell may contain coincident doors/bonnet/glass; without overlap filtering the car gets duplicate animated panels. Pinned by `coincident_shell_geometry_is_skipped` plus the real render check.
- An attachment authored at another origin/scale would offset the whole car; positions are preserved and a bbox-overlap guard rejects unrelated files. Pinned by `rejects_attachment_outside_base_bounds`.
- Mod-part YFTs leaking into the vehicle picker would offer broken, non-rigged "vehicles". Pinned by the archive test asserting `Catalog::names()` excludes attachments.

---

## File Structure

- Create `crates/rageconv/src/convert/shell.rs` — discovery, shell detection, merge. One responsibility: turn an optional body part into geometries on the base drawable.
- Modify `crates/rageconv/src/convert/mod.rs` — `pub mod shell;`.
- Modify `crates/rageconv/src/convert/pipeline.rs` — `ConvertArgs.shells`, `ConvertOptions.shells`, `--shell`, merge call in `convert_level`.
- Modify `crates/rageconv/src/preview.rs` — merge in `preview_fragment` after extras filtering, before surface repair.
- Modify `crates/rageconv/src/package/vehicle.rs` — discover and pass the import folder's shell attachments.
- Modify `workshop/src-tauri/src/archive.rs` — store `_mods.rpf` YFTs as attachments on the base model's group; publish them with the base; tests.
- Modify `CLAUDE.md` — document the attachment/merge convention.
- Test: `crates/rageconv/tests/shell_merge.rs` — env-gated real-asset merge+conversion.

---

## Task 1: Import mod-part YFTs as attachments

**Files:**
- Modify: `workshop/src-tauri/src/archive.rs` (`Assets`, `Catalog::files`, `Import`, `Import::rpf`, tests)
- Test: `workshop/src-tauri/src/archive.rs` unit tests

**Interfaces:**
- Consumes: existing `Assets { branch, files, size }`, `Catalog { groups, models }`, `Import { loose, addons, packed, ... }`, `Import::rpf(data, depth)` used by tests.
- Produces: `Assets.attachments: BTreeMap<String, BTreeMap<String, Vec<u8>>>` (base model → file name → bytes); `fn Assets::add_attachment(&mut self, base: &str, name: String, data: Vec<u8>) -> Result<()>`; `fn Import::rpf_into(&mut self, data: &[u8], depth: usize, attach_to: Option<&str>) -> Result<()>`; `Import::rpf` remains a wrapper calling `rpf_into(data, depth, None)`.

- [ ] **Step 1: Write the failing test**

Add a multi-entry RPF helper next to `fn container` (same row encoding: each entry in its own 512-byte sector, non-resource, name blob after the directory). Then:

```rust
#[test]
fn mods_rpf_shell_is_imported_with_the_vehicle() {
    let vehicles = archive(&[("voyage.yft", b"base"), ("voyage.ytd", b"tex")]);
    let mods = archive(&[("voyage_roof.yft", b"shell"), ("voyage_rollcage.yft", b"cage")]);
    let dlc = archive(&[("vehicles.rpf", &vehicles), ("voyage_mods.rpf", &mods)]);
    let dir = pack(&[("addon/dlc.rpf", &dlc)]);
    let library = dir.path().join("imports");
    let catalog = inspect(&dir.path().join("vehicles.zip")).unwrap();
    assert_eq!(catalog.names(), ["voyage"]);
    catalog.publish(&library, vec!["voyage".into()]).unwrap();
    let folder = library.join("voyage");
    assert!(folder.join("voyage.yft").is_file());
    assert!(folder.join("voyage_roof.yft").is_file());
    assert!(folder.join("voyage_rollcage.yft").is_file());
}
```

`fn archive(entries: &[(&str, &[u8])]) -> Vec<u8>` builds a valid `7FPR` directory for all entries at successive sectors; it is test-only. Header words: `[entry_count, names_len, 0x4e45504f]`; each directory row uses `word0 = name_offset`, `flags = sector << 8` (non-resource, stored length 0 so the reader takes the size from `sys`), `sys = payload.len()`, `gfx = 0`; names are NUL-terminated and concatenated after the rows; payload `i` starts at sector `1 + i` (offset 512 × (1 + i)) and the header+rows+names must fit in sector 0. This mirrors the single-entry `fn container` helper already in the tests.

- [ ] **Step 2: Run the test to verify it fails**

Run: `cargo test --manifest-path workshop/src-tauri/Cargo.toml mods_rpf_shell_is_imported_with_the_vehicle`
Expected: FAIL — the published folder has no `voyage_roof.yft` (and/or `names()` contains `voyage_roof`).

- [ ] **Step 3: Implement attachment storage and copying**

In `Assets`: add `attachments`; `add_attachment` applies the same `safe`/size/file-count checks as `add` and stores under `attachments[base]`. In `Catalog::files(name)`: after the group loop, insert `group.attachments.get(name)` entries (same duplicate/ownership checks as the group files). In `Import::rpf_into`: keep the existing RPF walk; before skipping an entry named `*_mods.rpf`, strip the suffix to get the base name and recurse with `attach_to = Some(base)`; while walking with `attach_to = Some(base)`, route `.yft` payloads whose stem starts with `base + "_"` to `self.packed.add_attachment(base, name, payload)` instead of `self.packed.add(...)`, and count them in `self.packed_bytes`. Skip `.ytd`/`.meta` and non-matching names inside mods RPFs. Delete the old `_mods.rpf` skip comment.

- [ ] **Step 4: Run the test and the import suite**

Run: `cargo test --manifest-path workshop/src-tauri/Cargo.toml archive`
Expected: PASS, including the existing `selection_is_deferred_and_keeps_lods_and_shared_assets` and `separate_addons_can_share_filenames`.

- [ ] **Step 5: Commit**

```bash
git add workshop/src-tauri/src/archive.rs
git commit -m "feat(import): keep mods.rpf body parts with their base vehicle"
```

---

## Task 2: Shell discovery, detection and merge helper

**Files:**
- Create: `crates/rageconv/src/convert/shell.rs`
- Modify: `crates/rageconv/src/convert/mod.rs` (`pub mod shell;`)
- Test: inline `#[cfg(test)] mod tests` in `shell.rs`

**Interfaces:**
- Consumes: `crate::ir::{Fragment, Drawable, Geometry, VertexData}`, `crate::value::NdArray`, `crate::hashes::bone_tag`.
- Produces:
  - `#[derive(Default, Debug, PartialEq)] pub struct MergeStats { pub geometries: usize, pub triangles: usize, pub skipped: usize }`
  - `pub fn find_shells(folder: &Path, model: &str) -> Vec<PathBuf>`
  - `pub fn has_body_shell(fragment: &Fragment) -> bool`
  - `pub fn merge_shell(base: &mut Fragment, part: &Fragment) -> Result<MergeStats, String>`

- [ ] **Step 1: Write the failing tests for discovery**

```rust
#[test]
fn find_shells_prefers_roof_and_skips_levels() {
    let dir = tempdir();
    for f in ["voyage.yft", "voyage_hi.yft", "voyage_mid.yft", "voyage_rollcage.yft", "voyage_roof.yft"] {
        std::fs::write(dir.path().join(f), b"").unwrap();
    }
    assert_eq!(super::find_shells(dir.path(), "voyage"), vec![dir.path().join("voyage_roof.yft")]);
}

#[test]
fn find_shells_falls_back_to_other_parts() {
    // same folder without voyage_roof.yft
    assert_eq!(super::find_shells(dir.path(), "voyage"), vec![dir.path().join("voyage_rollcage.yft")]);
}
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test -p rageconv convert::shell`
Expected: FAIL — module/function not found.

- [ ] **Step 3: Implement `find_shells`**

Read `folder`; keep files named `<model>_*.yft`; exclude suffixes `_hi`, `_mid`, `_lo` and the base `<model>.yft`; return `*_roof.yft` first if present, else all sorted. Add `// shortcut: VMT types are not parsed from carcols.meta; the painted-roof part is preferred by name, upgrade when other shell types appear.`

- [ ] **Step 4: Run the discover tests**

Run: `cargo test -p rageconv convert::shell`
Expected: PASS (2 tests).

- [ ] **Step 5: Write the failing tests for shell detection**

```rust
#[test]
fn chassis_bound_geometry_counts_as_a_shell() {
    let base = fragment_with(&[bone("chassis", -1)], vec![geom_at(&[[0., 0., 0.]], &[0])]);
    assert!(super::has_body_shell(&base));
    let part = fragment_with(&[bone("Chas", -1)], vec![geom_at(&[[0.5, 1.5, 0.2]], &[0])]);
    assert!(!super::has_body_shell(&part));
}
```

- [ ] **Step 6: Run it to verify it fails**

Run: `cargo test -p rageconv convert::shell::tests::chassis_bound_geometry_counts_as_a_shell`
Expected: FAIL — function missing.

- [ ] **Step 7: Implement `has_body_shell`**

For each LOD0 geometry with palette + blend data, find the dominant palette joint per vertex (max weight); map through the palette and skeleton; count vertices whose dominant bone name is `chassis` or `bodyshell` (case-insensitive). Return true when that count is ≥ 1% of all vertices.

- [ ] **Step 8: Write the failing tests for merge**

```rust
#[test]
fn merges_shell_onto_chassis() {
    // Base has only a door-bound part, so it is shell-less.
    let mut base = fragment_with(
        &[bone("chassis", -1), bone("door_dside_f", 0)],
        vec![geom_at(&[[0., 0., 0.]], &[1])],
    );
    let part = fragment_with(&[bone("Chas", -1)], vec![geom_at(&[[0.5, 1.5, 0.2]], &[0])]);
    let stats = super::merge_shell(&mut base, &part).unwrap();
    assert_eq!(stats, MergeStats { geometries: 1, triangles: 1, skipped: 0 });
    let merged = last_geometry(&base);
    assert_eq!(merged.bone_palette.as_deref(), Some(&[0][..]));
    assert_eq!(merged.vertices.blend_weights.as_ref().unwrap().as_u8_vec()[0], 255);
    assert_eq!(merged.vertices.positions.as_f64_vec(), [0.5, 1.5, 0.2]);
    assert_eq!(base.drawable.shaders[merged.shader_index as usize].name.as_deref(), Some("vehicle_paint1"));
    assert_eq!(base.drawable.skeleton.as_ref().unwrap().bones.len(), 2);
}

#[test]
fn complete_base_ignores_attachments() {
    let mut base = fragment_with(&[bone("chassis", -1)], vec![geom_at(&[[0., 0., 0.]], &[0])]);
    let part = fragment_with(&[bone("Chas", -1)], vec![geom_at(&[[0.5, 1.5, 0.2]], &[0])]);
    let before = base.drawable.lods[0].as_ref().unwrap().models[0].geometries.len();
    assert_eq!(super::merge_shell(&mut base, &part).unwrap(), MergeStats::default());
    assert_eq!(base.drawable.lods[0].as_ref().unwrap().models[0].geometries.len(), before);
}

#[test]
fn coincident_shell_geometry_is_skipped() {
    // Base has only a door-bound part; the part duplicates the base positions.
    let mut base = fragment_with(
        &[bone("chassis", -1), bone("door_dside_f", 0)],
        vec![geom_at(&[[0., 0., 0.]], &[1])],
    );
    let stats = super::merge_shell(&mut base, &part_with_positions(&base_positions)).unwrap();
    assert_eq!((stats.geometries, stats.skipped), (0, 1));
}

#[test]
fn rejects_attachment_outside_base_bounds() {
    let mut base = fragment_with(
        &[bone("chassis", -1), bone("door_dside_f", 0)],
        vec![geom_at(&[[0., 0., 0.]], &[1])],
    );
    let part = part_with_positions(&[[50.0, 50.0, 50.0]]);
    assert!(super::merge_shell(&mut base, &part).is_err());
}
```

Test helpers `bone`, `geom_at`, `fragment_with`, `part_with_positions`, `last_geometry` build minimal `Fragment`s with a one-model LOD0, one shader named `vehicle_paint1`, positions, indices, a palette (given per geometry) and 4-column blend arrays with weight 255 on the first joint.

- [ ] **Step 9: Run the merge tests to verify they fail**

Run: `cargo test -p rageconv convert::shell`
Expected: FAIL — `merge_shell` missing.

- [ ] **Step 10: Implement `merge_shell`**

Return `Ok(default)` when `has_body_shell(base)`. Find `chassis` (else `bodyshell`) in the base skeleton, error if absent. Take the part's first non-empty LOD and all model geometries; require the part bbox to intersect the base bbox (error otherwise). For each part geometry with indices: skip empty batches; skip when ≥ 80% of its quantized (1 mm grid) vertex positions already exist in the base's position set (`stats.skipped += 1`); otherwise append a clone with `bone_palette = Some(vec![chassis as i64])`, blend indices zeroed, blend weights 255 in column 0 (keep the original column count `k`, default 4), `shader_index` remapped by appending the part's shaders to the base's shader list, and update `stats.geometries/triangles`. Append the part's `embedded_textures` once. Do not touch the base skeleton.

- [ ] **Step 11: Run all shell tests**

Run: `cargo test -p rageconv convert::shell`
Expected: PASS (6 tests).

- [ ] **Step 12: Commit**

```bash
git add crates/rageconv/src/convert/shell.rs crates/rageconv/src/convert/mod.rs
git commit -m "feat(rageconv): merge optional body shells onto the chassis"
```

---

## Task 3: Conversion CLI/options and pipeline merge

**Files:**
- Modify: `crates/rageconv/src/convert/pipeline.rs:411` (`ConvertArgs`), `:431` (`USAGE`), `:446` (`parse_convert_args`), `:580` (`ConvertOptions`), `:603` (`Default`), `:788-806` (`convert_level`), `:1301` (`convert_with_movers`)
- Test: `crates/rageconv/src/convert/pipeline.rs` unit test for argument parsing; `crates/rageconv/tests/shell_merge.rs` (ignored real-asset test)

**Interfaces:**
- Consumes: `crate::convert::shell::{find_shells, merge_shell, has_body_shell, MergeStats}` from Task 2.
- Produces: `ConvertArgs.shells: Vec<String>`; `ConvertOptions.shells: Vec<PathBuf>`; `--shell <path>` accepted (repeatable).

- [ ] **Step 1: Write the failing test**

```rust
#[test]
fn shell_option_is_repeatable() {
    let a = parse_convert_args(&[
        "a.yft".into(), "--name".into(), "a_gta5".into(), "-o".into(), "out".into(),
        "--shell".into(), "s1.yft".into(), "--shell".into(), "s2.yft".into(),
    ]).unwrap();
    assert_eq!(a.shells, ["s1.yft", "s2.yft"]);
}
```

- [ ] **Step 2: Run it to verify it fails**

Run: `cargo test -p rageconv shell_option_is_repeatable`
Expected: FAIL — unknown argument `--shell`.

- [ ] **Step 3: Implement the wiring**

Add `shells` to both structs (empty default), parse `--shell` (value follows, repeatable; accept `--shell=path` through the existing splitter), document it in `USAGE`, and copy `a.shells` into `base.shells` in `convert_with_movers`. In `convert_level`, after `omit_grounded_extras` (line 805) and before texture preparation:

```rust
for shell in &o.shells {
    match crate::gta5::read_yft(shell) {
        Ok(part) => match crate::convert::shell::merge_shell(&mut g5.fragment, &part.fragment) {
            Ok(s) if s.geometries > 0 => report.add("approximation", "geometry",
                format!("attached {}: {} geometries, {} triangles ({} coincident skipped)",
                    shell.display(), s.geometries, s.triangles, s.skipped)),
            Ok(s) => report.add("info", "geometry",
                format!("{}: no shell geometry attached ({} coincident)", shell.display(), s.skipped)),
            Err(e) => report.add("unsupported", "geometry", format!("{}: {e}", shell.display())),
        },
        Err(e) => report.add("unsupported", "geometry", format!("{}: {e:?}", shell.display())),
    }
}
```

- [ ] **Step 4: Run the unit test and the crate suite**

Run: `cargo test -p rageconv`
Expected: PASS all existing tests plus the new parse test.

- [ ] **Step 5: Add the ignored real-asset test**

Create `crates/rageconv/tests/shell_merge.rs`:

```rust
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
        dir.join("voyage_hi.yft").display().to_string(),
        dir.join("voyage.yft").display().to_string(),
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
}
```

- [ ] **Step 6: Run the ignored test against the real folder**

Extract `18025d-voyage.rar`, copy `voyage_roof.yft` from `voyage_mods.rpf` into a copy of the import folder (or re-import after Task 1), then:
Run: `VOYAGE_IMPORT=<folder> cargo test -p rageconv voyage_roof_shell_merges_and_converts -- --ignored --nocapture`
Expected: PASS and every level's validation `passed()`.

- [ ] **Step 7: Commit**

```bash
git add crates/rageconv/src/convert/pipeline.rs crates/rageconv/tests/shell_merge.rs
git commit -m "feat(convert): accept body-shell attachments and report the merge"
```

---

## Task 4: Preview merge

**Files:**
- Modify: `crates/rageconv/src/preview.rs:497` (`preview_fragment`), `:546` (call site in `run`)
- Test: real gallery render (no unit harness for the renderer)

**Interfaces:**
- Consumes: `rageconv::convert::shell::{find_shells, merge_shell}` from Task 2.
- Produces: `fn preview_fragment(source: &Path, folder: &Path, model: &str) -> Result<Fragment>` (signature change; private).

- [ ] **Step 1: Change the call site and signature, add the merge**

In `run`: `let mut f = preview_fragment(&source, folder, model)?;`. In `preview_fragment`, after `omit_grounded_extras` and before the `repair_surface` loop:

```rust
for shell in rageconv::convert::shell::find_shells(folder, model) {
    if let Ok(part) = rageconv::gta5::read_yft(&shell) {
        let _ = rageconv::convert::shell::merge_shell(&mut fragment, &part.fragment);
    }
}
```

- [ ] **Step 2: Build and render the real import folder**

Run: `cargo run -p rageconv -- gallery "<import folder>"` with the Voyage folder containing `voyage_roof.yft`.
Expected: `preview/quarter.png` shows the complete car: grille, front fenders, bumpers, painted roof, no floating hood/door duplicates, matching the reference image.

If a duplicate hood/door/glass surface appears, tighten the overlap rule (raise the quantized-position tolerance to 1 cm, or also skip a part geometry whose bbox matches a base geometry's bbox within 1 cm) and add a unit test for the chosen rule before proceeding.

- [ ] **Step 3: Verify the no-merge path**

Run the gallery on a folder for a complete car (any existing import without a `_mods.rpf` shell). Expected: image unchanged; stderr has no merge errors.

- [ ] **Step 4: Commit**

```bash
git add crates/rageconv/src/preview.rs
git commit -m "feat(preview): draw imported body shells"
```

---

## Task 5: App packaging, portable rebuild and end-to-end verification

**Files:**
- Modify: `crates/rageconv/src/package/vehicle.rs` (where `parse_convert_args` is called before `convert_with_movers`)
- Rebuild: `rageconv.exe` and `vehicle-workshop.exe` in the portable folder

**Interfaces:**
- Consumes: `rageconv::convert::shell::find_shells(source: &Path, base: &str) -> Vec<PathBuf>`.
- Produces: `ConvertArgs.shells` populated for every prepare/rebuild/install conversion.

- [ ] **Step 1: Wire discovery into the package path**

After `let mut options = rageconv::convert::pipeline::parse_convert_args(&args)?;`, add:

```rust
options.shells = rageconv::convert::shell::find_shells(source, base)
    .into_iter().map(|p| p.display().to_string()).collect();
```

(Use the existing `source` and `base` bindings; `base` is `name.strip_suffix("_gta5")`.)

- [ ] **Step 2: Run the app and converter tests**

Run: `cargo test -p rageconv`
Run: `cargo test --manifest-path workshop/src-tauri/Cargo.toml`
Expected: PASS.

- [ ] **Step 3: Build the portable binaries over the local files**

```powershell
cargo build --release -p rageconv
Set-Location workshop; npm run build
cargo build --release --features tauri/custom-protocol --manifest-path src-tauri/Cargo.toml
```

Copy `source/target/release/rageconv.exe` and `workshop/src-tauri/target/release/vehicle-workshop.exe` over `C:\Users\revenda33\Desktop\Vehicle Workshop\` (the app changed in Task 1, so both binaries must be replaced).

- [ ] **Step 4: Re-import the RAR in the app and verify**

Delete the old Voyage import, re-import `18025d-voyage.rar`, and confirm:
- the Source files list contains `voyage_roof.yft`;
- the gallery renders the complete car (grille, fenders, roof), matching the reference;
- Install/prepare completes and the conversion report contains `attached ... voyage_roof.yft`;
- the three levels report `validation PASS`.

- [ ] **Step 5: Commit**

```bash
git add crates/rageconv/src/package/vehicle.rs
git commit -m "feat(workshop): convert with imported body shells"
```

---

## Task 6: Documentation and final verification

**Files:**
- Modify: `CLAUDE.md` (architecture/conventions: `_mods.rpf` attachments, shell merge, preview/convert parity)

- [ ] **Step 1: Update CLAUDE.md**

Add to the conversion flow: importer keeps `_mods.rpf` YFTs as attachments; `convert::shell` merges a preferred `_roof` shell onto `chassis` only when the base lacks chassis/bodyshell-bound geometry; preview and conversion share the helper.

- [ ] **Step 2: Full verification**

```powershell
cargo test -p rageconv
cargo test --manifest-path workshop/src-tauri/Cargo.toml
```

Expected: all green. Re-run the ignored real-asset test with `VOYAGE_IMPORT`. Re-open the app, refresh previews, confirm the queue finishes and the car displays complete.

- [ ] **Step 3: Commit**

```bash
git add CLAUDE.md
git commit -m "docs: describe mods.rpf shell attachments"
```

---

## Acceptance Checklist

- [ ] Importing the Voyage RAR copies `voyage_roof.yft` but does not list it as a separate vehicle.
- [ ] A complete car (with chassis/bodyshell geometry) imports and converts with byte-identical geometry to today.
- [ ] The Voyage preview shows the painted roof, grille, front fenders and bumpers with no floating or duplicated panels.
- [ ] `rageconv convert ...`/the app's prepare produces `validation PASS` for `_hi`, `_mid` and base, and the report lists the attached shell.
- [ ] Unit tests, the archive tests and the ignored real-asset test pass.
- [ ] `rageconv.exe` and `vehicle-workshop.exe` in the local portable folder are rebuilt from this source.

## Known Limits (shortcuts)

- `find_shells` prefers `*_roof.yft` by name; it does not parse `carcols.meta`/`VMT_*` types. Upgrade when other shell variants (e.g. a full body under another suffix) appear.
- Import copies only `_mods.rpf` YFTs whose stem starts with `<base>_`. A pack that names its parts differently is not imported; extend the rule then.
- Only one attachment is merged (the first that contributes geometry); optional parts such as a rollcage are deliberately not added.
- Overlap detection is position-based (1 mm grid, 80% of vertices); an attachment with intentionally near-coincident but distinct panels may be skipped. Verify with the real render before shipping.
- Attachments from archives imported before this change are absent; the vehicle must be re-imported.
