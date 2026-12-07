//! Port of `mcp/e2e_test.go`: the MCP server against the Rust daemon. The
//! daemon runs in this process on a fresh data folder; the server runs on
//! in-memory pipes and talks to it through a real socket as an `agent`, while
//! a second client plays the GUI. (The built executable, with daemon
//! auto-start, is covered by `crates/workspace-manager/tests/mcp_stdio.rs`.)

use std::sync::Arc;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines};
use wm_api::types as t;
use wm_daemon::Daemon;
use wm_db::Db;
use wm_mcp::{DaemonLink, serve};
use wm_rpc::{CancellationToken, Client, Options, Transport};

struct Harness {
    daemon: Arc<Daemon>,
    cancel: CancellationToken,
    options: Options,
    _dir: tempfile::TempDir,
}

impl Harness {
    async fn start() -> Harness {
        // Short path: AF_UNIX paths are limited to ~108 characters.
        let dir = tempfile::Builder::new().prefix("wm").tempdir().unwrap();
        let db = Arc::new(Db::open_in(dir.path()).expect("open database"));
        let daemon = Daemon::new(db, None).expect("new daemon");
        daemon.set_idle_exit(Duration::from_secs(300));
        let cancel = CancellationToken::new();
        tokio::spawn({
            let (d, c) = (daemon.clone(), cancel.clone());
            async move { d.run(c).await }
        });
        let options = Options {
            version: "test".into(),
            socket: Some(daemon.socket_path()),
            transport: Transport::Unix,
            ..Default::default()
        };
        let h = Harness {
            daemon,
            cancel,
            options,
            _dir: dir,
        };
        for _ in 0..100 {
            if Client::dial(h.opts("agent")).await.is_ok() {
                return h;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the daemon did not come up");
    }

    fn opts(&self, kind: &str) -> Options {
        Options {
            kind: kind.into(),
            ..self.options.clone()
        }
    }

    async fn gui(&self) -> Client {
        Client::dial(self.opts("gui")).await.expect("GUI dial")
    }

    fn mcp(&self) -> Mcp {
        let (client_w, server_r) = tokio::io::duplex(1 << 20);
        let (server_w, client_r) = tokio::io::duplex(1 << 20);
        let link = DaemonLink::with_options(self.opts("agent"));
        tokio::spawn(serve(server_r, server_w, link));
        Mcp {
            w: client_w,
            r: BufReader::new(client_r).lines(),
            next: 0,
        }
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.daemon.stop();
        self.cancel.cancel();
    }
}

struct Mcp {
    w: DuplexStream,
    r: Lines<BufReader<DuplexStream>>,
    next: i64,
}

impl Mcp {
    async fn send(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let mut req = json!({"jsonrpc": "2.0", "id": self.next, "method": method});
        if !params.is_null() {
            req["params"] = params;
        }
        self.w
            .write_all(format!("{req}\n").as_bytes())
            .await
            .unwrap();
        let line = self.r.next_line().await.unwrap().expect("server closed");
        serde_json::from_str(&line).unwrap()
    }

    /// A tools/call result object (`isError` and all).
    async fn raw(&mut self, name: &str, args: Value) -> Value {
        let resp = self
            .send("tools/call", json!({"name": name, "arguments": args}))
            .await;
        resp["result"].clone()
    }

    /// Calls a tool that must succeed and returns its text.
    async fn text(&mut self, name: &str, args: Value) -> String {
        let result = self.raw(name, args.clone()).await;
        assert!(
            result.is_object() && result["isError"] != json!(true),
            "{name} {args}: {result}"
        );
        result["content"][0]["text"].as_str().unwrap().to_string()
    }

    /// A `wm_get` query.
    async fn get<T: DeserializeOwned>(&mut self, query: &str, mut args: Value) -> T {
        args["query"] = json!(query);
        let text = self.text("wm_get", args).await;
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("decode {query}: {e}: {text}"))
    }

    /// A `wm_execute` call that must complete; returns the whole result.
    async fn exec(&mut self, args: Value) -> Value {
        let text = self.text("wm_execute", args.clone()).await;
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["status"], "done", "{args}: {v}");
        v
    }

    /// One `wm_execute` step that must succeed; returns its result.
    async fn op<T: DeserializeOwned>(&mut self, op: &str, mut fields: Value) -> T {
        fields["op"] = json!(op);
        let v = self.exec(json!({"steps": [fields]})).await;
        serde_json::from_value(v["steps"][0]["result"].clone())
            .unwrap_or_else(|e| panic!("decode {op}: {e}: {v}"))
    }

    async fn refused(&mut self, name: &str, args: Value) -> String {
        let result = self.raw(name, args.clone()).await;
        assert_eq!(
            result["isError"],
            json!(true),
            "{name} {args} was not refused: {result}"
        );
        result["content"][0]["text"].as_str().unwrap().to_string()
    }
}

fn platform(windows: &'static str, unix: &'static str) -> &'static str {
    if cfg!(windows) { windows } else { unix }
}

/// The text of the app's command outputs (`wm_get logs`).
fn logs_text(logs: &Value) -> String {
    logs.as_array()
        .map(|l| {
            l.iter()
                .map(|e| e["text"].as_str().unwrap_or("").to_string())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct WaitOut {
    reason: String,
    urls: Vec<WaitUrl>,
    status: t::StatusEvent,
}

#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct WaitUrl {
    #[serde(rename = "commandId")]
    command_id: i64,
    label: String,
}

#[tokio::test(flavor = "multi_thread")]
async fn serves_tools_against_the_daemon() {
    let h = Harness::start().await;
    let mut mcp = h.mcp();

    let init = mcp
        .send("initialize", json!({"protocolVersion": "2025-06-18"}))
        .await;
    assert!(!init["result"].is_null(), "initialize: {init}");
    let list = mcp.send("tools/list", Value::Null).await;
    let names: Vec<&str> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["wm_get", "wm_execute"]);
    assert!(
        !list.to_string().contains("\"git"),
        "tools/list exposes git"
    );

    // GUI and MCP share the daemon: both writes survive and reach the GUI.
    let created: t::Workspace = mcp.op("workspace.create", json!({"name": "mcp-ws"})).await;
    assert_eq!(created.name, "mcp-ws");
    let gui = h.gui().await;
    let workspaces: Vec<t::Workspace> = gui.call("workspaces.list", &json!(null)).await.unwrap();
    assert!(
        workspaces.len() == 1 && workspaces[0].name == "mcp-ws",
        "GUI cannot see MCP write: {workspaces:?}"
    );
    let mut events = gui.subscribe(&Default::default()).await.unwrap();
    let ws: t::Workspace = gui
        .call("workspaces.create", &json!({"name": "gui-ws"}))
        .await
        .unwrap();
    let overview = mcp.text("wm_get", json!({"query": "overview"})).await;
    assert!(
        overview.contains("mcp-ws") && overview.contains("gui-ws"),
        "{overview}"
    );
    let order = ["\"workspace\"", "\"apps\"", "\"status\""].map(|k| overview.find(k).unwrap());
    assert!(order[0] < order[1] && order[1] < order[2], "{overview}");
    let _: Value = mcp
        .op("workspace.create", json!({"name": "event-ws"}))
        .await;
    let found = tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(ev) = events.recv().await {
            if ev.kind != wm_api::EVENT_DATA_CHANGED {
                continue;
            }
            let Ok(change) = serde_json::from_value::<wm_api::DataChanged>(ev.data) else {
                continue;
            };
            if change.entity == "workspace" && change.ids.iter().any(|id| *id != ws.id) {
                return;
            }
        }
        std::future::pending::<()>().await
    })
    .await;
    assert!(found.is_ok(), "GUI missed MCP workspace change event");

    // Workspaces: rename, pin and order, as the GUI does.
    mcp.exec(json!({"steps": [
        {"op": "workspace.update", "workspace": "event-ws", "name": "events", "color": "#336699"},
        {"op": "workspace.pin", "workspace": "events"},
        {"op": "workspace.reorder", "ids": ["gui-ws", "events", "mcp-ws"]},
    ]}))
    .await;
    let listed: Vec<t::Workspace> = mcp.get("workspaces", json!({})).await;
    let names: Vec<&str> = listed.iter().map(|w| w.name.as_str()).collect();
    assert_eq!(names, ["gui-ws", "events", "mcp-ws"]);
    assert!(listed[1].pinned, "pin was not saved");

    let proj = tempfile::tempdir().unwrap();
    let app: t::App = mcp
        .op(
            "app.create",
            json!({"name": "demo", "workspace": "mcp-ws", "path": proj.path()}),
        )
        .await;
    let updated: t::App = mcp
        .op("app.update", json!({"excludeFromStartAll": true}))
        .await;
    assert!(
        updated.exclude_from_start_all,
        "excludeFromStartAll not saved"
    );

    // Notes keep their title and checklist completion.
    let note: t::Note = mcp
        .op(
            "note.save",
            json!({"title": "Release", "content": "Context",
                   "items": [{"text": "Ship", "done": true}, {"text": "Verify", "done": false}]}),
        )
        .await;
    let notes: Vec<t::Note> = mcp.get("notes", json!({})).await;
    assert!(
        notes.len() == 1 && notes[0].items.len() == 2 && notes[0].items[0].done,
        "MCP lost note title or checklist completion: {notes:?}"
    );
    let _: Value = mcp.op("note.delete", json!({"id": note.id})).await;
    let notes: Vec<t::Note> = mcp.get("notes", json!({})).await;
    assert!(notes.is_empty(), "MCP did not delete note: {notes:?}");

    // Private variables are never shown and cannot be made public.
    let secret: t::EnvVar = mcp
        .op(
            "env.set",
            json!({"key": "SECRET", "value": "original-secret", "private": true}),
        )
        .await;
    assert!(secret.value.is_empty() && secret.private);
    let secret: t::EnvVar = mcp
        .op(
            "env.set",
            json!({"key": "SECRET", "value": "replacement-secret"}),
        )
        .await;
    assert!(
        secret.value.is_empty() && secret.private,
        "update exposed or published it"
    );
    let mut vars: Vec<t::EnvVar> = mcp.get("vars", json!({})).await;
    assert!(vars.len() == 1 && vars[0].value.is_empty() && vars[0].private);
    mcp.refused(
        "wm_execute",
        json!({"steps": [{"op": "env.set", "key": "SECRET", "private": false}]}),
    )
    .await;

    // Shared config: link, read-only in the app, follows workspace edits.
    mcp.exec(json!({"workspace": "mcp-ws", "steps": [
        {"op": "shared.createSet", "name": "dev"},
        {"op": "shared.set", "shared": "dev", "key": "DATABASE_URL", "value": "postgres://one"},
        {"op": "shared.link", "app": "demo", "shared": "dev"},
    ]}))
    .await;
    let linked = |vars: &[t::EnvVar]| {
        vars.iter()
            .find(|v| v.key == "DATABASE_URL")
            .map(|v| (v.value.clone(), v.shared_var_id.is_some()))
    };
    vars = mcp.get("vars", json!({})).await;
    assert_eq!(
        linked(&vars),
        Some(("postgres://one".into(), true)),
        "{vars:?}"
    );
    let refusal = mcp
        .refused(
            "wm_execute",
            json!({"steps": [{"op": "env.set", "key": "DATABASE_URL", "value": "mine"}]}),
        )
        .await;
    assert!(refusal.contains("shared"), "{refusal}");
    let _: Value = mcp
        .op(
            "shared.set",
            json!({"workspace": "mcp-ws", "shared": "dev", "key": "DATABASE_URL", "value": "postgres://two"}),
        )
        .await;
    vars = mcp.get("vars", json!({})).await;
    assert_eq!(linked(&vars).map(|v| v.0), Some("postgres://two".into()));
    let _: Value = mcp.op("shared.unlink", json!({"app": "demo"})).await;
    vars = mcp.get("vars", json!({})).await;
    assert!(linked(&vars).is_none() && vars.len() == 1, "{vars:?}");

    // Dynamic environment script: saved, kept on a partial update, cleared.
    let _: Value = mcp
        .op(
            "envScript.set",
            json!({"command": "node gen.js", "timeout": 60}),
        )
        .await;
    let _: Value = mcp.op("envScript.set", json!({"timeout": 90})).await;
    let script: t::EnvProvider = mcp.get("envScript", json!({})).await;
    assert!(
        script.command == "node gen.js" && script.timeout == 90,
        "{script:?}"
    );
    let _: Value = mcp
        .op(
            "envScript.set",
            json!({"workspace": "mcp-ws", "shared": "dev", "command": "node shared.js", "directory": "relative"}),
        )
        .await;
    let script: t::EnvProvider = mcp
        .get("envScript", json!({"workspace": "mcp-ws", "shared": "dev"}))
        .await;
    assert_eq!(script.directory, "relative");
    let _: Value = mcp.op("envScript.clear", json!({})).await;
    let script: t::EnvProvider = mcp.get("envScript", json!({})).await;
    assert!(script.command.is_empty(), "{script:?}");

    // Run a chosen set without activating it.
    let selected: t::ConfigSet = mcp.op("set.create", json!({"name": "selected"})).await;
    for kind in ["dev", "build"] {
        let _: Value = mcp
            .op(
                "runConfig.save",
                json!({"kind": kind, "commands": [{"command": format!("echo selected-{kind}")}]}),
            )
            .await;
    }
    let gui_set: t::ConfigSet = mcp.op("set.create", json!({"name": "gui"})).await;
    for kind in ["dev", "build"] {
        let v = mcp
            .exec(json!({"run": {"base": "selected", "kind": kind, "wait": {"for": "exit", "timeoutSeconds": 20}}}))
            .await;
        let r = &v["steps"][0]["result"];
        assert_eq!(r["set"]["id"], json!(selected.id), "{kind}: {r}");
        assert_eq!(r["wait"]["reason"], "completed", "{kind}: {r}");
        let current: t::App = mcp.get::<Value>("app", json!({})).await.pipe_app();
        assert_eq!(
            current.active_config_set_id,
            Some(gui_set.id),
            "{kind} changed the active set"
        );
    }

    // Diagnostics collect process output and runner failures without raw logs.
    let failing = platform(
        "echo error: diagnostic-marker & exit /b 1",
        "echo error: diagnostic-marker; exit 1",
    );
    let _: Value = mcp
        .op(
            "runConfig.save",
            json!({"set": "selected", "kind": "dev", "commands": [{"command": failing}]}),
        )
        .await;
    let v = mcp
        .exec(json!({"run": {"base": "selected", "wait": {"for": "exit", "timeoutSeconds": 20}}}))
        .await;
    assert_eq!(v["steps"][0]["result"]["wait"]["reason"], "failed", "{v}");
    let session = v["steps"][0]["result"]["status"]["sessionId"]
        .as_str()
        .unwrap()
        .to_string();
    let mut diagnostics: t::DiagnosticsResult = mcp.get("diagnostics", json!({})).await;
    assert!(
        diagnostics.session_id == session && diagnostics.error_groups >= 2,
        "diagnostics: {diagnostics:?}"
    );
    let marker = diagnostics
        .items
        .iter()
        .find(|i| i.message.contains("diagnostic-marker"))
        .map(|i| i.id)
        .expect("process error was not captured");
    diagnostics = mcp
        .get("diagnostics", json!({"id": marker, "sessionId": session}))
        .await;
    assert!(diagnostics.items[0].context.contains("diagnostic-marker"));

    // The GUI reload uses the active set after MCP ran with an explicit one.
    let _: Value = mcp
        .op(
            "runConfig.save",
            json!({"set": "gui", "kind": "dev", "commands": [{"command": "echo gui-active"}]}),
        )
        .await;
    let gui_reload: t::StatusEvent = gui
        .call("runner.reload", &json!({"appID": app.id}))
        .await
        .unwrap();
    assert_eq!(
        gui_reload.config_set_id, gui_set.id,
        "GUI reload retained MCP override"
    );
    let _: WaitOut = mcp
        .get(
            "wait",
            json!({"sessionId": gui_reload.session_id, "until": "exit", "timeoutSeconds": 20}),
        )
        .await;

    // Parallel servers become ready independently.
    let (frontend, backend) = (
        platform(
            "echo Local: http://localhost:3101/ & ping -n 7 127.0.0.1 > nul",
            "echo Local: http://localhost:3101/; sleep 6",
        ),
        platform(
            "ping -n 2 127.0.0.1 > nul & echo Local: http://localhost:3102/ & ping -n 6 127.0.0.1 > nul",
            "sleep 1; echo Local: http://localhost:3102/; sleep 5",
        ),
    );
    let _: Value = mcp
        .op(
            "runConfig.save",
            json!({"set": "selected", "kind": "dev", "mode": "parallel",
                   "commands": [{"command": frontend, "label": "frontend"}, {"command": backend, "label": "backend"}]}),
        )
        .await;
    let v = mcp
        .exec(json!({"run": {"base": "selected", "wait": {"timeoutSeconds": 10}}}))
        .await;
    let r = &v["steps"][0]["result"];
    assert_eq!(r["wait"]["reason"], "ready", "{r}");
    let urls = r["wait"]["urls"].as_array().unwrap();
    assert_eq!(urls.len(), 2, "{r}");
    let parallel: t::StatusEvent = serde_json::from_value(r["status"].clone()).unwrap();
    let waited: WaitOut = mcp
        .get(
            "wait",
            json!({"sessionId": parallel.session_id, "commandIds": [parallel.processes[1].command_id], "timeoutSeconds": 2}),
        )
        .await;
    assert!(
        waited.urls.len() == 1
            && waited.urls[0].label == "backend"
            && waited.urls[0].command_id != 0
    );
    let waited: WaitOut = mcp
        .get(
            "wait",
            json!({"sessionId": parallel.session_id, "until": "exit", "timeoutSeconds": 1}),
        )
        .await;
    assert!(
        waited.reason == "timeout" && waited.status.running,
        "{}",
        waited.reason
    );
    let _: Value = mcp.op("run.stop", json!({})).await;
    let waited: WaitOut = mcp
        .get(
            "wait",
            json!({"sessionId": parallel.session_id, "until": "exit"}),
        )
        .await;
    assert_eq!(waited.reason, "stopped");
    let logs: Value = mcp.get("logs", json!({"tail": 5})).await;
    assert!(
        logs.as_array().is_some_and(|l| l.len() == 2),
        "logs: {logs}"
    );

    // A step that fails stops the call and reports what ran before it.
    let report = mcp
        .refused(
            "wm_execute",
            json!({"steps": [
                {"op": "env.set", "key": "BEFORE", "value": "1"},
                {"op": "env.import", "file": "does-not-exist.env"},
                {"op": "env.set", "key": "AFTER", "value": "1"},
            ]}),
        )
        .await;
    let report: Value = serde_json::from_str(&report).unwrap();
    assert_eq!(report["status"], "failed", "{report}");
    assert_eq!(report["failedStep"], 1, "{report}");
    assert_eq!(report["skipped"], 1, "{report}");
    vars = mcp.get("vars", json!({})).await;
    assert!(vars.iter().any(|v| v.key == "BEFORE") && !vars.iter().any(|v| v.key == "AFTER"));

    // A bad reference is caught before anything is written.
    let refusal = mcp
        .refused(
            "wm_execute",
            json!({"steps": [
                {"op": "env.set", "key": "NEVER", "value": "1"},
                {"op": "set.activate", "set": "missing"},
            ]}),
        )
        .await;
    assert!(
        refusal.contains("step 1") && refusal.contains("nothing was changed"),
        "{refusal}"
    );
    vars = mcp.get("vars", json!({})).await;
    assert!(!vars.iter().any(|v| v.key == "NEVER"));

    // Removed tools are gone.
    let resp = mcp
        .send("tools/call", json!({"name": "wm_call", "arguments": {}}))
        .await;
    assert_eq!(resp["error"]["code"], json!(-32602));
}

/// `wm_get app` returns the app inside an object.
trait PipeApp {
    fn pipe_app(self) -> t::App;
}

impl PipeApp for Value {
    fn pipe_app(self) -> t::App {
        serde_json::from_value(self["app"].clone()).unwrap()
    }
}

/// Temporary runs, persist, shared variables and confirmation of near misses.
#[tokio::test(flavor = "multi_thread")]
async fn temporary_runs_persist_and_confirmation() {
    let h = Harness::start().await;
    let mut mcp = h.mcp();
    let proj = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let echo = platform(
        "echo mode=%DB_MODE% port=%PORT% db=%DB_URL% flag=%NEW_FLAG%",
        "echo mode=$DB_MODE port=$PORT db=$DB_URL flag=$NEW_FLAG",
    );
    mcp.exec(json!({"steps": [
        {"op": "workspace.create", "name": "ws"},
        {"op": "app.create", "name": "api", "path": proj.path()},
        {"op": "app.create", "name": "web", "path": other.path()},
        {"op": "env.set", "app": "api", "key": "DB_MODE", "options": [{"label": "docker", "value": "docker-db"}, {"label": "local", "value": "local-db"}]},
        {"op": "env.set", "app": "api", "key": "PORT", "value": "3000"},
        {"op": "runConfig.save", "app": "api", "kind": "dev", "commands": [{"command": echo}]},
        {"op": "shared.createSet", "name": "Databases"},
        {"op": "shared.set", "shared": "Databases", "key": "DB_URL", "options": [{"label": "a", "value": "pg-a"}, {"label": "b", "value": "pg-b"}]},
        {"op": "shared.link", "app": "api", "shared": "Databases"},
        {"op": "shared.link", "app": "web", "shared": "Databases"},
    ]}))
    .await;

    // The copy a run starts from.
    let eff: Value = mcp.get("effective", json!({"app": "api"})).await;
    let db_url = eff["vars"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["key"] == "DB_URL")
        .unwrap();
    assert_eq!(db_url["source"], "shared");
    assert_eq!(db_url["options"], json!(["a", "b"]));
    assert_eq!(db_url["selected"], "a");

    let selected_of = |vars: &[t::EnvVar], key: &str| {
        vars.iter()
            .find(|v| v.key == key)
            .map(|v| (v.selected.clone(), v.value.clone()))
            .unwrap()
    };

    // 1. A temporary run: every change reaches the process, nothing is stored.
    let v = mcp
        .exec(json!({"app": "api", "run": {
            "env": {"DB_MODE": "local", "PORT": {"value": "3001"}, "DB_URL": "b", "NEW_FLAG": {"value": "on", "add": true}},
            "wait": {"for": "exit", "timeoutSeconds": 20},
        }}))
        .await;
    let r = &v["steps"][0]["result"];
    assert_eq!(r["wait"]["reason"], "completed", "{r}");
    assert_eq!(r["status"]["temporary"], true, "{r}");
    let logs: Value = mcp.get("logs", json!({"app": "api"})).await;
    let text = logs_text(&logs);
    for want in ["mode=local-db", "port=3001", "db=pg-b", "flag=on"] {
        assert!(text.contains(want), "missing {want}: {text}");
    }
    let vars: Vec<t::EnvVar> = mcp.get("vars", json!({"app": "api"})).await;
    assert_eq!(selected_of(&vars, "DB_MODE").0, "docker");
    assert_eq!(selected_of(&vars, "PORT").1, "3000");
    assert_eq!(selected_of(&vars, "DB_URL").0, "a");
    assert!(!vars.iter().any(|v| v.key == "NEW_FLAG"));

    // 2. A near miss asks first; the token confirms exactly that call.
    let call = json!({"app": "api", "run": {"env": {"DB_MODE": "locl", "PORT": "3002"}, "wait": {"for": "exit", "timeoutSeconds": 20}}});
    let text = mcp.text("wm_execute", call.clone()).await;
    let pending: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(pending["status"], "needs_confirmation", "{pending}");
    assert_eq!(pending["suggestions"][0]["proposed"], "local");
    let status: t::StatusEvent = mcp.get("status", json!({"app": "api"})).await;
    assert!(!status.running, "a run started before confirmation");
    let token = pending["token"].as_str().unwrap().to_string();
    let mut other_call = call.clone();
    other_call["run"]["env"]["PORT"] = json!("9999");
    other_call["confirm"] = json!(token);
    let refusal = mcp.refused("wm_execute", other_call).await;
    assert!(refusal.contains("different arguments"), "{refusal}");
    let mut confirmed = call.clone();
    confirmed["confirm"] = json!(token);
    let v = mcp.exec(confirmed.clone()).await;
    assert!(v["notes"].to_string().contains("confirmed"), "{v}");
    let text = logs_text(&mcp.get::<Value>("logs", json!({"app": "api"})).await);
    assert!(
        text.contains("mode=local-db") && text.contains("port=3002"),
        "{text}"
    );
    let refusal = mcp.refused("wm_execute", confirmed).await;
    assert!(refusal.contains("expired"), "a token was reused: {refusal}");

    // A case-only difference is fixed and noted; nothing close is an error.
    let v = mcp
        .exec(json!({"app": "api", "run": {"env": {"DB_MODE": "LOCAL"}, "wait": {"for": "exit", "timeoutSeconds": 20}}}))
        .await;
    assert!(v["notes"].to_string().contains("local"), "{v}");
    let refusal = mcp
        .refused(
            "wm_execute",
            json!({"app": "api", "run": {"env": {"DB_MODE": "postgres-prod"}}}),
        )
        .await;
    assert!(refusal.contains("options: docker, local"), "{refusal}");

    // 3. A dry run shows the plan and writes nothing.
    let text = mcp
        .text("wm_execute", json!({"app": "api", "dryRun": true, "run": {"env": {"DB_MODE": "local"}, "persist": {"newSet": "local-dev"}}}))
        .await;
    let plan: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(plan["status"], "dry_run");
    assert_eq!(
        plan["steps"][0]["plan"]["changes"][0]["to"]["selected"], "local",
        "{plan}"
    );
    let sets: Vec<t::ConfigSet> = mcp.get("sets", json!({"app": "api"})).await;
    assert_eq!(sets.len(), 1, "a dry run created a set");

    // 4. persist "update": the app's own changes are saved, the shared one is not.
    let v = mcp
        .exec(json!({"app": "api", "run": {"env": {"DB_MODE": "local", "DB_URL": "b"}, "persist": "update", "start": false}}))
        .await;
    let r = &v["steps"][0]["result"];
    assert_eq!(r["saved"], json!(["DB_MODE"]), "{r}");
    assert_eq!(r["notSaved"][0]["key"], "DB_URL", "{r}");
    let vars: Vec<t::EnvVar> = mcp.get("vars", json!({"app": "api"})).await;
    assert_eq!(
        selected_of(&vars, "DB_MODE"),
        ("local".into(), "local-db".into())
    );
    assert_eq!(
        selected_of(&vars, "DB_URL").0,
        "a",
        "the shared set was written"
    );

    // 5. persistShared writes the shared set: every linked app follows.
    mcp.exec(json!({"app": "api", "run": {"env": {"DB_URL": "b"}, "persistShared": true, "start": false}}))
        .await;
    let web: Vec<t::EnvVar> = mcp.get("vars", json!({"app": "web"})).await;
    assert_eq!(selected_of(&web, "DB_URL").0, "b");

    // 6. A new set from the changes, still linked to the shared set.
    let v = mcp
        .exec(json!({"app": "api", "run": {
            "env": {"DB_MODE": "docker", "PORT": "4000"},
            "persist": {"newSet": "docker-4000"},
            "wait": {"for": "exit", "timeoutSeconds": 20},
        }}))
        .await;
    let r = &v["steps"][0]["result"];
    assert_eq!(r["set"]["created"], true, "{r}");
    assert_eq!(
        r["status"]["temporary"],
        Value::Null,
        "saved values ran as temporary: {r}"
    );
    let vars: Vec<t::EnvVar> = mcp
        .get("vars", json!({"app": "api", "set": "docker-4000"}))
        .await;
    assert_eq!(selected_of(&vars, "PORT").1, "4000");
    assert_eq!(selected_of(&vars, "DB_MODE").0, "docker");
    assert!(
        vars.iter()
            .find(|v| v.key == "DB_URL")
            .unwrap()
            .shared_var_id
            .is_some(),
        "the new set lost its shared link: {vars:?}"
    );
    let base: Vec<t::EnvVar> = mcp
        .get("vars", json!({"app": "api", "set": "default"}))
        .await;
    assert_eq!(selected_of(&base, "PORT").1, "3000", "the base set changed");
    let refusal = mcp
        .refused(
            "wm_execute",
            json!({"app": "api", "run": {"persist": {"newSet": "docker-4000"}, "start": false}}),
        )
        .await;
    assert!(refusal.contains("already has a config set"), "{refusal}");

    // 7. env.select saves selections; linked variables are refused there.
    mcp.exec(
        json!({"app": "api", "steps": [{"op": "env.select", "values": {"DB_MODE": "docker"}}]}),
    )
    .await;
    let refusal = mcp
        .refused(
            "wm_execute",
            json!({"app": "api", "steps": [{"op": "env.select", "values": {"DB_URL": "a"}}]}),
        )
        .await;
    assert!(refusal.contains("shared.select"), "{refusal}");
    mcp.exec(json!({"steps": [{"op": "shared.select", "shared": "Databases", "values": {"DB_URL": "a"}}]})).await;
    let web: Vec<t::EnvVar> = mcp.get("vars", json!({"app": "web"})).await;
    assert_eq!(selected_of(&web, "DB_URL").0, "a");

    // 8. Temporary commands from a package.json script.
    std::fs::write(
        proj.path().join("package.json"),
        r#"{"name": "api", "scripts": {"hello": "echo hello-script"}}"#,
    )
    .unwrap();
    let text = mcp
        .text(
            "wm_execute",
            json!({"app": "api", "dryRun": true, "run": {"commands": [{"script": "hello"}]}}),
        )
        .await;
    let plan: Value = serde_json::from_str(&text).unwrap();
    let cmd = plan["steps"][0]["plan"]["commands"]["commands"][0]["command"]
        .as_str()
        .unwrap();
    assert!(cmd.ends_with(" run hello"), "{cmd}");

    // 9. Start all with per-app temporary values.
    let _: Value = mcp
        .op(
            "app.update",
            json!({"app": "web", "excludeFromStartAll": true}),
        )
        .await;
    let v = mcp
        .exec(json!({"steps": [{"op": "run.startAll", "env": {"api": {"PORT": "5000"}}}]}))
        .await;
    let results = v["steps"][0]["result"]["results"].as_array().unwrap();
    let status_of =
        |name: &str| results.iter().find(|r| r["name"] == name).unwrap()["status"].clone();
    assert_eq!(status_of("web"), "excluded", "{v}");
    assert_eq!(status_of("api"), "started", "{v}");
    let waited: WaitOut = mcp
        .get(
            "wait",
            json!({"app": "api", "until": "exit", "timeoutSeconds": 20}),
        )
        .await;
    assert!(
        waited.status.temporary && waited.status.overridden_keys == ["PORT"],
        "{:?}",
        waited.status
    );
    let text = logs_text(&mcp.get::<Value>("logs", json!({"app": "api"})).await);
    assert!(text.contains("port=5000"), "{text}");
}
