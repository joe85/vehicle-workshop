# Tasks

## 1. Manifest plan

- [x] 1.1 Add a pure `oiv_plan(assembly_xml)` parser that returns target basename -> source and verify unit tests cover `<add>`, backslashes, missing targets and duplicate basenames.
- [x] 1.2 Add model-stem helpers for `.yft`/`.ytd` and verify the unit tests for `_hi`, `_mid`, `+hi` and plain names.

## 2. OIV reader

- [x] 2.1 Add `read_oiv` and route `.oiv` in `inspect` and nested ingestion to it; verify a malformed/missing manifest fails with the package name.
- [x] 2.2 Build synthetic `oiv/<model>/<file>` and `oiv/shared/<file>` paths, reuse `select`/`Sources::add`; verify the entry and byte limits still apply.
- [x] 2.3 Deduplicate by target basename with last-wins and verify a two-archive fixture imports one copy.

## 3. Verification

- [x] 3.1 Add unit tests for the plan and grouping using small in-memory ZIP fixtures; verify `cargo test --manifest-path workshop/src-tauri/Cargo.toml archive` passes.
- [x] 3.2 Import `Cars/BRAZILIANCARPACK1.0.oiv` in the app and verify the catalog lists the models (`blista2`, `asea`, `surge`, `sadler`, `picador`, `prairie`, `bison`, `oracle`, `oracle2`, `vigero`) with both `.yft` and `.ytd` files.
- [x] 3.3 Document the OIV behaviour in the import error/help text and verify the README or UI string mentions `.oiv`.

## Workflow follow-up

- Archive this change after 3.2 passes against the provided pack.
