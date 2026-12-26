# Native engine audio

## Try an import

Import the vehicle archive, then open **Tune Car → Audio**. The player reads the vehicle's original mono PCM samples. Select a waveform's play button, click along the active waveform to seek, or enable Loop. Only one clip plays at a time. The in-game sound depends on engine speed, load and the game's mix.

Reimport archives whose sound banks were discarded by older Workshop versions. For imports that already list an AWC, rebuild and reinstall as usual. Restart the game after changing the installed audio. Workshop uses native game audio with no script or second playback layer.

## Requirements

The 1.0.2.1 game archives and a matching pre-registered Workshop audio bank are required for installation. The registration is local reference data. To provision a new development machine from the supplied registration ZIP or its verified `sounds_common.dat166.rel`, run this once in PowerShell from the repository root.

```powershell
python tools/provision_engine_bank.py "$HOME/Downloads/GT500-audio-findings.zip" "$env:LOCALAPPDATA/local.rageconv.workshop/references/1.0.2.1"
```

The command verifies the supplied table and copies only its two name sections and registered pack name. The pack name is fixed by that reference. It is shared across vehicle models. No GT500 model ID is required for a vehicle to use the bank. Workshop locates the game archive from Settings. For direct CLI installation, also set `RAGECONV_AUDIO_ARCHIVE` to the full path to the game's `audio.rpf`.

## Scope

- Workshop picks the player bank by the selected model's `audioNameHash`, falling back to the model name. It keeps matching NPC and routing files as source data. Native conversion currently uses the six engine and exhaust idle, acceleration and deceleration recordings from the player bank and their grain metadata. It does not convert separate NPC, startup, shutdown or horn sounds.
- Unsupported recordings or missing registration keep donor audio on new builds. Preview can play readable clips even if a complete engine cannot be installed.
- Distinct banks share one 5,388,432-byte slot. Identical inputs share tracks. Removing a car regenerates the remaining routes. An over-capacity combination or modified managed file stops publication and leaves the previous installation intact. The verified configuration raises the streaming buffer budget by approximately 76 MiB while custom engines are installed.
- Native audio targets the current Workshop installation. Rebuild from original archives when moving a collection to another installation.

## Verify

With `RAGECONV_AUDIO_ARCHIVE` set and `WORKSHOP_ENGINE_FIXTURE` pointing to a compatible player AWC, run the focused tests from the repository root.

```powershell
cargo test --release --locked -p rageconv --bin rageconv package::native_audio -- --include-ignored --test-threads=1
```

`rageconv workshop audio <import-folder>` returns clip metadata. Append a clip ID such as `engine_idle` for a binary WAV on stdout.
