//! `wm_call` (port of `mcp/tools_call.go`): the raw escape hatch. Its
//! allowlist comes from `wm_api::agent_methods()`.

use serde_json::{Value, json};
use wm_api::{Error, agent_methods};

use super::{Output, Tool, out, schema, str_prop};
use crate::daemon::*;

pub fn tool() -> Tool {
    Tool {
        name: "wm_call",
        description: "Call any daemon method available to an agent client directly with raw params. Escape hatch for what the curated tools do not cover; prefer them when they fit.".into(),
        schema: schema(
            "Raw daemon call",
            json!({
                "method": str_prop("daemon method, e.g. apps.list (see wm_call with method \"\" for the full list)"),
                "params": {"type": "object", "description": "method params object"},
            }),
            &["method"],
        ),
        handler: |link, args| Box::pin(handle(link, args)),
        structured: false,
    }
}

async fn handle(link: DaemonLink, args: Args) -> Res<Output> {
    let method = arg_str(&args, "method");
    if method.is_empty() {
        return out(Value::Array(
            agent_methods().map(|m| json!(m.name)).collect(),
        ));
    }
    if !agent_methods().any(|m| m.name == method) {
        return Err(Error::failed(format!(
            "method {method:?} is not available to MCP clients (GUI-only or unknown)"
        )));
    }
    let params = args.get("params").cloned().unwrap_or(Value::Null);
    out(link.call(method, params).await?)
}
