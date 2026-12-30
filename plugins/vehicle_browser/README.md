# Vehicle Workshop for VISE

A Windows x64 vehicle browser and spawner for VISE 0.9.1. Browsing reads only installed packages and existing renders. Only an explicit spawn command requests a game model. The plugin never runs the Workshop renderer or writes to the runner or imports.

## Vehicle model pool

The standard `workshop-browser.asi` asks VISE to raise both vehicle model counts to at least 512 during GTA VI 1.0.2.1 startup. A larger custom pool stays unchanged. The plugin checks the game build and both queries before registering. It cannot resize an already allocated pool, so restart the game after updating the plugin.

To verify a stock installation, check `vise.log` for `CVehicleModelInfo observed allocation=350->512 aggregate=350->512` after startup. Both counts should agree. Workshop detects the plugin on disk, which cannot guarantee that VISE loaded it. If the line is missing, reports `unchanged` or says `NOT confirmed`, stay within the capacity of your gameconfig (23 add-ons on stock) until you resolve the startup issue. Before disabling the plugin with a larger fleet, provide a compatible gameconfig. Never uninstall vehicles registered as your own in game.

## Pause menu

Workshop installs the plugin with a fresh VISE setup and when installing or rebuilding vehicles in the selected VISE runner. For an existing fleet, close the game and use **Settings → Open setup → Install Workshop menu** or **Update Workshop menu**. In free roam, open **Pause → Vehicle Workshop**. The game supplies the pause row and background blur. The plugin draws the Workshop pages. On hosts without pause support, the trainer menu below remains available.

**Vehicles** shows the latest installs first in All Vehicles, Favorites, categories and the trainer menu. Reinstalling moves a vehicle to the top. Rebuilding keeps its place. Older packages use their folder creation date. **Recent** follows spawn order.

The grid shows up to nine thumbnails per page and changes pages as you move through it. **Options** controls spawn location, manufacturer labels, menu sounds and the spawn effect. These preferences last for the session. **Help** describes each control.

Under **Options → Spawn Effect**, press Left or Right to cycle through three arrivals. Enter or Cross/A advances to the next one.

- **Transporter** is the default. A rising shimmer plays as the blue sparks appear. The sparks keep moving during loading. The vehicle fades in over 0.97 seconds, and the sparks fade just after it becomes solid.
- **Lightning** pairs a bolt and a thunderclap at the spawn point with a bright flash as the vehicle appears. The effect uses lights without an explosion or weather override.
- **Instant** skips both the visuals and the arrival sound.

The plugin includes two original mono arrival sounds. X3DAudio positions each one where the effect starts and updates direction and volume as the camera moves. The sounds play through the Windows default device, independently of Menu Sounds and the game's effects slider. They do not use the game's wall occlusion or room reverb. To check both sounds with a simulated camera turn, run `check-garage.exe --probe-effects` from the build.

Workshop limits the wait for high detail to two seconds so a stalled load cannot leave the car invisible.

The bundled converter builds the 3D beams, lightning, embers and three surface layers per model from the local 1.0.2.1 game files and installed ZFTs. Foreground objects obscure the sparks. The generated files live in `mods/stream/workshop-arrivals/addon`. Workshop caches them by vehicle checksum and retires them when a vehicle is removed. A vehicle with unsupported geometry can still use the shared beams. With no beams available, the plugin falls back to the screen overlay.

To refresh the effects manually with the game closed, run the following from the extracted Workshop directory, substituting your runner and game paths.

```powershell
.\rageconv.exe workshop arrivals "D:\Runner\mods\stream\vehicles" "D:\Game\levels.rpf"
```

| Action | Keyboard | Controller |
| --- | --- | --- |
| Switch tabs | Q / E | L1 / R1 or LB / RB |
| Choose category or help topic | Up / Down | D-pad Up / Down |
| Enter grid | Right or Enter | D-pad Right or Cross / A |
| Highlight a vehicle | Arrow keys | D-pad or left stick |
| Change an option | Left, Right or Enter | D-pad Left, Right or Cross / A |
| Favorite or remove | F | Y / Triangle |
| Enlarge, then change camera | V | X / Square |
| Spawn ahead or inside | I | View / Share |
| Spawn the selected vehicle | Enter | A / Cross |
| Back one level | Backspace or Esc | B / Circle |

Back leaves the photo or grid first. From the category list, Options or Help it returns to the main Pause screen. Confirm a highlighted vehicle to resume gameplay and spawn it. Workshop retries a stalled pause close twice. If a manual resume prompt appears, resume gameplay to complete the request or reopen Workshop to cancel. A request still waiting to start after 12 seconds expires automatically. Choose an open area. Workshop first tries eight metres ahead. For cars and bikes, it checks the terrain near the centre and both axles and tries nearby spots to either side or behind if necessary. If none are suitable, it cancels the spawn. Terrain checks do not detect traffic, walls or other obstacles.

The pause page reads gamepads through SDL3, XInput and direct PlayStation HID (USB or Bluetooth) even when the game window loses focus. Keyboard and mouse shortcuts require focus. Workshop honors VODKA's `LARP_PROMPTS` override and the `Prompts` setting in the selected bindings file. Fixed styles keep PlayStation, Xbox or keyboard hints even when you change devices. Auto starts with a connected pad when available, then follows input within Workshop.

**Options → Menu Sounds** toggles the installed game's navigation, selection, confirmation and back effects. The 1.0.2.1 reader checks the local `audio.rpf` bank header, wave IDs, format and packet bounds. It uses `LARP_GAME_DIR`, the game executable argument, or the runner folder. Windows decodes the Opus packets in memory. The plugin does not bundle or write the game's menu audio to disk.

Workshop uses XAudio2 through the Windows default device while game scripts are paused. The game’s effects slider and additional mixer layers do not apply. If the bank version, decoder or device is unavailable, the menu stays silent and logs a warning. For a local playback check, set `LARP_GAME_DIR` and run `check-garage.exe --probe-audio` from the build. This checks all four effects and plays the navigation cue once.

The page scans installed packages when opened. Make and model come from the optional `rvr-identifier.json` with a fallback to the package name. Preview angles use existing Workshop renders. A missing preview does not prevent spawning. Favorites persist in `%LOCALAPPDATA%\local.rageconv.workshop\garage-favorites.txt`. Recent tracks the last 20 distinct spawn requests accepted by VISE this session.

### Stock VISE layout

On VISE 0.9.10, **Vehicle Workshop** appears below **Settings** and uses the same sliders icon. Store remains visible when present. Workshop installs the plugin without replacing the VISE core.

## VISE trainer menu

Close the game, then choose **Settings → Open setup** in Workshop. Select **Install Workshop menu** or **Update Workshop menu** and continue with step 2.

1. With the game closed, copy **only** `rageconv\workshop-browser.asi` from the Workshop ZIP to `<runner>\plugins\` alongside `vise-menu.asi`. Leave all existing files in place. The build tree contains a test double named `vise-menu.asi` that must stay in the test directory.
2. Open VISE with your usual shortcut. Select **Extensions & Custom Menus → Vehicle Workshop**.
3. The preview opens automatically. Press Left/Right on the first row to browse using the keyboard or D-pad. The header shows the selected model ID and position. Up/Down moves between VISE controls. For collections over 64, use Left/Right on **Page**.
4. With the first row highlighted, press **PlayStation ×**, **Xbox A** or **Enter** (VISE Select) to spawn the current vehicle. **Xbox X** and keyboard **X** also work anywhere on this page when the game has focus and HUD callbacks are running. VISE does not expose row focus for these shortcuts.
5. Turn on **Spawn inside** before spawning to enter the driver's or pilot's seat automatically. The toggle starts off each session and applies to both Select and the X shortcut. Both modes use the same placement checks as the pause menu and keep your heading. Earlier spawns stay in place.
   Watch the **Spawn** line for progress. **Spawning** means VISE accepted the request. With **Spawn inside** enabled, **Entered** confirms you are in the seat. If entry times out, check for the vehicle before spawning another one.
6. **Close gallery** hides the preview for this visit. Back and closing VISE also dismiss it. **Refresh vehicles** rescans after installs, removals or render changes and keeps the selected ID if still installed.

### Rims

Two more rows appear once wheels from Workshop's **Wheels** page are installed. They are only in the trainer menu, not on the pause page.

- **Rims** shows what the car you drive is wearing, or why it can't wear these rims. Only Workshop cars with their own rims can.
- The row below it browses the installed rims with Left/Right and shows their picture in the preview panel. Select puts them on. The first choice is the car's original rims.

The plugin checks 1.5 seconds later that the game took the rims, and tries once more if it did not. It then saves the choice for that car model in `%LOCALAPPDATA%\local.rageconv.workshop\garage-rims.txt` and puts the rims on again the next time you get in one. Rims from the game's own mod shop stay on when you get back in the same car.

The list comes from `mods\stream\workshop-rims\rvr-rims-menu.json`, which Workshop writes whenever wheels or cars change. Another script that also puts rims on can undo the choice.

To uninstall, exit the game and remove only `<runner>\plugins\workshop-browser.asi`. Close the gallery before hot reload. The SDK lends the drawing table only during a HUD callback, so the next frame releases the canvas on close. If frames stop while the gallery is open, final canvas cleanup belongs to the host overlay. Shutdown unregisters the menu and callbacks and joins the worker.

## Build and test

Use Windows x64, Visual Studio 2022 with Desktop development with C++, the Windows SDK and CMake 3.24 or newer. Run these PowerShell commands from the repository root.

```powershell
Set-Location plugins\vehicle_browser
cmake -S . -B build -G "Visual Studio 17 2022" -A x64 -DBUILD_TESTING=ON
cmake --build build --config Release -- /m:1 /nr:false
ctest --test-dir build -C Release --output-on-failure
cmake --install build --config Release --prefix stage
```

CMake reads the checkout at `work/vise-sdk` (fetched by `tools/build_workshop.ps1`). Pass `-DVISE_SOURCE="C:/path/to/vise"` to use a different checkout. The ASI also uses VISE’s controller reader and Windows Opus decoding code at build time. The integration test uses the checkout’s menu registry header. No SDK binaries are linked or installed.

To include the virtual gamepad test, configure with `-DWORKSHOP_SDL3_SDK=<path>` pointing to an SDL3 SDK with `include/SDL3`, `lib/SDL3.lib` and `bin/SDL3.dll`. This test uses a process-local joystick to exercise the controller mappings, tabs, grid and Back behavior. The plugin uses the runner's loaded SDL3 and does not require a separate SDK at runtime.

The collection checker accepts the runner directory and an optional explicit imports directory for redirected profiles. It only reads the supplied collection and reports one line per installed model. The audit ignores fallback images by default. To test a separate preview library, pass the imports directory as the second argument and the preview library as the third. At runtime, set `WORKSHOP_BROWSER_PREVIEWS` to that absolute library path. A vehicle can have a single `<model_id>.png` or a `<model_id>` directory containing Workshop's `quarter-card.png`, `front-card.png`, `side-card.png` and `rear-card.png`. Local import renders take priority.

```powershell
.\build\Release\check-collection.exe 'D:\Downloads\vodka'
```

## Optional repeat-spawn diagnostic

Configure a separate build directory with `-DWORKSHOP_RESPAWN_TRACE=ON` to enable this test. The default build keeps the original timing.

1. In Vehicle Workshop, spawn a vehicle and confirm it appears. Wait until the Spawn line returns to idle.
2. Reload a save without restarting the runner. Select the same model in Vehicle Workshop and spawn once.
3. Watch the Spawn line count down for ten seconds after the model reports ready. The plugin keeps checking readiness and the player handle. It cancels if either changes. Keep the area ahead clear.
4. Compare `[workshop-browser] [spawn-trace]` entries in `vise.log` with `[vise-vfs] [stream-trace]` from the diagnostic VFS build. The two use the same monotonic millisecond clock. `stage=create_call` is logged just before invoking VISE. `stage=create_return result=1` means the queue accepted the request.

The delay applies to every repeat of a model whose creation VISE previously accepted through this plugin during its current lifetime. It also works without reloading a save. The plugin keeps its usual three-second hold after acceptance. Restarting the runner or reloading the plugin clears the history.

## Discovery and preview behavior

- The plugin resolves the runner from its module path, including VISE's `plugins\.vise-hot` shadow directory. It lists complete packages in `mods\stream\vehicles\<id>` only. The INI name must match the directory and each declared file must exist in `addon`. Checks cover file presence, not content hashes. Parked packages and imports alone do not qualify.
- One trailing `_gta5` is removed for image lookup. Under the Windows Local AppData known folder, it tries `local.rageconv.workshop\imports\<import>\preview.png`, then `preview\quarter-card.png` under that same import. Optionally set the runner's `WORKSHOP_BROWSER_PREVIEWS` environment variable to an absolute directory containing `<id>.png` files as a last fallback.
- One worker scans and decodes PNGs with Windows Imaging Component. Each PNG is limited to 8 MiB and 1024 pixels per side, matching VISE's maximum canvas dimensions. Outdated results are discarded. Missing, damaged or oversized images display **Preview unavailable**. The panel targets the right side of the viewport for the default left-side VISE layout.
- The host must support ABI 1.10 and the extended menu 1.2 table with info and label updates. While VISE is open, the plugin checks the local `vise_menu_dev_state` export for the Workshop page before drawing or accepting spawn input. This also activates VISE's diagnostic outfit polling for up to five seconds after the last query. If the query is unavailable or its schema differs, the browser hides the panel and disables spawning. Browsing also works without a HUD or canvas.
- VISE's native integer row sends the existing value on Select. Extra values at each end wrap without activating Select. The plugin snapshots the model ID and entry preference on activation. Game calls run only on script ticks using the SDK and `VISE::_CREATE_VEHICLE`. One request can be in flight. The plugin allows ten seconds to load and submit, retries a busy queue and releases the model three seconds after acceptance. Wait for the Spawn line to return to idle before hot reload. VISE disallows native calls during shutdown.

For cars and bikes in either mode, and for other vehicles with **Spawn inside** enabled, Workshop records nearby vehicle handles before submitting the request. VISE returns no vehicle handle, so Workshop looks for a single new vehicle of the selected model near the spawn point. For an unoccupied road vehicle, it calls the game's wheel placement function. With **Spawn inside** enabled, it then requests entry and verifies the occupant. If the player changes, the seat is occupied, or multiple vehicles match, Workshop skips automatic entry.

## Verification scope

The collection tests use temporary package trees and real PNG decoding. The integration test loads the compiled ASI in a temporary runner, uses the SDK checkout's actual menu registry, and simulates the host, page state and drawing surface. It checks delayed attachment, ABI guards, empty and paged collections, rapid changes, refresh, missing/corrupt images, canvas reuse and aspect ratio, closing and reopening, leaving the page, fallback behavior and unload.

The offline host also simulates native calls, verifies the model and coordinates, checks held input, busy responses, rejection, timeout and release, and confirms that browsing never calls game natives. For live acceptance, check automatic display, scrolling and wraparound, spawn once on open ground with the first row highlighted, then press Back and close/reopen VISE. Check physical input and vehicle appearance in game.
