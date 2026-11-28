//! Connects to a running daemon (Go or Rust) and calls `hello` +
//! `workspaces.list` over the unix socket and over TCP.
//!
//! ```text
//! WM_DATA_DIR=/tmp/wm cargo run -p wm-rpc --example ping            # both
//! WM_DATA_DIR=/tmp/wm cargo run -p wm-rpc --example ping -- stop    # server.stop afterwards
//! WM_DAEMON=/path/to/workspace-manager cargo run -p wm-rpc --example ping -- autostart stop
//! ```

use serde_json::Value;
use wm_rpc::{Client, Options, Transport};

#[tokio::main]
async fn main() {
    let stop = std::env::args().any(|a| a == "stop");
    let auto = std::env::args().any(|a| a == "autostart");
    println!("data dir: {}", wm_api::data_dir().display());
    let mut failed = false;
    for (name, transport) in [("unix", Transport::Unix), ("tcp", Transport::Tcp)] {
        let opts = Options {
            kind: "gui".into(),
            version: "ping".into(),
            transport,
            start: auto.then(wm_rpc::start_daemon),
            ..Default::default()
        };
        match run(opts).await {
            Ok(summary) => println!("[{name}] ok: {summary}"),
            Err(e) => {
                failed = true;
                println!("[{name}] FAILED: {e}");
            }
        }
    }
    if stop {
        let opts = Options {
            kind: "agent".into(),
            transport: Transport::Unix,
            ..Default::default()
        };
        match Client::dial(opts).await {
            Ok(c) => println!(
                "server.stop -> {:?}",
                c.call_value("server.stop", &()).await
            ),
            Err(e) => println!("stop failed: {e}"),
        }
    }
    if failed {
        std::process::exit(1);
    }
}

async fn run(opts: Options) -> Result<String, String> {
    let c = Client::dial(opts).await.map_err(|e| e.to_string())?;
    let list: Value = c
        .call("workspaces.list", &())
        .await
        .map_err(|e| e.to_string())?;
    let n = list.as_array().map_or(0, Vec::len);
    let sub = c
        .subscribe(&Default::default())
        .await
        .map_err(|e| e.to_string())?;
    drop(sub);
    Ok(format!(
        "server version {} (dataDir {}), {n} workspaces, subscribe ok",
        c.info().version,
        c.info().data_dir
    ))
}
