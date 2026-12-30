# Spec Delta

## Purpose

Lets several GTA V mods that share a source model coexist as separate GTA VI add-ons without manual
renaming.

## ADDED Requirements

### Requirement: Duplicate imports receive a free suffix

When the chosen folder name already exists in Imports, the importer SHALL append `_2`, `_3`, ... until
a free name is found and SHALL publish there.

#### Scenario: Second blista import

- **WHEN** `blista` is already in Imports and another `blista` pack is imported
- **THEN** the new import is published as `blista_2`

### Requirement: The source model is preserved

When the folder is suffixed, the importer SHALL write `rvr-source-model.txt` containing the original
model name (`blista`).

#### Scenario: Marker file

- **WHEN** a suffixed import is published
- **THEN** its folder contains `rvr-source-model.txt` with `blista`

### Requirement: Conversion uses the source model for lookups

The converter SHALL resolve `.yft`/`.ytd`/meta, donor/template, tuning and audio using the recorded
source model, and SHALL name the generated package `<import>_gta5`.

#### Scenario: Convert blista_2

- **WHEN** `blista_2` contains `rvr-source-model.txt` = `blista`
- **THEN** conversion reads `blista.yft`/`blista.ytd`/`blista` meta and produces `blista_2_gta5`

### Requirement: Existing imports are unchanged

An import without `rvr-source-model.txt` SHALL use its folder name as the source model, exactly as
before.

#### Scenario: Normal import

- **WHEN** `vigero` has no marker
- **THEN** conversion reads `vigero.*` and produces `vigero_gta5`
