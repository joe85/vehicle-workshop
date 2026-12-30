# vehicle-hydraulics Specification

## Purpose

Lets converted lowrider vehicles articulate their suspension like GTA V hydraulics, raising one
axle or side at a time while every wheel stays on the ground.

## Requirements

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

#### Scenario: Held PageUp raises the front

- **WHEN** the player holds `PageUp`
- **THEN** the front stays raised until the key is released

#### Scenario: Held PageDown raises the rear

- **WHEN** the player holds `PageDown`
- **THEN** the rear stays raised until the key is released

### Requirement: Releasing restores stock ride height

The system SHALL restore every captured stock suspension height on release, exit, vehicle change,
native-lowered mode and plugin shutdown.

#### Scenario: Release

- **WHEN** the player releases L3
- **THEN** the four suspension heights return to their captured stock values

### Requirement: Jump input is unchanged

A single L3 tap SHALL jump in the same tick with the original 5.0 m/s impulse and 6.0 m/s cap when
the stick is centred; with a direction held, L3 SHALL only raise. `PageUp`/`PageDown` SHALL jump on
press.

#### Scenario: Single L3 tap

- **WHEN** the player taps L3 while on wheels, outside cooldown and with the stick centred
- **THEN** the vehicle jumps in the same tick, with no added input delay

#### Scenario: Holding L3 does not repeat the jump

- **WHEN** the player holds L3 down
- **THEN** exactly one jump is triggered on the rising edge, and the hold continues without further
  jumps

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
