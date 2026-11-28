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

/// Fixture: the original Go server's reply to `tools/list`.
#[tokio::test]
async fn tools_list_matches_go_snapshot() {
    let golden: Value = serde_json::from_str(include_str!("fixtures/tools_list.json")).unwrap();
    let got = session(&[r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#]).await;
    assert_eq!(got.len(), 1);
    assert_eq!(got[0], golden);
    assert_eq!(golden["result"]["tools"].as_array().unwrap().len(), 15);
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
        // Refused before any daemon call: GUI-only, and a missing argument.
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"wm_call","arguments":{"method":"settings.get"}}}"#,
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"wm_file","arguments":{}}}"#,
        r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"wm_call","arguments":{"method":""}}}"#,
    ])
    .await;
    assert_eq!(
        got[0]["error"],
        json!({"code":-32602,"message":"unknown tool \"wm_nope\""})
    );
    assert_eq!(got[1]["error"]["code"], json!(-32602));
    assert_eq!(
        got[2]["result"],
        json!({"content":[{"type":"text","text":"method \"settings.get\" is not available to MCP clients (GUI-only or unknown)"}],"isError":true})
    );
    assert_eq!(
        got[3]["result"]["content"][0]["text"],
        json!("missing the file to read, relative to the app folder: pass \"path\"")
    );
    // The allowlist is the registry's agent methods.
    let text = got[4]["result"]["content"][0]["text"].as_str().unwrap();
    let names: Vec<String> = serde_json::from_str(text).unwrap();
    let expected: Vec<_> = wm_api::agent_methods()
        .map(|m| m.name.to_string())
        .collect();
    assert_eq!(names, expected);
    assert!(!names.iter().any(|n| n == "settings.get"));
}
