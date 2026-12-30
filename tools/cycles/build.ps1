#requires -Version 7.2
[CmdletBinding()]
param([switch]$StageOnly)
$ErrorActionPreference = 'Stop'
function Invoke-CheckedTool {
    $program = $args[0]
    $arguments = $args[1..($args.Count - 1)]
    & $program @arguments
    if ($LASTEXITCODE) { throw "$($args[0]) failed ($LASTEXITCODE)" }
}
$root = (Resolve-Path "$PSScriptRoot/../..").Path
$work = "$root/work"
$src = "$work/cycles-src"
$libs = "$src/lib/windows_x64"
$runtime = "$work/cyc-runtime"
$dest = "$root/target/release/cycles"
$rev = '21981b16bd43ffe5012c689155d9c470d7ab811c'
$patch = "$PSScriptRoot/workshop.patch"
$errorsPatch = "$PSScriptRoot/errors.patch"
if (!(Test-Path "$src/.git")) {
    if ($StageOnly) { throw 'Build Cycles first' }
    Invoke-CheckedTool git init $src
    Invoke-CheckedTool git -C $src config core.autocrlf false
    Invoke-CheckedTool git -C $src remote add origin https://github.com/blender/cycles.git
}
if (!(Test-Path "$src/CMakeLists.txt") -and !$StageOnly) {
    Invoke-CheckedTool git -C $src fetch --depth=1 origin $rev
    Invoke-CheckedTool git -C $src checkout --detach $rev
}
if ((git -C $src rev-parse HEAD) -ne $rev) { throw "Unexpected Cycles checkout in $src" }
if (!$StageOnly) {
    $old = $env:GIT_LFS_SKIP_SMUDGE
    try {
        $env:GIT_LFS_SKIP_SMUDGE = '1'
        Invoke-CheckedTool git -C $src submodule update --init --depth 1 --checkout lib/windows_x64
    } finally { $env:GIT_LFS_SKIP_SMUDGE = $old }
    $include = 'OpenImageIO/**,openexr/**,openjph/**,imath/**,openimagedenoise/**,embree/**,tbb/**,pugixml/**,zlib/**,zstd/**,pthreads/**,fmt/**,openpgl/**,opencolorio/**,jpeg/**,png/**,openjpeg/**,webp/**,epoxy/**,dpcpp/lib/sycl9.lib,dpcpp/bin/sycl9.dll,dpcpp/bin/ur_loader.dll,dpcpp/bin/ur_win_proxy_loader.dll,level-zero/**,aom/**,dpcpp/bin/ur_adapter_level_zero*.dll'
    Invoke-CheckedTool git -C $libs lfs pull "--include=$include" '--exclude=**/*.pdb,**/*_d.dll,**/*_d.lib,**/*_debug.*'
    foreach ($change in $patch,$errorsPatch) {
        git -C $src apply --reverse --check $change 2>$null
        if ($LASTEXITCODE) { Invoke-CheckedTool git -C $src apply $change }
    }
}
if ((git -C $libs rev-parse HEAD) -ne '877c39f494ea17402a1d9ce8cc078bddb754cc74') { throw 'Unexpected library revision' }
Invoke-CheckedTool git -C $src apply --reverse --check $patch
Invoke-CheckedTool git -C $src apply --reverse --check $errorsPatch
if (!$StageOnly) {
    $vs = & "${env:ProgramFiles(x86)}/Microsoft Visual Studio/Installer/vswhere.exe" -version '[17.0,18.0)' -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if ($LASTEXITCODE -or !$vs) { throw 'The Cycles build requires Visual Studio 2022 with the x64 C++ tools.' }
    & "$vs/Common7/Tools/Launch-VsDevShell.ps1" -Arch amd64 -HostArch amd64 -SkipAutomaticLocation
    $compiler = (Get-Command cl.exe -CommandType Application).Source
    if (!$compiler.StartsWith("$vs\", [StringComparison]::OrdinalIgnoreCase)) {
        throw "Expected the VS 2022 compiler under $vs, found $compiler"
    }
    Write-Host "Cycles CUDA host compiler: $compiler"
    $env:Path = "$vs/Common7/IDE/CommonExtensions/Microsoft/CMake/Ninja;"+$env:Path
    # Cycles skips unsupported architectures. Pin CMake to the compiler checked
    # here so an older system installation or cache cannot override setup_cuda.
    $nvcc = Get-Command nvcc.exe -CommandType Application -TotalCount 1 -ErrorAction SilentlyContinue
    if (!$nvcc -or 'sm_120' -notin (& $nvcc.Source --list-gpu-code)) {
        throw 'Building Cycles requires nvcc with sm_120 support. Run ./tools/cycles/setup_cuda.ps1 -Destination ./work/cuda in this PowerShell session first.'
    }
    $cudaRoot = Split-Path (Split-Path $nvcc.Source -Parent) -Parent
    $cuda = @("-DCUDA_TOOLKIT_ROOT_DIR:PATH=$cudaRoot", "-DCUDA_NVCC_EXECUTABLE:FILEPATH=$($nvcc.Source)")
    $disabled = 'HYDRA_RENDER_DELEGATE','USD','ALEMBIC','OPENSUBDIV','OPENVDB','NANOVDB','OSL','DEVICE_OPTIX','DEVICE_HIP','DEVICE_ONEAPI'
    $off = $disabled | ForEach-Object { "-DWITH_CYCLES_$_=OFF" }
    Invoke-CheckedTool cmake -S $src -B "$work/cyc-native" -G Ninja -DCMAKE_BUILD_TYPE=Release "-DCMAKE_INSTALL_PREFIX=$runtime" `
        "-DCMAKE_PROJECT_Cycles_INCLUDE:FILEPATH=$PSScriptRoot/msvc.cmake" `
        -DWITH_CYCLES_STANDALONE=ON -DWITH_CYCLES_DEVICE_CUDA=ON -DWITH_CYCLES_CUDA_BINARIES=ON -DWITH_CUDA_DYNLOAD=ON @cuda @off
    Invoke-CheckedTool cmake --build "$work/cyc-native" --target install --parallel 8
}
foreach ($item in (Get-Content "$PSScriptRoot/data.json" -Raw | ConvertFrom-Json)) {
    $file = "$work/$($item.path)"
    if (!(Test-Path $file) -and !$StageOnly) {
        New-Item -ItemType Directory -Force (Split-Path $file) | Out-Null
        Invoke-WebRequest $item.url -OutFile "$file.part"
        if ((Get-FileHash "$file.part").Hash -ne $item.sha256) { throw "Checksum mismatch for $file" }
        Move-Item -LiteralPath "$file.part" -Destination $file
    }
    if ((Get-FileHash $file).Hash -ne $item.sha256) { throw "Checksum mismatch for $file" }
    $out = "$dest/" + ($item.path -replace '^ocio-source/', 'color/' -replace '^cyc-notices/', 'license/blender/')
    New-Item -ItemType Directory -Force (Split-Path $out) | Out-Null
    Copy-Item -LiteralPath $file -Destination $out
}
Get-ChildItem $runtime -File -Filter '*.dll' | Where-Object {
    $_.Name -notmatch '^(OpenColorIO_d_|openjph\..*d\.dll|OpenImageDenoise_device_(cuda|hip|sycl))'
} | Copy-Item -Destination $dest
Copy-Item "$src/LICENSE" -Destination "$dest/LICENSE.txt"
Copy-Item -LiteralPath "$src/AUTHORS",$patch,$errorsPatch,"$PSScriptRoot/NOTICE" -Destination $dest
$kernels = Get-Content "$work/cyc-native/install_manifest.txt" | Where-Object { $_ -match '/lib/kernel_.*\.(cubin|ptx)\.zst$' }
if (!($kernels -match '/lib/kernel_sm_120\.cubin\.zst$')) {
    throw 'The Cycles build did not produce a native RTX 50-series kernel. Check the cached CUDA compiler in work/cyc-native.'
}
New-Item -ItemType Directory -Force "$dest/lib" | Out-Null
Copy-Item -LiteralPath $kernels -Destination "$dest/lib"
Copy-Item -LiteralPath "$runtime/license" -Destination $dest -Force -Recurse
Copy-Item "$libs/embree/share/doc/embree4/*.txt" -Destination "$dest/license"
Copy-Item "$runtime/cycles.exe" -Destination $dest
& "$PSScriptRoot/verify_cuda.ps1" -Directory $dest

