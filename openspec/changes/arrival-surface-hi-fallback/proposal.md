# Proposal

## Why

Arrival effects sample the base `.zft` to build the spawn surface. For some converted cars the base
LOD is a sparse shell (the `vigero` base is 139 KB against a 41 MB `_hi`), the sampler finds fewer
than three surface points, and the installer falls back to the generic transporter beam. The car
installs, but it loses its custom arrival effect.

## What Changes

- Sample the base `.zft` first, as today.
- If that fails, retry the matching `_hi.zft` before falling back to the generic beam.
- Keep the existing warning and generic beam when both LODs fail.

## Capabilities

### New Capabilities

- `arrival-surface-lod-fallback`: selecting the high-detail drawable when the base LOD cannot provide
  an arrival surface.

### Modified Capabilities

<!-- none -->

## Impact

- `crates/rageconv/src/package/arrivals/mod.rs`.
- No package format, plugin or UI change.
