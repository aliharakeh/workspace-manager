//! `wm_env` (port of `mcp/tools_env.go`).

use serde_json::{Map, Value, json};
use wm_api::{Error, methods};

use super::{APP_REF_DESC, Output, SET_REF_DESC, Tool, bool_prop, out, schema, str_prop};
use crate::daemon::*;

pub fn tool() -> Tool {
    Tool {
        name: "wm_env",
        description: "Manage an app's environment variables on any config set (the active one by default). A variable can be a choice: give it options (label/value pairs) and the one in use is selected, the first by default; its value is always the selected option's. Private values can be replaced, but are never returned or made public by this MCP server.".into(),
        schema: schema(
            "Environment variables",
            json!({
                "action": {"type": "string", "description": "list, set (create or update), delete, import", "enum": ["list", "set", "delete", "import"]},
                "app": str_prop(APP_REF_DESC),
                "set": str_prop(&format!("{SET_REF_DESC} (all actions work on any set without activating it)")),
                "configSet": str_prop("alias of set"),
                "key": str_prop("variable name (set/delete)"),
                "value": str_prop("variable value (set; omit to keep the stored value on update)"),
                "options": {"type": "array", "description": "make the variable a choice: its options in order, replacing any existing ones; [] turns it back into a plain value (set)", "items": {"type": "object", "properties": {"label": {"type": "string"}, "value": {"type": "string"}}, "required": ["label"]}},
                "selected": str_prop("label of the option in use; omit to keep the current one (the first for new options) (set; needs options)"),
                "private": bool_prop("make the value private: agents never see it (set); omit to keep the current flag; a private variable cannot be made public here"),
                "file": str_prop(".env or YAML file to import (import)"),
            }),
            &["action"],
        ),
        handler: |link, args| Box::pin(handle(link, args)),
        structured: false,
    }
}

async fn handle(link: DaemonLink, args: Args) -> Res<Output> {
    let app = resolve_app(&link, arg_str(&args, "app")).await?;
    let app_id = app_id_of(&app);
    let set_id = set_id_arg(&link, &app, &args).await?;
    let list_params = json!({"appID": app_id, "configSetID": set_id});
    match arg_str(&args, "action") {
        "list" => out(link.call(methods::ENV_VARS_LIST, list_params).await?),
        "set" => {
            let key = need(&args, "key", "the variable name")?;
            let private = arg_bool(&args, "private", false);
            let vars = link
                .call(methods::ENV_VARS_LIST, list_params.clone())
                .await?;
            let list = as_maps(&vars);
            // Options and selection ride along whenever they were given.
            let extra = |body: &mut Map<String, Value>| {
                if let Some(options) = args.get("options") {
                    body.insert("options".into(), options.clone());
                }
                if let Some(selected) = args.get("selected").filter(|v| v.is_string()) {
                    body.insert("selected".into(), selected.clone());
                }
            };
            let value = args.get("value").map(|v| match v {
                Value::String(s) => json!(s),
                _ => json!(""),
            });
            for v in &list {
                if v.get("key").and_then(Value::as_str) == Some(key) {
                    refuse_shared(v)?;
                    let mut body = Map::new();
                    body.insert("key".into(), json!(key));
                    if args.contains_key("private") {
                        body.insert("private".into(), json!(private));
                    }
                    if let Some(value) = &value {
                        body.insert("value".into(), value.clone());
                    }
                    extra(&mut body);
                    return out(link
                        .call(
                            methods::ENV_VARS_UPDATE,
                            json!({"id": int_of(v, "id"), "body": body}),
                        )
                        .await?);
                }
            }
            let mut body = Map::new();
            body.insert("key".into(), json!(key));
            body.insert("private".into(), json!(private));
            if let Some(value) = &value {
                body.insert("value".into(), value.clone());
            }
            extra(&mut body);
            out(link
                .call(
                    methods::ENV_VARS_CREATE,
                    json!({"appID": app_id, "configSetID": set_id, "body": body}),
                )
                .await?)
        }
        "delete" => {
            let key = need(&args, "key", "the variable name")?;
            let vars = link.call(methods::ENV_VARS_LIST, list_params).await?;
            for v in as_maps(&vars) {
                if v.get("key").and_then(Value::as_str) == Some(key) {
                    refuse_shared(&v)?;
                    return out(link
                        .call(methods::ENV_VARS_DELETE, json!({"id": int_of(&v, "id")}))
                        .await?);
                }
            }
            Err(wm_api::errf!(
                NotFound,
                "no env var named {key:?} on this app"
            ))
        }
        "import" => {
            let file = abs_path(need(&args, "file", "the file to import")?);
            if std::fs::metadata(&file).is_err() {
                return Err(wm_api::errf!(NotFound, "cannot read {file}"));
            }
            out(link
                .call(
                    methods::ENV_VARS_IMPORT,
                    json!({"appID": app_id, "configSetID": set_id, "path": file}),
                )
                .await?)
        }
        other => Err(Error::failed(format!("unknown action {other:?}"))),
    }
}

/// Stops `wm_env` from changing a variable the config set takes from the
/// workspace's shared config: it is read-only in the app, and the way to
/// change it is `wm_shared` (which reaches every config set using it) or
/// unlink.
pub(crate) fn refuse_shared(v: &Value) -> Res<()> {
    if int_of(v, "shared_var_id") != 0 {
        return Err(wm_api::errf!(
            Invalid,
            "{} is shared from the workspace and read-only here: change it with wm_shared (set), or wm_shared unlink this config set",
            str_of(v, "key")
        ));
    }
    Ok(())
}
