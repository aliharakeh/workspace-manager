"""Seed a realistic dataset into a data folder through a running daemon.

    python bench/seed.py <exe> <data_dir> <projects_dir>

Starts `<exe> daemon` with WM_DATA_DIR=<data_dir>, seeds over RPC, stops it with
server.stop. Works with both the Go and the Rust binary (same protocol).
Dataset: 5 workspaces, 30 apps, 2 config sets per app with 40 env vars each,
3 templates and 4 run configs per active set, 4 notes per app.
"""
import os, random, subprocess, sys, time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from wmbench.rpc import Rpc, connect_retry

HERE = os.path.dirname(os.path.abspath(__file__))
EMIT = os.path.join(HERE, "emit.py")
WORKSPACES = ["Storefront", "Platform", "Data Pipeline", "Mobile", "Internal Tools"]
APP_NAMES = ["api-gateway", "web-client", "auth-service", "billing", "search", "notifications", "admin-ui",
             "worker-queue", "cms", "analytics", "ingest", "etl-batch", "reports", "ios-app", "android-app",
             "push-relay", "sdk-core", "design-system", "docs-site", "status-page", "feature-flags", "audit-log",
             "scheduler", "mailer", "media-proxy", "geo-service", "ml-scorer", "cli-tools", "e2e-tests", "infra-scripts"]
COLORS = ["#e5484d", "#30a46c", "#0091ff", "#f5a524", "#8e4ec6"]
random.seed(7)


def spawn_daemon(exe, data_dir):
    env = dict(os.environ, WM_DATA_DIR=data_dir)
    return subprocess.Popen([exe, "daemon"], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                            creationflags=0x08000000)


def seed(r, projects_dir):
    py = sys.executable
    n_apps = 0
    ids = {"workspaces": [], "apps": []}
    for wi, wname in enumerate(WORKSPACES):
        ws = r.call("workspaces.create", {"name": wname, "color": COLORS[wi]})
        ids["workspaces"].append(ws["id"])
        for k in range(6):
            name = APP_NAMES[n_apps]
            n_apps += 1
            pdir = os.path.join(projects_dir, name)
            os.makedirs(pdir, exist_ok=True)
            with open(os.path.join(pdir, "package.json"), "w") as f:
                f.write('{"name":"%s","scripts":{"dev":"vite","build":"vite build","test":"vitest","lint":"eslint ."}}' % name)
            app = r.call("apps.create", {"workspaceID": ws["id"], "body": {"name": name, "project_path": pdir}})
            ids["apps"].append(app["id"])
            sets = r.call("configSets.list", {"appID": app["id"]})
            active = None
            if not sets:
                active = r.call("configSets.create", {"appID": app["id"], "body": {"name": "default", "activate": True}})
                sets = [active]
            sets_all = list(sets)
            second = r.call("configSets.create", {"appID": app["id"], "body": {"name": "staging"}})
            sets_all.append(second)
            for cs in sets_all:
                for v in range(40):
                    body = {"key": "%s_VAR_%02d" % (name.upper().replace("-", "_"), v),
                            "value": "value-%s-%d-%s" % (cs["name"], v, "x" * random.randint(8, 60)),
                            "private": v % 10 == 0}
                    r.call("envVars.create", {"appID": app["id"], "configSetID": cs["id"], "body": body})
            act = r.call("apps.get", {"id": app["id"]})["active_config_set_id"]
            for cs in [c for c in sets_all if c["id"] == act]:
                for fp, content in [(".env", "\n".join("K%d={{env.%s_VAR_%02d}}" % (i, name.upper().replace("-", "_"), i) for i in range(20))),
                                    ("config/app.json", '{"name": "%s", "port": 3000, "features": [%s]}' % (name, ",".join('"f%d"' % i for i in range(30)))),
                                    ("docker-compose.override.yml", "services:\n  app:\n    image: %s\n" % name + "    environment:\n" + "".join("      - A%d=1\n" % i for i in range(25)))]:
                    r.call("templates.create", {"appID": app["id"], "configSetID": cs["id"], "body": {"file_path": fp, "content": content}})
                emit_cmd = '"%s" "%s" 20000' % (py, EMIT)
                for kind, cmds in [("dev", [("serve", emit_cmd)]), ("build", [("install", "echo install"), ("build", "echo build")]),
                                   ("setup", [("deps", "echo deps")]), ("prod", [("start", "echo start")])]:
                    r.call("runConfig.save", {"appID": app["id"], "configSetID": cs["id"], "kind": kind,
                                              "body": {"name": kind, "mode": "sequential", "detect_ready": kind == "dev",
                                                       "commands": [{"label": l, "command": c} for l, c in cmds]}})
            for ni in range(4):
                r.call("notes.save", {"appID": app["id"], "id": 0, "body": {
                    "title": "Note %d for %s" % (ni + 1, name),
                    "content": ("Lorem ipsum dolor sit amet, consectetur adipiscing elit. " * 12 + "\n") * 3,
                    "items": [{"text": "todo item %d" % i, "done": i % 2 == 0} for i in range(6)]}})
    return ids


def main():
    exe, data_dir, projects_dir = sys.argv[1:4]
    os.makedirs(data_dir, exist_ok=True)
    os.makedirs(projects_dir, exist_ok=True)
    p = spawn_daemon(exe, data_dir)
    r = connect_retry(os.path.join(data_dir, "wmd.sock"))
    t = time.perf_counter()
    try:
        ids = seed(r, projects_dir)
        print("seeded %d workspaces, %d apps in %.1fs" % (len(ids["workspaces"]), len(ids["apps"]), time.perf_counter() - t))
    finally:
        try:
            r.call("server.stop")
        except Exception:
            pass
        r.close()
        try:
            p.wait(15)
        except subprocess.TimeoutExpired:
            p.kill()


if __name__ == "__main__":
    main()
