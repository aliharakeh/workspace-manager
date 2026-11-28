//! Adds demo notes (markdown, a checklist, an image) to the first app of the
//! first workspace, and two blueprints, through the daemon (WM_DATA_DIR,
//! WM_DAEMON as for `seed`). `seed_notes <image file>`.

use base64::Engine as _;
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
    let image = std::env::args().nth(1).map(|p| {
        base64::engine::general_purpose::STANDARD.encode(std::fs::read(p).expect("image file"))
    });
    let ws: Vec<Value> = c.call("workspaces.list", &()).await.unwrap();
    let ws_id = ws[0]["id"].as_i64().unwrap();
    let apps: Vec<Value> = c
        .call("apps.list", &json!({"workspaceID": ws_id}))
        .await
        .unwrap();
    let app_id = apps[0]["id"].as_i64().unwrap();

    let notes = [
        json!({"title": "Release checklist", "content": "# Before shipping\n\nRun the **full** suite, then *tag* the build. See [the docs](https://example.com/docs).\n\n- bump `version`\n- update changelog\n\n> Never ship on a Friday.",
               "items": [{"text": "Run tests", "done": true}, {"text": "Tag release", "done": false}, {"text": "Announce", "done": false}]}),
        json!({"title": "Plain note", "content": "Just some text\nwith a second line.", "items": []}),
    ];
    for n in notes {
        let _: Value = c
            .call("notes.save", &json!({"appID": app_id, "id": 0, "body": n}))
            .await
            .unwrap();
    }
    if let Some(img) = image {
        let _: Value = c
            .call(
                "notes.save",
                &json!({"appID": app_id, "id": 0, "body": {
                    "title": "With a picture", "content": "```\ncode block\n```", "items": [], "image_data": img}}),
            )
            .await
            .unwrap();
    }

    let blueprints = [
        json!({"name": "Echo demo", "description": "Prints the placeholders", "sample_name": "Demo App",
               "create_folder": true,
               "commands": [{"label": "Hello", "command": "echo hello {{app_name}} in {{app_dir}}"},
                            {"label": "List", "command": "dir"}]}),
        json!({"name": "Failing demo", "description": "Second command fails", "sample_name": "Broken",
               "create_folder": true,
               "commands": [{"label": "ok", "command": "echo fine"}, {"label": "bad", "command": "exit 3"},
                            {"label": "after", "command": "echo after {{folder_name}}"}]}),
    ];
    for b in blueprints {
        let _: Value = c.call("blueprints.create", &b).await.unwrap();
    }
    println!("seeded notes and blueprints for app {app_id}");
}
