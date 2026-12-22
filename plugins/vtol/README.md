# VTOL switch for VISE

This experimental plugin requests a flight mode change on planes that the game reports as having vertical flight. It leaves model geometry and rotor animation unchanged.

Workshop installs the switch with new VISE installations and when you install or rebuild a supported aircraft. To install or update it separately, close the game and launcher and open **Settings → Open setup** in Workshop. Choose **Install VTOL switch** or **Update VTOL switch**.

**Controls** · As pilot, tap **E** or hold **L3** (left stick click) for 0.65 seconds. A short L3 tap requests landing gear on release. The plugin reads the physical controller through the VISE menu SDL3 poller, with XInput as a fallback. The switch waits 0.25 seconds for the game to respond before requesting the opposite mode. A HUD notice shows the input, attempt number and result for 3.5 seconds while piloting a plane. Amber means the request did not go through. Check vise.log for lines prefixed with [workshop-vtol]. A request in the log does not confirm a completed transition.

Startup requires VISE to identify build 1.0.2.1. The plugin checks the matched game image size, timestamp and first 16 bytes of four internal functions. These checks cannot verify function semantics or vehicle field offsets.

## Build and test

Use Windows x64, Visual Studio 2022 and CMake 3.24 or newer. The VISE checkout is read from `work/vise-sdk`, or pass `-DVISE_SOURCE=...`.

```powershell
Set-Location plugins\vtol
cmake -S . -B build -G "Visual Studio 17 2022" -A x64 -DGAME_EXE="C:/path/to/game.exe"
cmake --build build --config Release
ctest --test-dir build -C Release --output-on-failure
```

`GAME_EXE` is optional and checks the function addresses against the executable. The checks also build and run on macOS and Linux.
The Windows host test loads the ASI against a mock VISE host and checks startup and shutdown without invoking game functions.
