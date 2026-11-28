//! Adds env vars to the app named by the first argument (default `colors`)
//! after `seed`: plain, private and choice variables, and a linked shared set.
//! Run against a temp `WM_DATA_DIR`.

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
    let name = std::env::args().nth(1).unwrap_or_else(|| "colors".into());
    let workspaces: Vec<Value> = c.call("workspaces.list", &()).await.unwrap();
    let mut app = None;
    for w in &workspaces {
        let apps: Vec<Value> = c
            .call("apps.list", &json!({"workspaceID": w["id"]}))
            .await
            .unwrap();
        if let Some(a) = apps.into_iter().find(|a| a["name"] == name) {
            app = Some((w["id"].as_i64().unwrap(), a));
        }
    }
    let (ws_id, app) = app.expect("no such app");
    let app_id = app["id"].as_i64().unwrap();
    let set_id = app["active_config_set_id"].as_i64().unwrap();

    for (key, value, private) in [
        ("API_URL", "https://api.example.test", false),
        ("DATABASE_URL", "postgres://user:hunter2@localhost/db", true),
        ("LOG_LEVEL", "debug", false),
    ] {
        let _: Value = c
            .call(
                "envVars.create",
                &json!({"appID": app_id, "body": {"key": key, "value": value, "private": private}}),
            )
            .await
            .unwrap();
    }
    let _: Value = c
        .call(
            "envVars.create",
            &json!({"appID": app_id, "body": {
                "key": "MODE", "value": "http://localhost:3000",
                "options": [
                    {"label": "local", "value": "http://localhost:3000"},
                    {"label": "staging", "value": "https://staging.example.test"}],
                "selected": "local"}}),
        )
        .await
        .unwrap();

    let shared: Value = c
        .call(
            "sharedSets.create",
            &json!({"workspaceID": ws_id, "name": "Team"}),
        )
        .await
        .unwrap();
    let shared_id = shared["id"].as_i64().unwrap();
    for (key, value, private) in [
        ("TEAM_TOKEN", "tok_123", true),
        ("REGION", "eu-west-1", false),
    ] {
        let _: Value = c
            .call(
                "sharedVars.create",
                &json!({"setID": shared_id, "body": {"key": key, "value": value, "private": private}}),
            )
            .await
            .unwrap();
    }
    let _: Value = c
        .call(
            "configSets.linkShared",
            &json!({"id": set_id, "body": {"shared_set_id": shared_id, "replace": false}}),
        )
        .await
        .unwrap();
    println!("seeded env for app {app_id}, set {set_id}, shared {shared_id}");
}
