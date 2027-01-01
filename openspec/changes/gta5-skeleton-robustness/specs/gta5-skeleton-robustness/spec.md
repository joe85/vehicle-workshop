# Spec Delta

## Purpose

Keeps conversion working for GTA V skeletons whose duplicate bone names form a root or whose bone
names contain bytes that GTA VI's string table cannot store.

## ADDED Requirements

### Requirement: Shadowed bone without an ancestor folds into its survivor

When every ancestor of a shadowed (duplicate-named) bone is also shadowed, the converter SHALL fold
it into the surviving bone with the same name and record an approximation, instead of aborting.

#### Scenario: Duplicate root bone

- **WHEN** two root bones share the name `chassis` and the losing one has no surviving parent
- **THEN** the losing bone is folded into the surviving `chassis` and conversion continues

### Requirement: Bone names are printable

The converter SHALL replace bytes outside `0x20..=0x7E` in source bone names with `_` before hashing
and writing the GTA VI skeleton.

#### Scenario: Non-printable bone name

- **WHEN** a source `.yft` contains a bone name with a non-printable byte
- **THEN** the written name contains only printable ASCII and validation no longer reports
  `string.nonprintable`

### Requirement: Unnamed bones receive a deterministic name

When a source bone has an empty name, the converter SHALL write `unnamed_<bone index>` so the GTA VI
skeleton has a hashable name.

#### Scenario: Empty bone name

- **WHEN** a source `.yft` has a bone with no name (for example bone 45)
- **THEN** conversion writes `unnamed_45` instead of failing with `bone 45 has no name`

### Requirement: Printable names are unchanged

Names that are already printable SHALL remain byte-for-byte identical, preserving their hashes,
tag matching and wheel/bone lookups.

#### Scenario: Normal chassis and wheel names

- **WHEN** the source uses `chassis`, `wheel_lf` or `suspension_lf`
- **THEN** the converted skeleton keeps those exact names
