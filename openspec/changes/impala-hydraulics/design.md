# Design

## Context

GTA VI 1.0.2.1 has no hydraulics native and no vehicle flag equivalent to V's
`FLAG_HAS_LOWRIDER_HYDRAULICS`. The engine still owns four `CSuspension` units per vehicle. The VISE
stance backend (`work/vise-sdk/plugins/vise-menu/src/vehicle_handling.cpp`) and VIStancer (MIT) both
drive `CSuspension` on 1.0.2.1, which is the mechanism this design follows. See proposal.md - Why.

## Goals / Non-Goals

**Goals:**
- Body pitch/roll with all four wheels in the physics solver.
- Stable hold with no frame-rate cost once settled.
- Safe restore and fail-closed behaviour on an unknown game build.
- Keep the original jump feel and directional jump.

**Non-Goals:**
- Reimplementing V's hydraulic natives or stat mods.
- Moving the vehicle entity or applying forces as the hold mechanism.
- Animating suspension arms that the converted model does not have.

## Decisions

1. **`CSuspension_SetHeight` (+0x48) via RVA `0x024F1DD0`, plus the wheel visual setter at
   `0x053D5CF0`.** `+0x4C` (`Susp_HydraulicRaise`) is additive and owned by the engine's 60 Hz
   controller, so writing it would double the lift and fight the engine. This matches the shipped
   VISE stance backend, which raises corners with `+0x48` alone.
2. **One-sided lift with the full axle distance.** Raising only the requested axle/side pivots the
   body about the opposite axle, so `offset = tan(angle) * wheelbase` (2.90 m) and
   `tan(angle) * track` (1.54 m). Lowering the opposite side needs droop travel the stock car does
   not have and was the reason the axle ends "did not go down".
3. **Cap the per-corner lift at 0.30 m and scale all four corners together for diagonals.** 0.65 m
   left the wheels visually detached from the arches; a uniform scale preserves the requested plane.
4. **Write suspension only when `VEHICLE::IS_VEHICLE_ON_ALL_WHEELS` is true.** In the air a height
   write becomes an impulse, which flipped the car and nearby vehicles.
5. **Gate the write paths by cost.** Physics is re-enforced at 2 mm drift; the visual matrix and
   `WheelMgr_UpdateBounds` (RVA `0x005ED160`) run only when the target moves by >4 mm. Region checks
   are cached instead of calling `VirtualQuery` on every read. This removes the 30-128 ms hitches
   while keeping the hold steady.
6. **Bind on vehicle + `CVehicleECS_C32` + model hash, and restore only after re-resolving the stored
   handle.** Wheel pointers are re-checked each tick; a rebuilt rig drops the binding without writing
   through stale pointers. A live height that is neither ours nor stock is left alone.
7. **Input: jump stays immediate; the double tap rides the jump cooldown.** The first L3 tap jumps in
   the same tick with 5.0/6.0. A second tap within 0.28 s is inside the 0.6 s cooldown, so it cannot
   jump; it toggles the slam state emitted with every hold event.
8. **Restore the suspension before the impulse.** Taking off with one side raised gives the spring an
   asymmetric load, which rolls the car (the reported kickflip). On jump input the controller emits
   `active=false` and the impulse is applied on the next tick, so the car launches from stock ride
   height. This adds one controller tick of latency, not a change to the impulse.
9. **Edge-detect L3 and throttle drift re-enforcement.** The pad reported repeat presses while L3 was
   held, producing repeated `hydraulics: jump` lines; the controller now tracks the L3 down-state and
   only jumps on a rising edge. Re-writing physics every tick also made the hold tremble and cost
   ~20 ms per bind; each wheel now waits 4 ticks between drift-only re-enforcements while target
   moves still write immediately.

## Risks / Trade-offs

- Hard-coded 1.0.2.1 RVAs → five prologue checks; the plugin disables itself on mismatch.
- The engine controller can drift `+0x48` → physics-only re-enforcement at 2 mm.
- Slam lower travel may be clamped by the rig's droop limit → clamp the target to -0.16 m; verify the
  live value in `vise.log`.
- At 0.30 m the wheels show a visible arch gap, which is inherent to a lifted suspension → the user
  accepted the current look; lower the cap only with a measured request.
- `CSuspension_SetHeight` cost is not free → if hitches return, throttle physics re-enforcement
  instead of re-enabling bounds updates.

## Migration Plan

Ship as `workshop-hydraulics.asi` plus the generated `vehicle-workshop-hydraulics.luau`. Rebuilding an
installed vehicle rewrites the controller from the embedded script; the app compares its recorded
hash, so a live script edited outside Workshop must be removed before rebuilding. Rollback is the
previous ASI plus a rebuild of the vehicle package.

## Open Questions

None that change the specification. In-game feel (slam depth, 0.30 m cap) remains a tuning parameter,
not a design change.
