//! Handlers behind `wm_get`/`wm_execute` (formerly the `wm_template` tool; port of `mcp/tools_template.go`).

use serde_json::{Map, Value, json};
use wm_api::{Error, methods};

use super::{Output, out};
use crate::daemon::*;

/// Finds the template for a project-relative file path.
async fn find(link: &DaemonLink, params: &Value, file: &str) -> Res<Value> {
    let res = link.call(methods::TEMPLATES_LIST, params.clone()).await?;
    as_maps(&res)
        .into_iter()
        .find(|t| equal_fold(str_of(t, "file_path"), file))
        .ok_or_else(|| wm_api::errf!(NotFound, "no template for {file:?} on this app"))
}

pub(super) async fn handle(link: DaemonLink, args: Args) -> Res<Output> {
    let app = resolve_app(&link, arg_str(&args, "app")).await?;
    let app_id = app_id_of(&app);
    let set_id = set_id_arg(&link, &app, &args).await?;
    let list_params = json!({"appID": app_id, "configSetID": set_id});
    match arg_str(&args, "action") {
        "list" => out(link.call(methods::TEMPLATES_LIST, list_params).await?),
        "add" => {
            let file = need(&args, "file", "the project-relative file path")?;
            let mut body = Map::new();
            body.insert("file_path".into(), json!(file));
            if let Some(content) = args.get("content").filter(|v| v.is_string()) {
                body.insert("content".into(), content.clone());
            }
            if args.contains_key("private") {
                body.insert("private".into(), json!(arg_bool(&args, "private", false)));
            }
            out(link
                .call(
                    methods::TEMPLATES_CREATE,
                    json!({"appID": app_id, "configSetID": set_id, "body": body}),
                )
                .await?)
        }
        "edit" => {
            let file = need(&args, "file", "the project-relative file path")?;
            let tpl = find(&link, &list_params, file).await?;
            let mut body = Map::new();
            if let Some(content) = args.get("content").filter(|v| v.is_string()) {
                body.insert("content".into(), content.clone());
            }
            if args.contains_key("private") {
                body.insert("private".into(), json!(arg_bool(&args, "private", false)));
            }
            if body.is_empty() {
                return Err(Error::failed(
                    "nothing to change: pass \"content\" and/or \"private\"",
                ));
            }
            out(link
                .call(
                    methods::TEMPLATES_UPDATE,
                    json!({"id": int_of(&tpl, "id"), "body": body}),
                )
                .await?)
        }
        "delete" => {
            let file = need(&args, "file", "the project-relative file path")?;
            let tpl = find(&link, &list_params, file).await?;
            out(link
                .call(methods::TEMPLATES_DELETE, json!({"id": int_of(&tpl, "id")}))
                .await?)
        }
        other => Err(Error::failed(format!("unknown action {other:?}"))),
    }
}
