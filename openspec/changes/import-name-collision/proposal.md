# Proposal

## Why

Workshop converts GTA V vehicles into **add-ons** named `<import>_gta5`; it does not replace the
original game vehicle. Importing a second pack whose source model is already present (for example two
`blista` replacements) fails with `blista is already in Imports`, even though the two add-ons could
coexist under different names.

## What Changes

- On import, choose the first free folder name: `blista`, `blista_2`, `blista_3`, ... .
- Write `rvr-source-model.txt` in the new import with the original source model (`blista`) whenever the
  folder was suffixed.
- The converter uses the recorded source model for `.yft`/`.ytd`/meta lookups, donor/template
  selection, tuning and audio, while the generated package model stays `<import>_gta5`.
- Existing imports (no marker) keep the folder name as the source model.

## Capabilities

### New Capabilities

- `import-name-collision`: manual-free naming for multiple imports that share a source model.

### Modified Capabilities

<!-- none -->

## Impact

- `workshop/src-tauri/src/archive.rs` (publish naming and marker).
- `crates/rageconv/src/package/install.rs`, `vehicle.rs` and the auxiliary package commands
  (source-model lookup).
- Converter tests and the import UI name.
