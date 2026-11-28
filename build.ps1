#!/usr/bin/env pwsh
# Builds the GUI, MCP server and daemon modes into one release executable.
#   ./build.ps1                    -> build/bin/workspace-manager.exe
#   ./build.ps1 -OutDir build/bin-rust
# The version comes from `git describe` (or the Cargo version); set WM_VERSION
# to override it.
param([string]$OutDir = "build/bin")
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

Write-Host ""
Write-Host "Built into ${OutDir}:"
Get-ChildItem $OutDir -File |
  Select-Object Name, @{ n = "MB"; e = { [math]::Round($_.Length / 1MB, 1) } } |
  Format-Table
