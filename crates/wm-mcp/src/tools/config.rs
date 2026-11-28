//! `wm_config` (port of `mcp/tools_config.go`).

use serde_json::{Map, Value, json};
use wm_api::{Error, methods};

use super::{
    APP_REF_DESC, Output, SET_REF_DESC, Tool, bool_prop, command_entries, out, schema, str_prop,
};
use crate::daemon::*;

pub fn tool() -> Tool {
    Tool {
        name: "wm_config",
        description: "Manage config sets and custom named run configurations. Configuration keys stay stable across renames.".into(),
        schema: schema(
            "Config sets and command lists",
            json!({
                "action": {"type": "string", "description": "list, detail, create, rename, activate, copy, delete, list_commands, get_commands, save_commands, delete_commands, scripts", "enum": ["list", "detail", "create", "rename", "activate", "copy", "delete", "get_commands", "save_commands", "list_commands", "delete_commands", "scripts"]},
                "app": str_prop(APP_REF_DESC),
                "set": str_prop(SET_REF_DESC),
                "name": str_prop("name for a config set (create/rename) or run configuration (save_commands)"),
                "detect_ready": bool_prop("save_commands: detect ready URLs and idle activity; independent of the configuration name"),
                "kind": str_prop("stable run configuration key (get_commands/save_commands/delete_commands); arbitrary key for new configurations; list_commands returns keys"),
                "from": str_prop("source config set id or name (create/copy)"),
                "parts": str_prop("comma list: env,templates,run_configs (legacy dev,prod,build,setup also supported) (create/copy, default all)"),
                "noActivate": bool_prop("do not make the new set active (create)"),
                "mode": str_prop("parallel or sequential (save_commands)"),
                "commands": {"type": "array", "description": "command lines in order (save_commands)", "items": {"type": "object", "properties": {"command": {"type": "string"}, "label": {"type": "string"}}}},
            }),
            &["action"],
        ),
        handler: |link, args| Box::pin(handle(link, args)),
        structured: false,
    }
}

async fn handle(link: DaemonLink, args: Args) -> Res<Output> {
    let action = arg_str(&args, "action");
    if action == "detail" {
        // Fast path: a numeric set id needs no app lookup.
        if let Some(id) = parse_id(arg_str(&args, "set"))
            && arg_str(&args, "app").is_empty()
        {
            return out(link
                .call(methods::CONFIG_SETS_DETAIL, json!({"id": id}))
                .await?);
        }
    }
    let app = resolve_app(&link, arg_str(&args, "app")).await?;
    let app_id = app_id_of(&app);
    let set_ref = arg_str(&args, "set");
    match action {
        "list" => out(link
            .call(methods::CONFIG_SETS_LIST, json!({"appID": app_id}))
            .await?),
        "detail" => {
            let set = resolve_config_set(&link, &app, set_ref).await?;
            out(link
                .call(methods::CONFIG_SETS_DETAIL, json!({"id": set.id}))
                .await?)
        }
        "create" => {
            let name = need(&args, "name", "the config set name")?;
            let mut body = Map::new();
            body.insert("name".into(), json!(name));
            if arg_bool(&args, "noActivate", false) {
                body.insert("activate".into(), json!(false));
            }
            if let Some(from) = arg_opt(&args, "from") {
                let src = resolve_config_set(&link, &app, from).await?;
                body.insert("copy_from_id".into(), json!(src.id));
                body.insert("parts".into(), copy_parts(arg_str(&args, "parts")));
            }
            out(link
                .call(
                    methods::CONFIG_SETS_CREATE,
                    json!({"appID": app_id, "body": body}),
                )
                .await?)
        }
        "rename" => {
            let name = need(&args, "name", "the new name")?;
            let set = resolve_config_set(&link, &app, set_ref).await?;
            out(link
                .call(
                    methods::CONFIG_SETS_UPDATE,
                    json!({"id": set.id, "body": {"name": name}}),
                )
                .await?)
        }
        "activate" => {
            let set = resolve_config_set(&link, &app, set_ref).await?;
            out(link
                .call(methods::CONFIG_SETS_ACTIVATE, json!({"id": set.id}))
                .await?)
        }
        "copy" => {
            let set = resolve_config_set(&link, &app, set_ref).await?;
            let from = need(&args, "from", "the source config set")?;
            let src = resolve_config_set(&link, &app, from).await?;
            out(link
                .call(
                    methods::CONFIG_SETS_COPY_FROM,
                    json!({
                        "id": set.id, "sourceID": src.id,
                        "parts": copy_parts(arg_str(&args, "parts")),
                    }),
                )
                .await?)
        }
        "delete" => {
            let set = resolve_config_set(&link, &app, set_ref).await?;
            out(link
                .call(methods::CONFIG_SETS_DELETE, json!({"id": set.id}))
                .await?)
        }
        "list_commands" | "delete_commands" => {
            let set_id = set_id_arg(&link, &app, &args).await?;
            let mut params = json!({"appID": app_id, "configSetID": set_id});
            if action == "list_commands" {
                return out(link.call(methods::RUN_CONFIG_LIST, params).await?);
            }
            let kind = need(&args, "kind", "the configuration key")?;
            params["kind"] = json!(kind);
            out(link.call(methods::RUN_CONFIG_DELETE, params).await?)
        }
        "get_commands" => {
            let kind = need(&args, "kind", "the command list kind")?;
            check_kind(kind)?;
            let set_id = set_id_arg(&link, &app, &args).await?;
            out(link
                .call(
                    methods::RUN_CONFIG_GET,
                    json!({"appID": app_id, "configSetID": set_id, "kind": kind}),
                )
                .await?)
        }
        "save_commands" => {
            let kind = need(&args, "kind", "the command list kind")?;
            check_kind(kind)?;
            // Absent `commands` sends null (the daemon keeps the stored list).
            let cmds = if args.contains_key("commands") {
                Value::Array(command_entries(arg_list(&args, "commands")))
            } else {
                Value::Null
            };
            let mut body = Map::new();
            body.insert("commands".into(), cmds);
            if let Some(name) = arg_opt(&args, "name") {
                body.insert("name".into(), json!(name));
            }
            if args.contains_key("detect_ready") {
                body.insert(
                    "detect_ready".into(),
                    json!(arg_bool(&args, "detect_ready", false)),
                );
            }
            if let Some(mode) = arg_opt(&args, "mode") {
                body.insert("mode".into(), json!(mode));
            }
            let set_id = set_id_arg(&link, &app, &args).await?;
            out(link
                .call(
                    methods::RUN_CONFIG_SAVE,
                    json!({"appID": app_id, "configSetID": set_id, "kind": kind, "body": body}),
                )
                .await?)
        }
        "scripts" => out(link
            .call(methods::PACKAGE_SCRIPTS_LIST, json!({"appID": app_id}))
            .await?),
        other => Err(Error::failed(format!("unknown action {other:?}"))),
    }
}

/// The parts of a config set to copy, from a comma list (default all).
pub(crate) fn copy_parts(list: &str) -> Value {
    let list = if list.is_empty() {
        "env,templates,run_configs"
    } else {
        list
    };
    let mut parts = Map::new();
    for key in ["env", "templates", "dev", "prod", "build", "setup"] {
        parts.insert(key.into(), json!(false));
    }
    for p in list.split(',').map(|p| p.trim_matches([' ', '\t'])) {
        if matches!(
            p,
            "env" | "templates" | "dev" | "prod" | "build" | "setup" | "run_configs"
        ) {
            parts.insert(p.into(), json!(true));
        }
    }
    Value::Object(parts)
}

pub(crate) fn check_kind(kind: &str) -> Res<()> {
    if kind.is_empty() || kind.len() > 128 {
        return Err(Error::failed(
            "configuration key must be between 1 and 128 characters",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Port of `TestCommandKinds`.
    #[test]
    fn command_kinds() {
        for kind in ["setup", "dev", "build", "prod", "run", "custom-tests"] {
            check_kind(kind).unwrap_or_else(|e| panic!("{kind}: {e}"));
        }
        assert!(check_kind("").is_err(), "accepted an empty key");
        assert!(check_kind(&"k".repeat(129)).is_err());

        let legacy = copy_parts("dev");
        assert_eq!(legacy["dev"], json!(true));
        assert_eq!(legacy["env"], json!(false));
        assert!(legacy.get("run_configs").is_none());

        let parts = copy_parts("");
        for part in ["env", "templates", "run_configs"] {
            assert_eq!(parts[part], json!(true), "default copy missing {part}");
        }
        let spaced = copy_parts(" env , setup ,,bogus");
        assert_eq!(spaced["env"], json!(true));
        assert_eq!(spaced["setup"], json!(true));
        assert!(spaced.get("bogus").is_none());
    }
}
