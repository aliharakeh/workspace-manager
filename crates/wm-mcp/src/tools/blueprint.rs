//! Handlers behind `wm_get`/`wm_execute` (formerly the `wm_blueprint` tool; port of `mcp/tools_blueprint.go`).

use serde_json::{Map, Value, json};
use wm_api::{Error, methods};

use super::{Output, command_entries, out};
use crate::daemon::*;

fn blueprint_cmds(args: &Args) -> Value {
    let cmds = command_entries(arg_list(args, "commands"));
    if cmds.is_empty() {
        Value::Null
    } else {
        Value::Array(cmds)
    }
}

pub(super) async fn handle(link: DaemonLink, args: Args) -> Res<Output> {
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
