<p align="center">
  <img src="workshop/public/garage.svg" width="96" height="96" alt="Vehicle Workshop garage logo">
</p>
<h1 align="center">Vehicle Workshop</h1>
<p align="center">
  Import GTA V vehicle mods, preview them from four angles and install them in GTA VI through VISE.
</p>
<p align="center">
  <a href="https://github.com/joe85/vehicle-workshop/releases/latest/download/Vehicle-Workshop-windows-x64.zip"><strong>Download for Windows x64</strong></a>
  · <a href="#getting-started">Getting started</a>
  · <a href="#tune-a-car">Tune a car</a>
  · <a href="#report-a-problem">Report a problem</a>
  · <a href="#submit-a-pull-request">Submit a pull request</a>
</p>

> [!WARNING]
> **Vehicle Workshop is experimental. Do not register Workshop vehicles as your own in GTA VI.**
>
> Deleting or uninstalling a registered vehicle can corrupt your save and prevent it from loading. If you registered a vehicle or you're unsure, choose **Cancel** when removing it.
>
> Future Workshop updates could also cause problems with your save. **Back up your saves before using or updating Workshop.**

![All Vehicles shows previews, spawn IDs and installation status for a sample collection](docs/screenshots/collection.jpg)

## Getting started

You'll need **Windows x64**, **GTA VI 1.0.2.1** and **VODKA**, **Vodka Continued**, **VIctory Suspect**, **VIctory Bogdy**, **Darner**, **LarpMoreBetter** or **Coroq**. Workshop installs the latest stable Windows release of VISE during setup. The Windows build is unsigned and uses WebView2 and the Microsoft Visual C++ x64 runtime.

1. [Download the Windows ZIP](https://github.com/joe85/vehicle-workshop/releases/latest/download/Vehicle-Workshop-windows-x64.zip) and extract the entire folder. Keep both executables and the `cycles` and `rageconv` folders together.
2. Run **`vehicle-workshop.exe`**. Workshop uses the VODKA launcher configuration if present. Otherwise it checks the VIctory Suspect configuration, then VIctory Bogdy if neither configuration exists. To choose manually, click **Locate runner** (or **Change folder**) and select the folder containing `vodka.exe`, `vodka-continued.exe`, `victory-suspect.exe`, `victory-amd.exe` or `darner.exe`. For VIctory Suspect, use the engine folder under `%LOCALAPPDATA%\VIctorySuspect\versions`. Select Darner, LarpMoreBetter and Coroq manually.
   - **LarpMoreBetter** accepts the folder containing `larp-launcher.exe` or its `bin` subfolder. Workshop uses `bin\mods\stream\vehicles` and `bin\plugins` for both `larp.exe` and `larp-znver5.exe`.
   - **VIctory Bogdy (AMD)** uses `%LOCALAPPDATA%\VIctoryBogdy\launcher\versions\<selected>\victory-amd.exe`. For manual setup, choose the version folder containing this executable. Turn off **Bogdy Menu** in the launcher's **Mods** tab before playing so it won't restore conflicting files. When both `mods\BogdyMenu.asi` and `mods\ViceHook.dll` are present, Workshop asks VISE to move the bundled menu files to `mods_disabled_external` during installation or upgrade.
   - **Coroq** loads VISE as a script hook, so Workshop does not install VISE for it. Add `vise_kelvaroq_hook.dll` from the VISE Kelvaroq bundle on Coroq's Mods page first. Then select the Coroq folder or the folder containing the hook. Workshop uses `mods\stream\vehicles` and `plugins` beside the hook.
3. If VISE is missing, close the game, then click **Download & install VISE**. Enable the **vise-vfs** plugin in VISE and keep it enabled when you play. GTA VI needs it to load Workshop vehicles. You can return to this screen through **Settings → Open setup**.
4. If Workshop needs your game files, go to **Settings → GTA VI game files → Choose game folder** and select your GTA VI folder.

## Check for updates

Workshop checks GitHub for updates in the background each time it starts. A download icon next to the version in the bottom-left corner means an update is available. Click the version and choose **View updates** to read the changelog.

You can also check manually in **Settings → Updates**. Choose **Install** to review the changes. **Cancel** leaves your installation unchanged. Back up your saves, let the queue finish and choose **Continue** to download, verify and install the update. Workshop restarts automatically.

If you’re using v0.1.0, [download the latest Windows ZIP](https://github.com/joe85/vehicle-workshop/releases/latest) and extract it into a new folder when a newer version is available. The original v0.1.0 release predates the update checker.

### Apply conversion fixes to existing vehicles

Updating Workshop leaves installed vehicles unchanged. Open a vehicle to see if it was built with an older version or has no recorded version. To apply conversion fixes, close the game, back up your saves and choose **Rebuild and reinstall**. Cancel if you registered the vehicle in-game or are unsure.

Workshop checks prepared files when you install a vehicle. If the saved conversion is out of date, Workshop rebuilds it from the original import. Without that import, you can still reinstall the saved package as it is. Import the original archive again to get the latest conversion fixes.

**Rebuild and reinstall all vehicles** builds and verifies each replacement in a temporary folder on the game drive. Allow extra space for the rebuilt vehicles. Workshop keeps the installed packages in place until it can register the fleet and swap the folders. If installation stops, retry from the results dialog before closing it. Closing the dialog discards any pending replacements.

## Import and install a vehicle

**The Workshop menu automatically raises GTA VI 1.0.2.1's vehicle model pool from 350 to 512 slots at startup.** Workshop reserves 327 slots for the game, leaving room for **185 installed Workshop vehicles**. Check **Settings → Vehicle limit** for the selected installation.

- Close the game and install a vehicle or collection in your selected VISE runner with the VISE menu. Workshop updates the plugin during installation, even if you already have 23 vehicles. You can also update the menu from Setup. Start the game with the plugin enabled. No gameconfig export is needed.
- The plugin preserves larger pools and leaves existing files untouched. Other mods can consume slots and large fleets may hit other game limits. See [startup verification](plugins/vehicle_browser/README.md#vehicle-model-pool) if you use a different VISE setup.
- Without the updated plugin, Workshop uses the destination's `mods/platform/data/gameconfig.zmt` or the stock allowance of 23. A 400-slot override allows 73 vehicles. If the file is unreadable, Workshop warns and falls back to 23. With no override or plugin available, **Settings → Vehicle limit → Choose gameconfig** can install a verified 512-slot override from your original 1.0.2.1 binary export.

Keep **vise-vfs** and the Workshop menu enabled. If your fleet exceeds the detected capacity, restore the plugin or a compatible override before launching GTA VI. Only uninstall vehicles you haven't registered in-game. Collections use the destination's capacity. Imports and previews don't count toward the limit.

On **Import vehicle**, drop a trusted ZIP, 7z or RAR archive onto the window or choose **Browse files**. Look for matching files like `demo.yft` and `demo.ytd`. If the archive contains several vehicles, select the ones you want and click **Import**.

For the [DeLorean time machine](tools/delorean/README.md), drop the original Back to the Future V 2.3.2 OIV or a ZIP containing it into Workshop and install `dmc12_gta5`. Enable the VISE Luau plugin before driving.

If the archive contains a separate ZIP for each vehicle, drop the outer archive directly. Workshop reads one level of nested ZIPs and keeps each vehicle package's files separate. For deeper nesting, extract the individual vehicle ZIPs and open them one at a time.

**Retractable roofs** work automatically when the mod includes a compatible GTA V roof animation. For loose imports, select the matching `.ycd` and `vehicles.meta` alongside the vehicle files. With the engine running, use **Convertible Top** in Vehicle Controls. A roof provided only as a tuning part has no animation to convert.

Older imports may lack the animation file. Copy the original matching `.ycd` into `%LOCALAPPDATA%\local.rageconv.workshop\imports\<car>` and rebuild the vehicle. If the animation is incompatible, Workshop skips it and records the reason in `rvr-roof.txt` in the converted package.

![Import vehicle screen with the archive drop area, Browse files button and installed vehicles](docs/screenshots/import.jpg)

Open **All Vehicles** and select a vehicle to see its gallery. Close the game, then click **Install**. You can leave the launcher open. Wait for the green confirmation before launching the game.

![Supra A80 gallery showing the spawn ID, four preview angles and Install button](docs/screenshots/gallery.jpg)

**Uninstall** keeps the converted package for later. **Delete** permanently removes the imported copy, previews, package and saved name. Your original archive stays intact. If you registered the vehicle in-game, **cancel either action**.

### Wheels

Workshop converts the car's own rims together with their tires, so the two keep the fit they had. Front and rear wheels each keep their own size and design. Rims keep the light and dark parts of their textures, but not their hue, so a bronze rim comes out gray. Rims that take the vehicle's wheel color still do. Brakes that would stick out through the car's own rims move inward, behind the spokes. A car keeps the donor's wheels if its rims can't be separated from its tires.

If a car's own wheels look wrong, you can keep the donor's wheels for that car. Save a text file named `workshop-wheels.json` in its import folder, `%LOCALAPPDATA%\local.rageconv.workshop\imports\<car>`, with this line:

```json
{"wheels": "stock"}
```

Then rebuild the car. Remove the file and rebuild to go back to its own wheels. Deleting the import also deletes this choice.

#### Add wheel packs

On **Wheels**, drop a GTA V wheel pack onto the window or choose **Import wheels**. Importing only fills your library. Install at least one Workshop car first. Then close the game, select the wheels you want and choose **Install**. Each installed wheel takes about 30 MB.

In the game, get in a Workshop car that has its own rims and open **Extensions & Custom Menus → Vehicle Workshop** in VISE. Browse the rims row with **Left/Right** and press **Enter**, **Xbox A** or **PlayStation ×** to put them on. Workshop remembers the rims for each car. Cars with the donor's wheels can't wear them.

If the files of an installed wheel are damaged, Workshop leaves that wheel out and still installs your cars. Install the wheel again to get it back.

### Pop-up headlights

Rebuild from the original import if you installed the car before pop-up support. Keep **vise-luau** enabled. While you drive, low or high beams raise the headlights and switching both off retracts them. Workshop manages one controller for the supported cars.

Workshop detects pop-up headlights from the source rig and geometry. A shared lamp hinge can use a free rear-left door controller on a two-door car, leaving the convertible top independent. Workshop checks all source levels for an unused door and compatible physics before assigning it. On cars that use this method, a menu that opens all doors can also lift the lamps.

For paired hinges, occupied rear-door slots, or incompatible physics, Workshop uses a spare convertible controller when available. An existing convertible animation always takes priority.

- For a shared `light_cover` pivot, Workshop reads the matching handling entry's `fPopUpLightRotation` or a single-axis joint limit. Both headlamps must be attached to the hinge.
- Some authors repurpose a rear door or `scoop` joint. Workshop checks for a centered hinge at the nose, both headlights attached to it, and a positive pitch limit in the YFT.
- Some kits replace the closed lamp assemblies with an open version. Workshop compares both sides of the two meshes, checks the lenses and reflectors, and fits each hinge separately. Leave the stock covers selected to animate them. Selecting the raised part explicitly keeps that part in place.
- The Ruiner has a dedicated conversion for models with raised auxiliary lights under matching painted covers and separate headlights in the bumper. Workshop estimates the closing motion from the edges of the hood and bumper. The bumper lights stay in place.

If the source doesn't establish a supported motion, Workshop leaves the lights static. Rebuild the car after updating Workshop to apply detection.

## Tune a car

Open **All Vehicles**, select an imported car and choose **Tune car** next to **Overview**. You can tune a car before its first install or change one you’ve already installed. Workshop needs the original import to rebuild the car.

### Try a different drivetrain

1. In **Powertrain**, find **Front drive bias**. Use the slider or type a value. `0` sends all torque to the rear wheels, `1` sends it all to the front, and `0.5` splits it evenly.
2. In **Drag race**, select **Original setup** and click **Race** to compare your draft with the car before any tuning. You can also race against your last **Saved setup**, the stock **Donor**, or another imported car.
3. Use the reset arrow beside the field to undo the edit, or choose **Review changes** to keep going. Switching between **Overview** and **Tune car** keeps your draft. Closing the vehicle window discards unapplied changes.

![Tune car showing the Integra’s front drive bias changed from 1 to 0.5, with a simulated quarter mile of 13.54 seconds versus 16.08 seconds for the original setup](docs/screenshots/tuning.png)

In this example, changing the Integra from front-wheel drive to a 50/50 split cut its **simulated** quarter-mile time from 16.08 to 13.54 seconds. In-game results can differ.

**Replay** shows a separate 1 km run with speed, RPM and gear changes. The lap estimate uses a 2 km test circuit. Steering lock affects the saved car without changing the estimates. Select **How it works** for the simulation assumptions.

### Where the settings come from

**Upgrading from v0.1.2?** Imported suspension settings could cause GTA VI to crash during startup. With the game closed, open an affected car and choose **Rebuild and reinstall** to regenerate the shared handling file. Back up your saves first. Cancel if you registered the car in-game or are unsure.

Workshop keeps the donor’s suspension settings. It ignores suspension values in `handling.meta` and older saved tunes. Other supported edits still apply.

Workshop starts with a stock GTA VI car called the **donor**. It then reads the matching entry in the mod’s `handling.meta`. **Imported** marks values Workshop could translate. **Donor** marks settings supplied by the stock car, including engine torque and inertia. If the mod has no matching handling file, you can still tune the donor settings.

Expand **Handling source** to see the donor, how many values came from the import and which fields Workshop skipped. GTA V gear counts, clutch settings, drive force and top speed do not transfer directly. Your edits take priority over both sources. Edited sliders show **Tuned**.

### Choose a different donor

In **Tune car**, expand **Handling source** and click the pencil beside **Donor**. The recommended car stays at the top as you search by make, model, category or spawn name. Select a vehicle and review the changes before applying them. Choose the recommended car again to restore automatic selection.

The picker offers 193 stock profiles for GTA VI 1.0.2.1. Workshop reads the selected vehicle’s resources from your local game files. A donor change can affect lights, seating, suspension and wheels as well as handling. Vehicles with more than four wheels keep their stock wheel dimensions. For the closest fit, start with a donor that has a similar body and wheel layout. Workshop checks the registration files, but unusual combinations still need testing in game.

| Tab | What you can adjust |
| --- | --- |
| Powertrain | Front drive bias, engine torque, engine inertia and air resistance |
| Transmission | Forward gear count, individual gear ratios and reverse |
| Grip | Steering lock, traction bias and low-speed grip loss |
| Brakes | Brake force, front brake bias and handbrake force |
| Body | Mass, center of mass, rotational inertia and oil volume |

**Transmission** starts with the donor’s gearbox. Choose 1–10 forward gears and enter progressively lower ratios from first to last. Reverse takes a negative value. Workshop suggests ratios for added gears. Raising a gear’s ratio gives more pull and a lower speed at redline. The redline estimates use the donor’s original top gear and gearbox speed. Workshop leaves the game’s final drive setting unchanged.

### Apply or reset a tune

Choose **Review changes** to see the old and new values. Select a row to edit it again.

- **Apply and rebuild** saves the tune and prepares an uninstalled car. Choose **Install** when you’re ready to use it.
- **Apply and reinstall** replaces the installed car. Close the game first and back up your saves. **Cancel if you registered the car in-game or you’re unsure.**

Workshop saves the tune alongside the import and leaves the original XML intact. **Reset to donor** in **Transmission** restores only the gearbox. **Reset all** restores the original mix of imported and donor settings. Review and apply the reset to replace a saved tune. Deleting the import also deletes its tune.

## Spawn a vehicle in VISE

Workshop removes the donor's loose cabin, seat and door props when registering an imported car. Keep **vise-luau** and VISE spawn events enabled for trunk cleanup. For the first three seconds after a spawn, Workshop looks for a new car at the spawn point and checks for known groups of junk attached to it. It calls the game's clear cargo action once on a match. It skips ambiguous spawns and unrecognized cargo. Reopening a door or getting back in won't trigger cleanup.

### Spawn by name

You can spawn by name without installing the Workshop extension. Launch the game, open VISE and enter the spawn ID shown in the Workshop gallery, such as `a80_gta5` for the Supra above.

### Spawn with the Workshop menu

**One-time setup** requires VISE with the VISE menu. **Settings → Runner and VISE** checks for updates when you open Settings. Close GTA VI and choose **Upgrade** to install a newer stable release. Workshop verifies the Windows runner bundle against GitHub’s SHA-256 digest and keeps your menu selection. If Workshop can’t identify your installation, use the [official VISE installer](https://github.com/letilav0/VISE/releases/latest).

1. Close the game. Workshop installs the menu with a new VISE setup. When you install or rebuild a vehicle or install a collection in the selected runner, Workshop updates the menu and any installed VTOL switch. It overwrites differing copies, including custom builds, with the bundled plugins without saving backups. To update the menu without installing a vehicle, choose **Settings → Open setup → Install Workshop menu** or **Update Workshop menu**.
2. In free roam, open **Pause → Vehicle Workshop**. Use **L1/R1**, **LB/RB** or **Q/E** for Vehicles, Options and Help. Choose a category with Up/Down, press Right to enter the grid and highlight a vehicle. Press **Enter**, **Xbox A** or **PlayStation ×** to resume and spawn it. Older VISE builds may prompt you to resume manually. See [pause controls](plugins/vehicle_browser/README.md#pause-menu) for camera angles and seat selection.

3. Under **Options → Spawn Effect**, choose **Transporter** (default), **Lightning** or **Instant**. Workshop generates both effects from the installed game and vehicles. Existing vehicles get their own sparkle silhouettes without a new import. Keep the entire extracted ZIP together.

The original trainer menu remains available in VISE.

1. Open **Main > Extensions & Custom Menus > Vehicle Workshop** in VISE.
2. Use **Left/Right** on the first row to browse previews. Press **Enter**, **Xbox A** or **PlayStation ×** to spawn the selected vehicle. Cars and bikes try dry ground eight metres ahead first, then nearby spots.

Turn on **Spawn inside** before spawning to start in the driver's or pilot's seat. It defaults to off each session. Leave plenty of space for large aircraft. If Workshop can't confirm entry, check the **Spawn** line before trying again.

Choose **Refresh vehicles** to rescan the list.

![VISE Vehicle Workshop menu with gc_01integ_gta5 selected and a preview of the white Integra Type R](docs/screenshots/vise-vehicle-workshop.png)

See the [menu guide](plugins/vehicle_browser/README.md) for manual installation, controls and build instructions.

### Fly a VTOL aircraft

Workshop supports vertical takeoff and landing (VTOL) for the **Osprey**, **X-Wing**, **Millennium Falcon**, and many more aircraft that define both forward and vertical flight in `handling.meta`. For aircraft installed with an earlier build, choose **Rebuild and reinstall** to import both modes.

Workshop installs the [VTOL switch for VISE](plugins/vtol/README.md) with new VISE installations and when you install or rebuild a supported aircraft. Once installed, the switch updates automatically when you install or rebuild any vehicle. You can also close the game and choose **Settings → Open setup → Install VTOL switch** or **Update VTOL switch**.

In the pilot's seat, tap **E** or hold **L3** for 0.65 seconds to switch flight modes. A short **L3** tap still operates the landing gear.

## Report a problem

Some models may fail to load or have issues with glass, doors, collisions or damage. [Open an issue](https://github.com/joe85/vehicle-workshop/issues/new?template=vehicle-problem.md) and include five things.

- A link to the model you used
- What went wrong
- Screenshots, if you have any
- Anything else you noticed, such as whether it happens every time
- Your runner and version (VODKA, Vodka Continued, VIctory Suspect, VIctory Bogdy, Darner, LarpMoreBetter or Coroq)

## Submit a pull request

**Pull requests are greatly appreciated!** Whether you fix a bug, improve vehicle conversion or clarify the docs, we’ll review your PR and follow up on GitHub.

1. [Fork Vehicle Workshop](https://github.com/joe85/vehicle-workshop/fork) and create a branch from `master` in your fork.
2. Make your changes, test them and push your commits to that branch.
3. [Open the comparison page](https://github.com/joe85/vehicle-workshop/compare) and select **compare across forks**. Choose your fork and branch as the source and `joe85/vehicle-workshop` on `master` as the base.
4. Click **Create pull request**. Briefly explain what changed, why and how you tested it. Link any related issue and include screenshots if they help. Then submit your PR.

## License

Vehicle Workshop’s original code and documentation are available under the [BSD Zero Clause License (0BSD)](LICENSE). You can copy, fork, modify, redistribute or sell them, including as part of a closed-source product. You don’t have to credit the authors, keep the license text or publish your changes. The software comes without warranty.

Third-party code and assets retain their own terms. See the notices for [meshoptimizer](MESHOPTIMIZER-LICENSE.md), the [native picture reader](workshop/src-tauri/vendor/vise/PREVIEW_NOTICES.md) and [Cycles](tools/cycles/NOTICE).
