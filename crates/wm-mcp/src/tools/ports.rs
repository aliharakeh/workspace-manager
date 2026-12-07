//! Handlers behind `wm_get`/`wm_execute` (formerly the `wm_ports` tool; port of `mcp/tools_ports.go`).

use serde_json::{Value, json};
use wm_api::{Error, methods};

use super::{Output, out};
use crate::daemon::*;

pub(super) async fn handle(link: DaemonLink, args: Args) -> Res<Output> {
    match arg_str(&args, "action") {
        "list" => {
            let mut res = link.call(methods::PORTS_LIST, Value::Null).await?;
            if let Some(port) = arg_num(&args, "port") {
                let kept: Vec<Value> = res
                    .get("processes")
                    .and_then(Value::as_array)
                    .map(|procs| {
                        procs
                            .iter()
                            .filter(|p| int_of(p, "port") == port)
                            .cloned()
                            .collect()
                    })
                    .unwrap_or_default();
                // Go leaves a nil slice here, which encodes as null.
                res["processes"] = if kept.is_empty() {
                    Value::Null
                } else {
                    Value::Array(kept)
                };
            }
            out(res)
        }
        "kill" => match arg_num(&args, "pid") {
            Some(pid) if pid > 0 => {
                out(link.call(methods::PORTS_KILL, json!({"pid": pid})).await?)
            }
            _ => Err(Error::failed("pass \"pid\": the process id to stop")),
        },
        other => Err(Error::failed(format!("unknown action {other:?}"))),
    }
}
