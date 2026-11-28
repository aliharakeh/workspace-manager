//! The notes panel against a scripted daemon (GPUI's `TestAppContext`).

use std::sync::{Arc, Mutex};

use gpui::TestAppContext;
use serde_json::{Value, json};

use super::*;
use crate::link::Link;
use crate::local::LocalStore;
use crate::state::Stores;

type Calls = Arc<Mutex<Vec<(String, Value)>>>;

fn note_json(id: i64, title: &str, items: Value) -> Value {
    json!({"id": id, "app_id": 7, "title": title, "content": "# Hi", "items": items,
           "image_path": "", "created_at": "", "updated_at": ""})
}

fn setup(
    cx: &mut TestAppContext,
    fail_list: bool,
) -> (Entity<NotesPanel>, Calls, tempfile::TempDir) {
    let calls: Calls = Default::default();
    let log = calls.clone();
    let link = Link::fake(move |method, params| {
        log.lock()
            .unwrap()
            .push((method.to_string(), params.clone()));
        Ok(match method {
            "notes.list" if fail_list => anyhow::bail!("daemon down"),
            "notes.list" => json!([
                note_json(
                    1,
                    "First",
                    json!([{"text": "a", "done": false}, {"text": "b", "done": true}])
                ),
                note_json(2, "Second", json!([]))
            ]),
            "notes.save" => {
                let body = &params["body"];
                json!({"id": params["id"], "app_id": 7, "title": body["title"],
                       "content": body["content"], "items": body["items"],
                       "image_path": "", "created_at": "", "updated_at": ""})
            }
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
        app_id: Some(7),
    };
    let panel = cx.new(|cx| NotesPanel::new(ctx, cx));
    cx.run_until_parked();
    (panel, calls, dir)
}

#[gpui::test]
async fn loads_the_notes_of_the_app(cx: &mut TestAppContext) {
    let (panel, calls, _dir) = setup(cx, false);
    panel.read_with(cx, |p, _| {
        assert!(!p.loading);
        assert_eq!(p.notes.len(), 2);
        assert!(p.error.is_empty());
    });
    let calls = calls.lock().unwrap();
    let list = calls.iter().find(|(m, _)| m == "notes.list").unwrap();
    assert_eq!(list.1["appID"], 7);
}

#[gpui::test]
async fn a_failed_load_shows_the_error_and_retry_reloads(cx: &mut TestAppContext) {
    let (panel, calls, _dir) = setup(cx, true);
    panel.read_with(cx, |p, _| {
        assert!(!p.loading);
        assert!(p.error.contains("daemon down"));
    });
    panel.update(cx, |p, cx| p.reload(cx));
    cx.run_until_parked();
    let n = calls
        .lock()
        .unwrap()
        .iter()
        .filter(|(m, _)| m == "notes.list")
        .count();
    assert_eq!(n, 2);
}

#[gpui::test]
async fn ticking_an_item_saves_the_checklist_without_touching_the_image(cx: &mut TestAppContext) {
    let (panel, calls, _dir) = setup(cx, false);
    let note = panel.read_with(cx, |p, _| p.notes[1].clone());
    // The list is newest first: id 2 is first, id 1 holds the checklist.
    assert_eq!(note.id, 2);
    let first = panel.read_with(cx, |p, _| {
        p.notes.iter().find(|n| n.id == 1).cloned().unwrap()
    });
    panel.update(cx, |p, cx| p.toggle(&first, 0, true, cx));
    cx.run_until_parked();
    let calls = calls.lock().unwrap();
    let save = calls.iter().find(|(m, _)| m == "notes.save").unwrap();
    assert_eq!(save.1["id"], 1);
    assert_eq!(save.1["body"]["items"][0]["done"], true);
    assert_eq!(save.1["body"]["items"][1]["done"], true);
    assert!(save.1["body"].get("image_data").is_none());
    drop(calls);
    panel.read_with(cx, |p, _| {
        assert!(!p.busy);
        assert!(p.notes.iter().find(|n| n.id == 1).unwrap().items[0].done);
    });
}

#[gpui::test]
async fn a_saved_note_is_placed_by_id(cx: &mut TestAppContext) {
    let (panel, _calls, _dir) = setup(cx, false);
    let new = Note {
        id: 9,
        title: "New".into(),
        ..Default::default()
    };
    panel.update(cx, |p, cx| p.saved(new, cx));
    panel.read_with(cx, |p, _| assert_eq!(p.notes[0].id, 9));
}
