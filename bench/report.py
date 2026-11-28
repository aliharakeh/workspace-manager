"""Turns target/bench/results.json into target/bench/REPORT.md (tables, ratios, methodology).

Hand-written observations live in target/bench/observations.md and are appended when present.
"""
import json, os, statistics, sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "target", "bench")
R = json.load(open(os.path.join(OUT, "results.json")))


def g(d, *path, default=None):
    for p in path:
        if d is None:
            return default
        try:
            d = d[p]
        except (KeyError, TypeError, IndexError):
            return default
    return d


def fnum(v, unit):
    if v is None:
        return "n/a"
    if unit == "ms":
        return "%.1f" % v if v >= 10 else "%.2f" % v
    if unit == "s":
        return "%.3f" % v
    if unit == "mb":
        return "%.1f" % v
    if unit == "us":
        return "%.0f" % v
    return "%.3g" % v


def ratio(go, rust):
    if not go or not rust:
        return "n/a"
    r = rust / go
    return "%.2fx" % r


def sec_ms(sm):
    """series summary in seconds -> dict of ms values"""
    if not sm or not sm.get("n"):
        return None
    return {k: sm[k] * 1000 for k in ("median", "p90", "min", "max")}


def row_series(name, metric_go, metric_rust, scale=1000.0, unit="ms", first=True):
    """Both are `series` dicts: {first_run, samples, summary}."""
    def cells(m):
        if not m or "summary" not in m or not m["summary"].get("n"):
            return ["n/a"] * 5
        s = m["summary"]
        return [fnum(s[k] * scale, unit) for k in ("median", "p90", "min", "max")] + [fnum(m["first_run"] * scale if m["first_run"] is not None else None, unit)]
    cg, cr = cells(metric_go), cells(metric_rust)
    mg = g(metric_go, "summary", "median")
    mr = g(metric_rust, "summary", "median")
    return "| %s | %s | %s | %s |" % (name, " / ".join(cg[:4]) + " (first %s)" % cg[4], " / ".join(cr[:4]) + " (first %s)" % cr[4], ratio(mg, mr))


HDR = "| Metric | Go: median / p90 / min / max | Rust: median / p90 / min / max | Rust/Go (median) |\n|---|---|---|---|"


def table(rows):
    return HDR + "\n" + "\n".join(rows) + "\n"


def mb(v):
    return v / 1e6 if v is not None else None


def build():
    L = []
    meta = R.get("meta", {})
    mach = meta.get("machine", {})
    sizes = R.get("size", {})
    L.append("# Workspace Manager: Go (Wails + React) vs Rust (GPUI) benchmark\n")
    L.append("Generated %s by `bench/run.ps1` (`bench/report.py`). Raw samples: `target/bench/results.json`.\n" % meta.get("date", ""))
    L.append("Every cell is `median / p90 / min / max` over %s measured runs after discarding 1 warmup run; the warmup (the first, cold-file-cache run) is shown as `first`. Ratio is Rust / Go, so below 1.00x means Rust is better (lower) for time, memory and size.\n" % meta.get("runs"))

    # ---- headline
    L.append("## Headline\n")
    H = []
    def add(name, go, rust, unit):
        H.append("| %s | %s | %s | %s |" % (name, fnum(go, unit), fnum(rust, unit), ratio(go, rust)))
    def med(metric, app, *path):
        v = g(R, metric, app, *path, "summary", "median")
        return v
    add("Executable size (MB)", mb(g(sizes, "go", "exe_bytes")), mb(g(sizes, "rust", "exe_bytes")), "mb")
    add("Daemon start to `hello` (ms)", *(None if med("daemon_start_seeded", a, "to_hello_s") is None else med("daemon_start_seeded", a, "to_hello_s") * 1000 for a in ("go", "rust")), "ms")
    add("Daemon `server.stop` to exit (ms)", *(None if med("daemon_start_seeded", a, "stop_to_exit_s") is None else med("daemon_start_seeded", a, "stop_to_exit_s") * 1000 for a in ("go", "rust")), "ms")
    add("MCP spawn to `initialize` (ms)", *(None if med("mcp_warm_daemon", a, "spawn_to_initialize_s") is None else med("mcp_warm_daemon", a, "spawn_to_initialize_s") * 1000 for a in ("go", "rust")), "ms")
    for mode in ("cold", "warm"):
        add("GUI open (%s): window visible (ms)" % mode, *(None if med("gui_open", a, mode, "t_window_s") is None else med("gui_open", a, mode, "t_window_s") * 1000 for a in ("go", "rust")), "ms")
        add("GUI open (%s): content settled (ms)" % mode, *(None if med("gui_open", a, mode, "t_ready_s") is None else med("gui_open", a, mode, "t_ready_s") * 1000 for a in ("go", "rust")), "ms")
    def sess(app, f):
        ss = g(R, "gui_sessions", app) or []
        ss = [s for s in ss if isinstance(s, dict) and "idle" in s]
        vals = [f(s) for s in ss]
        vals = [v for v in vals if v is not None]
        return statistics.median(vals) if vals else None
    add("App switch: first paint (ms)", *(sess(a, lambda s: g(s, "app_switch", "first_paint_s", "summary", "median")) and sess(a, lambda s: g(s, "app_switch", "first_paint_s", "summary", "median")) * 1000 for a in ("go", "rust")), "ms")
    add("App switch: settled (ms)", *(sess(a, lambda s: g(s, "app_switch", "settled_s", "summary", "median")) and sess(a, lambda s: g(s, "app_switch", "settled_s", "summary", "median")) * 1000 for a in ("go", "rust")), "ms")
    add("Tab switch: first paint (ms)", *(sess(a, lambda s: g(s, "tab_switch", "all_first_paint_s", "median")) and sess(a, lambda s: g(s, "tab_switch", "all_first_paint_s", "median")) * 1000 for a in ("go", "rust")), "ms")
    add("Tab switch: settled (ms)", *(sess(a, lambda s: g(s, "tab_switch", "all_settled_s", "median")) and sess(a, lambda s: g(s, "tab_switch", "all_settled_s", "median")) * 1000 for a in ("go", "rust")), "ms")
    add("GUI RAM idle: private bytes, GUI tree (MB)", *(sess(a, lambda s: g(s, "idle", "mem", "gui_private", "median_mb")) for a in ("go", "rust")), "mb")
    add("GUI RAM idle: working set, GUI tree (MB)", *(sess(a, lambda s: g(s, "idle", "mem", "gui_ws", "median_mb")) for a in ("go", "rust")), "mb")
    add("GUI RAM peak after 20k-line stream: private (MB)", *(sess(a, lambda s: g(s, "stream", "mem", "gui_private", "peak_mb")) for a in ("go", "rust")), "mb")
    add("Daemon RAM loaded with 30 apps: private (MB)", *(None if med("daemon_ram", a, "loaded_private") is None else med("daemon_ram", a, "loaded_private") / 1e6 for a in ("go", "rust")), "mb")
    L.append("| Metric | Go | Rust | Rust/Go |\n|---|---|---|---|\n" + "\n".join(H) + "\n")

    # ---- sizes
    L.append("## 1. Binary and output size\n")
    gs, rs = sizes.get("go", {}), sizes.get("rust", {})
    L.append("| | Go (Wails) | Rust (GPUI) |\n|---|---|---|")
    L.append("| Executable | %s bytes (%.1f MB) | %s bytes (%.1f MB) |" % (format(gs.get("exe_bytes", 0), ","), gs.get("exe_bytes", 0) / 1e6, format(rs.get("exe_bytes", 0), ","), rs.get("exe_bytes", 0) / 1e6))
    L.append("| Embedded frontend assets (`frontend/dist`) | %s bytes in %s files (inside the exe) | none |" % (format(int(g(gs, "build", "frontend_dist_bytes", default=0)), ","), g(gs, "build", "frontend_dist_files", default="?")))
    L.append("| Needs WebView2 runtime | yes (shared, evergreen, not bundled): %s bytes in %s files on this machine (`%s`) | no |" % (format(gs.get("webview2_runtime_bytes", 0), ","), gs.get("webview2_runtime_files", "?"), gs.get("webview2_runtime_dir", "?")))
    L.append("| Seeded data folder | %s bytes | %s bytes |\n" % (format(gs.get("seeded_data_folder_bytes", 0), ","), format(rs.get("seeded_data_folder_bytes", 0), ",")))
    L.append("Installed footprint: Go is the exe plus the system-wide WebView2 runtime (already present on Windows 11; the NSIS installer only adds a bootstrapper when it is missing), Rust is the single exe (statically linked, system DirectX/DirectWrite).\n")

    # ---- daemon
    L.append("## 2. Daemon and MCP start-up (ms)\n")
    rows = []
    for key, label in (("daemon_start_seeded", "seeded data"), ("daemon_start_empty", "fresh empty data folder")):
        for m, nm in (("to_hello_s", "spawn to `hello` OK"), ("to_workspaces_list_s", "spawn to `workspaces.list` returned"), ("stop_to_exit_s", "`server.stop` to process exit")):
            rows.append(row_series("daemon, %s: %s" % (label, nm), g(R, key, "go", m), g(R, key, "rust", m)))
    for key, label in (("mcp_warm_daemon", "daemon already running"), ("mcp_cold_autostart", "cold, daemon auto-started")):
        for m, nm in (("spawn_to_initialize_s", "spawn to `initialize` reply"), ("tools_list_s", "`tools/list` round trip"), ("tools_call_wm_overview_s", "`tools/call wm_overview` round trip")):
            rows.append(row_series("MCP, %s: %s" % (label, nm), g(R, key, "go", m), g(R, key, "rust", m)))
    L.append(table(rows))
    L.append("MCP `tools/list` reports %s tools (Go) and %s tools (Rust). `wm_overview` result ok: Go %s, Rust %s.\n" % (g(R, "mcp_warm_daemon", "go", "tools_count"), g(R, "mcp_warm_daemon", "rust", "tools_count"), g(R, "mcp_warm_daemon", "go", "call_ok"), g(R, "mcp_warm_daemon", "rust", "call_ok")))
    if "runner_stream_20k" in R:
        L.append("Daemon-only runner throughput (`runner.start` of a command printing 20,000 ANSI lines, no GUI):\n")
        L.append(table([row_series("start to process exit (ms)", g(R, "runner_stream_20k", "go", "start_to_exit_s"), g(R, "runner_stream_20k", "rust", "start_to_exit_s")),
                        row_series("daemon private peak (MB)", g(R, "runner_stream_20k", "go", "daemon_private_peak_bytes"), g(R, "runner_stream_20k", "rust", "daemon_private_peak_bytes"), 1e-6, "mb")]))

    # ---- GUI open
    L.append("## 3. GUI opening speed (ms from process spawn)\n")
    rows = []
    for mode, label in (("cold", "cold: fresh data folder copy, no daemon running (GUI auto-starts it)"), ("warm", "warm: daemon already running"), ("cold_empty_datadir", "cold, empty data folder")):
        for m, nm in (("t_window_s", "main window visible"), ("t_first_paint_s", "first painted change"), ("t_ready_s", "content painted and stable")):
            rows.append(row_series("%s: %s" % (mode if mode != "cold_empty_datadir" else "cold empty", nm), g(R, "gui_open", "go", mode, m), g(R, "gui_open", "rust", mode, m)))
    L.append(table(rows))
    L.append("Frame polling interval (median): Go %.1f ms, Rust %.1f ms (the measurement resolution).\n" % (g(R, "gui_open", "go", "cold", "frame_interval_ms_median", default=0), g(R, "gui_open", "rust", "cold", "frame_interval_ms_median", default=0)))

    # ---- RPC
    L.append("## 4a. Daemon RPC latency (200 iterations, unix socket, GUI client; ms)\n")
    L.append("| Call | Go median / p90 / p99 | Rust median / p90 / p99 | Rust/Go (median) | Go payload B | Rust payload B |\n|---|---|---|---|---|---|")
    for call in (g(R, "rpc", "go") or {}):
        a, b = g(R, "rpc", "go", call), g(R, "rpc", "rust", call)
        if not b or "latency_ms" not in a:
            continue
        la, lb = a["latency_ms"], b["latency_ms"]
        L.append("| `%s` | %s / %s / %s | %s / %s / %s | %s | %d | %d |" % (call, fnum(la["median"], "ms"), fnum(la["p90"], "ms"), fnum(la["p99"], "ms"), fnum(lb["median"], "ms"), fnum(lb["p90"], "ms"), fnum(lb["p99"], "ms"), ratio(la["median"], lb["median"]), a["payload_bytes_mean"], b["payload_bytes_mean"]))
    L.append("\nLatency includes the Python/ctypes client overhead (identical for both); payload is the mean response line size over 30 rotating apps.\n")

    # ---- GUI nav
    L.append("## 4b. Real GUI navigation (input to repaint; ms)\n")
    L.append("Per session: 12 sidebar app clicks (first = warm-up), then 11 cycles of the tabs Templates, Run config, Notes, Env. Samples pooled over %s session(s) per app; the first sample of each session is excluded. 'First paint' is the first frame differing from the pre-click frame; 'settled' is the last frame that still changed (then 300 ms quiet).\n" % meta.get("nav_sessions"))
    def pooled(app, getter):
        out = []
        for s in (g(R, "gui_sessions", app) or []):
            if isinstance(s, dict) and "idle" in s:
                out += getter(s) or []
        return out
    from_stats = lambda xs: (statistics.median(xs) * 1000, sorted(xs)[int(0.9 * (len(xs) - 1))] * 1000, min(xs) * 1000, max(xs) * 1000) if xs else None
    rows = []
    def nrow(name, getter):
        a, b = pooled("go", getter), pooled("rust", getter)
        sa, sb = from_stats(a), from_stats(b)
        f = lambda s, n: " / ".join(fnum(x, "ms") for x in s) + " (n=%d)" % n if s else "n/a"
        rows.append("| %s | %s | %s | %s |" % (name, f(sa, len(a)), f(sb, len(b)), ratio(sa[0] if sa else None, sb[0] if sb else None)))
    nrow("app switch: first paint", lambda s: g(s, "app_switch", "first_paint_s", "samples"))
    nrow("app switch: settled", lambda s: g(s, "app_switch", "settled_s", "samples"))
    for tab in ("Templates", "Run config", "Notes", "Env"):
        nrow("tab %s: first paint" % tab, lambda s, tab=tab: g(s, "tab_switch", tab, "first_paint_s", "samples"))
        nrow("tab %s: settled" % tab, lambda s, tab=tab: g(s, "tab_switch", tab, "settled_s", "samples"))
    L.append(table(rows))
    misses = {a: sum((g(s, "app_switch", "misses", default=0) + g(s, "tab_switch", "misses", default=0)) for s in (g(R, "gui_sessions", a) or []) if isinstance(s, dict) and "idle" in s) for a in ("go", "rust")}
    L.append("Clicks that produced no visible change (misses): Go %d, Rust %d.\n" % (misses["go"], misses["rust"]))

    # ---- RAM / CPU
    L.append("## 5. RAM and CPU\n")
    L.append("GUI tree = GUI process plus WebView2 children for Go (daemon excluded); daemon measured separately. MB = 1e6 bytes. Values are the median over %s session(s) of the per-session figure.\n" % meta.get("nav_sessions"))
    def srow(name, f, unit="mb"):
        a, b = sess("go", f), sess("rust", f)
        return "| %s | %s | %s | %s |" % (name, fnum(a, unit), fnum(b, unit), ratio(a, b))
    rows = []
    for phase, key in (("idle after open (10 s)", "idle"), ("during navigation", "navigation_ram"), ("during/after 20k-line stream", None)):
        for k, kn in (("gui_private", "GUI private"), ("gui_ws", "GUI working set"), ("daemon_private", "daemon private"), ("daemon_ws", "daemon working set")):
            for stat in ("median_mb", "peak_mb"):
                if key == "idle" and stat == "median_mb":
                    nm = "%s, %s, steady (median of samples)" % (phase, kn)
                elif stat == "peak_mb":
                    nm = "%s, %s, peak" % (phase, kn)
                else:
                    nm = "%s, %s, steady (median of samples)" % (phase, kn)
                if key:
                    rows.append(srow(nm, lambda s, key=key, k=k, stat=stat: g(s, key, "mem", k, stat) if key == "idle" else g(s, key, k, stat)))
                else:
                    rows.append(srow(nm, lambda s, k=k, stat=stat: g(s, "stream", "mem", k, stat)))
    rows.append(srow("after stream settled, GUI private", lambda s: g(s, "stream", "steady_after_mb", "gui_private")))
    rows.append(srow("after stream settled, GUI working set", lambda s: g(s, "stream", "steady_after_mb", "gui_ws")))
    rows.append(srow("GUI process count (idle)", lambda s: g(s, "idle", "mem", "procs"), "n"))
    L.append("| Phase / measure (MB) | Go | Rust | Rust/Go |\n|---|---|---|---|\n" + "\n".join(rows) + "\n")
    L.append("CPU time (seconds of CPU, sum over the GUI tree / daemon):\n")
    rows = [srow("GUI idle, per 10 s (s)", lambda s: g(s, "idle", "gui_cpu_s_per_10s"), "s"),
            srow("daemon idle, per 10 s (s)", lambda s: g(s, "idle", "daemon_cpu_s_per_10s"), "s"),
            srow("GUI during navigation flow (s)", lambda s: g(s, "navigation_cpu_s", "gui"), "s"),
            srow("daemon during navigation flow (s)", lambda s: g(s, "navigation_cpu_s", "daemon"), "s"),
            srow("GUI during 20k-line stream (s)", lambda s: g(s, "stream", "cpu_s", "gui"), "s"),
            srow("daemon during 20k-line stream (s)", lambda s: g(s, "stream", "cpu_s", "daemon"), "s"),
            srow("20k stream: runner.start to process exit (s)", lambda s: g(s, "stream", "process_exit_after_s"), "s"),
            srow("20k stream: runner.start to last GUI repaint (s)", lambda s: g(s, "stream", "gui_last_paint_after_s"), "s")]
    L.append("| Measure | Go | Rust | Rust/Go |\n|---|---|---|---|\n" + "\n".join(rows) + "\n")
    L.append("Daemon alone (10 runs, process private bytes / working set, MB):\n")
    rows = []
    for k, nm in (("empty_idle_private", "idle, empty data, private"), ("empty_idle_ws", "idle, empty data, working set"), ("seeded_idle_private", "idle, seeded data, private"), ("seeded_idle_ws", "idle, seeded data, working set"),
                  ("loaded_private", "after loading all 30 apps' data, private"), ("loaded_ws", "after loading all 30 apps' data, working set"), ("loaded_peak_private", "peak while loading, private"), ("loaded_peak_ws", "peak while loading, working set")):
        rows.append(row_series(nm, g(R, "daemon_ram", "go", k), g(R, "daemon_ram", "rust", k), 1e-6, "mb"))
    L.append(table(rows))

    L.append(METHOD.replace("@@MACHINE@@", json.dumps({k: v for k, v in mach.items() if k != "raw"}, indent=1)).replace("@@GO@@", json.dumps(g(sizes, "go", "build"), indent=1)))
    obs = os.path.join(OUT, "observations.md")
    if os.path.exists(obs):
        L.append(open(obs, encoding="utf-8").read())
    return "\n".join(L)


METHOD = """## Methodology

Machine (from the run):

```
@@MACHINE@@
```

Binaries

- Rust: `build.ps1` release build of the current checkout (`rust-migration`), copied to `target/bench/rust/`; `WM_VERSION` set to `git describe`.
- Go: `master` (`f89c6d9`) built with `wails3 build` (v3.0.0-beta.34, bun 1.4.4) in a temporary git worktree (removed afterwards) and copied to `target/bench/go/`. The user's own `build/bin/workspace-manager.exe` was never launched, overwritten or killed; its copy (made first) was older than the `master` HEAD commit date, so it was not used. Build info: see `target/bench/go/BUILD.json`:
```
@@GO@@
```
- Both are release builds (`strip`, Go `-s -w -trimpath -tags production -H windowsgui`).

Isolation and fairness

- Every run gets its own copy of a seeded data folder (`WM_DATA_DIR` always set). Each binary's own daemon seeded its own data (`bench/seed.py`): 5 workspaces, 30 apps, 2 config sets per app with 40 env vars each (10 percent private), 3 templates, 4 run configurations and 4 notes per app. `bench/setup.ps1` rebuilds and reseeds.
- The Wails app has no single-instance lock (no `SingleInstance` option in `main.go`), and the daemon lock is per data folder, so the copy can run next to the user's instance. WebView2 would otherwise share the user's profile (`%APPDATA%`/same exe name), so every Go GUI run sets `WEBVIEW2_USER_DATA_FOLDER` to its own folder under `target/bench/tmp` (persisting across the runs of one series, so the first run includes profile creation).
- Only processes started by the benchmark are touched (tracked by PID tree; WebView2 leftovers are matched by their private profile folder). Daemons are stopped with `server.stop`.
- Window: both GUIs are placed at the same outer size (1280x860, client 1264x821) and kept topmost so the screen capture sees them.

How each metric is measured (`bench/wmbench/`)

1. Size: file size on disk; Go frontend assets from `frontend/dist`; WebView2 runtime folder size from `Program Files (x86)\\Microsoft\\EdgeWebView`.
2. Daemon: `perf_counter` from just before `CreateProcess(<exe> daemon)` until a `hello` over the AF_UNIX socket succeeds (connect retried every ~1 ms), then `workspaces.list`; `server.stop` until the process handle signals. MCP: `<exe> mcp` over pipes, newline-delimited JSON-RPC: `initialize`, `tools/list`, and `tools/call wm_overview` (the first call that needs the daemon; it triggers the daemon auto-start in the cold variant).
3. GUI open: spawn, poll the process tree's top-level windows (`EnumWindows`) until a visible window larger than 400x300 exists ("window visible"). From then on the client area is captured by `BitBlt` from the screen DC every ~10-20 ms; "first painted change" is the first frame differing (more than 2 percent of pixels) from the first captured frame; "content painted and stable" is the first frame from which three consecutive frames match the final settled frame (under 0.5 percent of pixels differ). Cold = fresh data folder copy and no daemon (the GUI auto-starts it); warm = daemon already running. The screenshots in `target/bench/shots` were read to check the final frames are the real content.
4a. RPC: `perf_counter` around send/recv of one request line on a persistent connection (client `gui` kind), 20 warmup then 200 timed iterations per call, rotating over the 30 apps; payload = bytes of the response line.
4b. GUI navigation: Win32 `SendInput` mouse clicks at coordinates read from screenshots (sidebar rows 6 apps in Storefront, 6 in Platform; tab strip Templates/Run config/Notes/Env); layouts differ between the two UIs (the Go sidebar scrolls differently and tab positions differ), so the same flow uses per-app coordinates. Time runs from the button release to the first frame differing from the pre-click frame ("first paint") and to the last frame that still changed before 300 ms of quiet ("settled"). Verified by reading screenshots of each flow (`target/bench/shots/nav-*`). Capture polling loop interval is about 10-25 ms, so values below ~25 ms are indistinguishable.
5. RAM: `GetProcessMemoryInfo` (working set and private bytes) summed over the GUI process tree (for Go: the GUI plus msedgewebview2 children), the daemon separately, sampled every 250 ms in a thread. CPU: `GetProcessTimes` (kernel+user) over the same process sets. Flow per session (warm daemon): 3 s settle, 10 s idle, navigation flow, then `runner.start` over RPC of `python bench/emit.py 20000` (20,000 ANSI lines, about 1.5 MB) for the app whose Logs tab is open, until the process exits and the screen is stable for 1.5 s, then 2 s more for the steady value. Sessions are repeated (`--nav-sessions`).
6. Startup trace for the Rust app: not done.

Limits

- Screen polling sets a floor of roughly 10-25 ms on GUI timings; the first-paint numbers are upper bounds on the true latency, and DWM adds up to a frame of delay for both apps equally.
- Private bytes for the Go daemon include the Go runtime heap reservation; working set is the better comparison of resident memory, but both are reported.
- Python overhead (about 20-40 microseconds per RPC) is included in the RPC latencies for both.
- GUI RAM and navigation are measured over the number of sessions given by `--nav-sessions` per app (default 5, not 10) because each session takes about 70 s; each session still contains 11 app clicks and 44 tab clicks.
- Single machine, laptop CPU, no thermal control; background load from other processes (a hung Go instance of the user's own app is running) was not removed.
"""

if __name__ == "__main__":
    text = build()
    with open(os.path.join(OUT, "REPORT.md"), "w", encoding="utf-8") as f:
        f.write(text)
    print("wrote", os.path.join(OUT, "REPORT.md"))
