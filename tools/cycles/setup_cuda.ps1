#requires -Version 7.2
# Build-only CUDA 12.6.3 tools for the Windows release runner. No driver
# installation or GPU is needed to compile the standalone Cycles kernels.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Destination)
$ErrorActionPreference = 'Stop'
# https://developer.download.nvidia.com/compute/cuda/redist/redistrib_12.6.3.json
$packages = [ordered]@{
    cuda_nvcc   = @('12.6.85', '3fb9f76b87c37d02f947354be89b718ad5f2c76b6ab47995265bfa3a068a5e14')
    cuda_cudart = @('12.6.77', '7a313bc0c93b1a50bb03aa9783a199ae70c3b66e2d8084da65e8254a8577b925')
    cuda_cccl   = @('12.6.77', '469b783b6731964170b3d27ae214e97e2a63ec93c57ace3ed4052e6d01261f2e')
}
$root = (New-Item -ItemType Directory -Path $Destination).FullName
foreach ($name in $packages.Keys) {
    $version, $sha = $packages[$name]
    $folder = "$name-windows-x86_64-$version-archive"
    $zip = Join-Path $root "$folder.zip"
    $url = "https://developer.download.nvidia.com/compute/cuda/redist/$name/windows-x86_64/$folder.zip"
    Invoke-WebRequest -Uri $url -OutFile $zip -MaximumRetryCount 2
    if ((Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash -ne $sha) {
        throw "Checksum mismatch for $name"
    }
    [IO.Compression.ZipFile]::ExtractToDirectory($zip, $root)
    Get-ChildItem -LiteralPath "$root/$folder" | Copy-Item -Destination $root -Recurse -Force
}
$env:CUDA_PATH = $root
$env:CUDA_BIN_PATH = $root
$env:Path = "$root/bin;$env:Path"
& "$root/bin/nvcc.exe" --version
if ($LASTEXITCODE) { throw 'CUDA compiler check failed' }
