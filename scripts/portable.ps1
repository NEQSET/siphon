# Used by the release workflow (.github/workflows/release.yml):
#
#   scripts/portable.ps1 -Program src-tauri/target/release/siphon.exe -Out Siphon_0.4.0_x64-portable.zip
#
# Packs the program into the ZIP file for people who would rather not run an
# installer. portable.txt next to the program is what tells Siphon to keep
# everything in its own folder (src-tauri/src/paths.rs).

param(
    [Parameter(Mandatory)][string]$Program,
    [Parameter(Mandatory)][string]$Out
)
$ErrorActionPreference = "Stop"

$root = Split-Path $PSScriptRoot
$staging = Join-Path ([IO.Path]::GetTempPath()) "siphon-portable-$([Guid]::NewGuid())"
$folder = New-Item -ItemType Directory (Join-Path $staging "Siphon")
try {
    Copy-Item $Program (Join-Path $folder "Siphon.exe")
    Copy-Item (Join-Path $PSScriptRoot "portable.txt") $folder
    Copy-Item (Join-Path $root "LICENSE") (Join-Path $folder "LICENSE.txt")
    Compress-Archive -Path $folder -DestinationPath $Out -Force
}
finally {
    Remove-Item $staging -Recurse -Force
}
