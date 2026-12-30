# Tasks

## 1. Import naming

- [x] 1.1 In `Catalog::publish`, choose the first free `<name>`, `<name>_2`, ... folder and verify a unit test that a second import of `car` publishes as `car_2`.
- [x] 1.2 Write `rvr-source-model.txt` with the original model for suffixed imports and verify the file in the publish test.

## 2. Converter source base

- [x] 2.1 Add a `source_model(dir)` helper (marker or folder) and verify tests for marker present, absent, invalid and unsafe.
- [x] 2.2 Pass `source_base` through `install::change` → `prepare` → `vehicle::build`; verify a unit test that `blista_2` with marker `blista` reads `blista.*` and names the package `blista_2_gta5`.
- [x] 2.3 Use `source_model` in the auxiliary package commands (tuning, identifier, audio, paint, plate) and verify the existing command tests still pass.

## 3. Verification

- [x] 3.1 Import `Cars/97604-volkswagen-fox-v20-replace.zip` after the existing `blista`, convert it, and verify the package is `blista_2_gta5` while the source uses `blista` files.
- [x] 3.2 Verify the original `blista_gta5` is unchanged and both add-ons can be installed.
- [x] 3.3 Run `cargo test --workspace` and the Tauri archive tests; verify green.

## Workflow follow-up

- Archive this change after 3.1 and 3.2 pass with the real pack.
