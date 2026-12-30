# Build Vehicle Workshop on Windows x64

The repository has two Cargo projects. The root workspace builds the converter (`rageconv.exe`). The desktop app (`vehicle-workshop.exe`) lives in `workshop/src-tauri` and runs the converter as a separate process.

| Goal | Start here | Output |
| --- | --- | --- |
| Develop with live reload | [Development](#development) | `workshop\src-tauri\target\debug\vehicle-workshop.exe` |
| Debug the desktop app in RustRover | [RustRover](#rustrover) | Same debug executable with the frontend embedded |
| Run the desktop app without a dev server | [Local release](#local-release) | `workshop\src-tauri\target\release\vehicle-workshop.exe` |
| Distribute a complete build | [Portable ZIP](#portable-zip) | `work\latest\vehicle-workshop.exe` and a ZIP under `work\dist` |

## Prerequisites

- Git for Windows, Node.js 22 with npm, and stable Rust via rustup using the `x86_64-pc-windows-msvc` host.
- Visual Studio 2022 or Build Tools 2022 with **Desktop development with C++**, MSVC v143 x64/x86 tools and a Windows SDK. The Tauri build compiles C++ even for development.
- Microsoft Edge WebView2 Runtime and Microsoft Visual C++ x64 runtime to run the app.
- For RustRover, menu plugins or the portable ZIP, install PowerShell 7.2+ (`pwsh`). In Visual Studio Installer, select **C++ CMake tools for Windows** for CMake (3.24+), CTest and Ninja. The build script looks for Visual Studio's copy if CMake or CTest is missing from `PATH`. The full ZIP build also needs Git LFS.

Open a new PowerShell window after installing the tools. Use PowerShell 7 for packaging. Start each section at the repository root.

```powershell
git clone https://github.com/joe85/vehicle-workshop.git
Set-Location vehicle-workshop
rustup show active-toolchain
node --version
npm.cmd --version
```

If the active Rust host differs, run `rustup toolchain install stable-x86_64-pc-windows-msvc` and `rustup override set stable-x86_64-pc-windows-msvc` in the checkout. Keep both Cargo lockfiles and `workshop/package-lock.json`.

## Development

```powershell
cargo build --release --locked -p rageconv
Set-Location workshop
npm.cmd ci --no-audit --no-fund
npm.cmd run tauri dev
```

Tauri starts Vite on `http://127.0.0.1:1420`, compiles the debug app and opens it. Run the last command again for later sessions. Rebuild the **release** converter after changing its code. The app looks for `target\release\rageconv.exe` in a source checkout.

To compile without launching, run either command from the repository root.

```powershell
# Converter only
cargo build --profile dev --locked

# Desktop app only
cargo build --profile dev --locked --manifest-path workshop/src-tauri/Cargo.toml
```

The default debug build expects Vite to be running. If you launch that EXE directly, start `npm.cmd run dev` in `workshop` first.

## RustRover

1. Open the repository root in RustRover. If the Cargo tool window only lists the converter, attach `workshop/src-tauri/Cargo.toml` as a second Cargo project.
2. Select Node.js 22 and npm as the project's Node runtime and package manager. Install the frontend dependencies once from the repository root with `npm.cmd --prefix workshop ci --no-audit --no-fund`. Repeat after changes to the npm lockfile.
3. Select [Vehicle Workshop](.run/Vehicle%20Workshop.run.xml) in the Run/Debug menu. Set a breakpoint in `main` in `workshop/src-tauri/src/main.rs` and choose **Debug**, or choose **Run** to launch normally.

The npm task runs `build:desktop-deps` before Cargo builds the debug app. It builds the [menu plugins](#menu-plugins), release converter and frontend. Tauri embeds the UI with `tauri/custom-protocol`, so you can debug without starting Vite. Restart the configuration to pick up frontend edits. For live reload, use [Development](#development).

RustRover attaches to the desktop process. The converter runs in a separate process, so breakpoints in `crates/rageconv` need a separate debug session.

## Menu plugins

RustRover runs this step automatically. For live reload or a local release, run it from the repository root before installing vehicles and after editing the plugins.

```powershell
npm.cmd --prefix workshop run build:menu-plugins
```

The first run fetches the pinned VISE SDK into `work\vise-sdk`. The app reads `workshop-browser.asi` from `target\vehicle-browser\Release` and `workshop-vtol.asi` from `target\workshop-vtol\Release`. This step doesn't build Cycles or modify your game installation.

If a previous install reported **Vehicle installation succeeded** followed by a missing menu plugin, the vehicle is already installed. Close the game, restart Workshop with the updated build and use **Settings → Open setup → Workshop menu** to install or update the menu if needed.

## Local release

This builds the desktop app with the frontend embedded. It works from the checkout without building Cycles or the VISE plugins. Previews fall back to the Rust renderer when Cycles is absent.

```powershell
cargo build --release --locked -p rageconv
Set-Location workshop
npm.cmd ci --no-audit --no-fund
npm.cmd run build
cargo build --release --locked --features tauri/custom-protocol --manifest-path src-tauri/Cargo.toml
.\src-tauri\target\release\vehicle-workshop.exe
```

Keep the app in the checkout so it can find the converter and data files. Use the portable ZIP to run it elsewhere.

## Portable ZIP

This section works directly from a fresh clone. The [packaging script](tools/build_workshop.ps1) builds the renderer, three plugins, converter, frontend and desktop app, runs the release tests and packages the runtime files and licenses. It downloads pinned dependencies including Cycles, Blender libraries and the VISE SDK. No game files or NVIDIA GPU are required to build.

Run the following in **one PowerShell 7 session**. The CUDA setup script downloads and verifies the build tools in a new directory and sets environment variables for the current session. The Git settings enable long paths for this session only.

```powershell
git lfs version
$env:GIT_CONFIG_COUNT = '1'
$env:GIT_CONFIG_KEY_0 = 'core.longpaths'
$env:GIT_CONFIG_VALUE_0 = 'true'
.\tools\cycles\setup_cuda.ps1 -Destination .\work\cuda
.\tools\build_workshop.ps1
```

The first Cycles build can spend several minutes compiling CUDA kernels without printing progress.

- **Run locally** with `.\work\latest\vehicle-workshop.exe`.
- **Distribute** `work\dist\<timestamp>\Vehicle-Workshop-windows-x64.zip` and its adjacent `.sha256` file. Extract the whole **Vehicle Workshop** folder before launching. Keep both executables and the `cycles` and `rageconv` folders together.

### Repeat builds

Close any running copy of Workshop from this checkout. To reuse the verified renderer and rebuild the rest, run the following from the root.

```powershell
.\tools\build_workshop.ps1 -CyclesDirectory .\target\release\cycles
```

To rebuild Cycles in a new shell using the existing toolkit, restore its environment instead of running setup again.

```powershell
$env:CUDA_PATH = (Resolve-Path .\work\cuda).Path
$env:CUDA_BIN_PATH = $env:CUDA_PATH
$env:Path = "$env:CUDA_PATH\bin;$env:Path"
.\tools\build_workshop.ps1
```

## Troubleshooting

- **Only `rageconv.exe` appeared.** The root Cargo workspace explicitly excludes the desktop app. Use the desktop manifest or the Tauri command above.
- **`link.exe` missing or Git's `link.exe` runs.** Check the Visual Studio C++ components and Rust MSVC host. Try a VS 2022 x64 Developer PowerShell session.
- **Blank debug window or connection refused.** Check that Vite owns port 1420. Stop any existing Vite server before using `npm.cmd run tauri dev`, which starts its own.
- **Missing `dist` or release app expects localhost.** Run `npm.cmd run build` in `workshop` and build the desktop crate with `--features tauri/custom-protocol`.
- **MSVC error `C1001` in Cycles' `math_float4.h`.** Run `.\tools\build_workshop.ps1` again with the toolkit on `PATH`. It configures [the MSVC 19.43 workaround](tools/cycles/msvc.cmake) for `kernel_avx2.cpp` and reuses completed kernels. A direct retry of an older Ninja build skips that configuration.
- **Missing CUDA kernel or unsupported `sm_120`.** Older Workshop releases can lack `kernel_sm_120.cubin.zst`. Use the pinned CUDA 12.8.1 tools and rebuild Cycles from source. Check that `nvcc.exe --list-gpu-code` includes `sm_120`.
