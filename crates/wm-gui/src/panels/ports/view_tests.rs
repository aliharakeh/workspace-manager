//! The ports panel against a scripted daemon.

use std::sync::{Arc, Mutex};

use gpui::TestAppContext;
use serde_json::{Value, json};

use super::*;
use crate::link::Link;
use crate::local::LocalStore;

type Calls = Arc<Mutex<Vec<(String, Value)>>>;

fn setup(cx: &mut TestAppContext) -> (PanelCtx, Calls, tempfile::TempDir) {
    let calls: Calls = Default::default();
    let log = calls.clone();
    let link = Link::fake(move |method, params| {
        log.lock().unwrap().push((method.to_string(), params));
        Ok(match method {
            "ports.list" => json!({"min": 3000, "max": 9000, "processes": [
                {"port": 5173, "pid": 42, "name": "node.exe"},
                {"port": 8080, "pid": 77, "name": "java.exe"}
            ]}),
            "ports.kill" => json!({"ok": true, "pid": 42}),
            _ => json!({"ok": true}),
        })
    });
    let dir = tempfile::tempdir().unwrap();
    let local = LocalStore::load(dir.path());
    let stores = cx.update(|cx| {
        gpui_component::init(cx);
        Stores::new(link, local, cx)
    });
    let ctx = PanelCtx {
        stores,
        workspace_id: None,
        app_id: None,
    };
    (ctx, calls, dir)
}

#[gpui::test]
async fn loads_the_listening_processes_and_kills_one(cx: &mut TestAppContext) {
    let (ctx, calls, _dir) = setup(cx);
    let window = cx.add_window(|window, cx| PortsPanel::new(ctx, window, cx));
    cx.run_until_parked();
    let panel = window.root(cx).unwrap();
    panel.read_with(cx, |p, _| {
        assert_eq!(p.processes.len(), 2);
        assert_eq!(p.range, (3000, 9000));
        assert!(!p.loading);
    });

    let victim = panel.read_with(cx, |p, _| p.processes[0].clone());
    panel.update(cx, |p, cx| p.kill(victim, cx));
    cx.run_until_parked();
    let calls = calls.lock().unwrap();
    let kill = calls.iter().find(|(m, _)| m == "ports.kill").unwrap();
    assert_eq!(kill.1["pid"], 42);
    // The list is reloaded after a kill.
    assert_eq!(calls.iter().filter(|(m, _)| m == "ports.list").count(), 2);
}
