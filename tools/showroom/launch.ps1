# Only launch a purpose-built, private test runner. Never install this in a play profile.
[CmdletBinding()]
param(
    [switch]$PrepareOnly,
    [string]$Instance = 'studio',
    [switch]$Direct,
    [ValidatePattern('^(all|[a-zA-Z0-9_-]{1,128}_gta5)$')]
    [string]$PhotoModel,
    [ValidateNotNullOrEmpty()]
    [string[]]$Shots,
    [switch]$Day,
    [switch]$Night,
    [switch]$Both,
    [ValidateNotNullOrEmpty()]
    [string]$Before,
    [string]$BeforeLabel,
    [string]$AfterLabel,
    [ValidateSet('Race', 'Vice')]
    [string]$Mural,
    [string]$OpenRageCli = 'D:\Downloads\openrage-0.2.0-windows-x64\openrage-cli.exe'
)
$ErrorActionPreference = 'Stop'
if ($Mural -and (!$PhotoModel -or $PhotoModel -eq 'all')) { throw 'Choose one installed car for the mural preview.' }
$wallOptions = @()
if ($Mural) { $wallOptions = @('--mural', (Get-Culture).TextInfo.ToTitleCase($Mural.ToLowerInvariant())) }
if (($Day -and $Night) -or ($Both -and ($Day -or $Night))) {
    throw 'Choose only one of -Day, -Night or -Both.'
}
if (($Day -or $Night -or $Both -or $Shots) -and !$PhotoModel) { $PhotoModel = 'all' }
$photoOptions = @()
if ($Shots) { $photoOptions += @('--shots', ($Shots -join ',')) }
if ($Day) { $photoOptions += '--day' }
if ($Night) { $photoOptions += '--night' }
if ($Both) { $photoOptions += '--both' }
if ($Before) {
    if (!$PhotoModel -or $PrepareOnly) { throw 'Use -Before with a photo run. Choose -PhotoModel all or one installed model.' }
    $photoOptions += @('--before', (Get-Item -LiteralPath $Before).FullName)
    if ($BeforeLabel) { $photoOptions += @('--before-label', $BeforeLabel) }
    if ($AfterLabel) { $photoOptions += @('--after-label', $AfterLabel) }
} elseif ($BeforeLabel -or $AfterLabel) {
    throw 'Use -Before when labeling a comparison.'
}
if ($Direct -and !$PSBoundParameters.ContainsKey('Instance')) { $Instance = 'direct-bay' }
if ($PhotoModel) {
    if (!$Direct -or $PSBoundParameters.ContainsKey('Instance')) { throw 'Photos require -Direct and a dedicated runner.' }
    $Instance = if ($PhotoModel -eq 'all') { 'photo-fleet' } else { 'photo-studio' }
    if (Get-Process -Name vodka -ErrorAction SilentlyContinue) { throw 'Close VODKA before staging a vehicle.' }
}
$version = if ($PhotoModel -eq 'all') { 'Fleet-Bay01-v1' } elseif ($Direct) { 'Direct-Bay01-v1' } else { 'Bay01-v1' }
$entry = if ($Direct) { 'direct.luau' } else { 'bay01.luau' }
if ($Instance -notmatch '^[A-Za-z0-9_-]+$') { throw 'Use a simple test directory name.' }
$repo = (Get-Item -LiteralPath $PSScriptRoot).Parent.Parent.FullName
$work = Join-Path $repo "work\$Instance"
$root = Join-Path $work 'runner'
$marker = Join-Path $root '.workshop-bay01'
$config = Get-Content -LiteralPath (Join-Path $env:APPDATA 'app.skuza.vodka\launcher-config.json') -Raw | ConvertFrom-Json
$game = Join-Path $config.paths.gameDir 'game_scarlett_master.exe'
if (!(Test-Path -LiteralPath $game -PathType Leaf)) { throw 'Check the game path in VODKA.' }
if (!(Test-Path -LiteralPath $marker)) {
    if (Test-Path -LiteralPath $root) { throw "Unrecognized or incomplete test folder. Use a new -Instance name." }
    $src = Split-Path -Parent $config.paths.larpExe
    $data = Join-Path $config.paths.dataDir '7952987A'
    if (Get-Process -Name vodka -ErrorAction SilentlyContinue) { throw 'Close VODKA before copying the test profile.' }
    $bundle = Get-Content -LiteralPath "$src\vise-bundle.json" -Raw | ConvertFrom-Json
    if ($bundle.target_build -ne '1.0.2.1' -or $bundle.version -ne '0.9.10') {throw 'This experiment was tested with the VISE 0.9.10 runner bundle for 1.0.2.1.'}
    $scratch = Join-Path $work ('assets-' + [Guid]::NewGuid().ToString('N'))
    $mapOptions = @()
    if ($PhotoModel -eq 'all') { $mapOptions = @('--fleet') }
    python -B "$PSScriptRoot\build.py" $config.paths.gameDir $scratch @mapOptions
    if ($LASTEXITCODE -ne 0) { throw 'Map build failed.' }
    if ($Direct) {
        if (!(Test-Path -LiteralPath $OpenRageCli -PathType Leaf)) { throw 'Specify the installed OpenRAGE CLI with -OpenRageCli.' }
        python -B "$PSScriptRoot\build_direct.py" $config.paths.gameDir $OpenRageCli $scratch
        if ($LASTEXITCODE -ne 0) { throw 'Direct boot build failed.' }
    }
    New-Item -ItemType Directory -Path $root | Out-Null
    foreach ($sub in 'plugins','scripts','data\7952987A') {
        New-Item -ItemType Directory -Path "$root\$sub" | Out-Null
    }
    foreach ($item in 'vodka.exe','SDL3.dll','vise_core.dll','xinput1_4.dll','plugins\vise-vfs.asi','plugins\vise-luau.asi','plugins\vise-textures.asi','D3D12','dlss','profiles','shader-replace','streamline') {
        Copy-Item -LiteralPath "$src\$item" -Destination "$root\$item" -Recurse
    }
    Copy-Item -LiteralPath "$scratch\mods" -Destination "$root\mods" -Recurse
    if ($Direct) {
        # Only the local player and display settings, never story slots.
        $profiles = Get-ChildItem -Path "$data\saves\*\*\*" -Directory |
            Where-Object { $_.Name -match '^(Player|SettingsProfileSettings)~' }
        foreach ($profile in $profiles) {
            $dest = Join-Path "$root\data\7952987A\saves" ($profile.Parent.Parent.Name + '\' + $profile.Parent.Name)
            New-Item -ItemType Directory -Path $dest -Force | Out-Null
            Copy-Item -LiteralPath $profile.FullName -Destination $dest -Recurse
        }
    } else {
        Copy-Item -LiteralPath "$data\saves" -Destination "$root\data\7952987A\saves" -Recurse
    }
    Copy-Item -LiteralPath "$data\settings.ini" -Destination "$root\data\7952987A\settings.ini"
    Copy-Item -LiteralPath $config.paths.bindings -Destination "$root\bindings.ini"
    Copy-Item -LiteralPath "$PSScriptRoot\$entry" -Destination "$root\scripts\$entry"
    Copy-Item -LiteralPath "$PSScriptRoot\vise.ini" -Destination "$root\vise.ini"
    Set-Content -LiteralPath $marker -Value $version -Encoding Ascii
}
if ((Get-Content -LiteralPath $marker -Raw).Trim() -ne $version) { throw 'Wrong test profile version.' }
if ($Direct) {
    $story = Join-Path $root 'mods\stream\story000.zscript'
    $sha = [Security.Cryptography.SHA256]::Create()
    try {
        $digest = [BitConverter]::ToString($sha.ComputeHash([IO.File]::ReadAllBytes($story))).Replace('-','')
    } finally { $sha.Dispose() }
    if ($digest -ne 'A4BD402BD65CF666C7DC77CA47680418DC8E7F99B4D3EDE0C8E81E7BE56E06DA') {
        throw 'Unexpected Story000 resource. Use a fresh direct instance.'
    }
    if (Get-ChildItem -Path "$root\data\7952987A\saves\*\*\SARC*" -Directory -ErrorAction SilentlyContinue) {
        throw 'Story slots found in the isolated profile. Use a fresh direct instance.'
    }
}
foreach ($item in 'vodka.exe',"scripts\$entry",'mods\stream\tw10_06_11.zbn','mods\stream\tw10_06_hd_11_68_100.zmap','mods\common\data\levels\americas\area.meta','mods\stream\addon\vw_bay01.zdr','mods\stream\addon\vw_bay01.ztyp') {
    if (!(Test-Path -LiteralPath "$root\$item" -PathType Leaf)) { throw "Test profile is missing $item" }
}
if ($PhotoModel) {
    $vehicleRoot = Join-Path (Split-Path -Parent $config.paths.larpExe) 'mods\stream\vehicles'
    python -B "$PSScriptRoot\photos.py" stage $PhotoModel "$vehicleRoot" @photoOptions @wallOptions
    if ($LASTEXITCODE -ne 0) { throw 'Vehicle staging failed.' }
    python -B "$PSScriptRoot\photos.py" scenery $PhotoModel $config.paths.gameDir @wallOptions
    if ($LASTEXITCODE -ne 0) { throw 'Photo scenery build failed.' }
    $plugin = Join-Path (Split-Path -Parent $config.paths.larpExe) 'plugins\vise-textures.asi'
    Copy-Item -LiteralPath $plugin -Destination "$root\plugins\vise-textures.asi" -Force
    Copy-Item -LiteralPath "$PSScriptRoot\direct.luau" -Destination "$root\scripts\direct.luau" -Force
    Copy-Item -LiteralPath "$PSScriptRoot\quiet.luau" -Destination "$root\scripts\quiet.luau" -Force
}
if ($PrepareOnly) { Write-Output "Ready $root"; return }
if (Get-Process -Name vodka -ErrorAction SilentlyContinue) { throw 'Close the previous VODKA session first.' }
# Scope these settings to the new process, even when invoked from a developer shell.
$settings = @{
    LARP_GAME_DIR=$config.paths.gameDir
    LARP_CACHE_DIR=$config.paths.cacheDir
    LARP_DATA_DIR="$root\data"
    LARP_SHADER_REPLACE="$root\shader-replace"
    LARP_DLSS_PATH="$root\dlss"
    LARP_STREAMLINE_DIR="$root\streamline"
    LARP_MNK_BINDINGS="$root\bindings.ini"
    LARP_NO_MODS='1'
    LARP_LAZY_PIPELINES='1'
    LARP_INPUT_SCRIPT="$PSScriptRoot\startup.txt"
    LARP_PERF_OVERLAY='0'
    LARP_RT='hardware'
    LARP_SUBRENDER_WORKERS='8'
    VISE_DEV_BRIDGE='0'
    VISE_MENU_OVERLAY='dx12'
}
if ($PhotoModel) {
    $settings.VISE_DEV_BRIDGE='1'
    $settings.VISE_DEV_BRIDGE_PORT=[string](Get-Random -Minimum 49152 -Maximum 65536)
    $settings.VISE_DEV_BRIDGE_TOKEN=[Guid]::NewGuid().ToString('N')
    if (Test-Path -LiteralPath "$root\vise.log") {
        Move-Item -LiteralPath "$root\vise.log" -Destination "$work\previous.log" -Force
    }
}
$previous = @{}
try {
    foreach ($key in $settings.Keys) {
        $previous[$key] = [Environment]::GetEnvironmentVariable($key)
        [Environment]::SetEnvironmentVariable($key,$settings[$key])
    }
    $process = Start-Process -FilePath "$root\vodka.exe" -WorkingDirectory $root -WindowStyle Hidden -ArgumentList @('run',('"'+$game+'"'),'--execute','--console','series-x','--','-skipToIIS') -RedirectStandardOutput "$work\title.log" -RedirectStandardError "$work\error.log" -PassThru
    if ($PhotoModel) {
        Write-Host "Waiting for Bay 01 and $PhotoModel..."
        for ($i=0; $i -lt 360; $i++) {
            if ($process.HasExited) { throw "Showroom closed. Check $work\error.log" }
            if (Test-Path -LiteralPath "$root\vise.log") {
                $line = Get-Content -LiteralPath "$root\vise.log" -Tail 60 | Where-Object { $_ -match '\[direct\] (ready|stopped)' } | Select-Object -Last 1
                if ($line -match '\[direct\] stopped') { throw $line }
                if ($line -match '\[direct\] ready, ground 36\.000, camera (\d+)') {
                    python -B "$PSScriptRoot\photos.py" capture $PhotoModel $Matches[1] @photoOptions @wallOptions
                    if ($LASTEXITCODE -ne 0) { throw 'Photo session failed.' }
                    return
                }
            }
            Start-Sleep -Milliseconds 500
        }
        throw "Timed out waiting for the showroom. Check $root\vise.log"
    }
} finally {
    foreach ($key in $previous.Keys) { [Environment]::SetEnvironmentVariable($key,$previous[$key]) }
}
