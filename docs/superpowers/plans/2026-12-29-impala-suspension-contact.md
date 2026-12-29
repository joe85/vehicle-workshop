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
