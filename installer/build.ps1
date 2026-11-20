# Builds Pado's MSI from a release pado-native.exe, the same way here and in the release workflow.
#
#   powershell -ExecutionPolicy Bypass -File installer\build.ps1 -Exe <pado-native.exe> [-Out dist]
#
# The version is the workspace's (Cargo.toml's [workspace.package]): the file is named after all of
# it (Pado-1.0.0-rc.1-x64.msi) and the MSI takes its numbers only (1.0.0), as Windows Installer
# allows no more. Needs WiX v5 (`dotnet tool install --global wix --version 5.0.2`). Prints the
# MSI's path.
param(
  [Parameter(Mandatory = $true)][string]$Exe,
  [string]$Out = 'dist'
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$manifest = Get-Content (Join-Path $repo 'Cargo.toml') -Raw
if ($manifest -notmatch '(?ms)^\[workspace\.package\].*?^version\s*=\s*"([^"]+)"') { throw 'no version in Cargo.toml''s [workspace.package]' }
$version = $Matches[1]
$numbers = ($version -split '[-+]')[0]
if ($numbers -notmatch '^\d+\.\d+\.\d+$') { throw "the version $version does not start with three numbers" }
if (-not (Test-Path $Exe)) { throw "no $Exe" }
New-Item -ItemType Directory -Force $Out | Out-Null
$msi = Join-Path (Resolve-Path $Out) "Pado-$version-x64.msi"
wix build (Join-Path $PSScriptRoot 'pado.wxs') -arch x64 -d "Version=$numbers" -d "ExePath=$(Resolve-Path $Exe)" -d "RepoDir=$repo" -o $msi
if ($LASTEXITCODE -ne 0) { throw "wix build failed ($LASTEXITCODE)" }
# wix leaves the symbols file beside the MSI; only the MSI is shipped.
Remove-Item -ErrorAction SilentlyContinue ([IO.Path]::ChangeExtension($msi, '.wixpdb'))
$msi
