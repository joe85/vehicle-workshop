#requires -Version 7.2
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Directory)
$ErrorActionPreference = 'Stop'

# --help reports compiled backends even on a runner without an NVIDIA GPU.
# --list-devices only reports hardware usable on the machine running it.
$help = & "$Directory/cycles.exe" --help
if ($LASTEXITCODE -or !($help -match '^\s*--device\s+.*\bCUDA\b')) {
    throw "Cycles in $Directory lacks the CUDA backend. Rebuild with tools/cycles/build.ps1."
}
if (!($help -match '^\s*--workshop-gallery\s')) {
    throw "Cycles in $Directory lacks multi-view rendering. Rebuild with tools/cycles/build.ps1."
}
foreach ($backend in 'cpu','cuda') {
    $file = Get-Item -LiteralPath "$Directory/OpenImageDenoise_device_$backend.dll" -ErrorAction SilentlyContinue
    if (!$file -or $file.PSIsContainer -or !$file.Length) {
        throw "Missing OpenImageDenoise $backend backend in $Directory. Rebuild with tools/cycles/build.ps1."
    }
}
# Preserve native support for previous generations and the PTX fallback.
$kernels = '50','52','60','61','70','75','86','89','120' | ForEach-Object { "kernel_sm_$_.cubin.zst" }
foreach ($kernel in ($kernels + 'kernel_compute_75.ptx.zst')) {
    $file = Get-Item -LiteralPath "$Directory/lib/$kernel" -ErrorAction SilentlyContinue
    if (!$file -or $file.PSIsContainer -or !$file.Length) {
        throw "Missing Cycles GPU kernel in $Directory/lib/$kernel"
    }
}
