//! The templates panel against a scripted daemon.

use std::sync::{Arc, Mutex};

use gpui::TestAppContext;
use serde_json::{Value, json};

use super::*;
use crate::link::Link;
use crate::local::LocalStore;
use crate::state::Stores;

type Calls = Arc<Mutex<Vec<(String, Value)>>>;

fn setup(cx: &mut TestAppContext) -> (PanelCtx, Calls, tempfile::TempDir) {
    let calls: Calls = Default::default();
    let log = calls.clone();
    let link = Link::fake(move |method, params| {
        log.lock()
            .unwrap()
            .push((method.to_string(), params.clone()));
        Ok(match method {
            "templates.list" => json!([
                {"id": 1, "config_set_id": 5, "file_path": "src/.env", "content": "A={{A}}", "private": false},
                {"id": 2, "config_set_id": 5, "file_path": "config/app.yml", "content": "x: 1", "private": true}
            ]),
            "templates.update" => json!({
                "id": params["id"], "config_set_id": 5, "file_path": "src/.env",
                "content": params["body"]["content"], "private": false
            }),
            "templates.render" => json!({"content": "A=1"}),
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
        workspace_id: Some(1),
        app_id: Some(10),
    };
    (ctx, calls, dir)
}

#[gpui::test]
async fn lists_edits_previews_and_saves(cx: &mut TestAppContext) {
    let (ctx, calls, _dir) = setup(cx);
    let window = cx.add_window(|window, cx| TemplatesPanel::new(ctx, window, cx));
    cx.run_until_parked();
    let panel = window.root(cx).unwrap();
    let item = panel.read_with(cx, |p, _| {
        assert_eq!(p.rows.len(), 2);
        p.rows[0].item.clone()
    });

    // Typing makes the row dirty; saving sends only the content.
    item.read_with(cx, |i, cx| assert!(!i.is_dirty(cx)));
    window
        .update(cx, |_, window, cx| {
            item.update(cx, |i, cx| {
                i.set_text_for_test("A={{A}}\nB=2", window, cx);
            });
        })
        .unwrap();
    item.read_with(cx, |i, cx| assert!(i.is_dirty(cx)));
    window
        .update(cx, |_, window, cx| {
            item.update(cx, |i, cx| i.save_for_test(window, cx))
        })
        .unwrap();
    cx.run_until_parked();
    {
        let calls = calls.lock().unwrap();
        let update = calls.iter().find(|(m, _)| m == "templates.update").unwrap();
        assert_eq!(update.1["id"], 1);
        assert_eq!(update.1["body"]["content"], "A={{A}}\nB=2");
        assert!(update.1["body"]["private"].is_null());
    }
    item.read_with(cx, |i, cx| assert!(!i.is_dirty(cx)));

    // Preview asks the daemon to render the draft with the template's config set.
    window
        .update(cx, |_, window, cx| {
            item.update(cx, |i, cx| i.preview_for_test(window, cx))
        })
        .unwrap();
    cx.run_until_parked();
    {
        let calls = calls.lock().unwrap();
        let render = calls.iter().find(|(m, _)| m == "templates.render").unwrap();
        assert_eq!(render.1["config_set_id"], 5);
        assert_eq!(render.1["content"], "A={{A}}\nB=2");
    }
    // The rendered text lands in the read-only, highlighted preview editor.
    item.read_with(cx, |i, cx| assert_eq!(i.preview_editor_text(cx), "A=1"));
}
