//! Minimal MCP over stdio: newline-delimited JSON-RPC 2.0 (port of
//! `mcp/mcp.go`). Only what a tool server needs: `initialize`, `tools/list`,
//! `tools/call`, `ping`, plus empty answers to `resources/list` and
//! `prompts/list` probes.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};

use crate::daemon::{DaemonLink, sorted};
use crate::tools::{self, go_escape};

/// The protocol version answered when the client names none.
const DEFAULT_PROTOCOL_VERSION: &str = "2025-06-18";

#[derive(Deserialize)]
struct Request {
    #[serde(default)]
    id: Option<Value>,
    #[serde(default)]
    method: String,
    #[serde(default)]
    params: Option<Value>,
}

#[derive(Serialize)]
struct RpcError {
    code: i64,
    message: String,
}

/// Field order is the wire order: `jsonrpc`, `id`, `result`, `error`.
#[derive(Serialize)]
struct Response {
    jsonrpc: &'static str,
    id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<RpcError>,
}

fn ok(id: Value, result: Value) -> Response {
    Response {
        jsonrpc: "2.0",
        id,
        result: Some(result),
        error: None,
    }
}

fn fail(id: Value, code: i64, message: String) -> Response {
    Response {
        jsonrpc: "2.0",
        id,
        result: None,
        error: Some(RpcError { code, message }),
    }
}

/// Serves requests read from `input` until it ends (the client went away),
/// writing one response line per request. Requests are handled one at a time,
/// as the Go server does.
pub async fn serve<R, W>(input: R, mut output: W, link: DaemonLink) -> std::io::Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut lines = BufReader::new(input);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        if lines.read_until(b'\n', &mut buf).await? == 0 {
            return Ok(());
        }
        // A last line without a newline is dropped, as in Go (ReadBytes errors).
        if buf.last() != Some(&b'\n') {
            return Ok(());
        }
        while matches!(buf.last(), Some(b'\n' | b'\r')) {
            buf.pop();
        }
        if buf.is_empty() {
            continue;
        }
        if let Some(response) = handle_line(&link, &buf).await {
            output.write_all(response.as_bytes()).await?;
            output.write_all(b"\n").await?;
            output.flush().await?;
        }
    }
}

/// Handles one request line and returns the response line (without the
/// newline); notifications get none.
pub async fn handle_line(link: &DaemonLink, line: &[u8]) -> Option<String> {
    let request: Request = match serde_json::from_slice(line) {
        Ok(r) => r,
        Err(_) => {
            return Some(encode(fail(Value::Null, -32700, "parse error".into())));
        }
    };
    // Notifications carry no id and get no reply (notifications/initialized,
    // notifications/cancelled: nothing to do).
    let id = request.id?;
    Some(encode(
        handle(link, id, request.method, request.params).await,
    ))
}

fn encode(response: Response) -> String {
    let response = Response {
        result: response.result.map(sorted),
        ..response
    };
    go_escape(&serde_json::to_string(&response).unwrap_or_default())
}

async fn handle(link: &DaemonLink, id: Value, method: String, params: Option<Value>) -> Response {
    match method.as_str() {
        "initialize" => {
            let version = params
                .as_ref()
                .and_then(|p| p.get("protocolVersion"))
                .and_then(Value::as_str)
                .filter(|v| !v.is_empty())
                .unwrap_or(DEFAULT_PROTOCOL_VERSION);
            ok(
                id,
                json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "workspace-manager", "version": wm_api::VERSION},
                }),
            )
        }
        "ping" => ok(id, json!({})),
        "tools/list" => ok(id, json!({"tools": tools::tool_schemas()})),
        "tools/call" => call_tool(link, id, params).await,
        "resources/list" => ok(id, json!({"resources": []})),
        "prompts/list" => ok(id, json!({"prompts": []})),
        other => fail(id, -32601, format!("method not found: {other}")),
    }
}

async fn call_tool(link: &DaemonLink, id: Value, params: Option<Value>) -> Response {
    #[derive(Deserialize)]
    struct CallParams {
        #[serde(default)]
        name: String,
        #[serde(default)]
        arguments: Option<serde_json::Map<String, Value>>,
    }
    let params: CallParams = match params
        .ok_or_else(|| "unexpected end of JSON input".to_string())
        .and_then(|p| serde_json::from_value(p).map_err(|e| e.to_string()))
    {
        Ok(p) => p,
        Err(e) => return fail(id, -32602, format!("invalid params: {e}")),
    };
    let Some(tool) = tools::find_tool(&params.name) else {
        return fail(id, -32602, format!("unknown tool {:?}", params.name));
    };
    // Go decodes every JSON number as a float64 and re-encodes it, so 30.0
    // reaches the handlers (and the daemon) as 30.
    let args = match normalize_numbers(Value::Object(params.arguments.unwrap_or_default())) {
        Value::Object(map) => map,
        _ => unreachable!("an object stays an object"),
    };
    let (text, is_error, structured) = match (tool.handler)(link.session(), args).await {
        Ok(output) => {
            let structured = tool.structured.then(|| output.value.clone());
            (output.text(), false, structured)
        }
        Err(err) => (err.message, true, None),
    };
    let mut result = json!({"content": [{"type": "text", "text": text}]});
    if is_error {
        result["isError"] = json!(true);
    }
    if let Some(structured) = structured.filter(|v| !v.is_null()) {
        result["structuredContent"] = structured;
    }
    ok(id, result)
}

/// Turns integral floats into integers (see `call_tool`).
fn normalize_numbers(v: Value) -> Value {
    match v {
        Value::Number(n) if n.is_f64() => match n.as_f64() {
            Some(f) if f.fract() == 0.0 && f.abs() < 9.0e15 => json!(f as i64),
            _ => Value::Number(n),
        },
        Value::Array(items) => Value::Array(items.into_iter().map(normalize_numbers).collect()),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(k, v)| (k, normalize_numbers(v)))
                .collect(),
        ),
        other => other,
    }
}
