# Impala hydraulics — physics/plugin addendum

Date: 2026-12-29
Status: implementation complete, in-game selection pending

## What was added

The float `L3 + analog` now has three selectable hold modes, cycled with **R3** at runtime (the
active mode is logged as `hydraulics: mode rotation|force|clip`). Jump controls are unchanged:
L3 tap = four-wheel jump; L3 + analog = directional pitch/roll; PageUp/PageDown = keyboard
front/rear jump.

1. **rotation** (default) — `SET_ENTITY_ROTATION` each tick, blending current pitch/roll toward the
   held target. Holds the attitude after the jump; kinematic, no suspension travel.
2. **force** — `APPLY_FORCE_TO_ENTITY` at opposing front/rear and left/right offsets each tick
   (`HOLD_FORCE = 4000`). Lets the game physics/suspension react; needs in-game tuning.
3. **clip** — a regenerated `.zcd` pose: `chassis` translates up while `wheel_*`/`hub_*`
   counter-translate down by the same amount, so the body rises without separating parts. Played at
   phase 0.25 (raise) or 0.75 (lower) with rate 0 and stopped on release. This replaces the earlier
   multi-bone clip that distorted bodywork.

## Findings that change the plan

- GTA VI has no script native to set suspension ride height. `CVehicleECS_C32` (wheels/suspension)
  exposes only getters (`_ANIMSCRIPT_GET_SUSPENSION_COMPRESSION`, wheel radius), so a C++ plugin
  would have to reverse and write unknown ECS fields. That is not a guaranteed path and is deferred
  until the three modes are compared in game.
- The native data route (V `FLAG_HAS_LOWRIDER_HYDRAULICS`, stat mods, handling flag/travel) remains
  unproven in VI; the converter still keeps donor suspension for stability.

## In-game evidence collected

A 1.0.2.1 session log (temporary test save) shows the subplugin loading and the generated clip
registering with the streaming store:

```
[workshop-hydraulics] ready, hold events via workshop:hydraulics
loaded plugin 'workshop-hydraulics.asi'
[vise-vfs] [stream:registered_addon] ...\va_impalass_gta5_hydraulics.zcd (... rsc=1)
```

This proves the plugin ABI and the clip registration; it does not prove the hold behavior. The
behavioral A/B needs a live session and was aborted when the automated launch created a new save.

## Decision

**Rotation is the default.** It uses the same `SET_ENTITY_ROTATION` path that the directional jump
already exercised in game, and the C++ subplugin applies it when the handshake succeeds; the Luau
fallback covers a missing plugin.

This was confirmed in the user's live session: `rotation` held the front end raised without
deformation and is the only mode kept. Force and Clip were removed at the user's request; the clip
pipeline (`.zcd`, global addon copy and menu row) was deleted because the custom dictionary never
loaded (`hydraulics: clip unavailable`). There is no mode selector anymore: the script always uses
rotation, and the C++ subplugin applies it through the event handshake.


## Final evidence (2026-12-29)

- `cargo test -p rageconv --bin rageconv hydraulics::` → 4 passed.
- `cargo test -p rageconv --bin rageconv package` → 116 passed, 29 ignored.
- `ctest --test-dir target/vehicle-browser -C Release` → 4/4 passed.
- Luau strict validator on the rendered controller → 0 errors, 0 warnings.
- Live `vise.log`: `[workshop-hydraulics] ready`, plugin loaded, last selected mode `rotation`.
- In game the user confirmed rotation holds the front end raised without deformation; screenshot in
  `work/pr-assets/impala-hydraulics/rotation-hold.png`. Clip mode cannot load the custom dictionary
  (`hydraulics: clip unavailable`).

The mode rows were removed together with Force/Clip. The script no longer emits a mode selector
event; only `workshop:hydraulics` (the rotation target) and the readiness handshake remain.

## Resolution: per-wheel suspension (2026-12-29)

`SET_ENTITY_ROTATION` is rigid: it pivots the whole entity, so with the wheels already on the
ground one axle necessarily leaves the ground. That is the "flying car" screenshot, and no amount
of entity-level force fixes it. The engine's own mechanism is per-wheel suspension, and GTA VI
1.0.2.1 exposes it through `CSuspension` even though no script native exists.

Evidence, all against 1.0.2.1:

- The VISE menu stance backend (`work/vise-sdk/plugins/vise-menu/src/vehicle_handling.cpp`) resolves
  `CVehicle` -> `CVehicleECS_C32` -> four `CWheel` and calls `CSuspension_SetHeight` (RVA
  `0x024F1DD0`, writes `+0x48`, runs `RecalcLimits`) plus the wheel visual-height setter (RVA
  `0x053D5CF0`). It front/rear-tilts the body by ±120 mm with the wheels in the solver.
- VIStancer (`Bepsiii/VIStancer`, MIT) uses the same fields on 1.0.2.1 and re-enforces them every
  tick against the engine's 60 Hz air-suspension controller.

The subplugin now writes `stock_height + offset` per wheel each tick: front `+h` / rear `-h` for
pitch, right `+h` / left `-h` for roll, clamped to ±0.45 m and blended over ~0.1 s. Heights are
captured on first bind and restored on release, exit, vehicle change and plugin shutdown.
`SET_CAN_ADJUST_GROUND_CLEARANCE` was removed from the Luau: it is a ground-clearance bounds flag,
not a height setter, and it did not affect articulation.

The directional jump keeps its initial impulse and take-off rotation; that part is airborne and is
not what lifted a wheel while holding. The hold no longer rotates the entity at all.

### Direction mapping (user decision, 2026-12-29)

Forward raises the front; right raises the right side; left raises the left side.

RAGE `SET_ENTITY_ROTATION` roll is positive when the top tilts right (right side down), so the
Luau `jump()` negates the roll delta: stick right applies `-HOLD_ROLL` to the entity rotation and
`+HOLD_ROLL` to the plugin, where `+roll` lifts the right side. The hold and the jump therefore
lift the same side the player asked for.
