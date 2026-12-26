# Direct boot on 1.0.2.1

**The working path retains Story000 as the host.** Use [Launch Direct Bay 01.cmd](Launch%20Direct%20Bay%2001.cmd) in this folder. The earlier experiment removing both story packages failed. Keep all generated resources confined to this private runner.

## What changed

`build_direct.py` uses the local OpenRAGE CLI to read one program from the user's installation. On the supported build the data initializer is separate from the VM entry point. The entry passes a two-argument setup callback to `scriptbase`. The generated loose resource keeps the existing frame and returns before that callback builds its story configuration. The edit occupies 20 bytes and preserves all other instruction offsets, imports and metadata. Both the source program and the result are pinned by digest. No original archive is rewritten.

`direct.luau` takes over from the first live script ticks. It waits for an unspawned player at the origin, loads the bay, places the camera and positions the frozen player at the bay before signaling the initial spawn. That signal allowed collision streaming to finish and the screen to fade in. After five consecutive floor hits the script dismisses the loader and checks both loading flags, fade and camera status.

On the automated test run, the ground measured 35.99995 m. The player was at (-6414, 4122, 37.1), the camera was rendering, both loading flags were clear and the script iterator reported one thread. The screenshot is in `work/bootlab/Bay-01-direct.png`. A single observation cannot guarantee that no background work will ever run.

The final shortcut also removes the four shared minigame environment and terrain lists and leaves the stock startup groups in place. Its clean-profile test reached the fixed camera view with DevBridge off. The log reported 184,019 free map slots out of 187,000, leaving 2,981 in use. That launch took roughly 80 seconds including shader loading. This remains a reduced session within Americas. No vehicle spawner or photo capture is included.

## Earlier tests without a Story000 host

### Live comparison

Both runs used the isolated VODKA runner with the same VISE plugins, startup inputs, player settings, no story save slots and no Bay 01 teleport script. Both requested `core_script_basic` during mode startup. Both mounted the replacement TW10 map and bounds. A temporary VFS diagnostic build logged asset requests and streaming registrations.

| Observation | Basic group with story script lists emptied | Same configuration with stock script lists |
| --- | --- | --- |
| Redirected XML files | 14 | 12 |
| Unique paths under `/levels/americas/map/` | 29 | 29 |
| Requested `script_basic_final.rpf` | Yes | Yes |
| Registered `Story000` program | No registration observed | Yes |
| First VISE gameplay tick | None observed | Attached to `Story000` |
| Result | Loader exited with exception 0x80000003 | Valid player and Bay 01 archetype |

The only manifest differences were empty file lists in `ccs_story000_script.meta` and `ccs_story000_scriptdata.meta`. The control entered the opening sequence. It did not enter the showroom. The exception record contains the same `Story000` identifier (0x5B5EEFFE) as the control's script bridge. That supports a missing startup dependency. It does not establish which script resources are essential.

The two remaining base environment archives were TW10 metadata and merged assets. The 29 map paths also included TW10 ray-tracing data, two minimap archives and 24 shared minigame paths. Other game systems and story data were still requested. A path request does not establish residency. The control had 3,659 occupied map slots compared with 87,813 in the earlier working Bay 01 run. These counts do not measure loading time.

## Startup dependency

The installed game mode metadata names `Story000` as the program for the story mode. Both the default and story manifests point at the story package. The basic group requested `platform:/levels/americas/script/script_basic_final.rpf`. Neither that archive nor its master variant appeared in the top-level indexes of the 22 installed RPF files or at the loose fallback path. The script archive inside `script.rpf` resolved to `animscript_master`.

The VISE runtime waits for a game script with a resource container before running Luau ticks. Moving the camera earlier in the existing Luau code cannot create that initial session. A candidate standalone game mode would need to supply the initial script context, streaming focus and camera. Verify it by observing the room and floor before any story program starts, with unrelated map collections absent.

## Replacement program investigation

**A new script can be registered before gameplay.** A new program named `vw_bay_boot` has not successfully started a session. The direct launcher uses the separate approach above.

| Check | Evidence | Limit |
| --- | --- | --- |
| Original script resource | The stock VISE VFS plugin registered `vw_registration_probe.zscript` at type 89, stream index 1163900. See `work/bootlab/register-test/vise.log`. | Registration only. The test ended at the player prompt, with automatic input disabled. |
| Mode selector | The local PSO reader returned program ID `0x184A7115` for `vw_bay_boot`. The baseline matched byte for byte. Only the program ID and checksum changed in the candidate. | Offline metadata only. The candidate still has the original mode identity and other story package references. |
| Camera and streaming | The Luau tests simulated the first tick, requested the room without a player, checked five consecutive floor hits, and confirmed camera status and cleanup. | Simulated native responses cannot demonstrate an actual rendered frame or prove which scripts ran earlier. |

The next dependency is a runnable program named `vw_bay_boot` with an engine-compatible entry point, script resources and a cooperative update loop. The installed CLI does not provide a compiler for that. The [OpenRAGE script documentation](https://github.com/ragetools/openrage/blob/main/docs/features/GTA_VI_Script_Decompiler.md#editing-a-compiled-program) describes editing functions inside existing programs and limits native calls to bindings the program already has. Neither an inert registration sample nor the session callback creates that program.

### Checks

Run from the repository root with unused output directories. Keep the generated files outside the game. The following tools do not start RAGE.

* `tools/showroom/registration_probe.ps1 -OpenSixCore PATH_TO_OPENSIX_CORE_DLL -NewDirectory work/probe` generates an inert resource using the OpenSix parser and opcode API. Its only operation beyond padding is a return. Do not assign it to a game mode.
* `python tools/showroom/mode_probe.py OPENRAGE_CLI work/bootlab/modes/hash_91f070250db46f8f work/mode-check` uses the local uncompressed game mode resource from `packs/base/data/gamemodes/gamemodes_metadata`. It checks a pinned source digest, an unedited round trip, byte ranges, and a second XML read. A PSO file alone is insufficient to register a mode.
* `work/bootlab/luau-local/Release/luau.exe tools/showroom/test_session.luau` runs the offline tests using the Luau version pinned by VISE. The camera module is `showroom_session.luau`. It exits unless the current script is `vw_bay_boot` and refuses to run if `Story000` is loaded. The tests belong outside the VISE scripts folder.

## Offline reproduction

`python tools/showroom/boot_probe.py GAME_DIR NEW_OUTPUT_DIR` reads the local XML from the tested build and writes two manifest sets for comparison. Use a new folder under the ignored `work` directory. The tool checks the source digest and refuses to overwrite a directory. It does not install files, copy saves or launch the game. The original map resources are built separately by `build.py`.

On the test machine, `work/bootlab/basic` and `work/bootlab/control` contain the matching VISE, VFS and runner logs. In `registrations.log` each row records the archive handle, decimal file type and 32-bit asset identifier. The trace includes map registrations and selected mode and program identifiers only. The failed run ended abruptly, so its last buffered rows may be missing. The two generated manifest sets under `work/bootlab/verified` matched all redirected files byte for byte.
