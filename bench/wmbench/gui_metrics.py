"""GUI metrics: open speed, navigation latency, RAM and CPU, terminal streaming."""
import os, subprocess, sys, threading, time

import numpy as np

from . import win
from .common import *
from .daemon_metrics import sock_of
from .rpc import connect_retry

PERF = time.perf_counter
WIN_POS = (20, 20, 1280, 860)

# Client-relative click targets, read from screenshots of both UIs at a 1264x821 client area
# (see bench/README.md). Sidebar apps in order: Storefront x6, Platform x6, Data Pipeline x6.
LAYOUT = {
    "rust": {"app_y": lambda i: [131 + 30 * i, 348 + 30 * (i - 6), 565 + 30 * (i - 12)][min(i // 6, 2)],
             "app_x": 100, "tab_y": 177, "tabs": {"Env": 303, "Templates": 370, "Run config": 457, "Notes": 531, "Git": 582, "Logs": 631}},
    "go": {"app_y": lambda i: [153 + 32 * i, 377 + 32 * (i - 6), 601 + 32 * (i - 12)][min(i // 6, 2)],
           "app_x": 100, "tab_y": 197, "tabs": {"Env": 346, "Templates": 430, "Run config": 537, "Notes": 629, "Git": 697, "Logs": 760}},
}
# 12 distinct apps visited by the navigation flow (the first click is a warm-up)
NAV_APPS = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]
TABS_CYCLE = ["Templates", "Run config", "Notes", "Env"]


def webview_profile(app):
    return os.path.join(TMP, "wv2-" + app)


class Gui:
    """One GUI process (plus, for Go, its WebView2 tree) and, optionally, a daemon we started."""

    def __init__(self, app, data_dir, warm):
        self.app, self.data_dir, self.warm = app, data_dir, warm
        self.exe = EXES[app]
        self.env = child_env(data_dir, WEBVIEW2_USER_DATA_FOLDER=webview_profile(app))
        self.dproc = None
        self.proc = None
        self.hwnd = None
        self.g = None
        self.t0 = None

    def start(self):
        if self.warm:
            self.dproc = spawn([self.exe, "daemon"], env=self.env)
            connect_retry(sock_of(self.data_dir), kind="gui").close()
            time.sleep(0.5)
        self.t0 = PERF()
        self.proc = spawn([self.exe], env=self.env, creationflags=0)
        return self.t0

    def daemon_pids(self):
        out = []
        for pid, (ppid, name) in win.process_table().items():
            if name.lower() == "workspace-manager.exe" and pid != self.proc.pid:
                ip = win.image_path(pid)
                if ip and os.path.normcase(ip) == os.path.normcase(self.exe):
                    out.append(pid)
        return out

    def mem(self):
        dp = self.daemon_pids()
        gws, gpr, gn, per = win.tree_mem([self.proc.pid], exclude=dp)
        dws = dpr = 0
        for d in dp:
            m = win.mem(d)
            if m:
                dws += m[0]
                dpr += m[1]
        return {"gui_ws": gws, "gui_private": gpr, "gui_procs": gn, "daemon_ws": dws, "daemon_private": dpr}

    def cpu(self):
        dp = self.daemon_pids()
        g = win.tree_cpu([self.proc.pid], exclude=dp)
        d = sum(win.cpu_seconds(p) or 0 for p in dp)
        return g, d

    def locate(self):
        return win.main_window(win.tree(self.proc.pid))

    def attach_grabber(self):
        x, y, w, h = win.client_rect(self.hwnd)
        if self.g and (self.g.x, self.g.y, self.g.w, self.g.h) == (x, y, w, h):
            return
        if self.g:
            self.g.close()
        self.g = win.Grabber(x, y, w, h)

    def place(self):
        win.place(self.hwnd, *WIN_POS)
        time.sleep(0.4)
        self.attach_grabber()

    def close(self):
        if self.g:
            self.g.close()
            self.g = None
        if self.proc is not None:
            kill_tree(self.proc.pid)
        stop_daemon(self.data_dir, self.dproc)
        for p in self.daemon_leftovers():
            kill_tree(p)
        kill_webview_for(webview_profile(self.app))
        if self.proc is not None:
            try:
                self.proc.wait(5)
            except Exception:
                pass

    def daemon_leftovers(self):
        return [p for p in self.daemon_pids()]


# ------------------------------------------------------------------ open speed
def open_run(app, cold, data_dir=None, save_shot=None):
    """Spawns the GUI and watches the window. Times in seconds since spawn."""
    data_dir = data_dir or data_copy(app, "open")
    gui = Gui(app, data_dir, warm=not cold)
    t0 = gui.start()
    t_window = None
    frames = []  # (t, small frame)
    deadline = t0 + 40
    last_change = None
    try:
        while PERF() < deadline:
            if gui.hwnd is None:
                hw = gui.locate()
                if hw:
                    gui.hwnd = hw
                    t_window = PERF() - t0
                    win.u32.SetWindowPos(hw, win.W.HWND(-1), 0, 0, 0, 0, 0x0001 | 0x0002 | 0x0040)
                    gui.attach_grabber()
                else:
                    time.sleep(0.002)
                continue
            if (gui.g.x, gui.g.y, gui.g.w, gui.g.h) != win.client_rect(gui.hwnd):
                gui.attach_grabber()
            f = gui.g.grab_small(4)
            t = PERF() - t0
            if frames and frames[-1][1].shape == f.shape and win.diff_frac(frames[-1][1], f) < 0.0008:
                if last_change is not None and t - last_change > 1.5 and t - t_window > 3.0:
                    frames.append((t, f))
                    break
            else:
                last_change = t
            frames.append((t, f))
        final = frames[-1][1]
        first0 = frames[0][1]
        t_first_paint = None
        for t, f in frames:
            if win.diff_frac(f, first0) > 0.02:
                t_first_paint = t
                break
        diffs = [win.diff_frac(f, final) for _, f in frames]
        t_ready = None
        for i in range(len(frames)):
            if all(d < 0.005 for d in diffs[i:i + 3]):
                t_ready = frames[i][0]
                break
        dts = np.diff([t for t, _ in frames]) if len(frames) > 2 else [0]
        res = {"t_window_s": t_window, "t_first_paint_s": t_first_paint, "t_ready_s": t_ready,
               "frame_interval_ms_median": float(np.median(dts) * 1000), "frames": len(frames),
               "client_size": (gui.g.w, gui.g.h)}
        if save_shot:
            gui.place()
            win.save_png(gui.g.grab(), save_shot)
        res["mem_after_open"] = gui.mem()
        return res
    finally:
        gui.close()


def open_suite(app, runs):
    out = {}
    for mode, cold, empty in (("cold", True, False), ("warm", False, False), ("cold_empty_datadir", True, True)):
        rs = []
        for i in range(runs + 1):
            d = empty_data(app, "open") if empty else data_copy(app, "open")
            shot = os.path.join(SHOTS, "open-%s-%s.png" % (app, mode)) if i == 1 else None
            r = open_run(app, cold, d, save_shot=shot)
            log(app, "open", mode, i, {k: (round(v, 3) if isinstance(v, float) else v) for k, v in r.items() if k.startswith("t_")})
            rs.append(r)
            rm_dir(d)
        out[mode] = {k: series([r[k] for r in rs]) for k in ("t_window_s", "t_first_paint_s", "t_ready_s")}
        out[mode]["frame_interval_ms_median"] = stats([r["frame_interval_ms_median"] for r in rs[1:]])["median"]
        out[mode]["mem_after_open_private_mb"] = series([(r["mem_after_open"]["gui_private"]) / 1e6 for r in rs])
    return out


# ------------------------------------------------------------------ navigation
def timed_action(gui, action, quiet=0.30, miss_after=1.5, max_s=6.0):
    """Runs `action` (returns the perf_counter time of the input), then polls frames.
    Returns (first_paint_latency, last_change_latency) in seconds, or (None, None) when nothing changed."""
    g = gui.g
    base = g.grab_small(4)
    t_in = action()
    prev = base
    first = last = None
    while True:
        f = g.grab_small(4)
        t = PERF()
        if first is None and win.diff_frac(f, base) > 0.0015:
            first = t
        if win.diff_frac(f, prev) > 0.0004:
            last = t
        prev = f
        if first is not None and last is not None and t - last > quiet:
            break
        if first is None and t - t_in > miss_after:
            break
        if t - t_in > max_s:
            break
    if first is None:
        return None, None
    return first - t_in, (last or first) - t_in


class MemSampler(threading.Thread):
    def __init__(self, gui, interval=0.25):
        super().__init__(daemon=True)
        self.gui, self.interval = gui, interval
        self.samples = []
        self.stop_flag = threading.Event()
        self.t0 = PERF()

    def run(self):
        while not self.stop_flag.is_set():
            try:
                m = self.gui.mem()
                m["t"] = PERF() - self.t0
                self.samples.append(m)
            except Exception:
                pass
            self.stop_flag.wait(self.interval)

    def stop(self):
        self.stop_flag.set()
        self.join()
        return self.samples


def mem_summary(samples, key_prefix=""):
    out = {}
    for k in ("gui_ws", "gui_private", "daemon_ws", "daemon_private"):
        v = [s[k] for s in samples]
        if v:
            out[k] = {"peak_mb": max(v) / 1e6, "last_mb": v[-1] / 1e6, "median_mb": float(np.median(v)) / 1e6}
    if samples:
        out["procs"] = max(s["gui_procs"] for s in samples)
        out["tot_ws_peak_mb"] = max(s["gui_ws"] + s["daemon_ws"] for s in samples) / 1e6
        out["tot_private_peak_mb"] = max(s["gui_private"] + s["daemon_private"] for s in samples) / 1e6
    out["n_samples"] = len(samples)
    return out


def click_target(gui, x, y):
    """Move onto the target, let hover settle, then click; returns the click time."""
    ox, oy, _, _ = win.client_rect(gui.hwnd)
    win.move_to(ox + x, oy + y)
    time.sleep(0.25)
    return lambda: win.click(ox + x, oy + y)


def nav_session(app, reps=11, shots=True):
    """One warm GUI session: idle RAM/CPU, app switching, tab switching, then streaming 20k lines."""
    d = data_copy(app, "nav")
    L = LAYOUT[app]
    gui = Gui(app, d, warm=True)
    out = {}
    try:
        gui.start()
        deadline = PERF() + 40
        while PERF() < deadline and not gui.hwnd:
            gui.hwnd = gui.locate()
            time.sleep(0.01)
        gui.place()
        time.sleep(3.0)
        # ---- idle: 10 s of CPU, RAM sampled
        gui.mem()
        c0 = gui.cpu()
        sam = MemSampler(gui)
        sam.start()
        time.sleep(10.0)
        idle = sam.stop()
        c1 = gui.cpu()
        out["idle"] = {"mem": mem_summary(idle), "gui_cpu_s_per_10s": c1[0] - c0[0], "daemon_cpu_s_per_10s": c1[1] - c0[1]}
        log(app, "idle", out["idle"]["mem"].get("gui_private"), "cpu", round(c1[0] - c0[0], 3))

        # reset sidebar scroll
        ox, oy, cw, ch = win.client_rect(gui.hwnd)
        win.wheel(ox + 100, oy + 300, 40)
        time.sleep(0.6)

        sam = MemSampler(gui)
        sam.start()
        c0 = gui.cpu()
        # ---- (A) app switching
        first_p, settle_p, misses = [], [], 0
        for n, i in enumerate(NAV_APPS):
            y = L["app_y"](i)
            a = click_target(gui, L["app_x"], y)
            fp, st = timed_action(gui, a)
            if fp is None:
                misses += 1
            first_p.append(fp)
            settle_p.append(st)
            if n == 1 and shots:
                win.save_png(gui.g.grab(), os.path.join(SHOTS, "nav-%s-app%d.png" % (app, i)))
        ok = [(a, b) for a, b in zip(first_p, settle_p) if a is not None]
        out["app_switch"] = {"first_paint_s": series([a for a, _ in ok]), "settled_s": series([b for _, b in ok]),
                             "misses": misses, "apps_clicked": NAV_APPS}
        log(app, "app_switch", out["app_switch"]["first_paint_s"]["summary"].get("median"), out["app_switch"]["settled_s"]["summary"].get("median"), "misses", misses)

        # ---- (B) tab switching (cycle Templates, Run config, Notes, Env)
        per_tab = {t: ([], []) for t in TABS_CYCLE}
        tmiss = 0
        for rep in range(reps):
            for tab in TABS_CYCLE:
                a = click_target(gui, L["tabs"][tab], L["tab_y"])
                fp, st = timed_action(gui, a)
                if fp is None:
                    tmiss += 1
                    continue
                per_tab[tab][0].append(fp)
                per_tab[tab][1].append(st)
                if rep == 1 and shots:
                    win.save_png(gui.g.grab(), os.path.join(SHOTS, "nav-%s-tab-%s.png" % (app, tab.replace(" ", ""))))
        out["tab_switch"] = {t: {"first_paint_s": series(v[0]), "settled_s": series(v[1])} for t, v in per_tab.items()}
        out["tab_switch"]["misses"] = tmiss
        allfp = [x for v in per_tab.values() for x in v[0][1:]]
        allst = [x for v in per_tab.values() for x in v[1][1:]]
        out["tab_switch"]["all_first_paint_s"] = stats(allfp)
        out["tab_switch"]["all_settled_s"] = stats(allst)
        log(app, "tabs", out["tab_switch"]["all_first_paint_s"].get("median"), out["tab_switch"]["all_settled_s"].get("median"), "misses", tmiss)
        time.sleep(2.0)
        c1 = gui.cpu()
        nav = sam.stop()
        out["navigation_ram"] = mem_summary(nav)
        out["navigation_cpu_s"] = {"gui": c1[0] - c0[0], "daemon": c1[1] - c0[1]}
        after = gui.mem()
        out["after_nav_mem_mb"] = {k: v / 1e6 for k, v in after.items() if k != "gui_procs"}

        # ---- (C) streaming ~20k lines into the terminal panel
        out["stream"] = stream_test(gui, app, L)
    finally:
        gui.close()
        rm_dir(d)
    return out


def stream_test(gui, app, L):
    from .rpc import Rpc
    r = connect_retry(sock_of(gui.data_dir), kind="gui")
    appid = 1  # api-gateway = first app = sidebar row 0
    # select the app and open its Logs tab, so the terminal panel is open
    ox, oy, _, _ = win.client_rect(gui.hwnd)
    a = click_target(gui, L["app_x"], L["app_y"](0))
    timed_action(gui, a)
    a = click_target(gui, L["tabs"]["Logs"], L["tab_y"])
    timed_action(gui, a)
    win.save_png(gui.g.grab(), os.path.join(SHOTS, "stream-%s-before.png" % app))
    info = r.call("apps.get", {"id": appid})
    sam = MemSampler(gui, 0.25)
    sam.start()
    c0 = gui.cpu()
    g = gui.g
    t0 = PERF()
    r.call("runner.start", {"appID": appid, "configSetID": info["active_config_set_id"], "kind": "dev"})
    t_exit = None
    last_change = None
    prev = g.grab_small(4)
    changes = 0
    shot_at = t0 + 2.0
    shot_done = False
    while PERF() - t0 < 90:
        f = g.grab_small(4)
        t = PERF()
        if win.diff_frac(f, prev) > 0.0004:
            last_change = t
            changes += 1
        prev = f
        if not shot_done and t > shot_at:
            win.save_png(g.grab(), os.path.join(SHOTS, "stream-%s-during.png" % app))
            shot_done = True
        if t_exit is None:
            try:
                s = r.call("runner.status", {"appID": appid})
                if not s.get("running"):
                    t_exit = t
            except Exception:
                pass
        if t_exit is not None and last_change is not None and t - max(last_change, t_exit) > 1.5:
            break
    c1 = gui.cpu()
    ram = sam.stop()
    time.sleep(2.0)
    steady = gui.mem()
    win.save_png(g.grab(), os.path.join(SHOTS, "stream-%s-after.png" % app))
    r.close()
    res = {"process_exit_after_s": (t_exit - t0) if t_exit else None,
           "gui_last_paint_after_s": (last_change - t0) if last_change else None,
           "frames_with_change": changes, "mem": mem_summary(ram),
           "steady_after_mb": {k: v / 1e6 for k, v in steady.items() if k != "gui_procs"},
           "cpu_s": {"gui": c1[0] - c0[0], "daemon": c1[1] - c0[1]}}
    log(app, "stream", res["process_exit_after_s"], res["gui_last_paint_after_s"], res["mem"].get("gui_private"))
    return res
