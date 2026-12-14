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
    // Every workspace's reads in flight at once; entries keep the workspace
    // order and the first workspace's error wins, as when read in sequence.
    let mut tasks = tokio::task::JoinSet::new();
    let count = ws.len();
    for (i, w) in ws.into_iter().enumerate() {
        let link = link.clone();
        tasks.spawn(async move {
            let id = int_of(&w, "id");
            let (apps, status) = tokio::join!(
                link.call(methods::APPS_LIST, json!({"workspaceID": id})),
                link.call(methods::RUNNER_WORKSPACE_STATUS, json!({"workspaceID": id})),
            );
            let entry = apps.and_then(|apps| {
                Ok(Entry {
                    workspace: w,
                    apps,
                    status: status?,
                })
            });
            (i, entry)
        });
    }
    let mut slots: Vec<Option<Res<Entry>>> = (0..count).map(|_| None).collect();
    while let Some(done) = tasks.join_next().await {
        let (i, res) = done.map_err(|e| wm_api::Error::failed(e.to_string()))?;
        slots[i] = Some(res);
    }
    let mut entries = Vec::new();
    for res in slots.into_iter().flatten() {
        entries.push(res?);
    }
    let text = serde_json::to_string_pretty(&entries).unwrap_or_default();
    Ok(Output {
        value: serde_json::to_value(&entries).unwrap_or(Value::Null),
        text: Some(go_escape(&text)),
    })
}
