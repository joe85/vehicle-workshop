# Tasks

## 1. Fixes

- [x] 1.1 Add `printable_name` in the GTA V drawable reader and verify a unit test maps non-printable bytes to `_` while leaving `chassis` untouched.
- [x] 1.2 Add the parentless-shadowed fallback in `fold_shadowed_bones` and verify a unit test with two root `chassis` bones returns `Ok` and folds one.

## 2. Verification

- [ ] 2.1 Rebuild `rageconv` and convert the `prairie`, `oracle2` and `oracle` imports from the OpenIV pack; verify no `shadowed bone` or `string.nonprintable` error.
- [x] 2.2 Run `cargo test -p rageconv` and verify the suite is green.

## Workflow follow-up

- Archive this change after 2.1 passes on the three vehicles.
