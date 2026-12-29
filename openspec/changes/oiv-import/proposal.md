# Proposal

## Why

GTA V car packs are commonly distributed as OpenIV packages (`.oiv`). The importer already opens the
ZIP container, but an OIV stores each file under a GUID folder (`content/<guid>/file`) and keeps the
real destination in `assembly.xml`. Grouping by that container folder produces one incomplete import
per GUID instead of one vehicle per model.

## What Changes

- Parse `assembly.xml` from an `.oiv` and map every `source` GUID path to its `target` game path.
- Group imported assets by the target model (`.yft`/`.ytd` stem) and synthesise a folder per model, so
  the existing vehicle index sees complete sets.
- Deduplicate identical target basenames across nested archives (the last `<add>` wins, matching
  OpenIV apply order).
- Keep shared metadata in a `shared` group so a `vehicles.meta`/`carvariations.meta` still reaches
  every model in the package.
- Preserve the existing entry/size limits, path safety and nested-ZIP rules. A malformed
  `assembly.xml` fails with its file name instead of importing partial GUID folders.

## Capabilities

### New Capabilities

- `oiv-import`: importing OpenIV `.oiv` packages as complete, per-model vehicles in Workshop.

### Modified Capabilities

<!-- none -->

## Impact

- `workshop/src-tauri/src/archive.rs` (OIV branch of the importer and its unit tests).
- No change to the converter, package format, plugin or install flow.
