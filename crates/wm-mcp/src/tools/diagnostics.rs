//! Handlers behind `wm_get`/`wm_execute` (formerly the `wm_diagnostics` tool; port of `mcp/tools_diagnostics.go`).

use serde_json::{Map, json};
use wm_api::methods;

use super::{Output, out};
use crate::daemon::*;

pub(super) async fn handle(link: DaemonLink, args: Args) -> Res<Output> {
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
