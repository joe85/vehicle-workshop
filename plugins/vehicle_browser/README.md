# Vehicle Workshop for VISE

A Windows x64 vehicle browser and spawner for VISE 0.9.1. Browsing reads only installed packages and existing renders. Only an explicit spawn command requests a game model. The plugin never runs the Workshop renderer or writes to the runner or imports.

## Install and browse

Close the game and launcher, then choose **Settings → Open setup** in Workshop. Select **Install Workshop menu** or **Update Workshop menu** and continue with step 2.

1. With the game and runner closed, copy **only** `rageconv\workshop-browser.asi` from the Workshop ZIP to `<runner>\plugins\` alongside `vise-menu.asi`. Leave all existing files in place. The build tree contains a test double named `vise-menu.asi` that must stay in the test directory.
2. Open VISE with your usual shortcut. Select **Extensions & Custom Menus → Vehicle Workshop**.
3. The preview opens automatically. Press Left/Right on the first row to browse using the keyboard or D-pad. The header shows the selected model ID and position. Up/Down moves between VISE controls. For collections over 64, use Left/Right on **Page**.
4. With the first row highlighted, press **PlayStation ×**, **Xbox A** or **Enter** (VISE Select) to spawn the current vehicle. **Xbox X** and keyboard **X** also work anywhere on this page when the game has focus and HUD callbacks are running. VISE does not expose row focus for these shortcuts.
5. Turn on **Spawn inside** before spawning to enter the driver's or pilot's seat automatically. The toggle starts off each session and applies to both Select and the X shortcut. Both modes place the vehicle eight metres ahead, facing your direction. Choose an open area because there is no obstacle check. Earlier spawns stay in place.
   Watch the **Spawn** line for progress. **Spawning** means VISE accepted the request. With **Spawn inside** enabled, **Entered** confirms you are in the seat. If entry times out, check for the vehicle before spawning another one.
6. **Close gallery** hides the preview for this visit. Back and closing VISE also dismiss it. **Refresh vehicles** rescans after installs, removals or render changes and keeps the selected ID if still installed.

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

CMake reads the checkout at `work/vise-sdk` (fetched by `tools/build_workshop.ps1`). Pass `-DVISE_SOURCE="C:/path/to/vise"` to use a different checkout. The ASI needs only the SDK headers at build time. The integration test additionally uses the checkout's menu registry header. No SDK binaries are linked or installed.

The collection checker accepts the runner directory and an optional explicit imports directory for redirected profiles. It only reads the supplied collection and reports one line per installed model. It ignores the optional fallback directory during this audit.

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

With **Spawn inside** enabled, Workshop records nearby vehicle handles before submitting the request. VISE returns no vehicle handle, so Workshop looks for a single new vehicle of the selected model near the spawn point. It checks the driver seat before requesting entry and then verifies the occupant. If the player changes, the seat is occupied, or multiple vehicles match, Workshop skips automatic entry.

## Verification scope

The collection tests use temporary package trees and real PNG decoding. The integration test loads the compiled ASI in a temporary runner, uses the SDK checkout's actual menu registry, and simulates the host, page state and drawing surface. It checks delayed attachment, ABI guards, empty and paged collections, rapid changes, refresh, missing/corrupt images, canvas reuse and aspect ratio, closing and reopening, leaving the page, fallback behavior and unload.

The offline host also simulates native calls, verifies the model and coordinates, checks held input, busy responses, rejection, timeout and release, and confirms that browsing never calls game natives. For live acceptance, check automatic display, scrolling and wraparound, spawn once on open ground with the first row highlighted, then press Back and close/reopen VISE. Check physical input and vehicle appearance in game.
