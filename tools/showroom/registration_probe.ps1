# Build an original, inert type-89 test resource. For registration only.
# Never use this fixture as a game mode or attach it to an existing program.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$OpenSixCore,
    [Parameter(Mandatory)][string]$NewDirectory
)
$ErrorActionPreference = 'Stop'
Add-Type -Path (Resolve-Path -LiteralPath $OpenSixCore).Path
$ops = [OpenSix.Core.Formats.Gta6.Gta6ScriptOpcodes]
$scriptType = [OpenSix.Core.Formats.Gta6.Gta6Script]
$name = 'vw_registration_probe'
$id = [OpenSix.Core.Hashing.GtaHash]::Joaat($name)
if ($ops::Name(144) -ne 'ret' -or $ops::Length(144) -ne 2) { throw 'Unexpected VM version' }

# Synthetic module, no dependencies, native bindings, objects or game code.
# Layout follows OpenSix Gta6Script. The main entry points to a single return.
$body = [byte[]]::new(0x1C0)
function Write-ProbeWord([int]$Offset, [uint32]$Value) {
    [BitConverter]::GetBytes($Value).CopyTo($body, $Offset)
}
Write-ProbeWord 0x10 $id
Write-ProbeWord 0x18 $scriptType::FormatVersion
[BitConverter]::GetBytes($scriptType::FormatHash).CopyTo($body, 0x1C)
Write-ProbeWord 0xBC ([uint32]::MaxValue)
Write-ProbeWord 0xC0 ([uint32]::MaxValue)
Write-ProbeWord 0xE8 0x500001B0
Write-ProbeWord 0xF8 12
Write-ProbeWord 0x100 0x500001A0
Write-ProbeWord 0x144 1
Write-ProbeWord 0x148 0x50000180
Write-ProbeWord 0x1A4 2
[BitConverter]::GetBytes($ops::Encode(144)).CopyTo($body, 0x1B2)

$module = $scriptType::Load($body)
$badOffset = 0
$code = $module.Disassemble([ref]$badOffset)
if ($badOffset -ne -1 -or $module.NameHash -ne $id -or $module.EntryPoints.Count -ne 1 -or
    $module.Imports.Count -ne 1 -or $module.EncryptedTableCount -ne 0 -or
    $module.EntryPoints[0].CodeOffset -ne $code[1].Offset -or $code[1].Opcode -ne 144 -or
    @($code | Where-Object { $_.Opcode -notin 0,144 }).Count -ne 0) {
    throw 'OpenSix failed to validate the registration fixture'
}
$dir = New-Item -ItemType Directory -Path $NewDirectory -ErrorAction Stop
$path = Join-Path $dir.FullName "$name.zscript"
$file = [IO.BinaryWriter]::new([IO.File]::Open($path, [IO.FileMode]::CreateNew))
try {
    # RSC8 system payload, version 0x31, no graphics section.
    foreach ($word in 0x38435352,0x1F31,($body.Length -bor 3),1) {
        $file.Write([uint32]$word)
    }
    $file.Write($body)
} finally {
    $file.Dispose()
}
Write-Output ("{0} (0x{1:X8}) passed the offline parser. Registration test only." -f $path, $id)
