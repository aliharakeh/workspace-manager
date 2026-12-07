"""Daemon-side metrics: start/stop, MCP round trips, RPC latency and payloads, daemon RAM."""
import json, os, queue, subprocess, threading, time

from . import win
from .common import *
from .rpc import Rpc, connect_retry

PERF = time.perf_counter


def sock_of(d):
    return os.path.join(d, "wmd.sock")


# ---------------------------------------------------------------- daemon start / stop
def daemon_start(app, runs, seeded=True):
    exe = EXES[app]
    hello, listed, stop, spawn_ret = [], [], [], []
    for i in range(runs + 1):
        d = data_copy(app, "ds") if seeded else empty_data(app, "ds")
        env = child_env(d)
        t0 = PERF()
        p = spawn([exe, "daemon"], env=env)
        t_spawn = PERF()
        r = connect_retry(sock_of(d), kind="gui")
        t_hello = PERF()
        r.call("workspaces.list")
        t_list = PERF()
        spawn_ret.append(t_spawn - t0)
        hello.append(t_hello - t0)
        listed.append(t_list - t0)
        ts = PERF()
        try:
            r.call("server.stop")
        except Exception:
            pass
        try:
            p.wait(15)
            stop.append(PERF() - ts)
        except subprocess.TimeoutExpired:
            kill_tree(p.pid)
            stop.append(float("nan"))
        r.close()
        rm_dir(d)
    return {"spawn_call_s": series(spawn_ret), "to_hello_s": series(hello), "to_workspaces_list_s": series(listed),
            "stop_to_exit_s": series(stop), "data": "seeded" if seeded else "empty"}


# ---------------------------------------------------------------- MCP
class Pipe:
    def __init__(self, p):
        self.p = p
        self.q = queue.Queue()
        threading.Thread(target=self._rd, daemon=True).start()

    def _rd(self):
        for line in self.p.stdout:
            self.q.put((PERF(), line))
        self.q.put((PERF(), None))

    def send(self, obj):
        self.p.stdin.write((json.dumps(obj) + "\n").encode())
        self.p.stdin.flush()

    def recv(self, want_id, timeout=30):
        end = PERF() + timeout
        while True:
            t, line = self.q.get(timeout=max(0.01, end - PERF()))
            if line is None:
                raise EOFError("mcp closed")
            try:
                m = json.loads(line)
            except Exception:
                continue
            if m.get("id") == want_id:
                return t, m


def mcp_round(app, warm_daemon, runs):
    exe = EXES[app]
    init, tlist, tcall, first_call_ok = [], [], [], []
    for i in range(runs + 1):
        d = data_copy(app, "mcp")
        env = child_env(d)
        dproc = None
        if warm_daemon:
            dproc = spawn([exe, "daemon"], env=env)
            connect_retry(sock_of(d), kind="gui").close()
        t0 = PERF()
        p = spawn([exe, "mcp"], env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        pipe = Pipe(p)
        pipe.send({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": {"name": "bench", "version": "1"}}})
        t1, _ = pipe.recv(1)
        pipe.send({"jsonrpc": "2.0", "method": "notifications/initialized"})
        ta = PERF()
        pipe.send({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})
        t2, resp = pipe.recv(2)
        tools = resp.get("result", {}).get("tools", [])
        ntools = len(tools)
        # The overview: its own tool in the Go build, a wm_get query since the
        # MCP server has two tools.
        if any(t.get("name") == "wm_overview" for t in tools):
            overview = {"name": "wm_overview", "arguments": {}}
        else:
            overview = {"name": "wm_get", "arguments": {"query": "overview"}}
        tb = PERF()
        pipe.send({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": overview})
        t3, cresp = pipe.recv(3, timeout=40)
        ok = "result" in cresp and not cresp["result"].get("isError")
        init.append(t1 - t0)
        tlist.append(t2 - ta)
        tcall.append(t3 - tb)
        first_call_ok.append(ok)
        try:
            p.stdin.close()
            p.wait(5)
        except Exception:
            kill_tree(p.pid)
        stop_daemon(d, dproc)  # also stops a daemon the mcp server auto-started
        rm_dir(d)
    return {"spawn_to_initialize_s": series(init), "tools_list_s": series(tlist),
            "tools_call_wm_overview_s": series(tcall), "tools_count": ntools, "call_ok": all(first_call_ok)}


# ---------------------------------------------------------------- RPC latency + payloads
def rpc_suite(app, iters=200):
    exe = EXES[app]
    d = data_copy(app, "rpc")
    dp = spawn([exe, "daemon"], env=child_env(d))
    r = connect_retry(sock_of(d), kind="gui")
    ws = r.call("workspaces.list")
    apps = []
    for w in ws:
        apps += r.call("apps.list", {"workspaceID": w["id"]})
    info = []
    for a in apps:
        full = r.call("apps.get", {"id": a["id"]})
        info.append((a["id"], a["workspace_id"], full["active_config_set_id"]))
    calls = {
        "workspaces.list": lambda i: ("workspaces.list", {}),
        "apps.list": lambda i: ("apps.list", {"workspaceID": info[i % len(info)][1]}),
        "apps.get": lambda i: ("apps.get", {"id": info[i % len(info)][0]}),
        "configSets.detail": lambda i: ("configSets.detail", {"id": info[i % len(info)][2]}),
        "envVars.list": lambda i: ("envVars.list", {"appID": info[i % len(info)][0], "configSetID": info[i % len(info)][2]}),
        "templates.list": lambda i: ("templates.list", {"appID": info[i % len(info)][0], "configSetID": info[i % len(info)][2]}),
        "runConfig.list": lambda i: ("runConfig.list", {"appID": info[i % len(info)][0], "configSetID": info[i % len(info)][2]}),
        "notes.list": lambda i: ("notes.list", {"appID": info[i % len(info)][0]}),
        "runner.status": lambda i: ("runner.status", {"appID": info[i % len(info)][0]}),
    }
    out = {}
    for name, mk in calls.items():
        for i in range(20):
            m, p = mk(i)
            r.call_raw_timed(m, p)
        times, sizes = [], []
        for i in range(iters):
            m, p = mk(i)
            dt, nb = r.call_raw_timed(m, p)
            times.append(dt * 1000)
            sizes.append(nb)
        out[name] = {"latency_ms": stats(times), "payload_bytes_mean": sum(sizes) / len(sizes),
                     "payload_bytes_min": min(sizes), "payload_bytes_max": max(sizes)}
    r.close()
    stop_daemon(d, dp)
    rm_dir(d)
    return out


# ---------------------------------------------------------------- daemon RAM
def daemon_ram(app, runs):
    exe = EXES[app]
    res = {k: [] for k in ("empty_idle_ws", "empty_idle_private", "seeded_idle_ws", "seeded_idle_private",
                           "loaded_ws", "loaded_private", "loaded_peak_ws", "loaded_peak_private")}
    for i in range(runs + 1):
        d = empty_data(app, "ram")
        p = spawn([exe, "daemon"], env=child_env(d))
        connect_retry(sock_of(d), kind="gui").close()
        time.sleep(2.0)
        ws, priv, _, _ = win.tree_mem([p.pid])
        res["empty_idle_ws"].append(ws)
        res["empty_idle_private"].append(priv)
        stop_daemon(d, p)
        rm_dir(d)

        d = data_copy(app, "ram")
        p = spawn([exe, "daemon"], env=child_env(d))
        r = connect_retry(sock_of(d), kind="gui")
        time.sleep(2.0)
        ws, priv, _, _ = win.tree_mem([p.pid])
        res["seeded_idle_ws"].append(ws)
        res["seeded_idle_private"].append(priv)
        pk_ws = pk_pr = 0
        for w in r.call("workspaces.list"):
            for a in r.call("apps.list", {"workspaceID": w["id"]}):
                full = r.call("apps.get", {"id": a["id"]})
                cs = full["active_config_set_id"]
                for c in r.call("configSets.list", {"appID": a["id"]}):
                    r.call("configSets.detail", {"id": c["id"]})
                r.call("envVars.list", {"appID": a["id"], "configSetID": cs})
                r.call("templates.list", {"appID": a["id"], "configSetID": cs})
                r.call("runConfig.list", {"appID": a["id"], "configSetID": cs})
                r.call("notes.list", {"appID": a["id"]})
                r.call("runner.status", {"appID": a["id"]})
                m = win.mem(p.pid)
                pk_ws, pk_pr = max(pk_ws, m[0]), max(pk_pr, m[1])
        time.sleep(1.0)
        ws, priv, _, _ = win.tree_mem([p.pid])
        res["loaded_ws"].append(ws)
        res["loaded_private"].append(priv)
        res["loaded_peak_ws"].append(max(pk_ws, ws))
        res["loaded_peak_private"].append(max(pk_pr, priv))
        r.close()
        stop_daemon(d, p)
        rm_dir(d)
    return {k: series(v) for k, v in res.items()}


# ---------------------------------------------------------------- runner throughput (no GUI)
def runner_stream(app, runs):
    """runner.start of a command printing 20k lines (python bench/emit.py 20000) -> status not running."""
    exe = EXES[app]
    exits, rams = [], []
    for i in range(runs + 1):
        d = data_copy(app, "run")
        p = spawn([exe, "daemon"], env=child_env(d))
        r = connect_retry(sock_of(d), kind="gui")
        info = r.call("apps.get", {"id": 1})
        t0 = PERF()
        r.call("runner.start", {"appID": 1, "configSetID": info["active_config_set_id"], "kind": "dev"})
        t_exit = None
        peak = 0
        while PERF() - t0 < 60:
            s = r.call("runner.status", {"appID": 1})
            m = win.mem(p.pid)
            peak = max(peak, m[1])
            if not s.get("running"):
                t_exit = PERF() - t0
                break
            time.sleep(0.02)
        exits.append(t_exit if t_exit is not None else float("nan"))
        rams.append(peak)
        time.sleep(1.0)
        rams[-1] = max(rams[-1], win.mem(p.pid)[1])
        r.close()
        stop_daemon(d, p)
        rm_dir(d)
    return {"start_to_exit_s": series(exits), "daemon_private_peak_bytes": series(rams)}
