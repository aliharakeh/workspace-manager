//! Adds, on top of `seed`, what the templates, run configuration and script
//! panels need: a package.json, templates, an env var, a second run
//! configuration and an env script for the "colors" app.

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
    let dir = wm_api::data_dir();
    std::fs::write(
        dir.join("package.json"),
        r#"{"name":"demo","scripts":{"dev":"vite","build":"vite build","test":"vitest run"}}"#,
    )
    .unwrap();
    let workspaces: Vec<Value> = c.call("workspaces.list", &()).await.unwrap();
    let ws = workspaces.iter().find(|w| w["name"] == "Demo").unwrap();
    let apps: Vec<Value> = c
        .call("apps.list", &json!({"workspaceID": ws["id"]}))
        .await
        .unwrap();
    let app = apps.iter().find(|a| a["name"] == "colors").unwrap();
    let id = app["id"].as_i64().unwrap();
    let _: Value = c
        .call(
            "envVars.create",
            &json!({"appID": id, "body": {"key": "API_URL", "value": "http://localhost:3000"}}),
        )
        .await
        .unwrap();
    for (path, content) in [
        (
            "app.env",
            "API_URL={{API_URL}}\nMODE=development\n# {{MISSING}}\n",
        ),
        (
            "config/app.yml",
            "server:\n  url: \"{{API_URL}}\"\n  port: 3000\nitems:\n  - a\n  - b\n",
        ),
        (
            "src/main.rs",
            "fn main() {\n    println!(\"{{API_URL}}\");\n}\n",
        ),
    ] {
        let _: Value = c
            .call(
                "templates.create",
                &json!({"appID": id, "body": {"file_path": path, "content": content}}),
            )
            .await
            .unwrap();
    }
    let _: Value = c
        .call(
            "runConfig.save",
            &json!({"appID": id, "configSetID": 0, "kind": "custom-tests",
                    "body": {"name": "Tests", "detect_ready": true, "mode": "sequential",
                             "commands": [{"label": "unit", "command": "npm run test"},
                                          {"label": null, "command": "npm run build"}]}}),
        )
        .await
        .unwrap();
    println!("seeded app {id}");
}
