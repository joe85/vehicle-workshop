#requires -Version 7.2
[CmdletBinding()]
param([switch]$SkipNpmInstall, [string]$CyclesDirectory, [switch]$SkipLatest, [switch]$MenuPluginsOnly)
$ErrorActionPreference = 'Stop'
function Invoke-WorkshopBuildStep {
    param([string]$Program, [string[]]$Arguments)
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Program $Arguments failed ($LASTEXITCODE)" }
}
$previousFlags = $env:CARGO_ENCODED_RUSTFLAGS
$previousPath = $env:Path
Push-Location (Split-Path $PSScriptRoot -Parent)
try {
    $root = (Get-Location).Path
    # The VS installer supplies CMake and CTest without adding them to PATH.
    if (!(Get-Command cmake.exe -ErrorAction SilentlyContinue) -or !(Get-Command ctest.exe -ErrorAction SilentlyContinue)) {
        $vswhere = "${env:ProgramFiles(x86)}/Microsoft Visual Studio/Installer/vswhere.exe"
        $vs = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.CMake.Project -property installationPath
        $bin = "$vs/Common7/IDE/CommonExtensions/Microsoft/CMake/CMake/bin"
        if (!$vs -or !(Test-Path "$bin/cmake.exe") -or !(Test-Path "$bin/ctest.exe")) {
            throw 'Install C++ CMake tools for Windows in Visual Studio Installer or add CMake 3.24+ and CTest to PATH.'
        }
        $env:Path = "$bin;$env:Path"
    }
    # Keep developer home paths out of distributed Rust panic messages and PE debug directories.
    $flags = @("--remap-path-prefix=$env:USERPROFILE=~", '-Clink-arg=/PDBALTPATH:%_PDB%')
    if ($previousFlags) { $flags = @($previousFlags) + $flags }
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
    $cli = Join-Path $root 'target'
    if (!$MenuPluginsOnly) {
        if (!$CyclesDirectory) {
            Invoke-WorkshopBuildStep pwsh @('-NoProfile','-File',"$PSScriptRoot/cycles/build.ps1")
            $CyclesDirectory = "$cli/release/cycles"
        }
        foreach ($file in 'cycles.exe','color/config.ocio','OpenImageDenoise_device_cpu.dll','NOTICE') {
            if (!(Test-Path -LiteralPath "$CyclesDirectory/$file")) { throw "Missing Cycles file $file" }
        }
        # A reused renderer must meet the same requirements as a fresh build.
        & "$PSScriptRoot/cycles/verify_cuda.ps1" -Directory $CyclesDirectory
    }
    # Build the plugins against the VISE 0.9.1 SDK. Never distribute the test menu.
    $sdk = Join-Path $root 'work/vise-sdk'
    $rev = '9fea479fcf67e9f4b1d04b67640e50acb59873b8'
    if (!(Test-Path "$sdk/.git")) {
        Invoke-WorkshopBuildStep git @('init',$sdk)
    }
    # A failed first fetch leaves an empty repository. Retry it on the next launch.
    if (!(git -C $sdk rev-parse --verify --quiet HEAD)) {
        Invoke-WorkshopBuildStep git @('-C',$sdk,'fetch','--depth=1','https://github.com/letilav0/VISE.git',$rev)
        Invoke-WorkshopBuildStep git @('-C',$sdk,'checkout','--detach',$rev)
    }
    if ((git -C $sdk rev-parse HEAD) -ne $rev) { throw "Unexpected VISE checkout in $sdk" }
    $browser = Join-Path $cli 'vehicle-browser'
    Invoke-WorkshopBuildStep cmake @('-S','plugins/vehicle_browser','-B',$browser,'-A','x64',"-DVISE_SOURCE=$sdk",'-DBUILD_TESTING=ON','-DWORKSHOP_RESPAWN_TRACE=OFF')
    $vtol = Join-Path $cli 'workshop-vtol'
    Invoke-WorkshopBuildStep cmake @('-S','plugins/vtol','-B',$vtol,'-A','x64',"-DVISE_SOURCE=$sdk",'-DBUILD_TESTING=ON')
    if ($MenuPluginsOnly) {
        Invoke-WorkshopBuildStep cmake @('--build',$browser,'--config','Release','--target','workshop-browser')
        Invoke-WorkshopBuildStep cmake @('--build',$vtol,'--config','Release','--target','workshop-vtol')
        return
    }
    Invoke-WorkshopBuildStep cmake @('--build',$browser,'--config','Release')
    Invoke-WorkshopBuildStep ctest @('--test-dir',$browser,'-C','Release','--output-on-failure')
    Invoke-WorkshopBuildStep cmake @('--build',$vtol,'--config','Release')
    Invoke-WorkshopBuildStep ctest @('--test-dir',$vtol,'-C','Release','--output-on-failure')
    Invoke-WorkshopBuildStep pwsh @('-NoProfile','-File',"$PSScriptRoot/delorean/build-fold.ps1",'-OutputDirectory',"$cli/dmc-fold")
    $app = Join-Path $root 'workshop/src-tauri/target'
    Invoke-WorkshopBuildStep cargo @('build','--release','--locked','--target-dir',$cli)
    Invoke-WorkshopBuildStep cargo @('test','--release','--locked','--workspace','--target-dir',$cli)
    Push-Location workshop
    try {
        if (!$SkipNpmInstall) { Invoke-WorkshopBuildStep npm.cmd @('ci','--no-audit','--no-fund') }
        Invoke-WorkshopBuildStep npm.cmd @('run','build')
        $flags = @('--release','--locked','--features','tauri/custom-protocol','--manifest-path','src-tauri/Cargo.toml','--target-dir',$app)
        Invoke-WorkshopBuildStep cargo (@('build') + $flags)
        Invoke-WorkshopBuildStep cargo (@('test') + $flags)
    } finally { Pop-Location }
    $output = Join-Path $root ('work/dist/' + (Get-Date -Format 'yyyyMMdd-HHmmss-fff'))
    $folder = (New-Item -ItemType Directory -Path "$output/Vehicle Workshop").FullName
    Copy-Item -LiteralPath $CyclesDirectory -Destination "$folder/cycles" -Recurse
    Copy-Item -LiteralPath "$cli/release/rageconv.exe","$app/release/vehicle-workshop.exe" -Destination $folder
    foreach ($dir in @('rageconv/materials/data','rageconv/validate/data','rageconv/gta6/data')) {
        if (Test-Path -LiteralPath $dir) {
            New-Item -ItemType Directory -Path "$folder/$dir" | Out-Null
            Get-ChildItem -LiteralPath $dir -File | Where-Object Extension -in '.json','.txt' |
                Copy-Item -Destination "$folder/$dir"
        }
    }
    Copy-Item -LiteralPath 'LICENSE','MESHOPTIMIZER-LICENSE.md','workshop/src-tauri/vendor/vise/PREVIEW_NOTICES.md' -Destination $folder
    Copy-Item -LiteralPath "$browser/Release/workshop-browser.asi","$vtol/Release/workshop-vtol.asi","$cli/dmc-fold/dmc-fold.asi" -Destination "$folder/rageconv/"
    Copy-Item -LiteralPath "$sdk/LICENSE" -Destination "$folder/VISE-LICENSE.txt"
    $zip = "$output/Vehicle-Workshop-windows-x64.zip"
    Compress-Archive -LiteralPath $folder -DestinationPath $zip
    (Get-FileHash -LiteralPath $zip).Hash + '  Vehicle-Workshop-windows-x64.zip' |
        Set-Content -Encoding ascii -Path "$zip.sha256"

    # Publish the complete portable app only after packaging succeeds. Keep the
    # previous app with its own ZIP, and never merge stale files into a build.
    $latest = Join-Path $root 'work/latest'
    Split-Path $output -Leaf | Set-Content -Encoding ascii -LiteralPath "$folder/.workshop-build"
    if ($SkipLatest) {
        Write-Host "Workshop app: $folder/vehicle-workshop.exe"
        Write-Output $zip
        return
    }
    $archive = $null
    if (Test-Path -LiteralPath $latest) {
        $stamp = (Get-Content -LiteralPath "$latest/.workshop-build" -Raw).Trim()
        if ($stamp -notmatch '^\d{8}-\d{6}-\d{3}$' -or (Get-Item -LiteralPath $latest).LinkType) {
            throw "Cannot archive an unmanaged folder at $latest"
        }
        $archive = Join-Path $root "work/dist/$stamp/Vehicle Workshop"
        [IO.Directory]::CreateDirectory((Split-Path $archive -Parent)) | Out-Null
        [IO.Directory]::Move($latest, $archive)
    }
    try { [IO.Directory]::Move($folder, $latest) }
    catch {
        if ($archive) { [IO.Directory]::Move($archive, $latest) }
        throw
    }
    Write-Host "Workshop app: $latest/vehicle-workshop.exe"
    Write-Output $zip
} finally {
    $env:Path = $previousPath
    $env:CARGO_ENCODED_RUSTFLAGS = $previousFlags
    Pop-Location
}
