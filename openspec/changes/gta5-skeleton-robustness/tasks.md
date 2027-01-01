# Tasks

## 1. Fixes

- [x] 1.1 Add `printable_name` in the GTA V drawable reader and verify a unit test maps non-printable bytes to `_` while leaving `chassis` untouched.
- [x] 1.2 Add the parentless-shadowed fallback in `fold_shadowed_bones` and verify a unit test with two root `chassis` bones returns `Ok` and folds one.
- [x] 1.3 Reparent children of a shadowed root to the surviving bone and verify a unit test that the child's parent is the survivor, not a negative index.
- [x] 1.4 Choose the root-most duplicate when the tag-table survivor sits below another duplicate and verify a unit test that no cycle is produced.
- [x] 1.5 Name empty source bones `unnamed_<index>` and verify the unit test covers an empty name and a printable name.

## 2. Verification

- [x] 2.1 Rebuild `rageconv` and convert the `prairie`, `oracle2` and `oracle` imports from the OpenIV pack; verify no `shadowed bone` or `string.nonprintable` error.
- [x] 2.2 Run `cargo test -p rageconv` and verify the suite is green.

## Workflow follow-up

- Archive this change after 2.1 passes on the three vehicles.
