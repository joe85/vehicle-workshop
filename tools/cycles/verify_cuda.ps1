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
foreach ($kernel in 'kernel_sm_89.cubin.zst','kernel_compute_75.ptx.zst') {
    $file = Get-Item -LiteralPath "$Directory/lib/$kernel" -ErrorAction SilentlyContinue
    if (!$file -or $file.PSIsContainer -or !$file.Length) {
        throw "Missing Cycles GPU kernel in $Directory/lib/$kernel"
    }
}
