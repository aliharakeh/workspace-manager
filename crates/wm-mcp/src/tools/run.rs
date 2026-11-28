//! `wm_run` (port of `mcp/tools_run.go`).

use base64::Engine;
use serde_json::{Value, json};
use wm_api::{Error, methods};

use super::{APP_REF_DESC, Output, Tool, arr_prop, bool_prop, num_prop, out, schema, str_prop};
use crate::daemon::*;

pub fn tool() -> Tool {
    Tool {
        name: "wm_run",
        description: "Run, build and stop apps; check runner status; read recent terminal output. Use wm_wait for completion or ready URLs, and wm_diagnostics for detected errors/warnings without downloading logs. Select a configSet for each start without changing the app's active set. An app runs one session at a time.".into(),
        schema: schema(
            "Runner",
            json!({
                "action": {"type": "string", "description": "start (custom configuration key), dev, prod, build, setup, stop, reload, status, logs (run is a legacy alias for dev); startAll and stopAll act on every app of a workspace", "enum": ["start", "dev", "prod", "run", "build", "setup", "stop", "reload", "status", "logs", "startAll", "stopAll"]},
                "kind": str_prop("start: stable run configuration key, returned by wm_config list_commands"),
                "app": str_prop(APP_REF_DESC),
                "configSet": str_prop("config set id or name for start, dev, prod, run, build or setup; omit for the active set; does not activate it"),
                "workspace": str_prop("workspace name or id (startAll, stopAll)"),
                "exclude": arr_prop("apps to leave out, by name or id (startAll, stopAll); apps flagged \"exclude from Start all\" are always left out of startAll", "string"),
                "sequential": bool_prop("startAll: start the apps one after another instead of together"),
                "commandId": num_prop("only this command id (logs)"),
                "tail": num_prop("only the last N bytes of each command's output (logs)"),
            }),
            &["action"],
        ),
        handler: |link, args| Box::pin(handle(link, args)),
        structured: false,
    }
}

async fn handle(link: DaemonLink, args: Args) -> Res<Output> {
    let action = arg_str(&args, "action");
    if action == "startAll" || action == "stopAll" {
        let ws = resolve_workspace(&link, arg_str(&args, "workspace")).await?;
        let mut exclude = Vec::new();
        for reference in arg_str_list(&args, "exclude") {
            exclude.push(app_id_of(&resolve_app(&link, &reference).await?));
        }
        let mut params = json!({"workspaceID": ws.id, "excludeAppIds": exclude});
        if action == "stopAll" {
            return out(link.call(methods::RUNNER_STOP_WORKSPACE, params).await?);
        }
        params["sequential"] = json!(arg_bool(&args, "sequential", false));
        return out(link.call(methods::RUNNER_START_WORKSPACE, params).await?);
    }
    let app = resolve_app(&link, arg_str(&args, "app")).await?;
    let app_id = app_id_of(&app);
    match action {
        "start" | "dev" | "prod" | "run" | "build" | "setup" => {
            let kind = if action == "run" { "dev" } else { action };
            let mut method = match kind {
                "prod" => methods::RUNNER_PROD,
                "build" => methods::RUNNER_BUILD,
                "setup" => methods::RUNNER_SETUP,
                _ => methods::RUNNER_DEV,
            };
            let mut params = json!({"appID": app_id});
            if kind == "start" {
                let key = need(&args, "kind", "the configuration key")?;
                params["kind"] = json!(key);
                method = methods::RUNNER_START;
            }
            if let Some(reference) = arg_opt(&args, "configSet") {
                let set = resolve_config_set(&link, &app, reference).await?;
                params["configSetID"] = json!(set.id);
            }
            out(link.call(method, params).await?)
        }
        "stop" => out(link
            .call(methods::RUNNER_STOP, json!({"appID": app_id}))
            .await?),
        "reload" => out(link
            .call(methods::RUNNER_RELOAD, json!({"appID": app_id}))
            .await?),
        "status" => out(link
            .call(methods::RUNNER_STATUS, json!({"appID": app_id}))
            .await?),
        "logs" => logs(&link, &app, &args).await,
        other => Err(Error::failed(format!("unknown action {other:?}"))),
    }
}

async fn logs(link: &DaemonLink, app: &Value, args: &Args) -> Res<Output> {
    let app_id = app_id_of(app);
    let status = link
        .call(methods::RUNNER_STATUS, json!({"appID": app_id}))
        .await?;
    let procs = status
        .get("processes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if procs.is_empty() {
        return Err(wm_api::errf!(
            NotFound,
            "app {} has no active session",
            str_of(app, "name")
        ));
    }
    let filter = arg_num(args, "commandId");
    let tail = arg_num(args, "tail").unwrap_or(0);
    let mut result = Vec::new();
    for p in &procs {
        let cid = int_of(p, "commandId");
        if filter.is_some_and(|f| f != cid) {
            continue;
        }
        let res = link
            .call(
                methods::RUNNER_OUTPUT,
                json!({"appID": app_id, "commandID": cid}),
            )
            .await?;
        let encoded = match res.get("data") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Null) | None => "<nil>".to_string(),
            Some(other) => other.to_string(),
        };
        let mut data = base64::engine::general_purpose::STANDARD
            .decode(encoded.as_bytes())
            .unwrap_or_default();
        if tail > 0 && data.len() as i64 > tail {
            data.drain(..data.len() - tail as usize);
        }
        result.push(json!({
            "commandId": cid,
            "text": String::from_utf8_lossy(&data),
        }));
    }
    if let Some(f) = filter
        && result.is_empty()
    {
        return Err(wm_api::errf!(
            NotFound,
            "no command {f} in the app's session"
        ));
    }
    out(Value::Array(result))
}
