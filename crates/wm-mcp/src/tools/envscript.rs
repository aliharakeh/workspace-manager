//! Handlers behind `wm_get`/`wm_execute` (formerly the `wm_env_script` tool; port of `mcp/tools_envscript.go`).

use serde_json::{Map, Value, json};
use wm_api::{Error, methods};

use super::shared::resolve_shared_set;
use super::{Output, out};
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

pub(super) async fn handle(link: DaemonLink, args: Args) -> Res<Output> {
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
