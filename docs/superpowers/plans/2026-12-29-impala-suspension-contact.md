# Impala suspension contact implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement tasks one by one.

**Goal:** When Rotation holds the front, rear, side or diagonal attitude, the raised axle's wheels must
stay on the ground instead of the car appearing to fly. The result should feel like the air
suspension of earlier GTA lowriders: body attitude changes, wheels keep contact.

**Architecture:** First test the VI ground-clearance switch that is already wired in the Luau
controller. If the game does not lower the suspension, preserve the source car's suspension travel
for hydraulics cars and let the C++ subplugin measure wheel-bone world positions and compensate the
entity pose. The clip path is discarded unless the custom animation dictionary loads.

**Tech Stack:** Luau (`vise.native`), C++ VISE subplugin, rageconv handling conversion, GTA VI
1.0.2.1 natives.

**Spec:** `docs/superpowers/specs/2026-12-29-impala-hydraulics-physics-addendum.md`

## What is known

- The V mod's lowrider handling (`IMPALASS`) declares `fSuspensionUpperLimit = 1.0`,
  `fSuspensionRaise = 0.075`, `strHandlingFlags = 0x20000000`; the stock `IMPALASS2` has 0.1/0.
- The converter intentionally keeps the donor suspension (v0.1.3 stability hotfix), so the converted
  car has about 0.1 m travel, not the lowrider's 1 m.
- VI has `VEHICLE::SET_CAN_ADJUST_GROUND_CLEARANCE` (`h,b->`, ECS `CVehicleECS_C01 +0x220`), already
  enabled by the controller. There is no native to set wheel/suspension height directly.
- VI has `ENTITY::GET_WORLD_POSITION_OF_ENTITY_BONE`, `_GET_LAST_DRAWN_POSITION_OF_ENTITY_BONE`,
  `_GET_WORLD_ROTATION_OF_ENTITY_BONE`; the plugin can measure each wheel bone.
- The camera-visible symptom is rotation around the entity centre: one axle lifts clear of the road.

## Approaches

1. **Ground-clearance switch only (implemented, awaiting game test).** Enable
   `SET_CAN_ADJUST_GROUND_CLEARANCE` on supported cars; let the game's suspension settle while the
   body is rotated. Cheapest; unknown if VI lowers the body relative to wheels.
2. **Preserve source suspension per hydraulics car.** Copy the V handling suspension component into
   the VI handling for detected lowriders only. The converter already parses V handling and knows
   the component layout; the VI suspension field offsets must be located in the donor component.
   This restores the 1 m travel the mod author authored. Risk: the v0.1.3 crash came from writing
   suspension data; it must be opt-in, tested, and rejected for stock cars.
3. **Subplugin wheel-contact compensation.** In C++, read the four wheel bones' world positions each
   tick, find the lowest wheel, and lower the entity until that wheel touches the ground, then clamp
   the pitch/roll target so no wheel goes below the surface. A raycast at each wheel
   (`GET_GROUND_Z_FOR_3D_COORD`) gives the target plane. This keeps at least the loaded wheels
   grounded; the suspension itself stays rigid.
4. **Pose clip with per-wheel compensation.** Generate `.zcd` tracks that rotate the chassis and
   counter-transform the lifted wheel bones. The clip never loaded via `REQUEST_ANIM_DICT`
   (`hydraulics: clip unavailable`), so this is blocked unless the dictionary plumbing is proven.
5. **Native hydraulics data route.** Preserve `FLAG_HAS_LOWRIDER_HYDRAULICS`, the
   `VMT_WHEELS_REAR_OR_HYDRAULICS` stat mods and the handling flag. Unproven in VI; test only after
   2/3.

## Recommended order

- **Task 1 — verify approach 1 in game.** Rebuild/install the lowrider, hold L3+up, log wheel-bone
  world Z positions (plugin or a temporary Luau probe). Pass if the loaded axle stays within ~2 cm
  of the road while the body pitches.
- **Task 2 — if Task 1 fails, preserve the source suspension for hydraulics cars.** Add a per-car
  flag in `handling::create` that copies the V suspension fields into the VI suspension component;
  gate it to detected hydraulics models only; unit-test the copied values; re-run the wheel-Z probe.
- **Task 3 — if Task 2 still lets a wheel lift, add subplugin contact compensation.** Use
  `GET_WORLD_POSITION_OF_ENTITY_BONE` + `GET_GROUND_Z_FOR_3D_COORD` to lower/limit the pose per tick;
  log the four wheel heights for evidence.
- **Task 4 — only if 1–3 fail**, revisit the clip dictionary or native hydraulics data.

## Acceptance

- Holding L3+up/down/left/right/diagonal keeps the body attitude and every wheel within 2 cm of the
  road on flat ground.
- The car does not float, sink, or clip visibly; releasing returns to stock height.
- Stock Impala and non-hydraulics cars are unchanged.
- Tests: `cargo test -p rageconv`, plugin `ctest`, Luau strict validator; in-game screenshots from the
  same camera for each direction.

## Executed (2026-12-29): approach 4 replaced by per-wheel CSuspension

Approaches 1-3 all act on the entity (suspension data, contact lowering) and cannot pitch a rigid
body while holding both axles down. Research found the mechanism the engine already has and that
VIStancer and the VISE menu already drive on 1.0.2.1: write each wheel's `CSuspension` height
(`+0x48`, `CSuspension_SetHeight` @ `0x024F1DD0`, visual height @ `0x053D5CF0`) and let
`RecalcLimits` keep the wheels in the solver.

Implemented in `plugins/hydraulics/src/plugin.cpp`:

- resolve `CVehicle` -> ECS -> `CVehicleECS_C32` -> wheels 30-33 (LF, RF, LR, RR);
- verify the five 1.0.2.1 prologues before any call;
- capture stock heights on first bind of a vehicle;
- per tick write `stock + offset`, front/rear for pitch and left/right for roll, clamped to ±0.45 m,
  blended over ~0.1 s;
- restore stock on release, exit, vehicle change, resolve failure and plugin shutdown.

The Luau controller no longer calls `SET_CAN_ADJUST_GROUND_CLEARANCE` and no longer has a rotation
fallback for the hold; it only emits `workshop:hydraulics` with the target pitch/roll (radians) and
keeps the directional jump impulse.

## Correction 2 plan (2026-12-29) — one-sided lift + bounds update

Sources read: `work/vise-sdk/plugins/vise-menu/src/vehicle_handling.cpp` (shipped 1.0.2.1 stance
backend) and `Bepsiii/VIStancer` `src/gta6_offsets.hpp` + `src/gta6_seh.cpp` (MIT, 1.0.2.1).

Verified contract:

- `CSuspension_SetHeight(susp, value)` @ `0x024F1DD0` writes `Susp_HeightOffset +0x48` and runs
  `RecalcLimits`. Positive value raises that corner (VISE menu `+120 mm = lifted`).
- `Susp_HydraulicRaise +0x4C` is a second, independent raise term (VIStancer "Air Ride").
- After changing suspension values VIStancer calls `WheelMgr_UpdateBounds(wheel_mgr, nullptr)` @
  `0x005ED160` (prologue `83 79 64 00 0F 8E 76 54`).
- Values are clamped to `[-0.45, 0.65]` (VIStancer); lower travel beyond stock needs
  `Susp_ExtraLowerTravel +0x38`, which is only needed to *slam*, not to lift.

Correction to the previous implementation:

1. **One-sided lift, not front-up/rear-down.** Raising the front suspension alone pivots the body
   about the rear axle with the rear wheels untouched; the raised wheels stay on the ground because
   the suspension extends between the chassis and the wheel. Pushing the rear down hit the droop
   limit (`fSuspensionLowerLimit`), which is exactly why the axle ends "did not go down".
   - `pitch >= 0` → front offset `tan(pitch)*halfWheelbase`, rear 0.
   - `pitch < 0` → rear offset `tan(-pitch)*halfWheelbase`, front 0.
   - `roll >= 0` → right offset `tan(roll)*halfTrack`, left 0.
   - `roll < 0` → left offset, right 0.
   - The four offsets add for diagonals; clamp to `[-0.45, 0.65]`.
2. **Write only `+0x48`** through `CSuspension_SetHeight`; do not also write `+0x4C`, otherwise the
   physical raise is counted twice (the visual total already adds `+0x4C`).
3. **Call `WheelMgr_UpdateBounds`** once per tick after the four writes, as VIStancer does.
4. Keep capture/restore of the stock `+0x48` per wheel; restore on release, exit, vehicle change,
   resolve failure and shutdown.
5. No force, no entity rotation on hold. The jump keeps its impulse and take-off direction.

Acceptance stays: on flat ground, holding L3 + direction tilts the body with all four wheels in
contact; release returns to stock; no spin; stock and non-hydraulics cars untouched.

### Review corrections applied (2026-12-29)

An independent review of Correction 2 found and this plan adopts:

- **Lever arm is the full axle distance.** With one-sided lift the pivot is the opposite axle:
  `offset = tan(angle) * 2.90 m` for pitch and `tan(angle) * 1.54 m` for roll. The previous
  half-wheelbase/half-track constants made the attitude half of what the user had already accepted.
- **Do not write `+0x4C`.** `+0x48` and `+0x4C` are additive physical terms; `+0x4C` is also owned by
  the engine's 60 Hz controller. Writing both doubles the lift. The visual total still reads the
  live `+0x4C`, which is correct because it is part of the wheel offset.
- **`WheelMgr_UpdateBounds` only when a value actually changed** (>1.5 mm), RVA `0x005ED160`,
  prologue `83 79 64 00 0F 8E 76 54`, executable-page check and RVA bound, as VIStancer does.
- **Joint clamp.** Compute the four corner offsets, then scale all four by
  `min(1, 0.65 / max_corner)` so a diagonal keeps its requested plane instead of clipping one corner.
- **Guards:** refuse to write while `CVehicleECS_C32+0x10` bit 0 (native lowered mode) is set;
  reject non-finite event numbers; bind on `vehicle + c32 + model hash`, not just the vehicle;
  verify unique wheel/runtime pointers; restore only after re-resolving the stored handle, and only
  when the live height is still ours (`height_known`), otherwise drop the binding untouched.
- **No idle churn:** when inactive and unbound, return before resolving; write only when the live
  `+0x48` differs from the target by more than 1.5 mm.

### Runtime result and tuning (2026-12-29, live session)

The live `vise.log` proved the mechanism: `hold off=0.648,0.648,0,0 live=0.647,0.647,0,0`
(front), `off=0,0.344,0,0.344` (right side), `off=0,0,0.648,0.648` (rear), and a scaled diagonal
`0.425,0.650,0,0.225`; `live` tracked `off` within 1 mm, so the engine accepted the height offsets
without clamp, and the hold used no entity rotation or force.

Two problems showed up in the screenshots and profiler:

1. 0.65 m of travel is far more than a lowrider lift and leaves the wheels visually detached from
   the arches. Cap the per-corner lift at 0.30 m.
2. `perf hitch ... top workshop-hydraulics 30-128 ms`. The plugin was re-writing physics and the
   visual matrix every frame, even when the value had converged, and calling
   `WheelMgr_UpdateBounds` on each write. Now it writes physics+visual only when the target moved
   by >4 mm, re-enforces physics alone only on >20 mm engine drift, skips the visual setter for a
   pure re-enforcement, and calls `UpdateBounds` only when a write happened. Region checks are
   cached instead of calling `VirtualQuery` on every read.

## Jump regression RCA (2026-12-29)

Good state (16:36): L3 jumped **immediately** with `JUMP_IMPULSE_MPS = 5.0` / cap `6.0`; no slam.

What changed and what broke the jump:

1. 16:51 added the 2 mm physics re-enforcement (to stop the hold vibrating), the L3 double-tap slam, and a
   **0.32 s deferred L3 jump**. The deferral applied while driving: the first tap looked unresponsive,
   the player tapped again, and the second tap within 0.28 s toggled `slam_on` and cancelled the jump.
2. With `slam_on`, the next jump left a loaded/compressed suspension, which is the violent launch and
   the flipped/roofed car in the screenshots.
3. 17:03 added `IS_VEHICLE_ON_ALL_WHEELS` gating (correct: no suspension writes in the air) but also
   lowered the impulse to 3.0/4.0, which made the jump feel worse rather than fixing the input.

Fix: the double-tap/slam path is now gated to `ENTITY::GET_ENTITY_SPEED < 0.5 m/s` (parked). While
moving, L3 jumps immediately with the original 5.0/6.0 impulse and no deferral. The parked single tap
still jumps after 0.32 s, and a parked double tap toggles slam. Airborne suspension writes stay
disabled.
