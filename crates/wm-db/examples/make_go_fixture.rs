//! Creates the data of `tests/fixtures/go-current.db` through a **Go** daemon,
//! then stops it. Build the Go binary first and point both variables at it:
//!
//! ```text
//! go build -o /tmp/wm.exe .
//! WM_DATA_DIR=/tmp/wmfix WM_DAEMON=/tmp/wm.exe \
//!   cargo run -p wm-db --example make_go_fixture
//! cp /tmp/wmfix/workspace-manager.sqlite crates/wm-db/tests/fixtures/go-current.db
//! ```
//!
//! The fixture test (`tests/go_fixture.rs`) asserts exactly what is created here.

use serde_json::{Value, json};
use wm_rpc::{Client, Options, Transport};

const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

#[tokio::main]
async fn main() {
    let c = Client::dial(Options {
        kind: "gui".into(),
        version: "fixture".into(),
        transport: Transport::Unix,
        start: Some(wm_rpc::start_daemon()),
        ..Default::default()
    })
    .await
    .expect("dial (is WM_DAEMON set to a Go build?)");
    println!("server {:?}", c.info());

    let call = |m: &'static str, p: Value| {
        let c = c.clone();
        async move {
            match c.call_value(m, &p).await {
                Ok(v) => v,
                Err(e) => panic!("{m} {p}: {e}"),
            }
        }
    };
    let id = |v: &Value| v["id"].as_i64().unwrap();

    // Project folders must exist; their (machine-specific) paths are reduced to
    // the folder name in the expected output.
    let projects = wm_api::data_dir().join("projects");
    for n in ["web", "api"] {
        std::fs::create_dir_all(projects.join(n)).unwrap();
    }
    let project = |n: &str| projects.join(n).to_string_lossy().into_owned();

    let alpha = call(
        "workspaces.create",
        json!({"name": "Alpha", "color": "#ff0000", "logo_data": PNG}),
    )
    .await;
    let beta = call("workspaces.create", json!({"name": "Beta"})).await;
    call(
        "workspaces.setPinned",
        json!({"id": id(&beta), "pinned": true}),
    )
    .await;

    let web = call(
        "apps.create",
        json!({"workspaceID": id(&alpha), "body": {"name": "web", "project_path": project("web")}}),
    )
    .await;
    let api = call(
        "apps.create",
        json!({"workspaceID": id(&alpha), "body": {"name": "api", "project_path": project("api")}}),
    )
    .await;
    call(
        "apps.update",
        json!({"id": id(&api), "body": {"exclude_from_start_all": true}}),
    )
    .await;
    let web_id = id(&web);

    let staging = call(
        "configSets.create",
        json!({"appID": web_id, "body": {"name": "Staging"}}),
    )
    .await;
    let staging_id = id(&staging);

    // Env vars: a plain one, a private one and a choice, on the active ("Default") set.
    for body in [
        json!({"key": "PORT", "value": "3000"}),
        json!({"key": "SECRET", "value": "s3cr<t>", "private": true}),
        json!({"key": "MODE", "options": [{"label": "dev", "value": "development"}, {"label": "prod", "value": "production"}], "selected": "prod"}),
    ] {
        call(
            "envVars.create",
            json!({"appID": web_id, "configSetID": 1, "body": body}),
        )
        .await;
    }
    call(
        "envVars.create",
        json!({"appID": web_id, "configSetID": staging_id, "body": {"key": "PORT", "value": "4000"}}),
    )
    .await;

    call(
        "templates.create",
        json!({"appID": web_id, "configSetID": 1, "body": {"file_path": ".env", "content": "PORT={{PORT}}\n"}}),
    )
    .await;
    call(
        "templates.create",
        json!({"appID": web_id, "configSetID": 1, "body": {"file_path": "secret.txt", "content": "{{SECRET}}", "private": true}}),
    )
    .await;

    call(
        "runConfig.save",
        json!({"appID": web_id, "configSetID": 1, "kind": "dev",
               "body": {"mode": "sequential", "commands": [{"label": "install", "command": "npm i"}, {"command": "npm run dev"}]}}),
    )
    .await;
    call(
        "runConfig.save",
        json!({"appID": web_id, "configSetID": 1, "kind": "custom-checks",
               "body": {"name": "Checks", "detect_ready": false, "mode": "parallel", "commands": [{"command": "npm run lint"}]}}),
    )
    .await;

    let shared = call(
        "sharedSets.create",
        json!({"workspaceID": id(&alpha), "name": "Common"}),
    )
    .await;
    let shared_id = id(&shared);
    call(
        "sharedVars.create",
        json!({"setID": shared_id, "body": {"key": "API_URL", "value": "https://example.test"}}),
    )
    .await;
    call(
        "configSets.linkShared",
        json!({"id": staging_id, "body": {"shared_set_id": shared_id, "replace": false}}),
    )
    .await;

    call(
        "worktreeLinks.save",
        json!({"appID": web_id, "paths": ["node_modules", ".env"]}),
    )
    .await;
    call(
        "envProvider.save",
        json!({"shared": false, "id": staging_id, "body": {"command": "node env.js", "directory": ".", "timeout": 12}}),
    )
    .await;
    call("settings.set", json!({"key": "theme", "value": "dark"})).await;
    call(
        "blueprints.create",
        json!({"name": "Vite", "description": "Vite app", "sample_name": "my-app", "create_folder": true,
               "commands": [{"label": "install", "command": "bun install"}]}),
    )
    .await;
    call(
        "readyUrlPatterns.create",
        json!({"label": "Mine", "pattern": "mine (?<url>\\S+)", "flags": "i"}),
    )
    .await;
    call(
        "notes.save",
        json!({"appID": web_id, "id": 0, "body": {"title": "Todo", "content": "write tests", "items": [{"text": "one", "done": true}]}}),
    )
    .await;

    // What the Go daemon answers for reads; the fixture test compares wm-db's
    // answers with it. `logo_path` is machine-specific, so only its file name is kept.
    let mut expected = serde_json::Map::new();
    let mut workspaces = call("workspaces.list", json!({})).await;
    for w in workspaces.as_array_mut().unwrap() {
        let p = w["logo_path"].as_str().unwrap_or("").to_string();
        w["logo_path"] = json!(p.rsplit(['/', '\\']).next().unwrap_or(""));
    }
    let mut apps = serde_json::Map::new();
    let mut details = serde_json::Map::new();
    let mut links = serde_json::Map::new();
    for w in workspaces.as_array().unwrap() {
        let list = call("apps.list", json!({"workspaceID": id(w)})).await;
        for a in list.as_array().unwrap() {
            let sets = call("configSets.list", json!({"appID": id(a)})).await;
            for s in sets.as_array().unwrap() {
                let d = call("configSets.detail", json!({"id": id(s)})).await;
                details.insert(id(s).to_string(), d);
            }
            let l = call("worktreeLinks.get", json!({"appID": id(a)})).await;
            links.insert(id(a).to_string(), l);
        }
        let mut list = list;
        for a in list.as_array_mut().unwrap() {
            let p = a["project_path"].as_str().unwrap_or("").to_string();
            a["project_path"] = json!(p.rsplit(['/', char::from(92)]).next().unwrap_or(""));
        }
        apps.insert(id(w).to_string(), list);
    }
    expected.insert("workspaces".into(), workspaces);
    expected.insert("apps".into(), Value::Object(apps));
    expected.insert("config_set_details".into(), Value::Object(details));
    expected.insert("worktree_links".into(), Value::Object(links));
    expected.insert(
        "blueprints".into(),
        call("blueprints.list", json!({})).await,
    );
    expected.insert(
        "ready_url_patterns".into(),
        call("readyUrlPatterns.list", json!({})).await,
    );
    expected.insert("settings".into(), call("settings.get", json!({})).await);
    let path = std::env::var("WM_FIXTURE_EXPECTED")
        .unwrap_or_else(|_| "crates/wm-db/tests/fixtures/go-current.expected.json".into());
    std::fs::write(
        &path,
        serde_json::to_string_pretty(&Value::Object(expected)).unwrap(),
    )
    .expect("write expected");
    println!("wrote {path}");

    let _ = c.call_value("server.stop", &()).await;
    println!("done");
}
