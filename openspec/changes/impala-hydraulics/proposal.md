# Proposal

## Why

The 1964 Impala lowrider converted by Vehicle Workshop has no GTA V-style hydraulics in GTA VI
1.0.2.1. The first implementation rotated the entity with `SET_ENTITY_ROTATION`, which is rigid:
the body pitched but an axle left the ground, and force-based attempts spun the car in the air.

## What Changes

- Add a per-wheel `CSuspension` height hold in `workshop-hydraulics.asi`, so the chassis pitches
  or rolls while all four wheels stay in the physics solver.
- Lift only the requested axle/side (one-sided), with the opposite side left at stock ride height.
- Map L3 + stick: forward raises the front, back raises the rear, right raises the right side, left
  raises the left side; diagonals add.
- Cap the per-corner lift at 0.30 m and never write suspension while the vehicle is airborne.
- Restore captured stock heights on release, exit, vehicle change and plugin shutdown.
- Keep the directional jump (`PageUp`/`PageDown`, L3 + direction) with the original 5.0 m/s impulse
  and 6.0 m/s cap.
- Add a whole-car slam toggle: a second L3 tap within 0.28 s toggles -0.12 m without delaying or
  cancelling the first tap's jump (the second tap is inside the 0.6 s jump cooldown).
- Keep the VISE Workshop menu row limited to `Rotation`/`Off` (behaviour unchanged).

## Capabilities

### New Capabilities

- `vehicle-hydraulics`: lowrider suspension articulation, input mapping, jump/slam toggles and safe
  restore for converted hydraulics vehicles.

### Modified Capabilities

<!-- none: this is a new capability -->

## Impact

- `plugins/hydraulics/src/plugin.cpp` and its CMake build.
- `shared/hydraulics.luau` and `shared/hydraulics.rs` (generated controller and tests).
- `crates/rageconv/src/package/` (controller installation and hydraulics detection, unchanged here).
- In-game verification on the Vodka Continued 1.0.2.1 runner and the portable `work/latest` app.
