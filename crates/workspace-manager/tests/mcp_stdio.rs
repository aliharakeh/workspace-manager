//! Port of `TestStartsDaemonAndServesTools`: the real executable in `mcp`
//! mode over stdio, auto-starting the same executable as the daemon.

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

struct Session {
    stdin: std::process::ChildStdin,
    stdout: BufReader<std::process::ChildStdout>,
    next: i64,
}

impl Session {
    fn send(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let mut req = json!({"jsonrpc": "2.0", "id": self.next, "method": method});
        if !params.is_null() {
            req["params"] = params;
        }
        writeln!(self.stdin, "{req}").unwrap();
        self.stdin.flush().unwrap();
        let mut line = String::new();
        self.stdout.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("bad reply {line:?}: {e}"))
    }

    fn call(&mut self, name: &str, args: Value) -> (bool, String) {
        let resp = self.send("tools/call", json!({"name": name, "arguments": args}));
        let result = &resp["result"];
        (
            result["isError"] == json!(true),
            result["content"][0]["text"]
                .as_str()
                .unwrap_or_else(|| panic!("{name}: {resp}"))
                .to_string(),
        )
    }

    fn ok(&mut self, name: &str, args: Value) -> Value {
        let (is_error, text) = self.call(name, args);
        assert!(!is_error, "{name}: {text}");
        serde_json::from_str(&text).unwrap_or(Value::String(text))
    }
}

#[test]
fn starts_daemon_and_serves_tools() {
    // Short path: AF_UNIX paths are limited to ~108 characters.
    let data = tempfile::Builder::new().prefix("wm").tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_workspace-manager"))
        .arg("mcp")
        .env("WM_DATA_DIR", data.path())
        .env_remove("WM_SOCKET")
        .env_remove("WM_DAEMON")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let mut s = Session {
        stdin: child.stdin.take().unwrap(),
        stdout: BufReader::new(child.stdout.take().unwrap()),
        next: 0,
    };

    let init = s.send("initialize", json!({"protocolVersion": "2025-06-18"}));
    assert!(!init["result"].is_null(), "initialize: {init}");
    let list = s.send("tools/list", Value::Null).to_string();
    assert!(list.contains("\"wm_overview\""));

    // The first call starts the daemon.
    s.ok(
        "wm_call",
        json!({"method": "workspaces.create", "params": {"name": "ws"}}),
    );
    let overview = s.ok("wm_overview", json!({}));
    assert_eq!(overview[0]["workspace"]["name"], json!("ws"));
    let app = s.ok(
        "wm_app",
        json!({"action": "create", "name": "demo", "workspace": "ws", "path": project.path()}),
    );
    assert_eq!(app["name"], json!("demo"));
    s.ok(
        "wm_config",
        json!({"action": "save_commands", "kind": "dev", "commands": [{"command": "echo hello-from-rust"}]}),
    );
    let status = s.ok("wm_run", json!({"action": "dev"}));
    let session = status["sessionId"].as_str().unwrap().to_string();
    let waited = s.ok(
        "wm_wait",
        json!({"sessionId": session, "until": "exit", "timeoutSeconds": 20}),
    );
    assert_eq!(waited["reason"], json!("completed"), "{waited}");
    let logs = s.ok("wm_run", json!({"action": "logs"}));
    assert!(
        logs[0]["text"]
            .as_str()
            .unwrap()
            .contains("hello-from-rust"),
        "{logs}"
    );
    let (refused, _) = s.call("wm_call", json!({"method": "settings.get"}));
    assert!(refused, "settings.get should be refused to MCP clients");

    // Stop the daemon the server started, then the server.
    s.call("wm_call", json!({"method": "server.stop"}));
    drop(s.stdin);
    let _ = child.wait();
}
