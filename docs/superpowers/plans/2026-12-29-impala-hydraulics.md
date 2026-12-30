# Impala Lowrider Hydraulics Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make converted lowriders with `FLAG_HAS_LOWRIDER_HYDRAULICS` bounce on their wheels and jump in GTA VI through VISE, starting with the 1964 Impala SS lowrider.

**Architecture:** Detect the source hydraulics flag during conversion and record it in the package. Install a generated VISE Luau controller only for those models. The controller applies vertical impulses on input and plays a generated suspension clip on the vehicle's `bodyshell` bone. The stock Impala and all other cars keep their current behavior.

**Tech Stack:** Rust (rageconv package/convert), VISE Luau (`vise.native.call`, `vise.input`), RSC8 `.zcd` clip writer, Tauri installer.

**Spec:** `docs/superpowers/specs/2026-12-29-impala-hydraulics-design.md`

## Global Constraints

- Only models whose `vehicles.meta` has `FLAG_HAS_LOWRIDER_HYDRAULICS` get the feature. `impalass2` (stock) must stay unchanged.
- Do not change the converter's donor-suspension policy or carry GTA V suspension values.
- Generated scripts must pass `python work/vise-sdk/scripts/validate-luau-scripts.py <file> --strict --check` and stay under VISE's 256 KiB script limit.
- Script model maps are rendered through `shared/vehicle_scripts.rs::render`; never interpolate raw names.
- Install and remove the controller like the pop-up controller: write it into the package stage, record a SHA-256 in the package report, and include it in the install cleanup list.
- No new crate dependencies. No game assets shipped. Windows x64, GTA VI 1.0.2.1, VISE with `vise-vfs` and `vise-luau`.
- Never register the test car as the player's own vehicle.

## File Structure

- `crates/rageconv/src/package/hydraulics.rs` — capability detection and the generated clip's motion model.
- `crates/rageconv/src/package/clip.rs` — generic RSC8 `.zcd` writer moved from `roof/zcd.rs`; one clip per dictionary.
- `crates/rageconv/src/package/vehicle.rs` — write `hydraulics = true` in `rvr-package.ini` and the generated `.zcd` into the add-on.
- `crates/rageconv/src/package/install.rs` — install/remove the controller for packages with the feature.
- `shared/hydraulics.rs` — Luau template loader and validated model map.
- `shared/hydraulics.luau` — runtime controller: input, impulses, clip playback, cleanup.
- `shared/vehicle_scripts.rs` — include the new module beside `popups`.

## Review Focus

- Stock `impalass2` or any other car never receives the controller, even when installed in the same fleet.
- Leaving the car, dying, or opening the pause menu stops playback and never leaves a frozen pose.
- A jump at speed or against a curb must not flip or launch the car uncontrollably; ground and cooldown checks gate every impulse.
- If vehicle clip playback fails in the game, the script logs once and the jump still works; it must not crash or spam.
- Rebuilding or uninstalling updates/removes `vehicle-workshop-hydraulics.luau` exactly like `vehicle-workshop-popups.luau`, with the SHA-256 in the report.

---

### Task 1: Detect the lowrider hydraulics flag

**Files:**
- Create: `crates/rageconv/src/package/hydraulics.rs`
- Modify: `crates/rageconv/src/package/mod.rs`
- Modify: `crates/rageconv/src/package/vehicle.rs:818` (package INI writer)
- Test: `crates/rageconv/src/package/hydraulics.rs` (`#[cfg(test)]`)

**Interfaces:**
- Consumes: `rageconv::gta5::meta_xml(&str) -> String` (already used by `vehicle::build`).
- Produces: `pub(super) fn detect(source: &Path, base: &str) -> Result<bool>`.

- [ ] **Step 1: Write the failing test**

```rust
#[test]
fn only_the_lowrider_flag_enables_hydraulics() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("vehicles.meta"),
        "<root><Item><modelName>impalass</modelName>\
         <flags>FLAG_HAS_LOWRIDER_HYDRAULICS FLAG_POOR_CAR</flags></Item>\
         <Item><modelName>impalass2</modelName><flags>FLAG_POOR_CAR</flags></Item></root>",
    )
    .unwrap();
    assert!(detect(dir.path(), "impalass").unwrap());
    assert!(!detect(dir.path(), "impalass2").unwrap());
    assert!(!detect(dir.path(), "missing").unwrap());
}
```

- [ ] **Step 2: Run the test and confirm it fails**

Run: `cargo test -p rageconv --bin rageconv package::hydraulics::tests::only_the_lowrider_flag_enables_hydraulics`
Expected: FAIL with an unresolved `detect`.

- [ ] **Step 3: Implement `detect` in `crates/rageconv/src/package/hydraulics.rs`**

Parse `vehicles.meta` with `roxmltree` (same pattern as `vehicle::select`), find the `Item` whose `modelName` equals `base` case-insensitively, split its `flags` text on whitespace, and return whether it contains `FLAG_HAS_LOWRIDER_HYDRAULICS`. A missing or unreadable `vehicles.meta` returns `Ok(false)`.

Add `mod hydraulics;` to `crates/rageconv/src/package/mod.rs`.

- [ ] **Step 4: Run the test and confirm it passes**

Run: `cargo test -p rageconv --bin rageconv package::hydraulics::tests::only_the_lowrider_flag_enables_hydraulics`
Expected: PASS.

- [ ] **Step 5: Write the INI feature**

In `vehicle::build`, next to the `popup`/`roof` INI lines, add:

```rust
if hydraulics::detect(source, base)? {
    ini.push_str("hydraulics = true\n");
}
```

- [ ] **Step 6: Commit**

```bash
git add crates/rageconv/src/package/hydraulics.rs crates/rageconv/src/package/mod.rs crates/rageconv/src/package/vehicle.rs
git commit -m "feat: detect lowrider hydraulics in converted vehicles"
```

---

### Task 2: Install a hydraulics controller script

**Files:**
- Create: `shared/hydraulics.rs`
- Create: `shared/hydraulics.luau`
- Modify: `shared/vehicle_scripts.rs`
- Modify: `crates/rageconv/src/package/install.rs:340-390` (script staging) and `:670-685` (cleanup hash list)
- Test: `shared/hydraulics.rs` (`#[cfg(test)]`)

**Interfaces:**
- Consumes: `shared/vehicle_scripts.rs::render(source, names) -> io::Result<String>` (private to the shared module).
- Produces: `pub const SCRIPT: &str = "vehicle-workshop-hydraulics.luau";`; `pub fn controller(models: &[&str]) -> std::io::Result<String>`; script template marker `-- WORKSHOP_MODELS`.

- [ ] **Step 1: Write the failing test**

```rust
#[test]
fn only_registered_models_enter_the_controller() {
    let script = controller(&["impalass_gta5"]).unwrap();
    assert!(script.contains("[vise.mm3_64(\"impalass_gta5\")] = true,"));
    assert!(controller(&["x\")\n--_gta5"]).is_err());
}
```

- [ ] **Step 2: Run it and confirm it fails**

Run: `cargo test -p rageconv --bin rageconv hydraulics::only_registered_models`
Expected: FAIL (module/function missing).

- [ ] **Step 3: Create `shared/hydraulics.rs` and the template**

`shared/hydraulics.rs` mirrors `shared/popups.rs`:

```rust
pub const SCRIPT: &str = "vehicle-workshop-hydraulics.luau";
pub const SOURCE: &str = include_str!("hydraulics.luau");
pub fn controller(models: &[&str]) -> std::io::Result<String> {
    super::render(SOURCE, models.iter().map(|&n| (n, true)))
}
```

Add to `shared/vehicle_scripts.rs`:

```rust
#[path = "hydraulics.rs"]
pub mod hydraulics;
```

`shared/hydraulics.luau` starts with the same model map shape as `popups.luau` (`-- WORKSHOP_MODELS` marker) and a stub tick that only reads the player's vehicle and model hash. Jump/bounce behavior arrives in later tasks.

- [ ] **Step 4: Run the test and confirm it passes**

Run: `cargo test -p rageconv --bin rageconv hydraulics::only_registered_models`
Expected: PASS.

- [ ] **Step 5: Write and clean up the script in the package stage**

In `install.rs` where pop-ups are collected, add a `hydraulics_models: Vec<&str>` and push `n.as_str()` when `option("hydraulics", "true")`. After the pop-up script block, render `hydraulics::controller(&hydraulics_models)`, write it to `stage.join(hydraulics::SCRIPT)`, and set `report["hydraulics_script_sha256"]`.

Add `(hydraulics::SCRIPT, "hydraulics_script_sha256")` to the cleanup/hash list used by pop-ups.

- [ ] **Step 6: Run the install tests**

Run: `cargo test -p rageconv --bin rageconv package::install`
Expected: PASS, including the existing pop-up script lifecycle tests.

- [ ] **Step 7: Commit**

```bash
git add shared/hydraulics.rs shared/hydraulics.luau shared/vehicle_scripts.rs crates/rageconv/src/package/install.rs
git commit -m "feat: install a hydraulics controller for flagged lowriders"
```

---

### Task 3: Jump on input

**Files:**
- Modify: `shared/hydraulics.luau`
- Test: static validation plus in-game smoke

**Interfaces:**
- Consumes: model map from Task 2; VISE `vise.input.is_down`, `vise.input.just_pressed`, `vise.input.pad_is_down`, `vise.input.pad_just_pressed`, `vise.native.call`, `vise.on_tick`, `vise.log`.
- Produces: constants `JUMP_IMPULSE_MPS = 11.5`, `JUMP_COOLDOWN_S = 0.6`, `KEY = "LCTRL"`, `PAD = "L3"`.

- [ ] **Step 1: Implement the driver-vehicle gate**

Copy the pattern from `shared/popups.luau::driverCar`: player ped, `PED::IS_PED_IN_ANY_VEHICLE`, `PED::GET_VEHICLE_PED_IS_USING`, driver seat check, and `ENTITY::GET_ENTITY_MODEL` compared against the generated model map. If no supported car, return without touching anything.

- [ ] **Step 2: Implement the jump**

On `just_pressed(KEY)` or `pad_just_pressed(PAD)` with cooldown expired:

- require `VEHICLE::IS_VEHICLE_ON_ALL_WHEELS` (`"h->b"`);
- read `ENTITY::GET_ENTITY_SPEED_VECTOR` (`"h,b->v3"`, second arg `false`);
- call `ENTITY::SET_ENTITY_VELOCITY` (`"h,v3->"`) with the same x/y and `max(vz + 11.5, 11.5)`;
- set the cooldown to 0.6 s and log `hydraulics: jump`.

All native calls wrapped in `pcall`; any failure logs once and does not error the tick.

- [ ] **Step 3: Validate statically**

Render a sample script with `impalass_gta5` (a small Rust invocation or the existing controller test), save it under `work/hydraulics-check.luau`, and run:

`python work/vise-sdk/scripts/validate-luau-scripts.py work/hydraulics-check.luau --strict --check`

Expected: exit 0, no diagnostics. If `LCTRL` is rejected, use the validator's accepted name for left control.

- [ ] **Step 4: Install and smoke-test in game**

Install the lowrider in Vodka Continued, spawn it, and press/hold the key on clear ground.
Expected: the car jumps ~1 m, lands upright, and cannot retrigger before 0.6 s. Exiting the car and pressing the key does nothing.

- [ ] **Step 5: Commit**

```bash
git add shared/hydraulics.luau
git commit -m "feat: jump supported lowriders on input"
```

**Milestone A: the jump ships now.** Bounce follows, and is independent of this task.

---

### Task 4: Generate the suspension bounce clip

**Files:**
- Create: `crates/rageconv/src/package/clip.rs` (moved from `package/roof/zcd.rs`)
- Modify: `crates/rageconv/src/package/roof.rs` (import `super::clip::{Motion, Track, encode}`; pass `"roof"`)
- Modify: `crates/rageconv/src/package/roof/popup.rs` (pass `"roof"`)
- Modify: `crates/rageconv/src/package/hydraulics.rs` (add `bounce`)
- Modify: `crates/rageconv/src/package/vehicle.rs` (write the `.zcd` via the existing `write` closure)
- Test: `crates/rageconv/src/package/clip.rs` and `package/hydraulics.rs`

**Interfaces:**
- Consumes: `rig: &HashMap<String, (u32, String)>` from `vehicle::build`; `HashMap` key is the VI joint name, `.0` is the joint name hash.
- Produces: `pub(super) fn encode(dict: &str, clip: &str, motion: Motion) -> Result<Vec<u8>>`; `pub(super) fn bounce(dict: &str, rig: &HashMap<String, (u32, String)>) -> Result<Vec<u8>>`.

- [ ] **Step 1: Move the writer and generalize the clip name**

Move `roof/zcd.rs` to `package/clip.rs`; move `Key`, `Track`, `Motion` from `roof.rs` into it as `pub(super)`. Change `encode(dict, motion)` to `encode(dict, clip, motion)` and replace the hard-coded `"roof"` anim/clip hashes with `clip`. Update all callers to pass `"roof"`.

- [ ] **Step 2: Run the roof tests**

Run: `cargo test -p rageconv --bin rageconv package::roof`
Expected: PASS, proving the generalization changed no roof bytes.

- [ ] **Step 3: Write the failing bounce test**

In `package/hydraulics.rs`:

```rust
#[test]
fn bounce_targets_the_converted_bodyshell() {
    let rig = HashMap::from([("bodyshell".to_string(), (0xABCD_1234, "chassis".to_string()))]);
    let bytes = bounce("va_impalass_gta5_hydraulics", &rig).unwrap();
    assert!(!bytes.is_empty());
    assert!(bytes.windows(4).any(|w| u32::from_le_bytes(w.try_into().unwrap()) == 0xABCD_1234));
}
```

- [ ] **Step 4: Run it and confirm it fails**

Run: `cargo test -p rageconv --bin rageconv package::hydraulics::tests::bounce_targets_the_converted_bodyshell`
Expected: FAIL (missing `bounce`).

- [ ] **Step 5: Implement `bounce`**

Look up `bodyshell` in `rig`; error if absent. Build a 13-frame (30 fps, 0.4 s) translation track with `keys[i] = [0, 0, 0.06 * sin(2πi/12), 0]`, `rotation = false`, `bone = rig["bodyshell"].0`. Return `encode(dict, "hydraulics", Motion { duration: 12.0/30.0, tracks })`.

- [ ] **Step 6: Run the test and confirm it passes**

Run: `cargo test -p rageconv --bin rageconv package::hydraulics::tests::bounce_targets_the_converted_bodyshell`
Expected: PASS.

- [ ] **Step 7: Write the clip into the package**

In `vehicle::build`, after `rig` is resolved and before the INI is written, when `hydraulics::detect(source, base)?` and `rig` contains `bodyshell`, call `write(format!("va_{name}_hydraulics.zcd"), hydraulics::bounce(&format!("va_{name}_hydraulics"), &rig)?)`.

- [ ] **Step 8: Verify the package contains the clip**

Run the existing package tests plus `cargo test -p rageconv --bin rageconv package::vehicle`.
Expected: PASS; the write closure records `va_<name>_hydraulics.zcd` in the INI file hashes.

- [ ] **Step 9: Commit**

```bash
git add crates/rageconv/src/package/clip.rs crates/rageconv/src/package/roof.rs crates/rageconv/src/package/roof/popup.rs crates/rageconv/src/package/hydraulics.rs crates/rageconv/src/package/vehicle.rs
git commit -m "feat: generate a bodyshell bounce clip for hydraulics cars"
```

---

### Task 5: Play the bounce from the controller

**Files:**
- Modify: `shared/hydraulics.luau`
- Test: static validation plus in-game

**Interfaces:**
- Consumes: `.zcd` dictionary `va_<model>_hydraulics`, clip `hydraulics`; natives `STREAMING::REQUEST_ANIM_DICT` (`"u32->"`), `STREAMING::HAS_ANIM_DICT_LOADED` (`"u32->b"`), `TASK::PLAY_ENTITY_SCRIPTED_ANIM` (`"h,buf->"`), `ENTITY::STOP_ENTITY_ANIM` (`"h,u32,u32,f32->"`), `ENTITY::IS_ENTITY_PLAYING_ANIM`.
- Produces: `playBounce(car)`, `stopBounce(car)` local functions; holds while the key/pad is held; cleans up on exit.

- [ ] **Step 1: Implement the params buffer**

Build a 0x90-byte `buffer` with: dict hash at `+0x08`, clip hash at `+0x0C`, `playbackRate` 1.0 at `+0x14`, `weight` 1.0 at `+0x18`, blend in/out 0.1 at `+0x20/+0x24`, `durationMs = -1` at `+0x28`, `blendInOverride = -1.0` at `+0x50`. Dict/clip hashes come from `vise.joaat("va_<model>_hydraulics")` and `vise.joaat("hydraulics")`.

- [ ] **Step 2: Gate on the dictionary**

Each tick, call `REQUEST_ANIM_DICT(dict_hash)`; only play once `HAS_ANIM_DICT_LOADED` returns true. If it never loads, log `hydraulics: clip unavailable` once and continue with jump only.

- [ ] **Step 3: Hold and stop**

Play once when the key/pad goes down. While it is held, re-play only when
`ENTITY::IS_ENTITY_PLAYING_ANIM(car, dictHash, clipHash, 1)` returns false, so the loop is not
restarted every tick. On release, or when leaving the car, call
`STOP_ENTITY_ANIM(car, dictHash, clipHash, 0.15)` if a bounce was active. Never leave the car
without a stop call when a bounce was active.

- [ ] **Step 4: Validate statically**

Render a sample and run `python work/vise-sdk/scripts/validate-luau-scripts.py work/hydraulics-check.luau --strict --check`.
Expected: exit 0.

- [ ] **Step 5: In-game spike (decision gate)**

Install and test: hold the key while stationary; expected body bounce on the wheels. Then release, exit the car, pause, and die; expected no stuck pose. If the vehicle refuses the clip (no motion, log errors, or a crash), stop and record the SDK/diagnostic output; do not build a C++ fallback in this plan.

- [ ] **Step 6: Commit**

```bash
git add shared/hydraulics.luau
git commit -m "feat: play the hydraulics bounce while held"
```

**Milestone B: bounce + jump ship together.**

---

### Task 6: Regression and install lifecycle

**Files:**
- Modify: `crates/rageconv/src/package/install.rs` tests
- Modify: `crates/rageconv/src/package/hydraulics.rs` tests
- Test: `cargo test -p rageconv --bin rageconv package`

**Interfaces:**
- Consumes: Tasks 1-5.
- Produces: no new API.

- [ ] **Step 1: Add the stock-exclusion test**

In `package/hydraulics.rs`, assert a `vehicles.meta` with only `impalass2` produces `detect == false` and no `hydraulics = true` line in a built package INI. Use the existing package test fixtures where possible; if the fixture cannot build, assert the INI helper directly.

- [ ] **Step 2: Add the install/rebuild lifecycle test**

Extend the existing pop-up script lifecycle test: a package INI with `hydraulics = true` writes `vehicle-workshop-hydraulics.luau`, records `hydraulics_script_sha256`, and a package without the line does not. Rebuilding with a changed model list replaces the script.

- [ ] **Step 3: Run the full package tests**

Run: `cargo test -p rageconv --bin rageconv package`
Expected: PASS.

- [ ] **Step 4: In-game regression matrix**

Install the lowrider and the stock Impala in the same runner.

- Lowrider: jump and bounce only in that car; controls stop on exit.
- Stock Impala: no reaction to the hydraulics key.
- One unrelated car: no reaction.
- Rebuild the lowrider with the app; controls still work.
- Uninstall the lowrider; `vehicle-workshop-hydraulics.luau` is removed or stops listing the model.

- [ ] **Step 5: Capture evidence**

Use `tools/showroom` for stills and a short screen recording for motion. Record the exact build stamp and the script hash.

- [ ] **Step 6: Commit**

```bash
git add crates/rageconv/src/package/install.rs crates/rageconv/src/package/hydraulics.rs
git commit -m "test: cover hydraulics detection and install lifecycle"
```

---

## Deferred experiment (not required)

Try the native data route on a scratch install: preserve `FLAG_HAS_LOWRIDER_HYDRAULICS`, the `VMT_WHEELS_REAR_OR_HYDRAULICS` stat mods, and the `IMPALASS` handling flag/travel for this model only, then test whether GTA VI's own input bounces it. Success replaces the script bounce; failure discards the experiment. This is not part of the tasks above.
