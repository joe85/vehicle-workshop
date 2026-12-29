# Spec Delta

## Purpose

Lets converted lowrider vehicles articulate their suspension like GTA V hydraulics, raising one
axle or side at a time while every wheel stays on the ground.

## ADDED Requirements

### Requirement: Only flagged lowrider models are controlled

The Workshop SHALL install the hydraulics controller only for vehicles detected with the source
`FLAG_HAS_LOWRIDER_HYDRAULICS`, leaving stock and non-hydraulics cars untouched.

#### Scenario: Stock Impala

- **WHEN** the player enters the stock `impalass2`
- **THEN** no hydraulics event is emitted and the suspension is unchanged

### Requirement: Holding a direction raises only that side

While the player holds L3 and a direction, the system SHALL raise the requested corner group by
extending its suspension and SHALL leave the opposite corner group at stock ride height.

#### Scenario: Front raised

- **WHEN** the player holds L3 + forward
- **THEN** both front wheels extend and the body pitches nose-up, with the rear wheels and body at
  stock height

#### Scenario: Right side raised

- **WHEN** the player holds L3 + right
- **THEN** both right wheels extend and the body rolls right-side-up, with the left side at stock

#### Scenario: Diagonal

- **WHEN** the player holds L3 + forward + right
- **THEN** the front-right corner rises, the other three corners stay at stock, and the requested
  pitch/roll plane is preserved

### Requirement: Releasing restores stock ride height

The system SHALL restore every captured stock suspension height on release, exit, vehicle change,
native-lowered mode and plugin shutdown.

#### Scenario: Release

- **WHEN** the player releases L3
- **THEN** the four suspension heights return to their captured stock values

### Requirement: No suspension writes while airborne

The system SHALL NOT write suspension heights while the vehicle is not on all wheels.

#### Scenario: Jump

- **WHEN** the vehicle leaves the ground
- **THEN** the plugin stops writing and resumes only after the vehicle is back on all wheels

### Requirement: Jump input is unchanged

A single L3 tap SHALL jump on the next controller tick with the original 5.0 m/s impulse and
6.0 m/s cap; `PageUp`/`PageDown` SHALL keep their directional jump.

#### Scenario: Single L3 tap

- **WHEN** the player taps L3 while on wheels and outside cooldown
- **THEN** the vehicle jumps on the next controller tick, with no multi-tick delay

#### Scenario: Directional jump does not roll the body

- **WHEN** the player jumps while a direction is held
- **THEN** the suspension is restored to stock before the impulse, so the vehicle does not
  roll/kickflip

#### Scenario: Holding L3 does not repeat the jump

- **WHEN** the player holds L3 down
- **THEN** exactly one jump is triggered on the rising edge, and the hold continues without further
  jumps

### Requirement: Double-tap toggles whole-car slam

A second L3 tap within 0.28 s of the first SHALL toggle a -0.12 m whole-car ride height without
changing the first tap's jump behaviour.

#### Scenario: Slam on and off

- **WHEN** the player taps L3 twice within 0.28 s
- **THEN** the whole car lowers 0.12 m; repeating the gesture returns it to stock

### Requirement: Safe memory access

The plugin SHALL verify the five 1.0.2.1 prologues before calling game functions, wrap raw memory
access in SEH, and refuse to write through stale wheel pointers.

#### Scenario: Different game build

- **WHEN** the target image does not match the 1.0.2.1 prologues
- **THEN** the plugin reports `suspension backend unavailable` and applies nothing

### Requirement: Steady hold does not lower frame rate

The system SHALL skip the visual setter and `WheelMgr_UpdateBounds` while the target is unchanged,
and re-enforce physics only on measurable drift.

#### Scenario: Holding front for several seconds

- **WHEN** the player holds a direction after the blend settles
- **THEN** the frame rate stays at the pre-hydraulics level and no per-frame hitch is logged
