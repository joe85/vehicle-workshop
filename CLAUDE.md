# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this repository is

Vehicle Workshop converts GTA V vehicle mods (`.yft`/`.ytd` plus metadata) into installable GTA VI **1.0.2.1** add-ons for the [VISE](https://github.com/letilav0/VISE) loader. The product is a Windows x64 portable app; the converter also runs as a standalone CLI.

- `crates/rageconv/` — the converter library and `rageconv` CLI. Reads GTA V resources, builds the GTA VI fragment/skeleton/drawable RSC8 resources, validates them, renders gallery previews, and assembles the installable add-on package.
- `workshop/src-tauri/` — the Tauri (Rust) desktop app: archive import, GTA VI reference extraction, job orchestration, VISE/launcher detection, package installation. It runs conversion work by spawning `rageconv.exe` as a child process, never by linking the library. It is its own Cargo workspace (the root manifest excludes it and `work/`), so `cargo test --workspace` does not cover it.
- `workshop/src/` — React 19 + TypeScript frontend (Vite). `main.tsx` is the app shell; `TuneCar`, `Performance`, `simulation.ts` implement handling tuning and the drag-race simulator.
- `plugins/vehicle_browser/`, `plugins/vtol/` — C++ ASI plugins loaded into VISE. Built against the VISE SDK, which `tools/build_workshop.ps1` fetches to `work/vise-sdk` at a pinned revision.
- `shared/` — no shared crate; modules are pulled into both crates with `#[path]`: `vehicle_limit.rs` (plugin/gameconfig checks), `body_kit.rs`, `roof.rs`, `vehicle_labels.rs`, `vehicle_scripts.rs`, `time_machine.rs`, `psin.rs`, plus the Luau they embed (`clean_spawn.luau`, `tools/delorean/*.luau`). The standard browser raises the pool to at least 512 on startup (327 reserved, 185 available); stock without the plugin allows 23. Keep the DLL capability token in sync with `plugins/vehicle_browser/src/vehicle_pool.cpp`. Custom configs are read-only. The optional file-based fallback requires the pinned export.
- `rageconv/` (repo root) — runtime data (`materials/data`, `gta6/data`, `validate/data` JSON) and `crates/rageconv/src/package/registry.json` + `wheel-layout.json` for stock-vehicle layouts. `paths.rs` resolves the repo root from `RAGECONV_ROOT`, else the nearest ancestor of CWD/exe containing `rageconv/materials/data`. These data files are copied next to the shipped executables.
- `tools/` — `build_workshop.ps1` (release packaging), `cycles` (renderer build, patches, OIDN/OCIO downloads), `showroom` (in-game photobooth/regression shots), `delorean` (BTTF OIV import profile), `roof` (offline YCD→ZCD reference converter), `provision_engine_bank.py` (native audio reference data).

## Commands

### Converter

```powershell
cargo build -p rageconv                 # debug binary at target/debug/rageconv.exe
cargo test -p rageconv                  # unit + integration tests
cargo test -p rageconv window_door      # one test by name filter
cargo test -p rageconv --test skeleton_derive   # one integration test file
```

CLI subcommands (`crates/rageconv/src/main.rs`): `convert` (V→VI conversion), `gallery <import-dir>` / `gallery-mods <mod-dir>` (previews), and `workshop <vehicles-root> <imports-dir> <name> <action> <vi-refs> [flags]`, where action is `prepare|install|rebuild|uninstall|delete` and the flags (`--tune JSON`, `--identifier`, `--paint`, `--plate`/`--restore-plates`, `--mods`, `--wheels`) only apply to `prepare`/`rebuild`. `prepare --force` converts again even when the prepared package is current. `workshop <vehicles-root> <imports-dir> <names.json> rebuild-batch <vi-refs>` then installs those prepared packages and registers the fleet once; the app's bulk rebuild uses both. Auxiliary `workshop` commands: `gameconfig`, `arrivals`, `audio <import> [clip]`, `mods`, `identifier`, `paint`, `plate-support`, `isolate-identity`.

With the game closed, `rageconv workshop gameconfig <VISE-mods-folder> <binary-export>` installs the same verified override as Settings. The local patch and collection tests use `WORKSHOP_TEST_GAMECONFIG` pointing to a stock 1.0.2.1 export.

Golden-parity tests: records produced by the original Python implementation live under `$RAGECONV_GOLDEN` (default `work/rustport/golden`). Tests skip quietly when records are missing; `RAGECONV_REQUIRE_GOLDEN=1` makes absence a failure. Many integration tests are `#[ignore]`d and need local fixtures (`WORKSHOP_REFERENCE_DIR`, `WORKSHOP_TEST_*`, `*_YFT`); the default suite runs without them.

### Desktop app

```powershell
cd workshop
npm ci
npm run dev              # Vite only, 127.0.0.1:1420
npm run tauri dev        # full app (starts Vite through beforeDevCommand)
npm run build            # tsc --noEmit && vite build
npm run test:simulation  # drag-race/tuning simulation tests
npm run test:rebuild     # bulk rebuild order, stopping and failures
cargo test --manifest-path src-tauri/Cargo.toml
```

In a dev checkout the app looks for `rageconv.exe` at `target/release/rageconv.exe`, so run `cargo build --release -p rageconv` before exercising conversion/preview from the UI. In the portable build it uses the copy beside `vehicle-workshop.exe`.

### Plugins

```powershell
Set-Location plugins\vehicle_browser
cmake -S . -B build -G "Visual Studio 17 2022" -A x64 -DBUILD_TESTING=ON -DVISE_SOURCE="C:/path/to/work/vise-sdk"
cmake --build build --config Release -- /m:1 /nr:false
ctest --test-dir build -C Release --output-on-failure
```

`plugins/vtol` uses the same pattern (optional `-DGAME_EXE=...` for address checks). Both need VS 2022 C++, the Windows SDK and CMake 3.24+.

### Full packaged build

```powershell
./tools/build_workshop.ps1
```

Runs everything in release mode: fetches the pinned VISE SDK, builds Cycles, builds and `ctest`s both plugins, runs `cargo test --workspace`, builds the frontend and Tauri app, then writes `work/dist/<stamp>/Vehicle-Workshop-windows-x64.zip` plus `.sha256`. Requires Windows x64, VS 2022 C++, CMake 3.24+, Node 22. **Also required:** `cmake` and `ctest` on PATH (the VS-bundled copies under `<VS>\Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin` work) and, for the Cycles step, `nvcc` with `sm_120` — run `./tools/cycles/setup_cuda.ps1 -Destination ./work/cuda` once and put `work/cuda/bin` on PATH in the same session as the build. The release workflow (`.github/workflows/release.yml`) rejects a tag unless it equals the version in `workshop/src-tauri/tauri.conf.json` and publishes notes from `docs/releases/vX.Y.Z.md`.

## How conversion works

1. **Import** (`workshop/src-tauri/src/archive.rs`): ZIP/RAR/7z entries are scanned, RPF7 archives are descended recursively, and complete vehicle file sets are copied verbatim into `%LOCALAPPDATA%\local.rageconv.workshop\imports\<name>\`. It never modifies model data. YFTs inside a `<base>_mods.rpf` (top-level in the archive or nested under another RPF) whose stem starts with `<base>_` are kept as attachments in that same import folder; they are never listed as separate vehicles. A kit with a different prefix can supply chassis parts when `carvariations.meta` links the model to the kit in `carcols.meta`. Re-import older packs to pick up missing parts.
2. **References** (`references.rs`): the stock GTA VI resources needed to clone a donor vehicle are extracted from the installed game into `<app-data>\references\1.0.2.1\`.
3. **Preview** (`crates/rageconv/src/preview.rs`, invoked as `rageconv gallery`): renders four views to `preview/*.png` and `preview.png`. When a bundled `cycles/cycles.exe` exists it is preferred; `RAGECONV_RENDERER=rust` forces the built-in studio renderer and `RAGECONV_RENDERER=cpu` forces Cycles CPU. The preview is a simplified renderer: it draws LOD0 vertices in bind pose (no skinning) plus wheel-fragment drawables placed at wheel bones. Preview and conversion both call `convert::shell::attach_shells` to check the geometry and raw shader records before attaching a part.
4. **Convert** (`crates/rageconv/src/convert/pipeline.rs`): `convert_levels` maps the `_hi`, `_mid` and base YFT levels, then `gta6/from_v.rs` routes data through the subsystem translators — `skeleton/` (translate V bones, derive VI bones such as `wheel_turn_*`, calipers, window movers, door droop), `materials/`, `geometry/`, `physics/` — and `gta6/synth.rs` + `gta6/writer.rs` encode GTA VI RSC8 resources. Each level is validated (`validate/`, structural pointer-graph walk). `crates/rageconv/src/convert/shell.rs` prefers unambiguous chassis parts linked through kit metadata. Older packs use the model prefix and prefer an exact `_roof` suffix. A base with less than 1% of vertices bound to the chassis or bodyshell accepts one shell. A partial body with painted doors and bilateral gaps at the front fenders and bumper can accept complementary kit pieces. The converter checks projected paint area, skips duplicate geometry, and binds the parts to the chassis. The attached part's raw `ShaderRecord`s are carried into the material table in its parsed-shader order through `PrepareOptions.extra_shader_records`; appending parsed shaders alone loses the part's material entries.
5. **Package** (`crates/rageconv/src/package/`): `vehicle.rs` writes the `.zft`/`.zmt` add-on and hashes; `document.rs` edits and re-serializes the shared GTA VI vehicle registry document; `handling.rs`/`tuning` merge donor handling with the mod's `handling.meta` and saved tunes; `native_audio/` swaps engine sound banks (needs the pre-registered bank described in `docs/engine-audio.md`); `arrivals/` builds spawn-effect props; `install.rs` publishes the whole fleet atomically (registration is shared, so partial sets are never merged); `launcher.rs` detects the runner (VODKA, Vodka Continued, VIctory Suspect, Darner, LarpMoreBetter, Coroq/Kelvaroq hook) and stages files for VISE. `vehicle.rs` sets `options.shells` from `convert::shell::find_shells` so app conversion matches the preview. Outputs remain standard GTA VI 1.0.2.1 add-ons for VISE; package, registration, handling, the VISE SDK and plugin formats are unchanged.

## Conventions and footguns

- This codebase is a Rust port of an earlier Python converter. Module headers say `Port of rageconv/<path>.py`; keep behavioral parity. `ir.rs`, `value.rs`, `pyjson.rs`, `pyobj.rs` and `npcompat.rs` deliberately mirror Python dict/ndarray semantics — prefer the existing helpers over idiomatic Rust reshapes, and be careful changing float rounding/formatting (golden records compare exact values).
- `apply_plan` in `skeleton/derive.rs` enforces that reparenting does not move source bones; it aborts conversion rather than shipping a shifted bind pose. Native derivation first snaps non-unit quaternions and near-unit scales in `rigid_source`, because the reparenting math assumes rigid local transforms.
- Errors from conversion are surfaced verbatim by the app; `package/vehicle.rs` reports validation failures from the per-level `*.report.json`.
- The release tag must equal the version in `workshop/src-tauri/tauri.conf.json`; keep `workshop/src-tauri/Cargo.toml`, `crates/rageconv/Cargo.toml` and `workshop/package.json` in step. Release notes go in `docs/releases/`.
- The portable distribution layout matters: `vehicle-workshop.exe`, `rageconv.exe`, `cycles/`, `rageconv/*.asi` and the data folders ship together. The build never distributes the test-double `vise-menu.asi`.
- Production behavior is Windows-only (Tauri app uses Windows APIs; plugins are ASI), though the release test suite for `vtol` also runs on macOS/Linux.
- All user-facing UI text goes through `react-i18next`; add strings to `workshop/src/i18n/locales` instead of literals.
- Cross-build material comparison between an older converter and the current build: `docs/fleet-materials.md` (`WORKSHOP_BASELINE_EXE`, `WORKSHOP_FIXTURES`, `WORKSHOP_EXPECTED_CHANGES`).
