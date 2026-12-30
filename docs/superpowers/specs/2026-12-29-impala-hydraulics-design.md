# Impala lowrider hydraulics — design

Date: 2026-12-29
Status: awaiting approval

## Intent

Make the converted **1964 Chevrolet Impala SS Hard Top lowrider** (`impalass`) bounce on its
suspension and hop like the GTA V lowrider hydraulics, in GTA VI through VISE. Both behaviors are
wanted: the body moves on the wheels, and the car can jump. Only this car; the stock `impalass2`
must keep its current handling.

## What the asset declares

- `impalass` is the lowrider (`LAYOUT_LOW_LOWRIDER`, `handlingId=IMPALASS`); `impalass2` is stock
  (`handlingId=IMPALASS2`).
- `vehicles.meta`: `FLAG_HAS_LOWRIDER_HYDRAULICS` only on the lowrider.
- `handling.meta`: `IMPALASS` has `strHandlingFlags=0x20000000`, `fSuspensionUpperLimit=1.0`,
  `fSuspensionRaise=0.075`; `IMPALASS2` has flag 0 and upper limit 0.1.
- `carcols.meta`: stat mods of type `VMT_WHEELS_REAR_OR_HYDRAULICS` at values 20/40/60/80/100.
- Converted VI rig keeps `bodyshell`, `suspension_lf/rf`, `hub_*`, `wheel_*` and the derived
  `wheel_turn_*`/`wheel_*_drive` bones.
- The converter does **not** carry the hydraulics vehicle flag, the stat mods, the handling flag or
  the 1 m suspension travel. It deliberately keeps the donor suspension (v0.1.3 stability hotfix),
  so the native lowrider suspension travel is gone in the converted package.
- VISE Luau can apply `SET_ENTITY_VELOCITY` (the SDK's `stunt_vehicle_plus.luau` car jump) and read
  keyboard/pad input. GTA VI has `TASK::PLAY_ENTITY_SCRIPTED_ANIM` for any entity and the project
  already authors `.zcd` clips for the convertible roof.

## Approaches considered

1. **Native/data only** — preserve `FLAG_HAS_LOWRIDER_HYDRAULICS`, the `IMPALASS` handling flags and
   suspension travel, and the `VMT_WHEELS_REAR_OR_HYDRAULICS` stat mods in the VI package, hoping the
   game's own hydraulics input works. Most faithful if it works, but GTA VI support is unproven and
   the 1 m suspension travel conflicts with the converter's deliberate donor-suspension policy.
2. **Script only** — a VISE Luau script drives a bounce animation and vertical impulses. Fully under
   our control, independent of VI's handling schema, but the vehicle animation path plumbed this way
   has not been proven yet.
3. **Hybrid, script-first (chosen)** — ship the script path (bounce + jump) as the reliable feature;
   keep the native data route as a separate cheap experiment that can replace the bounce clip later
   if VI turns out to support it.

## Design

### Detection and capability

During conversion, detect `FLAG_HAS_LOWRIDER_HYDRAULICS` (and/or
`VMT_WHEELS_REAR_OR_HYDRAULICS` stat mods) and record a capability in the prepared package, e.g.
`rvr-hydraulics.json` with the model id and the source flags. No name lists; a second lowrider mod
with the same V flags gets the feature automatically. A per-import file
(`workshop-hydraulics.json`) can disable or tune it, like `workshop-wheels.json`.

### Runtime script

`shared/hydraulics.rs` embeds `hydraulics.luau` and installs it only for cars with the capability,
next to the existing pop-up/roof/DeLorean script installation. One script covers all supported
models; it compares `GET_ENTITY_MODEL` against its configured model hash, runs only while the player
is in that vehicle, and:

- reads a hold input (keyboard + pad; final key chosen in implementation, avoiding handbrake/horn);
- plays the bounce clip, looping while held, on `bodyshell` (translation/rotation) with optional
  suspension-bone motion;
- applies a vertical impulse on the beat/release, reusing the proven
  `SET_ENTITY_VELOCITY` pattern, with wheel/ground checks and a cooldown;
- stops cleanly on exit, death, pause or model change, and never touches other vehicles.

### Animation clip

Author a small `.zcd` (via the project's existing animation writer) with `bodyshell` translation
(and rotation for pitch/roll) plus `suspension_lf/rf` motion, sized to the converted rig. The script
requests the dictionary and plays/stops it with `TASK::PLAY_ENTITY_SCRIPTED_ANIM`. If vehicle clip
playback fails, fallback: a C++ VISE plugin using the SDK's hooking/pose facilities to offset the
`bodyshell` bone per tick.

### Packaging and installation

- Converter writes the capability report; package/install copies `hydraulics.luau` and the `.zcd`
  with the vehicle when the capability exists.
- No change for cars without the flag; `impalass2` is untouched.
- No preview animation (the gallery stays static).

### Native experiment (optional, after the script works)

Try, on a private install, preserving the V flag/stat mods/handling flag and the lowrider suspension
travel for this car only. If VI's own hydraulics input responds, keep it as the default and reduce
the script to the jump/boost. If it crashes or does nothing, drop it; the script remains.

## Goals

- Lowrider bounces on its wheels and can jump, with the stock Impala unchanged.
- Feature is data-detected, not hardcoded to `impalass`.
- Works with Vodka Continued + VISE, installed by Workshop like the other vehicle scripts.

## Non-goals

- Hydraulics for every car or a generic handling rewrite.
- Changing the converter's donor-suspension policy globally.
- Animating the gallery preview.
- Registering the test car in-game (save safety).

## Risks

- `PLAY_ENTITY_SCRIPTED_ANIM` may not drive vehicle bones; C++ fallback is more work.
- Impulses can flip the car; tuning and ground checks are mandatory.
- Input conflicts with the game's handbrake/horn; needs live testing.
- The native experiment may be a dead end; it is explicitly optional.

## Verification

- Unit: capability detection from `vehicles.meta` flags/stat mods; stock car excluded.
- In-game: jump on a clear road; hold-bounce against a curb; exit/pause cleanup; stock Impala and one
  other car unaffected.
- Evidence: `tools/showroom` photos plus a short screen capture (photos do not show motion).
