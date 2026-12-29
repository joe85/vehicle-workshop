# Tasks

## 1. Implementation

- [x] 1.1 Retry `_hi.zft` when `surface::layers` fails in `arrivals::sync` and verify the code still prefers the base when it succeeds.
- [x] 1.2 Keep the generic-beam warning and install success when both LODs fail; verify the message still names the base file.

## 2. Verification

- [x] 2.1 Rebuild `rageconv`, run `workshop arrivals` for the installed vehicles and verify `vigero_gta5` no longer reports the generic beam.
- [x] 2.2 Verify another installed car still uses the base LOD and the effects regenerate without warnings.

## Workflow follow-up

- Archive this change after 2.1 and 2.2 pass.
