# Local sandbox. Never points at the user's normal save folder or mod installation.
[CmdletBinding()]
param([switch]$Quiet)
$ErrorActionPreference='Stop'
$work=(Resolve-Path "$PSScriptRoot\..\..\work\bttf-check").Path
$root=Join-Path $work 'runner'
if(Get-Process -Name vodka -ErrorAction SilentlyContinue){throw 'Close the current VODKA session first.'}
if(!(Test-Path "$root\mods\stream\vehicles\dmc12_gta5\addon\dmc12_gta5_hi.zft")){throw 'Missing private DMC-12 conversion.'}
if(!(Test-Path "$root\plugins\dmc-fold.asi")){throw 'Missing private wheel plugin.'}
Copy-Item "$PSScriptRoot\dmc.luau","$PSScriptRoot\spawn.luau","$PSScriptRoot\flight_audio.luau","$PSScriptRoot\dmc_fx.luau","$PSScriptRoot\test_protection.luau" "$root\scripts\" -Force
Copy-Item "$PSScriptRoot\cabin.luau" "$root\scripts\" -Force
foreach($layer in 'lift','thrust'){
    if(!(Test-Path "$root\scripts\dmc\$layer.wav")){Write-Warning "Missing $layer.wav. See the flight audio instructions in README.md."}
}
$script=Get-Content "$PSScriptRoot\quiet.luau" -Raw
if(!$Quiet){$script=$script.Replace('local enabled=true','local enabled=false')}
$script |Set-Content "$root\scripts\quiet.luau" -Encoding ascii
$config=Get-Content -LiteralPath "$env:APPDATA\app.skuza.vodka\launcher-config.json" -Raw | ConvertFrom-Json
$game=Join-Path $config.paths.gameDir 'game_scarlett_master.exe'

$settings=@{
    LARP_GAME_DIR=$config.paths.gameDir
    LARP_CACHE_DIR=$config.paths.cacheDir
    LARP_DATA_DIR="$root\data"
    LARP_SHADER_REPLACE="$root\shader-replace"
    LARP_DLSS_PATH="$root\dlss"
    LARP_STREAMLINE_DIR="$root\streamline"
    LARP_MNK_BINDINGS="$root\bindings.ini"
    LARP_NO_MODS='1'
    LARP_LAZY_PIPELINES='1'
    LARP_INPUT_SCRIPT="$work\inputs.txt"
    LARP_PERF_OVERLAY='0'
    LARP_RT='hardware'
    LARP_SUBRENDER_WORKERS='8'
    VISE_DEV_BRIDGE='0'
    VISE_MENU_OVERLAY='dx12'
}
$original=@{}
try {
    foreach($key in $settings.Keys) {
        $original[$key]=[Environment]::GetEnvironmentVariable($key,'Process')
        [Environment]::SetEnvironmentVariable($key,$settings[$key],'Process')
    }
    $p=Start-Process -FilePath "$root\vodka.exe" -WorkingDirectory $root -WindowStyle Hidden -ArgumentList @('run',('"'+$game+'"'),'--execute','--console','series-x','--','-skipToIIS') -RedirectStandardOutput "$work\title.log" -RedirectStandardError "$work\error.log" -PassThru
} finally {
    foreach($key in $original.Keys) {
        [Environment]::SetEnvironmentVariable($key,$original[$key],'Process')
    }
}
Write-Host 'In free roam, stand in an open area and press U. H toggles flight and landing.'
Write-Host 'WASD to fly, Page Up/Down for height, Shift to boost. J opens doors. T arms, Y selects a date.'
Write-Host 'Click the left stick to fly or land. Pull back to climb, push forward to descend.'
Write-Host 'Tap D-pad Down to cycle dates. Hold D-pad Up to arm or cancel time travel.'
$p.WaitForExit()
if($p.ExitCode){throw "Game exited with code $($p.ExitCode). See $work\error.log."}
