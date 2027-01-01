# Compare Workshop materials across converter builds

The `workshop_fleet` integration test can run the previous converter and the
current source build on identical copies of each import. Each build prepares
a package in its own temporary directory. The test leaves the Workshop cache,
imported files and game installation alone.

## Run a comparison

Save a known-good converter outside Cargo's target directory before rebuilding.
Run these commands from the repository root in PowerShell. Adjust the baseline
path, reference version and import folder names for your installation.

```powershell
$app = Join-Path $env:LOCALAPPDATA 'local.rageconv.workshop'
$env:WORKSHOP_IMPORTS = Join-Path $app 'imports'
$env:WORKSHOP_REFERENCE_DIR = Join-Path $app 'references/1.0.2.1'
$env:WORKSHOP_BASELINE_EXE = (Get-Item './work/baseline/rageconv.exe').FullName
$env:WORKSHOP_FIXTURES = 'firebird willysmb marauder bell47'
$env:WORKSHOP_EXPECTED_CHANGES = 'firebird'
cargo test --release --locked --test workshop_fleet -- --ignored --nocapture
```

Use import folder names without the `_gta5` suffix. Set `WORKSHOP_FIXTURES`
to `*` to rebuild every import twice. Leave `WORKSHOP_EXPECTED_CHANGES` unset
when the output should stay identical. Otherwise, supply space-separated
names. The test fails on unexpected changes and on expected changes that
didn't occur. It also rejects expected vehicles outside the selected set.
If a converter exits with an error, the test still runs the other build and
continues with the next vehicle. It lists failed imports separately and fails
the run even if both builds rejected the same vehicle.

## Read the results

The test reports changes to the mapping from high, middle and base slots to
body files. It compares material rows by shader ID once per physical model.
It reports added or removed shaders, changed fields and before/after texture
bindings. It ignores report notes and package cache stamps. When rows match,
it checks the model bytes to catch changes such as new pixels under an existing
texture name. Geometry can also change those bytes.

An expected change applies to a whole vehicle. Review the reported shaders
even when the check passes. This test checks converted files. Gallery renders
and in-game appearance still need visual review.

To return to the original single-build fixture checks in this shell, clear
the comparison settings and fixture selection.

```powershell
$env:WORKSHOP_BASELINE_EXE = $null
$env:WORKSHOP_EXPECTED_CHANGES = $null
$env:WORKSHOP_FIXTURES = $null
```

Run `cargo test --test workshop_fleet` without `--ignored` to exercise the
comparison logic on synthetic data without local imports or game references.

## Shared detail levels

Workshop stores three distance references even when an asset uses fewer files.
For example, `body_lods = ["hi","hi","base"]` in `rvr-package.ini` means the
first two slots use the high body and the last uses the unsuffixed body.
When all three match, Workshop converts the high body once and writes only
the unsuffixed `<model>.zft`, which the game needs to register the vehicle.
All three slots then use `body_lods = ["base","base","base"]`.
Each rim and tyre can have its own `lods` array in `rvr-wheels.txt`. Packages
without a mapping use three separate files. Rebuild to apply sharing to an
existing vehicle.

The converter resolves fallback meshes before creating conversion jobs. A
base YFT can contain multiple authored meshes. Workshop also keeps a separate
middle file when it combines a finer near mesh with a reduced far mesh.
Shared bodies use the chosen model's materials at every mapped distance.
Check the transitions and lights in game when reviewing a changed mapping.
