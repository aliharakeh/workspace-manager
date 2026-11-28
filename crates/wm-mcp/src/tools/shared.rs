//! `wm_shared` (port of `mcp/tools_shared.go`).

use serde_json::{Map, Value, json};
use wm_api::{Error, methods};

use super::{APP_REF_DESC, Output, SET_REF_DESC, Tool, bool_prop, out, schema, str_prop};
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

pub fn tool() -> Tool {
    Tool {
        name: "wm_shared",
        description: concat!(
            "A workspace's shared config: sets of env vars several apps can use (for example a database URL per environment). ",
            "Edit them with set/delete; a change reaches every app config set that uses them at once. ",
            "An app config set takes all of a shared set's variables (also ones added later) with link (any shared set, whatever the names) and stops with unlink; ",
            "linked variables are read-only in the app (wm_env refuses them). Private values are never returned.",
        )
        .into(),
        schema: schema(
            "Workspace shared config",
            json!({
                "action": {"type": "string", "description": "list (shared sets), get (a set's variables and where they are used), create_set, rename_set, delete_set, set (create or update a variable), delete (a variable), link, unlink", "enum": ["list", "get", "create_set", "rename_set", "delete_set", "set", "delete", "link", "unlink"]},
                "workspace": str_prop("workspace id or name; omit when the app or the only workspace tells it"),
                "shared": str_prop("shared config set id or name"),
                "name": str_prop("set name (create_set) or the new name (rename_set)"),
                "key": str_prop("variable name (set/delete)"),
                "value": str_prop("variable value (set; omit to keep the stored value on update)"),
                "options": {"type": "array", "description": "make the variable a choice: its options in order (set); [] turns it back into a plain value", "items": {"type": "object", "properties": {"label": {"type": "string"}, "value": {"type": "string"}}, "required": ["label"]}},
                "selected": str_prop("label of the option in use (set; needs options)"),
                "private": bool_prop("make the value private: agents never see it (set); omit to keep the current flag; a private variable cannot be made public here"),
                "app": str_prop(&format!("{APP_REF_DESC} (link/unlink)")),
                "set": str_prop(&format!("{SET_REF_DESC} (link/unlink)")),
                "replace": bool_prop("let a shared variable overwrite an own variable of the same name (link)"),
                "keep": bool_prop("keep the shared variables as the app's own instead of deleting them (unlink)"),
            }),
            &["action"],
        ),
        handler: |link, args| Box::pin(handle(link, args)),
        structured: false,
    }
}

async fn handle(link: DaemonLink, args: Args) -> Res<Output> {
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
