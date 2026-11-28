//! `wm_app` (port of `mcp/tools_app.go`).

use serde_json::{Value, json};
use wm_api::{Error, methods};

use super::{APP_REF_DESC, Output, Tool, WS_REF_DESC, arr_prop, out, schema, str_prop};
use crate::daemon::*;

pub fn tool() -> Tool {
    Tool {
        name: "wm_app",
        description: "Manage apps: list, inspect (with config sets and runner status), create, rename/move, delete, reorder.".into(),
        schema: schema(
            "App management",
            json!({
                "action": {"type": "string", "description": "list, get, create, update, delete, reorder", "enum": ["list", "get", "create", "update", "delete", "reorder"]},
                "app": str_prop(APP_REF_DESC),
                "workspace": str_prop(&format!("{WS_REF_DESC} (for list/create/reorder)")),
                "name": str_prop("new app name (create/update)"),
                "path": str_prop("project folder (create: required; update: new path)"),
                "ids": arr_prop("ordered app ids or names (reorder)", "string"),
            }),
            &["action"],
        ),
        handler: |link, args| Box::pin(handle(link, args)),
        structured: false,
    }
}

async fn handle(link: DaemonLink, args: Args) -> Res<Output> {
    match arg_str(&args, "action") {
        "list" => {
            if let Some(w) = arg_opt(&args, "workspace") {
                let r = resolve_workspace(&link, w).await?;
                return out(link
                    .call(methods::APPS_LIST, json!({"workspaceID": r.id}))
                    .await?);
            }
            out(Value::Array(all_apps(&link).await?))
        }
        "get" => {
            let app = resolve_app(&link, arg_str(&args, "app")).await?;
            let app_id = app_id_of(&app);
            let sets = link
                .call(methods::CONFIG_SETS_LIST, json!({"appID": app_id}))
                .await?;
            let mut detail = Value::Null;
            if let Ok(set) = resolve_config_set(&link, &app, "").await {
                detail = link
                    .call(methods::CONFIG_SETS_DETAIL, json!({"id": set.id}))
                    .await
                    .unwrap_or(Value::Null);
            }
            let status = link
                .call(methods::RUNNER_STATUS, json!({"appID": app_id}))
                .await?;
            out(json!({
                "app": app, "configSets": sets,
                "activeConfigSetDetail": detail, "status": status,
            }))
        }
        "create" => {
            let name = need(&args, "name", "the app name")?;
            let path = abs_path(need(&args, "path", "the project folder")?);
            let ws = resolve_workspace(&link, arg_str(&args, "workspace")).await?;
            out(link
                .call(
                    methods::APPS_CREATE,
                    json!({
                        "workspaceID": ws.id,
                        "body": {"name": name, "project_path": path},
                    }),
                )
                .await?)
        }
        "update" => {
            let app = resolve_app(&link, arg_str(&args, "app")).await?;
            let mut body = serde_json::Map::new();
            if let Some(name) = arg_opt(&args, "name") {
                body.insert("name".into(), json!(name));
            }
            if let Some(path) = arg_opt(&args, "path") {
                body.insert("project_path".into(), json!(abs_path(path)));
            }
            if body.is_empty() {
                return Err(Error::failed(
                    "nothing to update: pass \"name\" and/or \"path\"",
                ));
            }
            out(link
                .call(
                    methods::APPS_UPDATE,
                    json!({"id": app_id_of(&app), "body": body}),
                )
                .await?)
        }
        "delete" => {
            let app = resolve_app(&link, arg_str(&args, "app")).await?;
            out(link
                .call(methods::APPS_DELETE, json!({"id": app_id_of(&app)}))
                .await?)
        }
        "reorder" => {
            let ids = arg_str_list(&args, "ids");
            if ids.is_empty() {
                return Err(Error::failed("pass \"ids\": the ordered app ids or names"));
            }
            let mut ws_id = 0;
            if let Some(w) = arg_opt(&args, "workspace") {
                ws_id = resolve_workspace(&link, w).await?.id;
            }
            let mut ordered = Vec::new();
            for reference in &ids {
                let a = resolve_app(&link, reference).await?;
                let a_ws = int_of(&a, "workspace_id");
                if ws_id == 0 {
                    if a_ws != 0 {
                        ws_id = a_ws;
                    }
                } else if a_ws != ws_id {
                    return Err(Error::failed(format!(
                        "app {} is not in workspace {ws_id}",
                        str_of(&a, "name")
                    )));
                }
                ordered.push(app_id_of(&a));
            }
            out(link
                .call(
                    methods::APPS_REORDER,
                    json!({"workspaceID": ws_id, "ids": ordered}),
                )
                .await?)
        }
        other => Err(Error::failed(format!("unknown action {other:?}"))),
    }
}
