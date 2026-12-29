#requires -Version 7.2
# Build-only CUDA 12.8.1 tools for the Windows release runner. No driver
# installation or GPU is needed to compile the standalone Cycles kernels.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Destination)
$ErrorActionPreference = 'Stop'
# https://developer.download.nvidia.com/compute/cuda/redist/redistrib_12.8.1.json
$packages = [ordered]@{
    cuda_nvcc   = @('12.8.93', '9fdc70b4271ed9aad4d64cd7076a7d96ec36512d074b9995fe638de669197391')
    cuda_cudart = @('12.8.90', '4a39058fd8519444a81cfc7ae055d136f48d1a31ffa41ae255b35b2edd61e13b')
    cuda_cccl   = @('12.8.90', 'bd8548fa1ae82f92910bebc3079e14bd58c5a92aa64596d46bd610a478cb39d7')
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
