//! `wm_template` (port of `mcp/tools_template.go`).

use serde_json::{Map, Value, json};
use wm_api::{Error, methods};

use super::{APP_REF_DESC, Output, SET_REF_DESC, Tool, bool_prop, out, schema, str_prop};
use crate::daemon::*;

pub fn tool() -> Tool {
    Tool {
        name: "wm_template",
        description: "Manage an app's file templates (generated config files) on any config set (the active one by default). At run start each template is rendered into its file (relative to the app folder): an existing file is replaced and restored when the run stops; a file (or folder) that does not exist yet is created and removed when the run stops.".into(),
        schema: schema(
            "File templates",
            json!({
                "action": {"type": "string", "description": "list, add, edit, delete", "enum": ["list", "add", "edit", "delete"]},
                "app": str_prop(APP_REF_DESC),
                "set": str_prop(&format!("{SET_REF_DESC} (all actions work on any set without activating it)")),
                "file": str_prop("project-relative file path, e.g. .env.local (add/edit/delete)"),
                "content": str_prop("template content, with {{placeholders}} (add/edit)"),
                "private": bool_prop("make the content private: agents never see it (add/edit)"),
            }),
            &["action"],
        ),
        handler: |link, args| Box::pin(handle(link, args)),
        structured: false,
    }
}

/// Finds the template for a project-relative file path.
async fn find(link: &DaemonLink, params: &Value, file: &str) -> Res<Value> {
    let res = link.call(methods::TEMPLATES_LIST, params.clone()).await?;
    as_maps(&res)
        .into_iter()
        .find(|t| equal_fold(str_of(t, "file_path"), file))
        .ok_or_else(|| wm_api::errf!(NotFound, "no template for {file:?} on this app"))
}

async fn handle(link: DaemonLink, args: Args) -> Res<Output> {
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
