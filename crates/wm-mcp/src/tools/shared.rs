//! Handlers behind `wm_get`/`wm_execute` (formerly the `wm_shared` tool; port of `mcp/tools_shared.go`).

use serde_json::{Map, Value, json};
use wm_api::{Error, methods};

use super::{Output, out};
use crate::daemon::*;

/// Finds a workspace shared set by id or name.
pub(crate) async fn resolve_shared_set(
    link: &DaemonLink,
    workspace_id: i64,
    reference: &str,
) -> Res<IdName> {
    if reference.is_empty() {
        return Err(Error::failed(
            "missing shared config set: pass \"shared\" (id or name)",
        ));
    }
    let res = link
        .call(
            methods::SHARED_SETS_LIST,
            json!({"workspaceID": workspace_id}),
        )
        .await?;
    let sets = as_maps(&res);
    if let Some(id) = parse_id(reference)
        && let Some(s) = sets.iter().find(|s| int_of(s, "id") == id)
    {
        return Ok(id_name(s));
    }
    if let Some(s) = sets
        .iter()
        .find(|s| equal_fold(str_of(s, "name"), reference))
    {
        return Ok(id_name(s));
    }
    Err(wm_api::errf!(
        NotFound,
        "no shared config set {reference:?} in this workspace"
    ))
}

pub(super) async fn handle(link: DaemonLink, args: Args) -> Res<Output> {
    let action = arg_str(&args, "action");
    let mut app = None;
    if action == "link" || action == "unlink" || !arg_str(&args, "app").is_empty() {
        app = Some(resolve_app(&link, arg_str(&args, "app")).await?);
    }
    // A single workspace needs no argument.
    let ws_id = workspace_id_or_only(&link, app.as_ref(), &args).await?;

    match action {
        "list" => {
            return out(link
                .call(methods::SHARED_SETS_LIST, json!({"workspaceID": ws_id}))
                .await?);
        }
        "create_set" => {
            let name = need(&args, "name", "the set name")?;
            return out(link
                .call(
                    methods::SHARED_SETS_CREATE,
                    json!({"workspaceID": ws_id, "name": name}),
                )
                .await?);
        }
        "link" | "unlink" => {
            let app = app.unwrap_or(Value::Null);
            let set = resolve_config_set(&link, &app, arg_str(&args, "set")).await?;
            if action == "unlink" {
                return out(link
                    .call(
                        methods::CONFIG_SETS_UNLINK_SHARED,
                        json!({"id": set.id, "keep": arg_bool(&args, "keep", false)}),
                    )
                    .await?);
            }
            let shared = resolve_shared_set(&link, ws_id, arg_str(&args, "shared")).await?;
            return out(link
                .call(
                    methods::CONFIG_SETS_LINK_SHARED,
                    json!({
                        "id": set.id,
                        "body": {
                            "shared_set_id": shared.id,
                            "replace": arg_bool(&args, "replace", false),
                        },
                    }),
                )
                .await?);
        }
        _ => {}
    }

    let shared = resolve_shared_set(&link, ws_id, arg_str(&args, "shared")).await?;
    match action {
        "get" => out(link
            .call(methods::SHARED_SETS_GET, json!({"id": shared.id}))
            .await?),
        "rename_set" => {
            let name = need(&args, "name", "the new name")?;
            out(link
                .call(
                    methods::SHARED_SETS_RENAME,
                    json!({"id": shared.id, "name": name}),
                )
                .await?)
        }
        "delete_set" => out(link
            .call(methods::SHARED_SETS_DELETE, json!({"id": shared.id}))
            .await?),
        "set" | "delete" => {
            let key = need(&args, "key", "the variable name")?;
            let detail = link
                .call(methods::SHARED_SETS_GET, json!({"id": shared.id}))
                .await?;
            let existing = detail
                .get("vars")
                .and_then(Value::as_array)
                .and_then(|vars| {
                    vars.iter()
                        .rfind(|v| v.get("key").and_then(Value::as_str) == Some(key))
                })
                .cloned();
            if action == "delete" {
                let Some(existing) = existing else {
                    return Err(wm_api::errf!(
                        NotFound,
                        "no variable named {key:?} in shared set {:?}",
                        shared.name
                    ));
                };
                return out(link
                    .call(
                        methods::SHARED_VARS_DELETE,
                        json!({"id": int_of(&existing, "id")}),
                    )
                    .await?);
            }
            let mut body = Map::new();
            body.insert("key".into(), json!(key));
            for field in ["value", "options", "selected"] {
                if let Some(v) = args.get(field) {
                    body.insert(field.into(), v.clone());
                }
            }
            if let Some(existing) = existing {
                if args.contains_key("private") {
                    body.insert("private".into(), json!(arg_bool(&args, "private", false)));
                }
                return out(link
                    .call(
                        methods::SHARED_VARS_UPDATE,
                        json!({"id": int_of(&existing, "id"), "body": body}),
                    )
                    .await?);
            }
            body.insert("private".into(), json!(arg_bool(&args, "private", false)));
            out(link
                .call(
                    methods::SHARED_VARS_CREATE,
                    json!({"setID": shared.id, "body": body}),
                )
                .await?)
        }
        other => Err(Error::failed(format!("unknown action {other:?}"))),
    }
}
