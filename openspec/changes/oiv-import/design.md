# Design

## Context

`workshop/src-tauri/src/archive.rs` already opens `.oiv` as a ZIP. `Package::index` groups files by
their archive folder and maps each `.yft` stem to that folder. An OIV stores files under
`content/<guid>/` and puts the real destination in `assembly.xml`, so the folder grouping cannot see
which files belong to the same model.

## Goals / Non-Goals

**Goals:**
- One complete import per vehicle model in a car-pack OIV.
- Reuse the existing limits, path safety, asset selection and vehicle index.
- Keep nested ZIP/OIV behaviour and error reporting.

**Non-Goals:**
- Reimplementing OpenIV's RPF writing or installing into a running game.
- Executing OIV scripts or copying non-vehicle game files.
- Changing the converter, package format or VISE install flow.

## Decisions

1. **Parse the manifest with `roxmltree`.** Walk `assembly.xml` `<add>` nodes and read `source` and
   `target`; ignore `<archive>` nesting for grouping. The source is resolved inside `content/` in the
   ZIP; both separators are normalised to `/`.
2. **Deduplicate by target basename, last wins.** OpenIV applies archive blocks in file order, so the
   last declaration of `blista2.yft` is the effective one. The plan keeps one source per basename.
3. **Synthesise one folder per model.** A `.yft` stem (after `_hi`/`_mid`) or a `.ytd` stem (after
   `+hi`/`_hi`) gives `oiv/<model>/<basename>`. Files with no model stem go to `oiv/shared/`, which
   `Package::files` already includes for every model.
4. **Reuse `Import::select` and `Sources::add`.** They enforce `MAX_FILES`, the 1 GiB limit, the asset
   extension allowlist and safe paths. The ZIP entry counter is incremented once for the package.
5. **Fail on a missing or unparsable manifest.** A GUID-folder import is never produced as a fallback,
   so the user sees the real cause instead of ten incomplete vehicles.
6. **Handle nested OIVs with the same reader.** The nested-ZIP guard stays unchanged (one level).

## Risks / Trade-offs

- OIVs that only patch RPFs and carry no per-car metadata rely on the stock template in the converter.
  This is the same behaviour as a loose `.yft`/`.ytd` replacement and is documented.
- Two different models sharing a metadata basename in one package would share the `shared` group.
  Deduplicating by basename is the OpenIV apply order; a package that needs per-model metadata must
  keep it under a model folder.
- Very large packs stream through the ZIP entry reader, but the extracted asset total still counts
  against the 1 GiB limit; the mismatched-limit error is the existing one.
- `assembly.xml` can declare `<add>` without a target; the source basename is used, preserving the
  intended filename.

## Migration Plan

The change is contained to the importer. Existing ZIP/RAR/7z/RPF behaviour is untouched; `.oiv`
packages that previously produced broken GUID imports now produce model imports. Rollback is the
previous `archive.rs`.
