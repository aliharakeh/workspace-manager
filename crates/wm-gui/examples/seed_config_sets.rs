//! Adds config set demo data to the data folder `seed` made (WM_DATA_DIR):
//! env vars, a second and third config set, a shared set linked to one of
//! them. Run it after `seed`.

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
    let workspaces: Vec<Value> = c.call("workspaces.list", &()).await.unwrap();
    let ws_id = workspaces
        .iter()
        .find(|w| w["name"] == "Demo")
        .and_then(|w| w["id"].as_i64())
        .expect("run `seed` first");
    let apps: Vec<Value> = c
        .call("apps.list", &json!({"workspaceID": ws_id}))
        .await
        .unwrap();
    let app = apps.iter().find(|a| a["name"] == "colors").expect("colors");
    let app_id = app["id"].as_i64().unwrap();
    let base = app["active_config_set_id"].as_i64().unwrap();

    for (k, v) in [
        ("PORT", "3000"),
        ("API_URL", "http://localhost:3000"),
        ("MODE", "dev"),
    ] {
        let _: Value = c
            .call(
                "envVars.create",
                &json!({"appID": app_id, "body": {"key": k, "value": v}}),
            )
            .await
            .unwrap();
    }
    let _: Value = c
        .call(
            "templates.create",
            &json!({"appID": app_id, "body": {"file_path": ".env.local", "content": "PORT={{PORT}}\n"}}),
        )
        .await
        .unwrap();

    let staging: Value = c
        .call(
            "configSets.create",
            &json!({"appID": app_id, "body": {"name": "staging", "copy_from_id": base, "activate": false}}),
        )
        .await
        .unwrap();
    let staging_id = staging["id"].as_i64().unwrap();
    let envs: Vec<Value> = c
        .call("envVars.list", &json!({"appID": app_id}))
        .await
        .unwrap();
    // Make staging differ from the default set.
    for e in envs {
        if e["config_set_id"].as_i64() == Some(staging_id) && e["key"] == "PORT" {
            let _: Value = c
                .call(
                    "envVars.update",
                    &json!({"id": e["id"], "body": {"value": "4000"}}),
                )
                .await
                .unwrap();
        }
    }
    let _: Value = c
        .call(
            "configSets.create",
            &json!({"appID": app_id, "body": {"name": "empty", "activate": false}}),
        )
        .await
        .unwrap();

    let shared: Value = c
        .call(
            "sharedSets.create",
            &json!({"workspaceID": ws_id, "name": "dev"}),
        )
        .await
        .unwrap();
    let shared_id = shared["id"].as_i64().unwrap();
    for (k, v, private) in [
        ("DATABASE_URL", "postgres://localhost/app", false),
        ("SECRET_KEY", "s3cr3t-value", true),
    ] {
        let _: Value = c
            .call(
                "sharedVars.create",
                &json!({"setID": shared_id, "body": {"key": k, "value": v, "private": private}}),
            )
            .await
            .unwrap();
    }
    let _: Value = c
        .call(
            "sharedSets.create",
            &json!({"workspaceID": ws_id, "name": "prod"}),
        )
        .await
        .unwrap();
    let _: Value = c
        .call(
            "configSets.linkShared",
            &json!({"id": staging_id, "body": {"shared_set_id": shared_id, "replace": false}}),
        )
        .await
        .unwrap();
    println!("seeded app {app_id}: sets {base}, {staging_id}; shared {shared_id}");
}
