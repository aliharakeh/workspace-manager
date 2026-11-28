//! `wm_env_script` (port of `mcp/tools_envscript.go`).

use serde_json::{Map, Value, json};
use wm_api::{Error, methods};

use super::shared::resolve_shared_set;
use super::{APP_REF_DESC, Output, SET_REF_DESC, Tool, num_prop, out, schema, str_prop};
use crate::daemon::*;

/// Reads a config set's or shared set's dynamic environment script.
async fn provider_of(link: &DaemonLink, shared: bool, id: i64) -> Res<Map<String, Value>> {
    let res = link
        .call(
            methods::ENV_PROVIDER_GET,
            json!({"shared": shared, "id": id}),
        )
        .await?;
    Ok(match res {
        Value::Object(m) => m,
        _ => Map::new(),
    })
}

pub fn tool() -> Tool {
    Tool {
        name: "wm_env_script",
        description: concat!(
            "The dynamic environment script of an app config set or of a workspace shared set: a command that prints one JSON object of strings, merged into the runtime environment of every start. ",
            "get reads it, set saves it (omitted fields keep their stored value), clear disables it, run executes it now with the saved configuration, stop ends the script that is running (no target needed; a script also stops by itself at its timeout). ",
            "Target an app config set with app/set, or a shared set with shared (+ workspace). ",
            "A script never runs on start or reload: run the shared script first, then the app script. Results stay in the daemon's memory and are never returned or stored. ",
            "App scripts run in the app's project folder; a shared script runs in its directory (absolute, or relative to the first linked app's folder; empty = that folder). Keep credentials out of the command.",
        )
        .into(),
        schema: schema(
            "Dynamic environment script",
            json!({
                "action": {"type": "string", "description": "get, set, clear, run, stop", "enum": ["get", "set", "clear", "run", "stop"]},
                "app": str_prop(&format!("{APP_REF_DESC} (app config set)")),
                "set": str_prop(&format!("{SET_REF_DESC} (app config set; works on any set without activating it)")),
                "configSet": str_prop("alias of set"),
                "shared": str_prop("shared config set id or name: targets the shared set's script instead of an app config set"),
                "workspace": str_prop("workspace id or name (shared sets only; omit when the app or the only workspace tells it)"),
                "command": str_prop("the script command, run with cmd.exe on Windows and sh elsewhere, no interactive input (set)"),
                "directory": str_prop("working directory (set); shared script only: absolute, or relative to the first linked app folder; empty = that folder"),
                "timeout": num_prop("timeout in seconds, 1 to 600, 30 by default (set)"),
            }),
            &["action"],
        ),
        handler: |link, args| Box::pin(handle(link, args)),
        structured: false,
    }
}

async fn handle(link: DaemonLink, args: Args) -> Res<Output> {
    let action = arg_str(&args, "action");
    if action == "stop" {
        return out(link.call(methods::ENV_PROVIDER_STOP, json!({})).await?);
    }
    let shared = !arg_str(&args, "shared").is_empty();
    let id = if shared {
        let mut app = None;
        if !arg_str(&args, "app").is_empty() {
            app = Some(resolve_app(&link, arg_str(&args, "app")).await?);
        }
        // A single workspace needs no argument.
        let ws_id = workspace_id_or_only(&link, app.as_ref(), &args).await?;
        resolve_shared_set(&link, ws_id, arg_str(&args, "shared"))
            .await?
            .id
    } else {
        let app = resolve_app(&link, arg_str(&args, "app")).await?;
        let mut set = set_id_arg(&link, &app, &args).await?;
        if set == 0 {
            set = int_of(&app, "active_config_set_id");
            if set == 0 {
                return Err(Error::failed(
                    "this app has no active config set: pass \"set\"",
                ));
            }
        }
        set
    };

    match action {
        "get" => out(Value::Object(provider_of(&link, shared, id).await?)),
        "run" => out(link
            .call(
                methods::ENV_PROVIDER_RUN,
                json!({"shared": shared, "id": id}),
            )
            .await?),
        "clear" => {
            let mut cur = provider_of(&link, shared, id).await?;
            cur.insert("command".into(), json!(""));
            out(link
                .call(
                    methods::ENV_PROVIDER_SAVE,
                    json!({"shared": shared, "id": id, "body": cur}),
                )
                .await?)
        }
        "set" => {
            let mut cur = provider_of(&link, shared, id).await?;
            if let Some(v) = args.get("command").filter(|v| v.is_string()) {
                cur.insert("command".into(), v.clone());
            }
            if let Some(v) = args.get("directory").filter(|v| v.is_string()) {
                cur.insert("directory".into(), v.clone());
            }
            if let Some(v) = arg_num(&args, "timeout") {
                cur.insert("timeout".into(), json!(v));
            }
            if cur
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or("")
                .is_empty()
            {
                return Err(Error::failed(
                    "missing the script: pass \"command\" (or use clear to disable it)",
                ));
            }
            out(link
                .call(
                    methods::ENV_PROVIDER_SAVE,
                    json!({"shared": shared, "id": id, "body": cur}),
                )
                .await?)
        }
        other => Err(Error::failed(format!("unknown action {other:?}"))),
    }
}
