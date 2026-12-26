# Bay 01 vehicle showroom

With VODKA closed, double-click **Photograph One Car.cmd** to photograph the installed Viper in daytime and at midnight in one RAGE session. To select a different installed car, use its Workshop folder name in PowerShell.

    .\tools\showroom\launch.ps1 -Direct -PhotoModel viper_gta5 -Both

For `-Both`, open `work/showroom-photos/<model>/<timestamp>/index.html`. Each run has one folder. The master gallery pairs the same angle in daylight and at midnight, then shows the nighttime passenger-door views. Click a photo to switch lighting at that angle, use the arrow keys to browse, or press Escape to close. The `day/` and `night/` folders each include their own gallery and `preview/` images. Copy the whole timestamp folder to keep every link working.

Leave the terminal open. A standard run finishes on the front three-quarter view with doors shut. Close with Alt+F4 before starting another run. If the timed input misses the local Player prompt, select Player manually.

The car gets six standard views including a straight rear shot and a driver's view. The camera uses the steering wheel and driver seat bones where available. The engine runs during interior shots to light the gauges. The script suppresses pedestrian spawning, sweeps a 45 m radius before turns and captures, and repeats the cleanup while the camera is active. It preserves the player and hides protected mission and scenario pedestrians.

## Choose shots

For a quick lighting check, run this from the repository root in PowerShell with VODKA closed.

    .\tools\showroom\launch.ps1 -Direct -Shots taillights,headlights

This saves two midnight photos per installed vehicle with the doors closed. `-Shots lights` is shorthand for both. Use `-Shots taillights` for just the straight rear or `-Shots headlights` for just the straight front. These use the normal low-beam setup with running lights. They don't activate the brakes or turn signals. Aircraft keep their own lights.

Choose any combination of camera names, separated by commas. Duplicate views are captured once.

    .\tools\showroom\launch.ps1 -Direct -Night -Shots straight-rear,rear,rear-right
    .\tools\showroom\launch.ps1 -Direct -PhotoModel viper_gta5 -Both -Shots front,side,interior
    .\tools\showroom\launch.ps1 -Direct -Shots front,open-front

- Exterior names are `front`, `quarter`, `side`, `rear`, `straight-rear`, `rear-right`, `side-right` and `quarter-right`. The `rear` camera is a three-quarter view.
- Use `interior` for the driver's view. Prefix a view with `open-` for a midnight shot with passenger doors open. Fleet runs skip bikes and aircraft for cabin and door views. For a wide wall shot, use `mural` with one car and `-Mural Race` or `-Mural Vice`.
- Light shortcuts and open-door views default to midnight. Other views default to both periods for the fleet and daytime for one car. Use `-Day`, `-Night` or `-Both` to choose explicitly. With `-Both`, include at least one closed-door view for daylight.
- Omit `-Shots` to run the full set. With `-Shots`, only named views are captured, including for night runs.

To compare with a previous full day-and-night run, pass its folder to `-Before`. The review includes only the selected vehicles, lighting and angles. Skipped views don't count as missing.

    .\tools\showroom\launch.ps1 -Direct -Shots lights -Before $before

## Compare two builds

Run these commands in PowerShell from the repository root. A full regression photographs the **installed** fleet in daylight and at midnight by default. Parked vehicles and uninstalled imports are excluded.

    .\tools\showroom\launch.ps1 -Direct -PhotoModel all

Copy the timestamped folder printed after `Gallery` and close the booth. Change builds and rebuild the installed vehicles in Workshop. A source checkout alone leaves the previously converted vehicles in the game. The booth only reads the installed packages and never operates Git.

Pass the saved folder or its `index.html` to the second run. Replace the example timestamp with yours. Both labels are optional.

    $before = '.\work\showroom-photos\batches\20261226-121049-750833'
    .\tools\showroom\launch.ps1 -Direct -PhotoModel all -Before $before -BeforeLabel 'Master' -AfterLabel 'PR #40'

Open the **Review** path printed at the end, `<new run>\review\index.html`. The review folder contains copies of the images and works offline. Copy the whole folder to share it. The original galleries remain intact. Allow extra space for both sets of PNGs.

The overview and side-by-side photos work even when scripts are blocked. Open `review\browse.html` for the basic version, or open `review\index.html` in a browser with JavaScript enabled for the interactive controls.

- Search by make, model or package. Filter the fleet by type or show only flagged or incomplete vehicles. **Show before** switches all overview thumbnails.
- Open a vehicle to see each angle side by side. Open a photo and drag across it for a split view or use the left and right keys to switch versions. Escape returns to the vehicle.
- Use **Flag issue** on an individual shot and enter a note. Flags stay in that browser for this review when local storage is available. **Export flags** saves a Markdown file with links to both originals. Put the file beside the review's `index.html` for the relative links to work. Export before moving the gallery or changing browsers.
- Night comparisons come first. Choose **Night** or **Day** in the lighting filter to review just that period across the fleet. Each photo is paired by vehicle, lighting, angle and door state. The game may choose different paint on separate runs.
- For full runs, use the same lighting options for both builds. Add `-Day` or `-Night` for a single lighting pass, including when comparing to older single-period runs. Use `-PhotoModel fmgt_gta5 -Both` for one car with both lighting passes.

For two existing runs, generate a new review without starting the game. The third argument must be a new directory. This also works with older timestamped captures in their original layout.

    python -B .\tools\showroom\compare.py $before $after .\work\my-review --before-label Master --after-label 'PR #40'

## Racing mural

With VODKA closed, run this from the repository root for one installed car.

    .\tools\showroom\launch.ps1 -Direct -PhotoModel viper_gta5 -Both -Mural Race

The racing mural replaces the neon tubes and their yellow lighting. Each gallery includes an extra wide view called `preview/mural.png` with the construction trailer hidden. The usual exterior shots keep the trailer. Omit `-Mural Race` to restore the neon setup on the next run. The mural option is for single vehicles only.

The builder reads two adjacent panels from the installed game at their 512-pixel level and fits them to a 9.7 × 3.72 m wall. The resulting 1024 × 512 image shares one 1024 × 1024 texture with the asphalt. Keeping the mip levels together lets the game load them in one read. The separate gallery in `work/graffiti/index.html` includes the full 2048 × 1024 panorama. The experimental `-Mural Vice` option uses three panels from the longer Vice City piece.

## Pavement, message board and wall sign

Each photo launch refreshes the asphalt and parking lines. The camera places the game's own Bulwark construction trailer (`prop_am_signboard_01a`) behind the car and turns it 23° inward. The script scales the trailer for the lens and hides it for cabin shots. It briefly borrows a VISE interaction label to set the message through `ENTITY::_SET_SIGN_TEXT_LABEL` and immediately restores the label.

The trailer shows only the make and model from `rvr-identifier.json`. It uses uppercase and fits long names into four rows of roughly 13 characters each. For older packages without that file, the script checks the matching Workshop import's `workshop-identifier.json` and `vehicles.meta`. Missing labels fall back to `UNKNOWN` and the package name.

The wall sign uses the Workshop garage logo and individual tubes mounted directly on the wall. The launcher builds the prop from `assets/Workshop.obj`. At midnight, `quiet.luau` uses local lights along the sign and broader lights to cast yellow onto the wall, car and asphalt. The material itself is matte. The lights switch off in the driver's view.

To edit the sign, open `assets/Workshop.blend` in Blender. Save your edits there and export the mesh from the repo root with the following command. The normal photo launcher does not need Blender.

    & 'C:\Program Files\Blender Foundation\Blender 5.3\blender.exe' --background '.\tools\showroom\assets\Workshop.blend' --python-exit-code 1 --python '.\tools\showroom\neon_blender.py' -- --export

Running the Blender script without `--export` regenerates both assets from the lettering paths and `workshop/public/garage.svg`, overwriting manual edits.

Daytime uses the dark overcast sky as a broad light source, with reduced direct sunlight, extra reflected light and lower exterior exposure. The midnight setup clears those daylight overrides. The trailer's illuminated text can flare in night views.

The VISE textures plugin loads the asphalt colour and surface detail from two generated `.dgtex` files. This runner version cannot stream the new texture keys reliably, so the private profile overrides the donor colour chart and camera bump map during play. Other objects in that profile using those same textures may also change. Keep the generated files inside the isolated runner.

## Midnight photos

Double-click **Launch Night Bay 01.cmd** to photograph the fleet at 00:00. Cars with working cabin doors also get nine `open-` views covering both sides, the four corners, straight front and rear, and the driver's seat. The hood and trunk stay shut. The launcher uses clear weather. It switches the low beams off during each turn and back on once the new heading is confirmed, so the beam direction follows the vehicle. This applies to cars and motorcycles. Aircraft keep their own lights. The visible lamps and beams depend on the game's lighting and each conversion.

Open `work/showroom-photos/night/batches/<timestamp>/index.html` to review the results. Daytime galleries stay separate. From PowerShell, the first command photographs the whole fleet and the second photographs one installed car.

    .\tools\showroom\launch.ps1 -Direct -Night
    .\tools\showroom\launch.ps1 -Direct -Night -PhotoModel bmwm84_gta5

Night-only sets go to `work/showroom-photos/night/<model>/<timestamp>/`. The game selects paint on spawn, so day and night sets can have different colors.

## All installed vehicles

    .\tools\showroom\launch.ps1 -Direct -PhotoModel all

**Launch Direct Bay 01.cmd** runs the full fleet. The booth takes the day and night photos of each vehicle in a single spawn before moving on. The same command accepts `-Both` in PowerShell. Use `-PhotoModel all -Day` or `-PhotoModel all -Night` to run only one period.

Open `work/showroom-photos/batches/<timestamp>/index.html` to search for models, compare one angle across the fleet, or click through to a full-size shot. Refresh the page to see newly completed models. Each vehicle has its own directory with an index and separate `day/` and `night/` folders. Fleet motorcycles and aircraft get the five exterior views per period. Check `progress.json` for incomplete models. A model failure is recorded and the loop continues if the bay can be cleared. An unresolved spawn or removal stops the batch to prevent overlapping vehicles.

The separate `work/photo-fleet` runner copies the installed packages and their shared registration, handling, engine audio and existing game configuration before launch. It excludes parked cars and raw imports. Allow disk space for the active collection plus a temporary copy during refresh. The fleet room is widened to 50 × 50 m to fit aircraft. Changes to the normal installation take effect on the next batch.

After each set, the script checks the exact vehicle reference, requests deletion and waits for the bay to clear. If the reduced story host retains the vehicle, the script moves it outside the scene and releases it. RAGE can retain those handles until the session closes. Use one pass per launch.

## Photograph one car

Install the car in Workshop, then run this from the repo root with its exact package folder name.

    .\tools\showroom\launch.ps1 -Direct -PhotoModel gtr_gta5

Open `index.html` in the single-car output folder. Daytime output goes to `work/showroom-photos/<model>/<timestamp>/`. The `preview/` folder contains `quarter`, `side`, `rear` (rear three-quarter), `front`, `straight-rear` and `interior` PNGs at 1920×960 plus a 640×320 `-card.png` for each view. The root `preview.png` is the quarter thumbnail. The original Workshop previews are untouched.

The launcher copies one installed package into `work/photo-studio` and uses the release build of rageconv to register it with Workshop's cached 1.0.2.1 references. This requires Pillow 9.1+ and a 16:9 game output. Only the photo session enables the VISE loopback DevBridge with a fresh port and token. Close the runner to stop it.

The game turns the car at Preview's angles (−39°, −90°, −141°, 0°) plus a straight rear view at 180°. The camera uses Preview's 0.045 rad pitch and estimates the fit from in-game model bounds. Large or unusually shaped conversions may need adjustment. Daytime runs use 12:30 and overcast weather. Both modes adjust exposure and clear dirt. Setting the wind minimum to zero still allows weather-driven gusts. The private runner clears particle effects within 28 m of the bay centre every 0.15 seconds and before turns and captures. This can also suppress effects such as exhaust. For each view the script picks one of three game frames to reduce the chance of airborne debris crossing the car. It only crops and resizes the selected shot.

Run `python -B tools/showroom/test_photos.py` for offline camera and frame selection tests. For a staging check without starting VODKA, add `-PrepareOnly` to the photo command.

## Empty bay

For the original empty scene, run `.\tools\showroom\launch.ps1 -Direct`.

The direct runner keeps a reduced Story000 host, skips its story configuration and puts the initial spawn in the bay before the loading screen closes. It uses its own settings profile without story save slots under `work/direct-bay`. It still loads the engine, common packages and part of the TW10 district. See [boot details and earlier experiments](BOOT.md).

**Keep these overrides out of your normal game.** They replace part of the world, including warehouse collision. Use only the test runner. Never copy its saves back into your play profile. Generated resources contain local game data and stay under the ignored work directory.

## Direct build

The first launch reads your installed game with OpenRAGE 0.2.0 and creates an isolated runner. Later launches reuse the files. The default CLI location is D:\Downloads\openrage-0.2.0-windows-x64\openrage-cli.exe. Use a fresh instance to rebuild after changes, or specify another CLI path with -OpenRageCli.

    .\tools\showroom\launch.ps1 -Direct -Instance direct-test -PrepareOnly
    .\tools\showroom\launch.ps1 -Direct -Instance direct-test

The map places an original 20 m by 20 m open-roof bay at (-6414, 4122, 36) in a native RSC8 map tile. It reuses an unparented map entry and a static bounds slot. Map geometry comes from the generated drawable and archetype. The follow camera can hide the room. Check work/direct-bay/runner/vise.log for the three mount interceptions and the final [direct] ready message.

Both launchers use Windows, GTA VI 1.0.2.1, VODKA 0.9.2 launcher configuration, the installed VISE 0.9.10 bundle, Python 3.10+, NumPy, Pillow 9.1+ and the Workshop SDK checkout at work/vise-sdk (tested with 9fea479). The VFS, Luau and textures plugins are copied. The shader cache is shared. DevBridge stays disabled for the empty bay and story tests.

## Original single-player test

**Launch Bay 01.cmd** still starts a normal single-player session and moves the player into the bay. It copies your saves once and needs a playable on-foot save.

Run from the repo root. Pick an unused instance name for a new build. Existing instances retain their files.

    .\tools\showroom\launch.ps1 -Instance bay-test -PrepareOnly
    .\tools\showroom\launch.ps1 -Instance bay-test

On the local Player screen the runner sends timed controller A presses using startup.txt. If the prompt outlasts them, select Player manually. The entry script waits 20 seconds of script ticks before requesting the bay. Use an on-foot free-roam save. Check work/<instance>/runner/vise.log for area.meta redirection, intercepted_at_mount for both tw10 files and [bay01] arrived. A missing floor cancels entry. Check the view as well because collision and rendering can load independently.
