"""Shared helpers: paths, stats, process management, data folders."""
import atexit, hashlib, json, os, shutil, statistics, subprocess, sys, time

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
OUT = os.path.join(ROOT, "target", "bench")
TMP = os.path.join(OUT, "tmp")
GOLDEN = os.path.join(OUT, "golden")
SHOTS = os.path.join(OUT, "shots")
EXES = {
    "go": os.path.join(OUT, "go", "workspace-manager.exe"),
    "rust": os.path.join(OUT, "rust", "workspace-manager.exe"),
}
LABEL = {"go": "Go (Wails+React)", "rust": "Rust (GPUI)"}
CREATE_NO_WINDOW = 0x08000000

_spawned = []  # Popen objects we started; killed at exit if still alive


def log(*a):
    print(time.strftime("%H:%M:%S"), *a, flush=True)


def stats(xs):
    xs = sorted(xs)
    n = len(xs)
    if not n:
        return {"n": 0}
    def pct(p):
        if n == 1:
            return xs[0]
        k = (n - 1) * p
        f = int(k)
        c = min(f + 1, n - 1)
        return xs[f] + (xs[c] - xs[f]) * (k - f)
    return {"n": n, "median": statistics.median(xs), "p90": pct(0.9), "min": xs[0], "max": xs[-1],
            "mean": statistics.fmean(xs), "p99": pct(0.99)}


def series(samples, warmup=1):
    """samples in run order. First `warmup` is reported as first_run and dropped from the stats."""
    return {"first_run": samples[0] if samples else None, "samples": samples[warmup:],
            "summary": stats(samples[warmup:])}


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for b in iter(lambda: f.read(1 << 20), b""):
            h.update(b)
    return h.hexdigest()


def fresh_dir(path):
    shutil.rmtree(path, ignore_errors=True)
    os.makedirs(path, exist_ok=True)
    return path


_counter = [0]


def _uniq(prefix):
    _counter[0] += 1
    return os.path.join(TMP, "%s-%d-%d" % (prefix, os.getpid(), _counter[0]))


def rm_dir(path, tries=10):
    for _ in range(tries):
        shutil.rmtree(path, ignore_errors=True)
        if not os.path.exists(path):
            return True
        time.sleep(0.2)
    return False


def data_copy(app, name):
    """A fresh (uniquely named) copy of the golden data folder for `app`."""
    dst = _uniq("d-%s-%s" % (app, name))
    shutil.copytree(os.path.join(GOLDEN, app + "-data"), dst)
    return dst


def empty_data(app, name):
    d = _uniq("e-%s-%s" % (app, name))
    os.makedirs(d)
    return d


def spawn(args, env=None, **kw):
    kw.setdefault("stdout", subprocess.DEVNULL)
    kw.setdefault("stderr", subprocess.DEVNULL)
    kw.setdefault("stdin", subprocess.DEVNULL)
    kw.setdefault("creationflags", CREATE_NO_WINDOW)
    p = subprocess.Popen(args, env=env, **kw)
    _spawned.append(p)
    return p


def child_env(data_dir, **extra):
    env = dict(os.environ)
    for k in ("WM_SOCKET", "WM_DAEMON", "WM_VERSION"):
        env.pop(k, None)
    env["WM_DATA_DIR"] = data_dir
    env.update(extra)
    return env


def kill_tree(pid):
    """Kills a process we started and all its descendants."""
    subprocess.run(["taskkill", "/F", "/T", "/PID", str(pid)], stdout=subprocess.DEVNULL,
                   stderr=subprocess.DEVNULL)


def stop_daemon(data_dir, proc=None, timeout=10):
    """server.stop through RPC, then wait; kill if it lingers. Returns seconds to exit or None."""
    from .rpc import Rpc
    t = time.perf_counter()
    try:
        r = Rpc(os.path.join(data_dir, "wmd.sock"), kind="agent")
        try:
            r.call("server.stop")
        except Exception:
            pass
        r.close()
    except Exception:
        pass
    if proc is not None:
        try:
            proc.wait(timeout)
            return time.perf_counter() - t
        except subprocess.TimeoutExpired:
            kill_tree(proc.pid)
    else:  # daemon we did not spawn ourselves (auto-started): wait for the socket to go away
        while time.perf_counter() - t < timeout:
            try:
                Rpc(os.path.join(data_dir, "wmd.sock"), kind="agent").close()
            except Exception:
                break
            time.sleep(0.05)
        time.sleep(0.2)
    return None


def cleanup_all():
    for p in _spawned:
        if p.poll() is None:
            kill_tree(p.pid)


atexit.register(cleanup_all)


def kill_webview_for(profile_root):
    """Kills msedgewebview2 processes whose command line mentions our profile folders (never anyone else's)."""
    ps = ("Get-CimInstance Win32_Process -Filter \"Name='msedgewebview2.exe'\" | "
          "Where-Object { $_.CommandLine -like '*%s*' } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }"
          % profile_root.replace("'", "''"))
    subprocess.run(["powershell", "-NoProfile", "-Command", ps], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def machine_info():
    ps = ("$c=Get-CimInstance Win32_Processor;$o=Get-CimInstance Win32_OperatingSystem;"
          "[pscustomobject]@{cpu=$c.Name;cores=$c.NumberOfCores;threads=$c.NumberOfLogicalProcessors;"
          "ram_gb=[math]::Round($o.TotalVisibleMemorySize/1MB,1);os=$o.Caption+' '+$o.Version;"
          "gpu=((Get-CimInstance Win32_VideoController|Select -Expand Name) -join ', ');"
          "power=(powercfg /getactivescheme)}|ConvertTo-Json -Compress")
    out = subprocess.run(["powershell", "-NoProfile", "-Command", ps], capture_output=True, text=True).stdout
    try:
        return json.loads(out)
    except Exception:
        return {"raw": out}


def load_results(path):
    try:
        with open(path) as f:
            return json.load(f)
    except Exception:
        return {}


def save_results(path, res):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    tmp = path + ".tmp"
    with open(tmp, "w") as f:
        json.dump(res, f, indent=1)
    os.replace(tmp, path)
