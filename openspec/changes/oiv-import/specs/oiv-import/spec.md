# Spec Delta

## Purpose

Lets Workshop import OpenIV `.oiv` car packages by honouring the package manifest instead of the
GUID content folders, producing one complete vehicle per model.

## ADDED Requirements

### Requirement: OIV targets determine the vehicle grouping

The importer SHALL map each `assembly.xml` source entry to its declared target path and group the
files by the target model, not by the GUID content folder.

#### Scenario: Car pack with several models

- **WHEN** an `.oiv` contains `blista2.yft`, `blista2.ytd` and `blista2_hi.yft` in different GUID
  folders
- **THEN** Workshop lists one `blista2` import containing all three files

### Requirement: Duplicate targets are resolved once

When the same target basename appears in more than one archive block, the importer SHALL keep the
last declaration, matching the order OpenIV applies them.

#### Scenario: Stock and upgrade variants

- **WHEN** the package declares `blista2.yft` twice under different archives
- **THEN** exactly one copy is imported and it is the last declared source

### Requirement: Shared metadata reaches every model

Files whose target has no model stem, such as `vehicles.meta` or `carvariations.meta`, SHALL be
kept in a shared group and included for every model in the package.

#### Scenario: Package with a vehicles.meta

- **WHEN** the package contains a `vehicles.meta` alongside the models
- **THEN** each imported model receives that metadata

### Requirement: Non-vehicle assets are ignored

The importer SHALL ignore OIV entries that are not accepted vehicle assets, including the manifest,
preview icon, scripts and unrelated game files.

#### Scenario: Manifest and icon

- **WHEN** the package contains `assembly.xml` and `icon.png`
- **THEN** neither is imported as a vehicle file

### Requirement: Invalid manifests fail clearly

If `assembly.xml` is missing or cannot be parsed, the import SHALL fail with an error naming the
package, rather than importing GUID folders.

#### Scenario: Broken manifest

- **WHEN** an `.oiv` has no readable `assembly.xml`
- **THEN** the import reports an error and adds no partial vehicle

### Requirement: Existing archive limits still apply

The OIV path SHALL count entries and extracted bytes against the same limits as ZIP/RAR/7z imports
and SHALL reject unsafe paths.

#### Scenario: Oversized package

- **WHEN** an `.oiv` expands beyond the configured asset limits
- **THEN** the import is rejected with the existing limit error
