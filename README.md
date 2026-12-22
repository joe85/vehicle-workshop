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

You'll need **Windows x64**, **GTA VI 1.0.2.1** and **VODKA** or **VIctory Suspect**. Workshop can install VISE during setup. The Windows build is unsigned and uses WebView2 and the Microsoft Visual C++ x64 runtime.

1. [Download the Windows ZIP](https://github.com/joe85/vehicle-workshop/releases/latest/download/Vehicle-Workshop-windows-x64.zip) and extract the entire folder. Keep both executables and the `cycles` and `rageconv` folders together.
2. Run **`vehicle-workshop.exe`**. Workshop uses the VODKA launcher configuration if present. Otherwise it checks the version selected in VIctory Suspect. To choose manually, click **Locate runner** (or **Change folder**) and select the folder containing `vodka.exe` or `victory-suspect.exe`. For Suspect, use the engine folder under `%LOCALAPPDATA%\VIctorySuspect\versions`, not the launcher folder.
3. If VISE is missing, close the game and launcher, then click **Download & install VISE**. You can return to this screen through **Settings → Open setup**.
4. If Workshop needs your game files, go to **Settings → GTA VI game files → Choose game folder** and select your GTA VI folder.

## Check for updates

Workshop checks GitHub for updates in the background each time it starts. A download icon next to the version in the bottom-left corner means an update is available. Click the version and choose **View updates** to read the changelog.

You can also check manually in **Settings → Updates**. Choose **Install** to review the changes. **Cancel** leaves your installation unchanged. Back up your saves, let the queue finish and choose **Continue** to download, verify and install the update. Workshop restarts automatically.

If you’re using v0.1.0, [download the latest Windows ZIP](https://github.com/joe85/vehicle-workshop/releases/latest) and extract it into a new folder when a newer version is available. The original v0.1.0 release predates the update checker.

### Apply conversion fixes to existing vehicles

Updating Workshop leaves installed vehicles unchanged. Open a vehicle to see if it was built with an older version or has no recorded version. To apply conversion fixes, close the game and launcher, back up your saves and choose **Rebuild and reinstall**. Cancel if you registered the vehicle in-game or are unsure.

Workshop checks prepared files when you install a vehicle. If the saved conversion is out of date, Workshop rebuilds it from the original import. Without that import, you can still reinstall the saved package as it is. Import the original archive again to get the latest conversion fixes.

## Import and install a vehicle

On **Import vehicle**, drop a trusted ZIP, 7z or RAR archive onto the window or choose **Browse files**. Look for matching files like `demo.yft` and `demo.ytd`. If the archive contains several vehicles, select the ones you want and click **Import**.

![Import vehicle screen with the archive drop area, Browse files button and installed vehicles](docs/screenshots/import.jpg)

Open **All Vehicles** and select a vehicle to see its gallery. With the game closed, click **Install**. Wait for the green confirmation before launching the game.

![Supra A80 gallery showing the spawn ID, four preview angles and Install button](docs/screenshots/gallery.jpg)

**Uninstall** keeps the converted package for later. **Delete** permanently removes the imported copy, previews, package and saved name. Your original archive stays intact. If you registered the vehicle in-game, **cancel either action**.

## Tune a car

Open an imported car in **All Vehicles** and select **Tune car**. Workshop reads the matching entry in `handling.meta` and uses the selected GTA VI donor for missing values. If the car has no handling file, you can start with the donor alone.

Switch between **Overview** and **Tune car** without losing your draft. Use **Replay** to watch a simulated 1 km run, or choose an opponent and select **Race** to compare quarter-mile times. Each comparison uses the car's own gearing. The lap estimate uses a 2 km test circuit. In-game results can differ. Select **How it works** to see the assumptions.

In **Transmission**, choose 1–10 forward gears, set their ratios in descending order, and enter a negative ratio for reverse. **Reset to donor** restores just the gearbox. Added gears start with suggested ratios. The simulator estimates shift speeds from the donor's original top gear and maximum gearbox speed, assuming a fixed final drive. Workshop leaves the game's final drive setting unchanged.

Adjust the sliders or enter exact values, then choose **Review changes**. **Apply and rebuild** prepares an uninstalled car for its next install. **Apply and reinstall** replaces an installed car. Close the game and launcher first. Cancel if the car is registered in-game or you’re unsure.

Workshop saves your overrides with the import and keeps the original XML intact. **Reset all** restores the imported and donor values after you review and apply. Deleting the import also deletes its tune.

The editor lists skipped fields. GTA V gear counts, clutch settings, drive force and top speed do not transfer directly. The torque and engine inertia controls adjust the GTA VI donor engine. Suspension changes apply to both axles.

## Spawn a vehicle in VISE

### Spawn by name

You can spawn by name without installing the Workshop extension. Launch the game, open VISE and enter the spawn ID shown in the Workshop gallery, such as `a80_gta5` for the Supra above.

### Spawn with the optional Workshop menu

**One-time setup** requires VISE 0.9.1 with the VISE menu. If you have an older version, upgrade it with the [official VISE installer](https://github.com/letilav0/VISE/releases/tag/v0.9.1) first.

1. Close the game and launcher. In Vehicle Workshop, choose **Settings → Open setup → Install Workshop menu**. Workshop leaves existing plugins in place.
2. Launch the game and open **Main > Extensions & Custom Menus > Vehicle Workshop** in VISE.
3. Use **Left/Right** on the first row to browse previews. Press **Enter**, **Xbox A** or **PlayStation ×** to spawn the selected vehicle eight metres ahead.

Choose **Refresh vehicles** to rescan the list.

![VISE Vehicle Workshop menu with gc_01integ_gta5 selected and a preview of the white Integra Type R](docs/screenshots/vise-vehicle-workshop.png)

See the [menu guide](plugins/vehicle_browser/README.md) for manual installation, controls and build instructions.

## Report a problem

Some models may fail to load or have issues with glass, doors, collisions or damage. [Open an issue](https://github.com/joe85/vehicle-workshop/issues/new?template=vehicle-problem.md) and include five things.

- A link to the model you used
- What went wrong
- Screenshots, if you have any
- Anything else you noticed, such as whether it happens every time
- Your runner and version (VODKA or VIctory Suspect)

## Submit a pull request

**Pull requests are greatly appreciated!** Whether you fix a bug, improve vehicle conversion or clarify the docs, we’ll review your PR and follow up on GitHub.

1. [Fork Vehicle Workshop](https://github.com/joe85/vehicle-workshop/fork) and create a branch from `master` in your fork.
2. Make your changes, test them and push your commits to that branch.
3. [Open the comparison page](https://github.com/joe85/vehicle-workshop/compare) and select **compare across forks**. Choose your fork and branch as the source and `joe85/vehicle-workshop` on `master` as the base.
4. Click **Create pull request**. Briefly explain what changed, why and how you tested it. Link any related issue and include screenshots if they help. Then submit your PR.

## License

Vehicle Workshop’s original code and documentation are available under the [BSD Zero Clause License (0BSD)](LICENSE). You can copy, fork, modify, redistribute or sell them, including as part of a closed-source product. You don’t have to credit the authors, keep the license text or publish your changes. The software comes without warranty.

Third-party code and assets retain their own terms. See the notices for [meshoptimizer](MESHOPTIMIZER-LICENSE.md), the [native picture reader](workshop/src-tauri/vendor/vise/PREVIEW_NOTICES.md) and [Cycles](tools/cycles/NOTICE).
