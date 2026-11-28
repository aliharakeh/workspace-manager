//! The run configuration editor against a scripted daemon.

use std::sync::{Arc, Mutex};

use gpui::TestAppContext;
use serde_json::{Value, json};

use super::editor::CommandConfigPanel;
use crate::link::Link;
use crate::local::LocalStore;
use crate::state::Stores;

type Calls = Arc<Mutex<Vec<(String, Value)>>>;

fn setup(cx: &mut TestAppContext) -> (Stores, Calls, tempfile::TempDir) {
    let calls: Calls = Default::default();
    let log = calls.clone();
    let link = Link::fake(move |method, params| {
        log.lock()
            .unwrap()
            .push((method.to_string(), params.clone()));
        Ok(match method {
            "runConfig.get" => json!({
                "id": 1, "config_set_id": 5, "kind": "dev", "name": "Dev",
                "detect_ready": true, "mode": "sequential",
                "commands": [{"id": 9, "label": "api", "command": "npm run api"}]
            }),
            "runConfig.save" => {
                let body = &params["body"];
                json!({
                    "id": 1, "config_set_id": 5, "kind": params["kind"], "name": body["name"],
                    "detect_ready": body["detect_ready"], "mode": body["mode"],
                    "commands": body["commands"]
                })
            }
            "packageScripts.list" => json!({"has_package_json": true, "package_manager": "bun",
                "scripts": [{"name": "dev", "script": "vite", "command": "bun run dev"}]}),
            _ => json!({"ok": true}),
        })
    });
    let dir = tempfile::tempdir().unwrap();
    let local = LocalStore::load(dir.path());
    let stores = cx.update(|cx| {
        gpui_component::init(cx);
        Stores::new(link, local, cx)
    });
    (stores, calls, dir)
}

#[gpui::test]
async fn loads_edits_and_saves_a_configuration(cx: &mut TestAppContext) {
    let (stores, calls, _dir) = setup(cx);
    let window = cx.add_window(|window, cx| {
        CommandConfigPanel::new(stores.clone(), 10, "dev".into(), window, cx)
    });
    cx.run_until_parked();
    let panel = window.root(cx).unwrap();
    panel.read_with(cx, |p, cx| {
        assert!(!p.is_dirty(cx));
        let d = p.draft_for_test(cx);
        assert_eq!(d.name, "Dev");
        assert_eq!(d.mode, "sequential");
        assert!(d.detect_ready);
        assert_eq!(d.commands.len(), 1);
    });

    // Adding a command and editing the name makes the draft dirty.
    window
        .update(cx, |p, window, cx| p.edit_for_test(window, cx))
        .unwrap();
    panel.read_with(cx, |p, cx| assert!(p.is_dirty(cx)));

    // An empty command is refused before anything is sent.
    window
        .update(cx, |p, window, cx| p.save_for_test(window, cx))
        .unwrap();
    cx.run_until_parked();
    assert!(
        !calls
            .lock()
            .unwrap()
            .iter()
            .any(|(m, _)| m == "runConfig.save")
    );

    window
        .update(cx, |p, window, cx| {
            p.fill_new_command_for_test(" npm test ", window, cx)
        })
        .unwrap();
    window
        .update(cx, |p, window, cx| p.save_for_test(window, cx))
        .unwrap();
    cx.run_until_parked();
    {
        let calls = calls.lock().unwrap();
        let save = calls.iter().find(|(m, _)| m == "runConfig.save").unwrap();
        assert_eq!(save.1["kind"], "dev");
        assert_eq!(save.1["body"]["name"], "Dev edited");
        assert_eq!(save.1["body"]["mode"], "sequential");
        assert_eq!(save.1["body"]["detect_ready"], true);
        let cmds = save.1["body"]["commands"].as_array().unwrap();
        assert_eq!(cmds.len(), 2);
        assert_eq!(cmds[1]["command"], "npm test");
        assert!(cmds[1]["label"].is_null());
    }
    panel.read_with(cx, |p, cx| assert!(!p.is_dirty(cx)));
}
