//! `wm_notes` (port of `mcp/tools_notes.go`).

use serde_json::{Map, Value, json};
use wm_api::methods;

use super::{APP_REF_DESC, Output, Tool, bool_prop, num_prop, out, schema, str_prop};
use crate::daemon::*;

pub fn tool() -> Tool {
    Tool {
        name: "wm_notes",
        description: "Manage titled app notes with text, an image and/or checklist items. Each item has text and a done boolean; done means crossed out. Images are copied beside the database and image_path is the managed absolute path. Save replaces title/content/items; omit image_data to retain the image, use an empty string to remove it. Notes belong to the app, across config sets.".into(),
        schema: schema(
            "App notes",
            json!({
                "action": {"type": "string", "enum": ["list", "save", "delete", "image"]},
                "app": str_prop(APP_REF_DESC),
                "id": num_prop("note id; omit or 0 to create on save"),
                "title": str_prop("required note title on save"),
                "content": str_prop("note text on save"),
                "items": {"type": "array", "items": schema("Checklist item", json!({"text": str_prop("item text"), "done": bool_prop("completed/crossed out")}), &["text", "done"])},
                "image_data": str_prop("base64 PNG/JPEG/GIF, maximum 5 MB decoded; empty removes image; omit retains it"),
            }),
            &["action"],
        ),
        handler: |link, args| Box::pin(handle(link, args)),
        structured: false,
    }
}

async fn handle(link: DaemonLink, args: Args) -> Res<Output> {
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
