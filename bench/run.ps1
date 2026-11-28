#!/usr/bin/env pwsh
# One command for the whole benchmark: builds both binaries and seeds data if needed, runs every
# metric, then writes target/bench/results.json and target/bench/REPORT.md.
#   bench/run.ps1                       # full run (about 40-60 minutes; do not touch the mouse)
#   bench/run.ps1 -Only daemon,rpc      # a subset (size,daemon,mcp,rpc,daemon_ram,runner,open,nav)
#   bench/run.ps1 -Runs 3 -NavSessions 1  # quick smoke run
param([string]$Only = "size,daemon,mcp,rpc,daemon_ram,runner,open,nav", [int]$Runs = 10, [int]$NavSessions = 5,
      [switch]$Setup, [switch]$Fresh)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
if ($Setup -or -not (Test-Path "target/bench/rust/workspace-manager.exe") -or -not (Test-Path "target/bench/golden/go-data")) {
  & "$PSScriptRoot/setup.ps1"
}
$argv = @("$PSScriptRoot/run.py", "--only", $Only, "--runs", $Runs, "--nav-sessions", $NavSessions)
if ($Fresh) { $argv += "--fresh" }
python @argv
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
python "$PSScriptRoot/report.py"
