"""Head-to-head benchmark driver (Go/Wails vs Rust/GPUI). See bench/README.md.

    python bench/run.py [--only size,daemon,mcp,rpc,daemon_ram,runner,open,nav] [--apps go,rust] [--runs 10] [--nav-sessions 5]
"""
import argparse, glob, json, os, sys, time, traceback

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from wmbench import daemon_metrics as dm, gui_metrics as gm
from wmbench.common import *

RESULTS = os.path.join(OUT, "results.json")


def dir_size(path):
    tot = n = 0
    for dp, _, fs in os.walk(path):
        for f in fs:
            try:
                tot += os.path.getsize(os.path.join(dp, f))
                n += 1
            except OSError:
                pass
    return tot, n


def size_metrics(app):
    exe = EXES[app]
    out = {"exe_bytes": os.path.getsize(exe), "exe_sha256": sha256(exe),
           "exe_mtime": time.strftime("%Y-%m-%d %H:%M:%S", time.localtime(os.path.getmtime(exe)))}
    if app == "go":
        try:
            out["build"] = json.load(open(os.path.join(OUT, "go", "BUILD.json")))
        except Exception:
            pass
        wv = glob.glob(r"C:\Program Files (x86)\Microsoft\EdgeWebView\Application\*\msedgewebview2.exe")
        if wv:
            root = os.path.dirname(wv[0])
            out["webview2_runtime_dir"] = root
            out["webview2_runtime_bytes"], out["webview2_runtime_files"] = dir_size(root)
        out["needs_webview2_runtime"] = True
    else:
        out["needs_webview2_runtime"] = False
    gd = os.path.join(GOLDEN, app + "-data")
    if os.path.isdir(gd):
        out["seeded_data_folder_bytes"] = dir_size(gd)[0]
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--only", default="size,daemon,mcp,rpc,daemon_ram,runner,open,nav")
    ap.add_argument("--apps", default="go,rust")
    ap.add_argument("--runs", type=int, default=10, help="measured runs per metric (plus 1 warmup/first run)")
    ap.add_argument("--nav-sessions", type=int, default=5, help="full GUI sessions (nav + RAM + stream) per app")
    ap.add_argument("--rpc-iters", type=int, default=200)
    ap.add_argument("--fresh", action="store_true", help="ignore an existing results.json")
    a = ap.parse_args()
    only = set(a.only.split(","))
    apps = a.apps.split(",")
    for app in apps:
        if not os.path.exists(EXES[app]) or not os.path.isdir(os.path.join(GOLDEN, app + "-data")):
            sys.exit("missing %s binary or golden data: run bench/setup.ps1 first" % app)
    os.makedirs(TMP, exist_ok=True)
    os.makedirs(SHOTS, exist_ok=True)
    res = {} if a.fresh else load_results(RESULTS)
    res.setdefault("meta", {})
    res["meta"].update({"machine": machine_info(), "date": time.strftime("%Y-%m-%d %H:%M:%S"),
                        "python": sys.version.split()[0], "runs": a.runs, "nav_sessions": a.nav_sessions,
                        "rpc_iters": a.rpc_iters, "binaries": {x: EXES[x] for x in apps}})

    def run(metric, app, fn):
        res.setdefault(metric, {})
        t = time.time()
        log("==", metric, app)
        try:
            res[metric][app] = fn()
        except Exception as e:
            traceback.print_exc()
            res[metric][app] = {"error": repr(e)}
        log("==", metric, app, "done in %.0fs" % (time.time() - t))
        save_results(RESULTS, res)

    for app in apps:
        if "size" in only:
            run("size", app, lambda: size_metrics(app))
        if "daemon" in only:
            run("daemon_start_seeded", app, lambda: dm.daemon_start(app, a.runs, True))
            run("daemon_start_empty", app, lambda: dm.daemon_start(app, a.runs, False))
        if "mcp" in only:
            run("mcp_warm_daemon", app, lambda: dm.mcp_round(app, True, a.runs))
            run("mcp_cold_autostart", app, lambda: dm.mcp_round(app, False, a.runs))
        if "rpc" in only:
            run("rpc", app, lambda: dm.rpc_suite(app, a.rpc_iters))
        if "daemon_ram" in only:
            run("daemon_ram", app, lambda: dm.daemon_ram(app, a.runs))
        if "runner" in only:
            run("runner_stream_20k", app, lambda: dm.runner_stream(app, a.runs))
    for app in apps:
        if "open" in only:
            run("gui_open", app, lambda: gm.open_suite(app, a.runs))
    for app in apps:
        if "nav" in only:
            def sessions():
                out = []
                for i in range(a.nav_sessions):
                    log(app, "nav session", i + 1, "of", a.nav_sessions)
                    out.append(gm.nav_session(app, shots=(i == 0)))
                    res.setdefault("gui_sessions", {})[app] = out
                    save_results(RESULTS, res)
                return out
            run("gui_sessions", app, sessions)
    save_results(RESULTS, res)
    cleanup_all()
    for app in apps:
        kill_webview_for(gm.webview_profile(app))
    shutil.rmtree(TMP, ignore_errors=True)
    log("results:", RESULTS)


if __name__ == "__main__":
    main()
