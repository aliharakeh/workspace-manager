//! Port of `mcp/e2e_test.go`: the MCP server against the Rust daemon. The
//! daemon runs in this process on a fresh data folder; the server runs on
//! in-memory pipes and talks to it through a real socket as an `agent`, while
//! a second client plays the GUI. (The built executable, with daemon
//! auto-start, is covered by `crates/workspace-manager/tests/mcp_stdio.rs`.)

use std::sync::Arc;
use std::time::{Duration, Instant};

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
        let result = self.raw(name, args).await;
        assert!(
            result.is_object() && result["isError"] != json!(true),
            "{name}: {result}"
        );
        if name == "wm_diagnostics" || name == "wm_wait" {
            assert!(
                !result["structuredContent"].is_null(),
                "{name} omitted structuredContent"
            );
        }
        result["content"][0]["text"].as_str().unwrap().to_string()
    }

    async fn call<T: DeserializeOwned>(&mut self, name: &str, args: Value) -> T {
        let text = self.text(name, args).await;
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("decode {name}: {e}: {text}"))
    }

    async fn run(&mut self, name: &str, args: Value) {
        self.text(name, args).await;
    }

    async fn refused(&mut self, name: &str, args: Value) -> String {
        let result = self.raw(name, args).await;
        assert_eq!(result["isError"], json!(true), "{name} was not refused");
        result["content"][0]["text"].as_str().unwrap().to_string()
    }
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
    let list = mcp.send("tools/list", Value::Null).await.to_string();
    assert!(
        list.contains("\"wm_overview\""),
        "tools/list has no wm_overview"
    );
    assert!(!list.contains("\"git"), "tools/list exposes git");

    // GUI and MCP share the daemon: both writes survive and reach the GUI.
    let create = mcp
        .text(
            "wm_call",
            json!({"method": "workspaces.create", "params": {"name": "mcp-ws"}}),
        )
        .await;
    assert!(create.contains("mcp-ws"), "workspaces.create: {create}");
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
    let overview = mcp.text("wm_overview", json!({})).await;
    assert!(
        overview.contains("mcp-ws"),
        "wm_overview misses the workspace: {overview}"
    );
    assert!(
        overview.contains("gui-ws"),
        "MCP cannot see GUI write: {overview}"
    );
    // The overview lists workspace, apps, status in that order.
    let order = ["\"workspace\"", "\"apps\"", "\"status\""].map(|k| overview.find(k).unwrap());
    assert!(order[0] < order[1] && order[1] < order[2], "{overview}");
    mcp.run(
        "wm_call",
        json!({"method": "workspaces.create", "params": {"name": "event-ws"}}),
    )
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

    let proj = tempfile::tempdir().unwrap();
    let app: t::App = mcp
        .call(
            "wm_app",
            json!({"action": "create", "name": "demo", "workspace": "mcp-ws", "path": proj.path()}),
        )
        .await;

    // Notes keep their title and checklist completion.
    let note: t::Note = mcp
        .call(
            "wm_notes",
            json!({"action": "save", "title": "Release", "content": "Context",
                   "items": [{"text": "Ship", "done": true}, {"text": "Verify", "done": false}]}),
        )
        .await;
    let notes: Vec<t::Note> = mcp.call("wm_notes", json!({"action": "list"})).await;
    assert!(
        notes.len() == 1
            && notes[0].title == "Release"
            && notes[0].items.len() == 2
            && notes[0].items[0].done
            && !notes[0].items[1].done,
        "MCP lost note title or checklist completion: {notes:?}"
    );
    mcp.run("wm_notes", json!({"action": "delete", "id": note.id}))
        .await;
    let notes: Vec<t::Note> = mcp.call("wm_notes", json!({"action": "list"})).await;
    assert!(notes.is_empty(), "MCP did not delete note: {notes:?}");

    // Private variables are never shown and cannot be made public.
    let secret: t::EnvVar = mcp
        .call(
            "wm_env",
            json!({"action": "set", "key": "SECRET", "value": "original-secret", "private": true}),
        )
        .await;
    assert!(
        secret.value.is_empty() && secret.private,
        "creating a hidden variable exposed its value"
    );
    // Omitting private must preserve the flag rather than making the variable visible.
    let secret: t::EnvVar = mcp
        .call(
            "wm_env",
            json!({"action": "set", "key": "SECRET", "value": "replacement-secret"}),
        )
        .await;
    assert!(
        secret.value.is_empty() && secret.private,
        "updating a hidden variable exposed its value"
    );
    let mut vars: Vec<t::EnvVar> = mcp.call("wm_env", json!({"action": "list"})).await;
    assert!(
        vars.len() == 1 && vars[0].value.is_empty() && vars[0].private,
        "listing a hidden variable exposed its value"
    );
    mcp.refused(
        "wm_env",
        json!({"action": "set", "key": "SECRET", "private": false}),
    )
    .await;

    // Shared config: an app config set links to a workspace set, the linked
    // variable is read-only through wm_env and follows edits made with wm_shared.
    mcp.run(
        "wm_shared",
        json!({"action": "create_set", "workspace": "mcp-ws", "name": "dev"}),
    )
    .await;
    mcp.run(
        "wm_shared",
        json!({"action": "set", "workspace": "mcp-ws", "shared": "dev", "key": "DATABASE_URL", "value": "postgres://one"}),
    )
    .await;
    mcp.run(
        "wm_shared",
        json!({"action": "link", "app": "demo", "shared": "dev"}),
    )
    .await;
    let linked = |vars: &[t::EnvVar]| {
        vars.iter()
            .find(|v| v.key == "DATABASE_URL")
            .map(|v| (v.value.clone(), v.shared_var_id.is_some()))
    };
    vars = mcp.call("wm_env", json!({"action": "list"})).await;
    assert_eq!(
        linked(&vars),
        Some(("postgres://one".into(), true)),
        "link did not add the shared variable: {vars:?}"
    );
    mcp.refused(
        "wm_env",
        json!({"action": "set", "key": "DATABASE_URL", "value": "mine"}),
    )
    .await;
    mcp.run(
        "wm_shared",
        json!({"action": "set", "workspace": "mcp-ws", "shared": "dev", "key": "DATABASE_URL", "value": "postgres://two"}),
    )
    .await;
    vars = mcp.call("wm_env", json!({"action": "list"})).await;
    assert_eq!(
        linked(&vars).map(|v| v.0),
        Some("postgres://two".into()),
        "a workspace edit did not reach the linked config set: {vars:?}"
    );
    mcp.run("wm_shared", json!({"action": "unlink", "app": "demo"}))
        .await;
    vars = mcp.call("wm_env", json!({"action": "list"})).await;
    assert!(
        linked(&vars).is_none() && vars.len() == 1,
        "unlink did not remove the shared variable: {vars:?}"
    );

    // Dynamic environment script: saved, read back, kept on a partial update, cleared.
    mcp.run(
        "wm_env_script",
        json!({"action": "set", "command": "node gen.js", "timeout": 60}),
    )
    .await;
    let mut script: t::EnvProvider = mcp.call("wm_env_script", json!({"action": "get"})).await;
    assert!(
        script.command == "node gen.js" && script.timeout == 60,
        "env script not saved: {script:?}"
    );
    mcp.run("wm_env_script", json!({"action": "set", "timeout": 90}))
        .await;
    script = mcp.call("wm_env_script", json!({"action": "get"})).await;
    assert!(
        script.command == "node gen.js" && script.timeout == 90,
        "a partial update lost the command: {script:?}"
    );
    let shared_dir = tempfile::tempdir().unwrap();
    mcp.run(
        "wm_env_script",
        json!({"action": "set", "workspace": "mcp-ws", "shared": "dev", "command": "node shared.js", "directory": shared_dir.path()}),
    )
    .await;
    mcp.run(
        "wm_env_script",
        json!({"action": "set", "workspace": "mcp-ws", "shared": "dev", "directory": "relative"}),
    )
    .await;
    script = mcp
        .call(
            "wm_env_script",
            json!({"action": "get", "workspace": "mcp-ws", "shared": "dev"}),
        )
        .await;
    assert_eq!(
        script.directory, "relative",
        "shared script lost its relative directory"
    );
    mcp.run("wm_env_script", json!({"action": "clear"})).await;
    script = mcp.call("wm_env_script", json!({"action": "get"})).await;
    assert!(
        script.command.is_empty(),
        "clear did not disable the script: {script:?}"
    );

    // Choose a config set on the run itself, leaving the app's active set alone.
    let selected: t::ConfigSet = mcp
        .call("wm_config", json!({"action": "create", "name": "selected"}))
        .await;
    for kind in ["dev", "prod", "build", "setup"] {
        mcp.run(
            "wm_config",
            json!({"action": "save_commands", "kind": kind,
                   "commands": [{"command": format!("echo selected-{kind}")}]}),
        )
        .await;
    }
    // Create an empty active set so a start using it would fail.
    let gui_set: t::ConfigSet = mcp
        .call("wm_config", json!({"action": "create", "name": "gui"}))
        .await;
    for kind in ["dev", "prod", "build", "setup", "run"] {
        let reference = if kind == "run" {
            selected.id.to_string()
        } else {
            "selected".to_string()
        };
        let status: t::StatusEvent = mcp
            .call("wm_run", json!({"action": kind, "configSet": reference}))
            .await;
        assert!(
            status.config_set_id == selected.id && status.running,
            "{kind} used the wrong config set: {status:?}"
        );
        let finished: WaitOut = mcp
            .call(
                "wm_wait",
                json!({"sessionId": status.session_id, "until": "exit", "timeoutSeconds": 20}),
            )
            .await;
        assert!(
            finished.reason == "completed" && !finished.status.running,
            "{kind} did not complete: {}",
            finished.reason
        );
        let current: t::App = mcp
            .call(
                "wm_call",
                json!({"method": "apps.get", "params": {"id": app.id}}),
            )
            .await;
        assert_eq!(
            current.active_config_set_id,
            Some(gui_set.id),
            "{kind} changed the active set"
        );
    }

    // Diagnostics collect process output and runner failures without raw logs.
    let failing = if cfg!(windows) {
        "echo error: diagnostic-marker & exit /b 1"
    } else {
        "echo error: diagnostic-marker; exit 1"
    };
    mcp.run(
        "wm_config",
        json!({"action": "save_commands", "set": "selected", "kind": "dev", "commands": [{"command": failing}]}),
    )
    .await;
    let mut failed_run: t::StatusEvent = mcp
        .call("wm_run", json!({"action": "dev", "configSet": "selected"}))
        .await;
    let deadline = Instant::now() + Duration::from_secs(20);
    while failed_run.running {
        assert!(Instant::now() < deadline, "diagnostic run did not finish");
        tokio::time::sleep(Duration::from_millis(20)).await;
        failed_run = mcp.call("wm_run", json!({"action": "status"})).await;
    }
    let failed_wait: WaitOut = mcp
        .call(
            "wm_wait",
            json!({"sessionId": failed_run.session_id, "until": "exit"}),
        )
        .await;
    assert_eq!(
        failed_wait.reason, "failed",
        "failed run reported as complete"
    );
    let mut diagnostics: t::DiagnosticsResult = mcp.call("wm_diagnostics", json!({})).await;
    assert!(
        diagnostics.session_id == failed_run.session_id && diagnostics.error_groups >= 2,
        "diagnostics: {diagnostics:?}"
    );
    let marker = diagnostics
        .items
        .iter()
        .find(|i| i.message.contains("diagnostic-marker"))
        .map(|i| i.id)
        .expect("process error was not captured");
    diagnostics = mcp
        .call(
            "wm_diagnostics",
            json!({"id": marker, "sessionId": diagnostics.session_id}),
        )
        .await;
    assert!(
        diagnostics.items.len() == 1 && diagnostics.items[0].context.contains("diagnostic-marker"),
        "diagnostic detail omitted context"
    );

    // The same reload method selects the active set for GUI callers, even
    // after MCP ran with an explicit set.
    mcp.run(
        "wm_config",
        json!({"action": "save_commands", "set": "gui", "kind": "dev", "commands": [{"command": "echo gui-active"}]}),
    )
    .await;
    let mut gui_reload: t::StatusEvent = gui
        .call("runner.reload", &json!({"appID": app.id}))
        .await
        .unwrap();
    assert_eq!(
        gui_reload.config_set_id, gui_set.id,
        "GUI reload retained MCP override"
    );
    while gui_reload.running {
        assert!(Instant::now() < deadline, "GUI reload did not finish");
        tokio::time::sleep(Duration::from_millis(20)).await;
        gui_reload = mcp.call("wm_run", json!({"action": "status"})).await;
    }

    // Parallel servers become ready independently. Waiting for all must return
    // both attributed URLs, while timeout/selected waits leave the servers running.
    let (frontend, backend) = if cfg!(windows) {
        (
            "echo Local: http://localhost:3101/ & ping -n 7 127.0.0.1 > nul",
            "ping -n 2 127.0.0.1 > nul & echo Local: http://localhost:3102/ & ping -n 6 127.0.0.1 > nul",
        )
    } else {
        (
            "echo Local: http://localhost:3101/; sleep 6",
            "sleep 1; echo Local: http://localhost:3102/; sleep 5",
        )
    };
    mcp.run(
        "wm_config",
        json!({"action": "save_commands", "set": "selected", "kind": "dev", "mode": "parallel",
               "commands": [{"command": frontend, "label": "frontend"}, {"command": backend, "label": "backend"}]}),
    )
    .await;
    let parallel: t::StatusEvent = mcp
        .call("wm_run", json!({"action": "dev", "configSet": "selected"}))
        .await;
    let mut waited: WaitOut = mcp
        .call(
            "wm_wait",
            json!({"sessionId": parallel.session_id, "timeoutSeconds": 10}),
        )
        .await;
    assert!(
        waited.reason == "ready" && waited.urls.len() == 2 && waited.status.running,
        "parallel readiness: {}",
        waited.reason
    );
    for url in &waited.urls {
        assert!(
            url.command_id != 0 && (url.label == "frontend" || url.label == "backend"),
            "URL attribution: {}",
            url.label
        );
    }
    waited = mcp
        .call(
            "wm_wait",
            json!({"sessionId": parallel.session_id, "commandIds": [parallel.processes[1].command_id], "timeoutSeconds": 2}),
        )
        .await;
    assert!(
        waited.reason == "ready" && waited.urls.len() == 1 && waited.urls[0].label == "backend",
        "selected readiness: {}",
        waited.reason
    );
    waited = mcp
        .call(
            "wm_wait",
            json!({"sessionId": parallel.session_id, "until": "exit", "timeoutSeconds": 1}),
        )
        .await;
    assert!(
        waited.reason == "timeout" && waited.status.running,
        "wait killed or failed to await parallel servers: {}",
        waited.reason
    );
    mcp.run("wm_run", json!({"action": "stop"})).await;
    waited = mcp
        .call(
            "wm_wait",
            json!({"sessionId": parallel.session_id, "until": "exit"}),
        )
        .await;
    assert!(
        waited.reason == "stopped" && waited.urls.is_empty(),
        "stopped servers: {}",
        waited.reason
    );

    // Logs of the stopped run: the tail option keeps only the last bytes.
    let logs: Value = mcp
        .call("wm_run", json!({"action": "logs", "tail": 5}))
        .await;
    assert!(
        logs.as_array().is_some_and(|l| l.len() == 2),
        "logs: {logs}"
    );

    // GUI-only methods are refused to an agent.
    let refusal = mcp
        .refused("wm_call", json!({"method": "settings.get"}))
        .await;
    assert!(
        refusal.contains("not available to MCP clients"),
        "{refusal}"
    );
}
