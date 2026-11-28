//! `wm_blueprint` (port of `mcp/tools_blueprint.go`).

use serde_json::{Map, Value, json};
use wm_api::{Error, methods};

use super::{Output, Tool, WS_REF_DESC, bool_prop, command_entries, out, schema, str_prop};
use crate::daemon::*;

pub fn tool() -> Tool {
    Tool {
        name: "wm_blueprint",
        description: "Blueprints: the recipes that scaffold new apps. Creating an app runs synchronously and fails fast on the first failing command.".into(),
        schema: schema(
            "Blueprints",
            json!({
                "action": {"type": "string", "description": "list, show, create, update, delete, create_app, resolve, cancel", "enum": ["list", "show", "create", "update", "delete", "create_app", "resolve", "cancel"]},
                "blueprint": str_prop("blueprint id or name"),
                "name": str_prop("blueprint name (create) or new app name (create_app)"),
                "description": str_prop("one sentence about what the blueprint creates (create/update)"),
                "sampleName": str_prop("example app name for the new-app dialog (create/update)"),
                "createFolder": bool_prop("commands run in the parent folder and the app folder is created first (create/update, default true)"),
                "commands": {"type": "array", "description": "shell lines in order; {{app_name}}, {{folder_name}} and {{app_dir}} are substituted (create/update)", "items": {"type": "object", "properties": {"command": {"type": "string"}, "label": {"type": "string"}}}},
                "workspace": str_prop(&format!("{WS_REF_DESC} (create_app)")),
                "parent": str_prop("parent folder for the new app (create_app, required)"),
                "folder": str_prop("folder name (create_app, default: slug of the app name)"),
                "runID": str_prop("run id to answer or stop (resolve/cancel)"),
                "decision": {"type": "string", "description": "skip or abort (resolve)", "enum": ["skip", "abort"]},
            }),
            &["action"],
        ),
        handler: |link, args| Box::pin(handle(link, args)),
        structured: false,
    }
}

fn blueprint_cmds(args: &Args) -> Value {
    let cmds = command_entries(arg_list(args, "commands"));
    if cmds.is_empty() {
        Value::Null
    } else {
        Value::Array(cmds)
    }
}

async fn handle(link: DaemonLink, args: Args) -> Res<Output> {
    let action = arg_str(&args, "action");
    match action {
        "list" => return out(link.call(methods::BLUEPRINTS_LIST, Value::Null).await?),
        "resolve" => {
            let run_id = need(&args, "runID", "the run id")?;
            let decision = need(&args, "decision", "the decision")?;
            if decision != "skip" && decision != "abort" {
                return Err(Error::failed(format!(
                    "decision must be skip or abort, got {decision:?}"
                )));
            }
            return out(link
                .call(
                    methods::BLUEPRINTS_RESOLVE,
                    json!({"runID": run_id, "action": decision}),
                )
                .await?);
        }
        "cancel" => {
            let run_id = need(&args, "runID", "the run id")?;
            return out(link
                .call(methods::BLUEPRINTS_CANCEL, json!({"runID": run_id}))
                .await?);
        }
        _ => {}
    }
    match action {
        "create" => {
            let name = need(&args, "name", "the blueprint name")?;
            out(link
                .call(
                    methods::BLUEPRINTS_CREATE,
                    json!({
                        "name": name, "description": arg_str(&args, "description"),
                        "sample_name": arg_str(&args, "sampleName"),
                        "create_folder": arg_bool(&args, "createFolder", true),
                        "commands": blueprint_cmds(&args),
                    }),
                )
                .await?)
        }
        "show" | "update" | "delete" => {
            let bp = resolve_blueprint(&link, arg_str(&args, "blueprint")).await?;
            let id = int_of(&bp, "id");
            match action {
                "show" => out(bp),
                "delete" => out(link
                    .call(methods::BLUEPRINTS_DELETE, json!({"id": id}))
                    .await?),
                _ => {
                    // update: omitted fields keep their current values
                    let get = |k: &str| bp.get(k).cloned().unwrap_or(Value::Null);
                    let mut body = Map::new();
                    body.insert("name".into(), get("name"));
                    body.insert("description".into(), get("description"));
                    body.insert("sample_name".into(), get("sample_name"));
                    body.insert("create_folder".into(), get("create_folder"));
                    body.insert("commands".into(), get("commands"));
                    if let Some(v) = args.get("name").filter(|v| v.is_string()) {
                        body.insert("name".into(), v.clone());
                    }
                    if let Some(v) = args.get("description").filter(|v| v.is_string()) {
                        body.insert("description".into(), v.clone());
                    }
                    if let Some(v) = args.get("sampleName").filter(|v| v.is_string()) {
                        body.insert("sample_name".into(), v.clone());
                    }
                    if let Some(v) = args.get("createFolder").filter(|v| v.is_boolean()) {
                        body.insert("create_folder".into(), v.clone());
                    }
                    if args.contains_key("commands") {
                        body.insert("commands".into(), blueprint_cmds(&args));
                    }
                    out(link
                        .call(methods::BLUEPRINTS_UPDATE, json!({"id": id, "body": body}))
                        .await?)
                }
            }
        }
        "create_app" => {
            let bp = resolve_blueprint(&link, arg_str(&args, "blueprint")).await?;
            let ws = resolve_workspace(&link, arg_str(&args, "workspace")).await?;
            let parent = abs_path(need(&args, "parent", "the parent folder for the new app")?);
            let mut name = arg_str(&args, "name").to_string();
            if name.is_empty() {
                name = str_of(&bp, "sample_name").to_string();
            }
            if name.is_empty() {
                return Err(Error::failed(
                    "pass \"name\" (the blueprint has no sample name)",
                ));
            }
            let mut folder = arg_str(&args, "folder").to_string();
            if folder.is_empty() {
                folder = slugify(&name);
            }
            let create_folder = bp
                .get("create_folder")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            out(link
                .call(
                    methods::BLUEPRINTS_CREATE_APP,
                    json!({
                        "run_id": format!("mcp-{}-{nanos}", std::process::id()),
                        "blueprint_id": int_of(&bp, "id"), "workspace_id": ws.id,
                        "name": name, "parent_path": parent, "folder_name": folder,
                        "create_folder": create_folder, "ask_on_error": false,
                    }),
                )
                .await?)
        }
        other => Err(Error::failed(format!("unknown action {other:?}"))),
    }
}

async fn resolve_blueprint(link: &DaemonLink, arg: &str) -> Res<Value> {
    if arg.is_empty() {
        return Err(Error::failed("pass \"blueprint\" (id or name)"));
    }
    let res = link.call(methods::BLUEPRINTS_LIST, Value::Null).await?;
    let all = as_maps(&res);
    if let Some(id) = parse_id(arg) {
        return all
            .into_iter()
            .find(|bp| int_of(bp, "id") == id)
            .ok_or_else(|| wm_api::errf!(NotFound, "no blueprint with id {id}"));
    }
    all.into_iter()
        .find(|bp| equal_fold(str_of(bp, "name"), arg))
        .ok_or_else(|| wm_api::errf!(NotFound, "no blueprint named {arg:?}"))
}
