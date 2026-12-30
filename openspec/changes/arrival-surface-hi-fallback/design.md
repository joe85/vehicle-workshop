# Design

## Context

`arrivals::sync` reads `<name>.zft` from the installed package and calls `surface::layers`. A sparse
base shell can produce fewer than three sampled points, which returns `Insufficient vehicle surface`
and triggers the generic beam. See proposal.md - Why.

## Goals / Non-Goals

**Goals:**
- Build custom arrival effects for the `vigero` and similar sparse-base cars.
- Avoid reading the 40 MB high LOD when the base works.

**Non-Goals:**
- Changing the surface sampler, mesh filters or the generic beam.
- Rebuilding arrival effects when the package hash is unchanged beyond this retry.

## Decisions

1. **Retry only on failure.** Keep the base LOD as the fast path. On any `surface::layers` error,
   derive `<stem>_hi.zft` beside the base, `plain` it, read it and try once. Use its meshes if
   successful; otherwise keep the original error for the warning.
2. **No hash lookup for the retry.** The package installer already verified the `_hi.zft` hash when it
   published the package; the retry only reads a plain file inside the add-on folder and never
   follows a link.
3. **Same warning text.** If both fail, the warning still names the base file and the original error,
   so the user sees the same actionable message.

## Risks / Trade-offs

- Reading the high LOD costs more time and memory once per changed vehicle. It only happens when the
  base cannot produce a surface, so normal installs are unaffected.
- A package whose `_hi` is also a sparse shell still falls back to the generic beam, as today.

## Migration Plan

Converter-only change. Re-run the install or the Workshop menu setup after rebuilding; the effects
are regenerated when the model hash is new.
