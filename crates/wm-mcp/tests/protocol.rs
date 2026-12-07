//! The stdio protocol and the `tools/list` snapshot taken from the Go server.

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use wm_mcp::{DaemonLink, serve};

/// Runs the server on in-memory pipes and returns the response lines for the
/// given request lines. No daemon is involved.
async fn session(lines: &[&str]) -> Vec<Value> {
    let (mut client_w, server_r) = tokio::io::duplex(1 << 20);
    let (server_w, client_r) = tokio::io::duplex(1 << 20);
    let link = DaemonLink::with_options(wm_rpc::Options::default());
    let server = tokio::spawn(serve(server_r, server_w, link));
    for line in lines {
        client_w.write_all(line.as_bytes()).await.unwrap();
        client_w.write_all(b"\n").await.unwrap();
    }
    drop(client_w);
    server.await.unwrap().unwrap();
    let mut out = Vec::new();
    let mut reader = BufReader::new(client_r).lines();
    while let Some(line) = reader.next_line().await.unwrap() {
        out.push(serde_json::from_str(&line).unwrap());
    }
    out
}

/// Fixture: the `tools/list` reply, two tools. Regenerate it on purpose
/// when a tool's description or schema changes.
#[tokio::test]
async fn tools_list_matches_snapshot() {
    let got = session(&[r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#]).await;
    assert_eq!(got.len(), 1);
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/tools_list.json"
    );
    if std::env::var_os("WM_UPDATE_FIXTURES").is_some() {
        let text = serde_json::to_string_pretty(&got[0]).unwrap() + "\n";
        std::fs::write(path, text).unwrap();
    }
    let golden: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(got[0], golden);
    let tools = golden["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["wm_get", "wm_execute"]);
    assert_eq!(tools[0]["annotations"]["readOnlyHint"], json!(true));
}

/// Every daemon method an agent may call is reachable through a `wm_get`
/// query or a `wm_execute` op, so the MCP server can do what the GUI does.
#[test]
fn every_agent_method_is_covered() {
    // Not features: the handshake, the lifecycle, and the legacy aliases of
    // runner.start.
    const NOT_EXPOSED: &[&str] = &[
        wm_api::methods::HELLO,
        wm_api::methods::STOP,
        wm_api::methods::RUNNER_RUN,
        wm_api::methods::RUNNER_DEV,
        wm_api::methods::RUNNER_PROD,
        wm_api::methods::RUNNER_BUILD,
        wm_api::methods::RUNNER_SETUP,
    ];
    let covered = wm_mcp::covered_methods();
    let missing: Vec<&str> = wm_api::agent_methods()
        .map(|m| m.name)
        .filter(|m| !NOT_EXPOSED.contains(m) && !covered.contains(m))
        .collect();
    assert!(
        missing.is_empty(),
        "no wm_get query or wm_execute op calls: {missing:?}"
    );
    // And nothing GUI-only is used.
    for name in &covered {
        let m = wm_api::find_method(name).unwrap_or_else(|| panic!("unknown method {name}"));
        assert!(m.agent, "{name} is GUI-only");
    }
}

#[tokio::test]
async fn initialize_ping_and_probes() {
    let got = session(&[
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}"#,
        r#"{"jsonrpc":"2.0","id":"a","method":"initialize"}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#,
        r#"{"jsonrpc":"2.0","id":3,"method":"ping"}"#,
        r#"{"jsonrpc":"2.0","id":4,"method":"resources/list"}"#,
        r#"{"jsonrpc":"2.0","id":5,"method":"prompts/list"}"#,
        r#"{"jsonrpc":"2.0","id":6,"method":"nope"}"#,
        "",
        "not json",
    ])
    .await;
    let server_info = json!({"name": "workspace-manager", "version": wm_api::VERSION});
    assert_eq!(
        got,
        vec![
            json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2024-11-05","capabilities":{"tools":{}},"serverInfo":server_info}}),
            json!({"jsonrpc":"2.0","id":"a","result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":server_info}}),
            json!({"jsonrpc":"2.0","id":3,"result":{}}),
            json!({"jsonrpc":"2.0","id":4,"result":{"resources":[]}}),
            json!({"jsonrpc":"2.0","id":5,"result":{"prompts":[]}}),
            json!({"jsonrpc":"2.0","id":6,"error":{"code":-32601,"message":"method not found: nope"}}),
            json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"parse error"}}),
        ]
    );
}

#[tokio::test]
async fn tools_call_errors() {
    let got = session(&[
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"wm_nope"}}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call"}"#,
        // Refused before any daemon call.
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"wm_call","arguments":{"method":"settings.get"}}}"#,
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"wm_execute","arguments":{}}}"#,
        r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"wm_execute","arguments":{"steps":[{"op":"settings.set"}]}}}"#,
        r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"wm_get","arguments":{"query":"settings"}}}"#,
        r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"wm_execute","arguments":{"steps":[{"op":"env.set"}]}}}"#,
    ])
    .await;
    assert_eq!(
        got[0]["error"],
        json!({"code":-32602,"message":"unknown tool \"wm_nope\""})
    );
    assert_eq!(got[1]["error"]["code"], json!(-32602));
    assert_eq!(
        got[2]["error"],
        json!({"code":-32602,"message":"unknown tool \"wm_call\""})
    );
    let text = |i: usize| {
        got[i]["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .to_string()
    };
    assert_eq!(text(3), "nothing to do: pass steps and/or run");
    assert!(
        text(4).starts_with("step 0: unknown op \"settings.set\""),
        "{}",
        text(4)
    );
    assert!(
        text(5).starts_with("unknown query \"settings\""),
        "{}",
        text(5)
    );
    assert!(text(6).contains("missing \"key\""), "{}", text(6));
    for reply in &got[3..7] {
        assert_eq!(reply["result"]["isError"], json!(true));
    }
}
