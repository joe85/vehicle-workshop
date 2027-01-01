# Design

## Context

`fold_shadowed_bones` folds duplicate-named GTA V bones into their parents because GTA VI requires
unique names. It aborts when the effective parent is negative. `gta5/drawable.rs` copies bone names
from the source string table verbatim, so a non-printable byte reaches the GTA VI writer and the
structural validator rejects it.

## Goals / Non-Goals

**Goals:**
- Convert `prairie`, `oracle2` and `oracle` from the OpenIV test pack.
- Keep all printable bone names and hashes unchanged.

**Non-Goals:**
- Renaming functional bones or changing the skeleton hierarchy beyond the fold fallback.
- Changing the validator to accept non-printable strings.

## Decisions

1. **Sanitize at read time.** A `printable_name` helper maps characters outside `0x20..=0x7E` to `_`
   immediately after the bone name is read. Hashing, duplicate grouping and tag resolution then all
   use the same sanitized string, so the fold and the written name cannot disagree.
2. **Fold a parentless shadowed bone into its survivor, and reparent its children there.** During group
   processing, remember the surviving index for every shadowed bone. If the tag-table survivor is a
   descendant of another duplicate, keep the root-most duplicate instead, so folding can never
   reparent a bone to itself. When the effective parent chain ends at a shadowed root, use that
   survivor as the parent for both the folded bone and its children. Only if no survivor exists fall
   back to the same-named bone in the fold loop.
3. **Leave printable names alone.** The sanitizer only rewrites out-of-range characters, so
   `chassis`, wheel and suspension names keep their exact bytes and hashes.

## Risks / Trade-offs

- Folding a root into its same-named survivor can move that bone's skinned vertices if the two roots
  had different transforms. The report names it as an approximation, and the alternative is an
  aborted vehicle.
- Sanitizing a functional-looking name that contains a stray control byte changes its hash; only the
  broken bytes change, and the source could not be written to GTA VI otherwise.

## Migration Plan

Converter-only change. Re-run the affected imports (`prairie`, `oracle2`, `oracle`) after rebuilding;
no package or game changes.
