# Tasks

## 1. Converter and controller

- [x] 1.1 Detect the hydraulics flag and write `hydraulics = true` in the package ini; verify the stock Impala is excluded by the unit test.
- [x] 1.2 Generate `vehicle-workshop-hydraulics.luau` with only detected models in the table; verify `cargo test -p rageconv hydraulics`.
- [x] 1.3 Install and remove the controller with the package; verify the install report hash.

## 2. Suspension plugin

- [x] 2.1 Resolve `CVehicle -> CVehicleECS_C32 -> wheels 30-33` and capture stock heights; verify the prologue checks pass on 1.0.2.1.
- [x] 2.2 Write per-wheel `CSuspension_SetHeight` and the visual height with one-sided, joint-scaled offsets; verify `off` matches `live` in `vise.log`.
- [x] 2.3 Restore stock on release, exit, vehicle change and shutdown; verify the restore path in `vise.log`.
- [x] 2.4 Add the region cache and write gating so visual/bounds only run when the target moves; verify no `perf hitch` line while holding.

## 3. Input

- [x] 3.1 Keep the immediate L3 jump at 5.0/6.0 and the directional `PageUp`/`PageDown` jump; verify `JUMP_IMPULSE_MPS = 5.0` and the generated script.
- [x] 3.2 Remove the double-tap slam after it launched the car from a loaded spring; verify the generated script has no `slam_on`.
- [x] 3.3 Remove `SET_CAN_ADJUST_GROUND_CLEARANCE` from the controller; verify the unit test rejects it.
- [x] 3.4 Remove the deferred jump; verify L3 jumps in the same tick with the stick centred and does not jump while a direction is held.
- [x] 3.5 Edge-detect L3 and throttle drift re-enforcement; verify `l3_press` in the script and that a held L3 produces one jump and no per-tick hitch.

## 4. Build and evidence

- [x] 4.1 Build `workshop-hydraulics.asi` and `rageconv.exe`; verify the release build and the 3/3 hydraulics tests pass.
- [x] 4.2 Collect live `vise.log` evidence that `live` tracks `off` (front, right, rear, diagonal); verify the logged values.
- [x] 4.3 Rebuild the Impala in Workshop, restart the game and verify: immediate jump, no vibration, steady FPS, L3+direction and PageUp/PageDown hold, no slam.
- [x] 4.4 Confirm no direction is inverted and the wheels remain in contact for all four directions and one diagonal.

## Workflow follow-up

- Archive this change after 4.3 and 4.4 pass, and regenerate the main `vehicle-hydraulics` spec.
