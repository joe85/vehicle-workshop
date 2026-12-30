# Design

## Context

`Catalog::publish` copies each selected model into `library/<name>` and rejects an existing folder.
`install::change` and `vehicle::build` derive the source base from the package name (`name` without
`_gta5`), and the same base is used for YFT/meta lookups, donor selection and the output model name.
See proposal.md - Why.

## Goals / Non-Goals

**Goals:**
- A second import of the same source model works without manual renaming.
- Donor/template and meta lookups still use the original model.
- The output add-on model is unique.

**Non-Goals:**
- Renaming the source `.yft`/`.ytd`/meta files.
- Replacing stock game vehicles.
- Merging two packs with the same model into one add-on.

## Decisions

1. **Suffix at publish time.** Keep the catalog model name (`blista`); choose
   `blista`, `blista_2`, ... for the folder, skipping names already in Imports, and reset the suffix
   search for each selected model.
2. **Record the original base in `rvr-source-model.txt`.** Only suffixed imports get the marker; the
   installer treats a missing marker as "folder name is the source model", so existing imports and
   packages are unaffected.
3. **Separate source base from output name.** `install::change` reads the marker and passes a
   `source_base` to `vehicle::build`; `vehicle::build` uses `source_base` for `body_sources`, `select`,
   mods, shells and entries, while `--name` and the package model remain `<import>_gta5`.
4. **Auxiliary commands read the marker.** Tuning, identifier, audio, paint and preview resolve the
   source model through the same helper instead of `file_name()`.

## Risks / Trade-offs

- The marker is an extra visible file in the import folder. It is small and the importer ignores it.
- The output model (`blista_2_gta5`) and the source model (`blista`) differ; any code that still
  derives the source from the output name must use the helper.
- The suffix can collide with a catalog model named `blista_2`; the search also skips names present in
  the current drop.

## Migration Plan

Import-side and converter-side change. Existing imports need no migration; re-import duplicates with
the new build to get the suffix.
