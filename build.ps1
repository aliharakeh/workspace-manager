#!/usr/bin/env pwsh
# Builds the GUI, MCP server and daemon modes into one release executable,
# copies it out of target/, then runs `cargo clean` so no build cache is left.
#   ./build.ps1                    -> build/bin-rust/workspace-manager.exe
#   ./build.ps1 -KeepTarget        -> skip `cargo clean` (bench/setup.ps1 keeps its
#                                     files under target/bench)
#   ./build.ps1 -OutDir <dir>      -> another folder; only bench/setup.ps1 uses it
#   ./build.ps1 -CloseOnly         -> only close the running copy, no build
# Before building, any running copy of the target exe (GUI, daemon or mcp) is
# closed: the GUI and mcp clients first (they would restart the daemon), then
# the daemon with server.stop (it stops the apps it runs).
# Always a release build. The version comes from `git describe` (or the Cargo
# version); set WM_VERSION to override it.
param([string]$OutDir = "build/bin-rust", [switch]$KeepTarget, [switch]$CloseOnly)
$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot

$onWindows = $IsWindows -or $env:OS -eq "Windows_NT"
$exeName = if ($onWindows) { "workspace-manager.exe" } else { "workspace-manager" }
$target = [System.IO.Path]::GetFullPath((Join-Path $OutDir $exeName))

# The running copies of the target exe, with their command lines.
function Get-TargetProcesses {
  $procs = if ($onWindows) {
    Get-CimInstance Win32_Process -Filter "Name='$exeName'" |
      ForEach-Object { [pscustomobject]@{ Id = $_.ProcessId; Path = $_.ExecutablePath; CommandLine = $_.CommandLine } }
  } else {
    Get-Process -Name "workspace-manager" -ErrorAction SilentlyContinue |
      ForEach-Object { [pscustomobject]@{ Id = $_.Id; Path = $_.Path; CommandLine = $_.CommandLine } }
  }
  @($procs | Where-Object { $_.Path -and [string]::Equals($_.Path, $target, [StringComparison]::OrdinalIgnoreCase) })
}

# The mode a process runs in, from its command line: daemon, mcp or gui.
function Get-Mode($proc) {
  if ($proc.CommandLine -match '\sdaemon(\s|$)') { return "daemon" }
  if ($proc.CommandLine -match '\smcp(\s|$)') { return "mcp" }
  return "gui"
}

# The data folder the daemon uses (as wm_api::data_dir).
function Get-DataDir {
  if ($env:WM_DATA_DIR) { return $env:WM_DATA_DIR }
  if ($onWindows) {
    $base = if ($env:LOCALAPPDATA) { $env:LOCALAPPDATA } else { Join-Path $env:USERPROFILE "AppData/Local" }
    return Join-Path $base "workspace-manager"
  }
  if ($IsMacOS) { return Join-Path $env:HOME "Library/Application Support/workspace-manager" }
  $base = if ($env:XDG_DATA_HOME) { $env:XDG_DATA_HOME } else { Join-Path $env:HOME ".local/share" }
  return Join-Path $base "workspace-manager"
}

# Asks the daemon to stop through its TCP endpoint (hello with the token, then
# server.stop). Returns whether the request was answered.
function Request-DaemonStop {
  $endpointFile = Join-Path (Get-DataDir) "wmd.endpoint"
  if (-not (Test-Path $endpointFile)) { return $false }
  try {
    $endpoint = Get-Content $endpointFile -Raw | ConvertFrom-Json
    $hostName, $port = $endpoint.addr -split ':(?=\d+$)'
    $client = [System.Net.Sockets.TcpClient]::new()
    $client.ReceiveTimeout = 15000
    $client.Connect($hostName, [int]$port)
    $stream = $client.GetStream()
    $writer = [System.IO.StreamWriter]::new($stream)
    $writer.AutoFlush = $true
    $reader = [System.IO.StreamReader]::new($stream)
    $hello = @{ id = 1; method = "hello"; params = @{ kind = "agent"; name = "build.ps1"; version = "build"; token = $endpoint.token } }
    $writer.WriteLine(($hello | ConvertTo-Json -Compress))
    $null = $reader.ReadLine()
    $writer.WriteLine((@{ id = 2; method = "server.stop"; params = @{} } | ConvertTo-Json -Compress))
    # Skip pushed events until the reply to the stop arrives.
    for ($i = 0; $i -lt 100; $i++) {
      $line = $reader.ReadLine()
      if ($null -eq $line) { break }
      if ($line -match '"id"\s*:\s*2') { break }
    }
    $client.Close()
    return $true
  } catch {
    return $false
  }
}

function Wait-Exit([int[]]$ids, [int]$seconds) {
  $deadline = (Get-Date).AddSeconds($seconds)
  while ((Get-Date) -lt $deadline) {
    if (-not (Get-Process -Id $ids -ErrorAction SilentlyContinue)) { return $true }
    Start-Sleep -Milliseconds 250
  }
  return $false
}

function Close-RunningApp {
  $running = Get-TargetProcesses
  if ($running.Count -eq 0) { return }
  Write-Host "Closing the running $target before building:"
  foreach ($p in $running) { Write-Host ("  pid {0} ({1})" -f $p.Id, (Get-Mode $p)) }

  # The clients first: the GUI and the mcp servers start the daemon again on
  # demand. The GUI is asked to close its window before it is ended.
  foreach ($p in $running | Where-Object { (Get-Mode $_) -ne "daemon" }) {
    $proc = Get-Process -Id $p.Id -ErrorAction SilentlyContinue
    if (-not $proc) { continue }
    if ((Get-Mode $p) -eq "gui" -and $proc.MainWindowHandle -ne 0) {
      $null = $proc.CloseMainWindow()
      if (Wait-Exit @($p.Id) 10) { continue }
    }
    Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
  }
  $null = Wait-Exit @($running.Id) 5

  # Then the daemon, cleanly: server.stop stops the apps it runs and releases
  # the data folder. A daemon of another data folder (WM_DATA_DIR) does not
  # answer this one's endpoint and is ended.
  $daemons = @(Get-TargetProcesses | Where-Object { (Get-Mode $_) -eq "daemon" })
  if ($daemons.Count -gt 0) {
    $asked = Request-DaemonStop
    if (-not ($asked -and (Wait-Exit $daemons.Id 20))) {
      Write-Warning "The daemon did not stop with server.stop; ending it."
      $daemons | ForEach-Object { Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue }
      $null = Wait-Exit $daemons.Id 5
    }
  }
}

# Closes every running copy; repeats when one came back (another client
# restarted the daemon meanwhile).
function Close-All {
  for ($pass = 1; $pass -le 3; $pass++) {
    Close-RunningApp
    if ((Get-TargetProcesses).Count -eq 0) { return }
  }
  $left = Get-TargetProcesses
  Write-Error "Could not close $target (pids $($left.Id -join ', '))."
  exit 1
}

Close-All
if ($CloseOnly) { exit 0 }

cargo build --release -p workspace-manager
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

New-Item -ItemType Directory -Force $OutDir | Out-Null
# A client may have restarted it during the build: close it again.
Close-All
try {
  Copy-Item "target/release/$exeName" $target -Force
} catch {
  Write-Warning "Could not overwrite $target (is it running?)."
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
