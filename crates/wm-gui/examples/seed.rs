//! Seeds a data folder (WM_DATA_DIR) through the daemon (auto-started via
//! WM_DAEMON): a workspace with a colored-output app and a 50k-line flood app.
//! `seed stop` calls `server.stop` instead.

use serde_json::{Value, json};
use wm_rpc::{Client, Options};

#[tokio::main]
async fn main() {
    let opts = Options {
        kind: "gui".into(),
        start: Some(wm_rpc::start_daemon()),
        ..Default::default()
    };
    let c = Client::dial(opts).await.expect("dial");
    if std::env::args().any(|a| a == "stop") {
        println!("{:?}", c.call_value("server.stop", &()).await);
        return;
    }
    let dir = wm_api::data_dir();
    let flood = dir.join("flood.txt");
    let mut text = String::new();
    for i in 1..=50_000 {
        text.push_str(&format!(
            "line {i:>6} the quick brown fox jumps over the lazy dog 0123456789\r\n"
        ));
    }
    std::fs::write(&flood, text).unwrap();

    let ws: Value = c
        .call(
            "workspaces.create",
            &json!({"name": "Demo", "color": "#3b82f6"}),
        )
        .await
        .unwrap();
    let ws_id = ws["id"].as_i64().unwrap();
    let ws2: Value = c
        .call("workspaces.create", &json!({"name": "Pinned stuff"}))
        .await
        .unwrap();
    let ws2_id = ws2["id"].as_i64().unwrap();
    let _: Value = c
        .call(
            "workspaces.setPinned",
            &json!({"id": ws2_id, "pinned": true}),
        )
        .await
        .unwrap();

    let colors = "powershell -NoProfile -Command \"$e=[char]27; 1..600 | % { $c=31+($_ % 7); Write-Host \\\"$e[$($c)mline $_$e[0m  $e[1;4mbold underline$e[0m  $e[38;2;255;128;0mtruecolor$e[0m  $e[48;5;21m bg $e[0m \u{4e2d}\u{6587}\u{5bbd}\u{5b57}\u{7b26} \u{2713}\\\"; Start-Sleep -Milliseconds 100 }\"";
    let flood_cmd = format!("cmd /c type \"{}\"", flood.display());
    for (wid, name, cmd) in [
        (ws_id, "colors", colors.to_string()),
        (ws_id, "flood-50k", flood_cmd),
        (
            ws2_id,
            "pinned-app",
            "cmd /c echo hello from a pinned workspace".to_string(),
        ),
    ] {
        let app: Value = c
            .call(
                "apps.create",
                &json!({"workspaceID": wid, "body": {"name": name, "project_path": dir.to_string_lossy()}}),
            )
            .await
            .unwrap();
        let id = app["id"].as_i64().unwrap();
        let r: Value = c
            .call(
                "runConfig.save",
                &json!({"appID": id, "configSetID": 0, "kind": "dev",
                        "body": {"name": "dev", "detect_ready": false,
                                 "commands": [{"label": name, "command": cmd}]}}),
            )
            .await
            .unwrap();
        println!("app {id} {name}: {}", r["kind"]);
    }
}
