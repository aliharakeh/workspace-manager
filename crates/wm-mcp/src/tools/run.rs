//! Runner actions for `wm_get` (status, logs) and `wm_execute` (stop,
//! reload, stopAll); starts are in `runplan`.

use base64::Engine;
use serde_json::{Value, json};
use wm_api::{Error, methods};

use super::{Output, out};
use crate::daemon::*;

pub(super) async fn handle(link: DaemonLink, args: Args) -> Res<Output> {
    let action = arg_str(&args, "action");
    if action == "stopAll" {
        let ws = resolve_workspace(&link, arg_str(&args, "workspace")).await?;
        let mut exclude = Vec::new();
        for reference in arg_str_list(&args, "exclude") {
            exclude.push(app_id_of(&resolve_app(&link, &reference).await?));
        }
        return out(link
            .call(
                methods::RUNNER_STOP_WORKSPACE,
                json!({"workspaceID": ws.id, "excludeAppIds": exclude}),
            )
            .await?);
    }
    let app = resolve_app(&link, arg_str(&args, "app")).await?;
    let app_id = app_id_of(&app);
    match action {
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
