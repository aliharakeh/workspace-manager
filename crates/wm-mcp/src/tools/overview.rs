//! `wm_overview` (port of `mcp/tools_overview.go`).

use serde::Serialize;
use serde_json::{Value, json};
use wm_api::methods;

use super::{Output, Tool, WS_REF_DESC, go_escape, schema, str_prop};
use crate::daemon::*;

pub fn tool() -> Tool {
    Tool {
        name: "wm_overview",
        description: "List workspaces, their apps and what is currently running. Start here to discover the setup.".into(),
        schema: schema(
            "Workspace overview",
            json!({"workspace": str_prop(&format!("optional: {WS_REF_DESC}"))}),
            &[],
        ),
        handler: |link, args| Box::pin(handle(link, args)),
        structured: false,
    }
}

/// Serialized in field order, as Go's struct is.
#[derive(Serialize)]
struct Entry {
    workspace: Value,
    apps: Value,
    status: Value,
}

async fn handle(link: DaemonLink, args: Args) -> Res<Output> {
    let mut ws = all_workspaces(&link).await?;
    if let Some(w) = arg_opt(&args, "workspace") {
        let r = resolve_workspace(&link, w).await?;
        ws.retain(|cand| int_of(cand, "id") == r.id);
    }
    let mut entries = Vec::new();
    for w in ws {
        let id = int_of(&w, "id");
        let apps = link
            .call(methods::APPS_LIST, json!({"workspaceID": id}))
            .await?;
        let status = link
            .call(methods::RUNNER_WORKSPACE_STATUS, json!({"workspaceID": id}))
            .await?;
        entries.push(Entry {
            workspace: w,
            apps,
            status,
        });
    }
    let text = serde_json::to_string_pretty(&entries).unwrap_or_default();
    Ok(Output {
        value: serde_json::to_value(&entries).unwrap_or(Value::Null),
        text: Some(go_escape(&text)),
    })
}
