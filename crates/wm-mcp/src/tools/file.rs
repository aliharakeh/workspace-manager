//! Handlers behind `wm_get`/`wm_execute` (formerly the `wm_file` tool; port of `mcp/tools_file.go`).

use serde_json::json;
use wm_api::methods;

use super::{Output, out};
use crate::daemon::*;

pub(super) async fn handle(link: DaemonLink, args: Args) -> Res<Output> {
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
