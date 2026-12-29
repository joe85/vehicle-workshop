# Proposal

## Why

Importing a real OpenIV car pack exposed two converter aborts on otherwise valid GTA V skeletons:
`shadowed bone chassis has no surviving ancestor` for `prairie`/`oracle2`, and
`name string at V ... has non-printable bytes` for `oracle`. Both stop the conversion instead of
producing a vehicle.

## What Changes

- A shadowed bone whose parent chain contains no surviving bone folds into the surviving bone with
  the same name instead of returning an error, and records an approximation in the report.
- Source bone names are sanitized to printable ASCII (0x20-0x7E) when the GTA V skeleton is read;
  non-printable characters become `_` before hashing and writing.
- Add unit tests for both cases.

## Capabilities

### New Capabilities

- `gta5-skeleton-robustness`: tolerant handling of duplicate-root and non-printable bone names from
  GTA V fragments.

### Modified Capabilities

<!-- none -->

## Impact

- `crates/rageconv/src/skeleton/translate.rs` (shadowed-bone fold fallback).
- `crates/rageconv/src/gta5/drawable.rs` (bone-name sanitization).
- Converter tests; no package, plugin or UI changes.
