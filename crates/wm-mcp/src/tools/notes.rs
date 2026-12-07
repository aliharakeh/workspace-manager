//! Handlers behind `wm_get`/`wm_execute` (formerly the `wm_notes` tool; port of `mcp/tools_notes.go`).

use serde_json::{Map, Value, json};
use wm_api::methods;

use super::{Output, out};
use crate::daemon::*;

pub(super) async fn handle(link: DaemonLink, args: Args) -> Res<Output> {
    let app = resolve_app(&link, arg_str(&args, "app")).await?;
    let mut params = Map::new();
    params.insert("appID".into(), json!(app_id_of(&app)));
    params.insert("id".into(), args.get("id").cloned().unwrap_or(Value::Null));
    match arg_str(&args, "action") {
        "list" => out(link.call(methods::NOTES_LIST, params.into()).await?),
        "delete" => out(link.call(methods::NOTES_DELETE, params.into()).await?),
        "image" => out(link.call(methods::NOTES_IMAGE, params.into()).await?),
        "save" => {
            let mut body = Map::new();
            for key in ["title", "content", "items", "image_data"] {
                if let Some(v) = args.get(key) {
                    body.insert(key.into(), v.clone());
                }
            }
            params.insert("body".into(), Value::Object(body));
            out(link.call(methods::NOTES_SAVE, params.into()).await?)
        }
        other => Err(wm_api::errf!(Invalid, "unknown notes action {other:?}")),
    }
}
