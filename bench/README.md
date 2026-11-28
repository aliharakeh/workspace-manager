# Go vs Rust benchmark

Head-to-head performance profile of the original Go/Wails+React app (`master`) and the Rust/GPUI port
(this branch) on Windows 11. One command:

```powershell
bench/run.ps1                              # setup if needed, run everything, write the report
bench/run.ps1 -Only daemon,mcp,rpc         # subset: size,daemon,mcp,rpc,daemon_ram,runner,open,nav
bench/run.ps1 -Runs 3 -NavSessions 1       # quick smoke run
bench/run.ps1 -Setup                       # force rebuild + reseed first
```

Results: `target/bench/results.json` (raw samples + summaries), `target/bench/REPORT.md`, screenshots in
`target/bench/shots`. Nothing under `target/` is committed.

The GUI metrics drive the real mouse and read the screen: **do not use the mouse or keyboard, and keep other
windows off the top, while the `open` and `nav` stages run** (about 30 minutes for the full run). The run
takes over the cursor.

## Requirements

- Windows 11, PowerShell 7 (`pwsh`), Python 3.12+ with `numpy` and `pillow` (`pip install numpy pillow`).
- Rust toolchain (for `build.ps1`); `wails3` v3.0.0-beta.34, `bun` and `go` on PATH to build `master`.
- WebView2 runtime (present on Windows 11).

## Files

| File | Role |
|---|---|
| `setup.ps1` | Builds the Rust exe (`build.ps1 -OutDir target/bench/rust`), builds `master` with `wails3 build` in a temporary git worktree (`target/bench/go`, `BUILD.json` records commit and tool versions; the worktree is removed), then seeds `target/bench/golden/<app>-data` with each binary's own daemon. Never touches `build/bin`. |
| `seed.py` | Seeds a data folder over RPC: 5 workspaces, 30 apps, 2 config sets x 40 env vars per app, templates, run configs (the `dev` config prints 20k lines through `emit.py`), notes. Works with both daemons. |
| `emit.py` | The 20,000-line ANSI output generator used for the terminal streaming test. |
| `run.py` | Driver; writes `results.json` incrementally. |
| `report.py` | `results.json` to `REPORT.md` (appends `target/bench/observations.md` when it exists). |
| `wmbench/rpc.py` | AF_UNIX JSON-lines client through winsock (Python has no `AF_UNIX` on Windows). |
| `wmbench/win.py` | ctypes helpers: process trees, working set / private bytes / CPU time, `EnumWindows`, `BitBlt` screen capture, `SendInput`. |
| `wmbench/daemon_metrics.py` | Daemon start/stop, MCP round trips, RPC latency and payloads, daemon RAM, runner throughput. |
| `wmbench/gui_metrics.py` | GUI open timing, navigation flows, RAM/CPU sampling, terminal streaming. |

## Isolation

- Every run uses its own copy of the golden data folder under `target/bench/tmp` via `WM_DATA_DIR`, deleted after use.
- The Go GUI gets its own `WEBVIEW2_USER_DATA_FOLDER` so it never shares a WebView2 browser process with a user's running
  instance. The Wails app has no single-instance lock, and the daemon lock is per data folder.
- Only processes the benchmark started are killed (PID tree, plus WebView2 processes whose command line contains the
  benchmark profile folder). Daemons are stopped with `server.stop`.

## Click coordinates

The two UIs have different layouts, so `gui_metrics.LAYOUT` holds the client-relative click targets (sidebar app rows,
tab strip) read from screenshots of both apps at a 1264x821 client area. If a UI changes, update them and check
`target/bench/shots/nav-*.png`. The run reports clicks that changed nothing as `misses`.
