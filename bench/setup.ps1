#!/usr/bin/env pwsh
# Prepares everything the benchmark needs under target/bench:
#   rust/workspace-manager.exe   release build of the current checkout
#   go/workspace-manager.exe     release build of `master` (Wails) from a temporary git worktree
#   golden/<app>-data            seeded data folders (each binary's own daemon seeds its own)
# Never touches build/bin (the user's running Go app). Use -Force to rebuild the Go binary.
param([switch]$Force, [switch]$SkipSeed, [string]$GoRef = "master")
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
$out = Join-Path $root "target/bench"
New-Item -ItemType Directory -Force "$out/rust", "$out/go", "$out/tmp", "$out/golden" | Out-Null

# ---- Rust ----
$env:WM_VERSION = (git describe --tags --always --dirty).Trim()
& "$PSScriptRoot/../build.ps1" -OutDir "target/bench/rust" -KeepTarget | Out-Null
if ($LASTEXITCODE -ne 0) { throw "rust build failed" }
Write-Host "rust exe: $((Get-Item "$out/rust/workspace-manager.exe").Length) bytes, version $env:WM_VERSION"
Remove-Item Env:WM_VERSION

# ---- Go (master) ----
$goExe = "$out/go/workspace-manager.exe"
if ($Force -or -not (Test-Path $goExe)) {
  foreach ($t in "wails3", "bun", "go") { if (-not (Get-Command $t -ErrorAction SilentlyContinue)) { throw "$t not found (needed to build the Go app)" } }
  $wt = Join-Path $env:TEMP "wm-bench-master-wt"
  if (Test-Path $wt) { git worktree remove --force $wt }
  git worktree add --detach $wt $GoRef | Out-Null
  try {
    Push-Location $wt
    wails3 build            # bindings + bun frontend build + go build (-tags production, -H windowsgui)
    if ($LASTEXITCODE -ne 0) { throw "wails3 build failed" }
    Copy-Item "build/bin/workspace-manager.exe" $goExe -Force
    $info = [ordered]@{
      ref = $GoRef; commit = (git rev-parse HEAD).Trim(); commit_date = (git log -1 --format=%cI).Trim()
      how = "wails3 v3.0.0-beta.34 build in a temporary git worktree of $GoRef; copied to target/bench/go"
      frontend_dist_bytes = (Get-ChildItem frontend/dist -Recurse -File | Measure-Object Length -Sum).Sum
      frontend_dist_files = (Get-ChildItem frontend/dist -Recurse -File | Measure-Object).Count
      wails = (wails3 version 2>&1 | Select-Object -First 1).ToString(); bun = (bun --version).Trim()
    }
    Pop-Location
    $info | ConvertTo-Json | Set-Content "$out/go/BUILD.json"
  } finally {
    if ((Get-Location).Path -ne $root) { Pop-Location -ErrorAction SilentlyContinue }
    Set-Location $root
    git worktree remove --force $wt
  }
}

# ---- seed ----
if (-not $SkipSeed) {
  foreach ($app in "rust", "go") {
    $data = "$out/golden/$app-data"
    if (Test-Path $data) { Remove-Item -Recurse -Force $data }
    python "$PSScriptRoot/seed.py" (Resolve-Path "$out/$app/workspace-manager.exe") $data "$out/golden/projects"
    if ($LASTEXITCODE -ne 0) { throw "seeding $app failed" }
  }
}
