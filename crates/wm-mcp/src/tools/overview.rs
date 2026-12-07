//! Handlers behind `wm_get`/`wm_execute` (formerly the `wm_overview` tool; port of `mcp/tools_overview.go`).

use serde::Serialize;
use serde_json::{Value, json};
use wm_api::methods;

use super::{Output, go_escape};
use crate::daemon::*;

/// Serialized in field order, as Go's struct is.
#[derive(Serialize)]
struct Entry {
    workspace: Value,
    apps: Value,
    status: Value,
}

pub(super) async fn handle(link: DaemonLink, args: Args) -> Res<Output> {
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
