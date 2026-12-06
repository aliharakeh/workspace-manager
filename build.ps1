#!/usr/bin/env pwsh
# Builds the GUI, MCP server and daemon modes into one release executable,
# copies it out of target/, then runs `cargo clean` so no build cache is left.
#   ./build.ps1                    -> build/bin-rust/workspace-manager.exe
#   ./build.ps1 -OutDir <dir>      -> another folder (e.g. when the exe is running)
#   ./build.ps1 -KeepTarget        -> skip `cargo clean` (bench/setup.ps1 keeps its
#                                     files under target/bench)
# Always a release build. The version comes from `git describe` (or the Cargo
# version); set WM_VERSION to override it.
param([string]$OutDir = "build/bin-rust", [switch]$KeepTarget)
$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot

cargo build --release -p workspace-manager
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$exeName = if ($IsWindows -or $env:OS -eq "Windows_NT") { "workspace-manager.exe" } else { "workspace-manager" }
New-Item -ItemType Directory -Force $OutDir | Out-Null
try {
  Copy-Item "target/release/$exeName" (Join-Path $OutDir $exeName) -Force
} catch {
  Write-Warning "Could not overwrite $OutDir/$exeName (is it running?). Stop it or use -OutDir."
  exit 1
}

if (-not $KeepTarget) {
  cargo clean
  if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

Write-Host ""
Write-Host "Built into ${OutDir}:"
Get-ChildItem $OutDir -File |
  Select-Object Name, @{ n = "MB"; e = { [math]::Round($_.Length / 1MB, 1) } } |
  Format-Table
