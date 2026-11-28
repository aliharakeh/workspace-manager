//! `wm_diagnostics` (port of `mcp/tools_diagnostics.go`).

use serde_json::{Map, json};
use wm_api::methods;

use super::{APP_REF_DESC, Output, Tool, num_prop, out, schema, str_prop};
use crate::daemon::*;

pub fn tool() -> Tool {
    Tool {
        name: "wm_diagnostics",
        structured: true,
        description: "Read detected errors and warnings from the app's current/latest run, retained independently of terminal scrollback and across daemon restarts. Returns small summaries; use id and sessionId for retained stack/context. Patterns cannot detect every error or establish health; problems are historical, not automatically resolved. Only the latest run per app is kept.".into(),
        schema: schema(
            "Diagnostics",
            json!({
                "app": str_prop(APP_REF_DESC),
                "sessionId": str_prop("sessionId from the previous result; required with cursor or id to avoid mixing runs"),
                "commandId": num_prop("filter by command id"),
                "severity": {"type": "string", "enum": ["error", "warning"]},
                "cursor": num_prop("revision from nextCursor; fetch new or updated groups after this revision (repeated problems reappear)"),
                "limit": num_prop("page size, default 10, maximum 20"),
                "id": num_prop("retrieve one diagnostic with its retained context; requires sessionId"),
            }),
            &[],
        ),
        handler: |link, args| Box::pin(handle(link, args)),
    }
}

async fn handle(link: DaemonLink, args: Args) -> Res<Output> {
    let app = resolve_app(&link, arg_str(&args, "app")).await?;
    let mut params = Map::new();
    params.insert("appID".into(), json!(app_id_of(&app)));
    for key in [
        "sessionId",
        "commandId",
        "severity",
        "cursor",
        "limit",
        "id",
    ] {
        if let Some(value) = args.get(key) {
            params.insert(key.into(), value.clone());
        }
    }
    out(link
        .call(methods::RUNNER_DIAGNOSTICS, params.into())
        .await?)
}
