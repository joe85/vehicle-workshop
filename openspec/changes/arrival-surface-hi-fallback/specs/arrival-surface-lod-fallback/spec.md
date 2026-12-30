# Spec Delta

## Purpose

Keeps custom arrival effects for vehicles whose base LOD is too sparse to sample a surface.

## ADDED Requirements

### Requirement: High-detail fallback for arrival surfaces

When sampling the base `.zft` fails to produce an arrival surface, the installer SHALL retry the
matching `_hi.zft` in the same add-on folder before using the generic transporter beam.

#### Scenario: Sparse base LOD

- **WHEN** the base `vigero_gta5.zft` yields insufficient surface points
- **THEN** the installer samples `vigero_gta5_hi.zft` and builds the custom arrival effect

### Requirement: Base LOD remains preferred

When the base `.zft` produces a valid surface, the installer SHALL NOT read the high-detail file.

#### Scenario: Normal car

- **WHEN** the base LOD provides at least three surface points
- **THEN** the arrival effect is built from the base LOD as before

### Requirement: Generic beam when both LODs fail

If the high-detail retry also fails, the installer SHALL keep the existing warning and generic
transporter beam and SHALL still install the vehicle.

#### Scenario: Both LODs unusable

- **WHEN** neither the base nor `_hi` produces a surface
- **THEN** the vehicle installs with the generic beam and the existing warning
