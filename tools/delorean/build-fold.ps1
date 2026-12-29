param([string]$OutputDirectory)
$ErrorActionPreference='Stop'
$repo=(Resolve-Path "$PSScriptRoot\..\..").Path
$sdk="$repo\work\vise-sdk"
$src="$sdk\plugins\vise-menu\src"
$out=if ($OutputDirectory) { $OutputDirectory } else { "$repo\work\bttf-check\fold" }
New-Item -ItemType Directory -Force -Path $out |Out-Null
# Use a private copy. The ordinary menu's tuning bounds must stay unchanged.
$header=Get-Content "$src\vehicle_handling.hpp" -Raw
$expanded=$header -replace 'kMaxCamberDeg\s*=\s*8\.0f;', 'kMaxCamberDeg = 90.0f;'
if($expanded -eq $header){throw 'Unexpected VISE handling header'}
Set-Content "$out\vehicle_handling.hpp" $expanded -Encoding utf8
# Keep VISE's permission checks and exception guards. Its observation already
# queries the wheel regions, but apply() normally queries them again for each
# height, track, basis and dirty flag. Share the cache for one observation only.
$backend=(Get-Content "$src\vehicle_handling.cpp" -Raw).Replace("`r`n","`n")
$start=$backend.IndexOf('bool addr_in_region(')
$end=$backend.IndexOf('template <typename T>')
$observe='LocalRegionCache cache{};' + "`n" + '    std::array<uintptr_t, 4> wheel_ptrs{};'
if($start -lt 0 -or $end -le $start -or !$backend.Contains($observe) -or
    !$backend.Contains('kSlots = 8u;')){throw 'Unexpected VISE wheel backend'}
$region=@'
static thread_local LocalRegionCache wheel_regions{};
bool addr_in_region(uintptr_t addr, size_t bytes, DWORD required_mask) noexcept {
    return wheel_regions.check(addr, bytes, required_mask);
}

'@
$backend=$backend.Substring(0,$start)+$region+"`n"+$backend.Substring($end)
$backend=$backend.Replace('kSlots = 8u;', 'kSlots = 24u;')
$backend=$backend.Replace($observe, "auto& cache = wheel_regions;`n    cache.clear();`n    std::array<uintptr_t, 4> wheel_ptrs{};")
Set-Content "$out\vehicle_handling.cpp" $backend -Encoding utf8
Copy-Item "$PSScriptRoot\fold.cpp" $out -Force
$vswhere="${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$install=& $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
$setup="$install\VC\Auxiliary\Build\vcvars64.bat"
Push-Location $out
try {
    cmd.exe /d /c "call ""$setup"" >nul && cl /nologo /LD /MT /std:c++20 /utf-8 /O2 /EHsc /DNOMINMAX /I""$sdk\sdk\include"" /I""$src"" fold.cpp vehicle_handling.cpp /link /OUT:dmc-fold.asi"
    if($LASTEXITCODE){throw 'Wheel plugin build failed'}
} finally {Pop-Location}
