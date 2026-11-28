//! `wm_file` (port of `mcp/tools_file.go`).

use serde_json::json;
use wm_api::methods;

use super::{APP_REF_DESC, Output, Tool, out, schema, str_prop};
use crate::daemon::*;

pub fn tool() -> Tool {
    Tool {
        name: "wm_file",
        description: "Read a file inside an app's project folder. Settings, git and opening URLs are GUI-only and not available here.".into(),
        schema: schema(
            "Read an app file",
            json!({
                "path": str_prop("file inside the app, relative to the app folder"),
                "app": str_prop(APP_REF_DESC),
            }),
            &["path"],
        ),
        handler: |link, args| Box::pin(handle(link, args)),
        structured: false,
    }
}

async fn handle(link: DaemonLink, args: Args) -> Res<Output> {
    let path = need(
        &args,
        "path",
        "the file to read, relative to the app folder",
    )?;
    let app = resolve_app(&link, arg_str(&args, "app")).await?;
    out(link
        .call(
            methods::FS_READ_APP_FILE,
            json!({"appID": app_id_of(&app), "path": path}),
        )
        .await?)
}
