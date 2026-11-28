//! Shared test helpers (Go: the `recorder` and `setup` of the ops tests).

use std::sync::{Arc, Mutex};

use wm_api::types as t;
use wm_db::Db;

use super::{Ops, Publisher};

/// Records what the ops layer announces.
#[derive(Default)]
pub struct Recorder {
    /// `(entity, ids)` of every `changed` call, in order.
    pub changed: Mutex<Vec<(String, Vec<i64>)>>,
    /// `(type, app id, data)` of every `publish` call.
    pub published: Mutex<Vec<(String, i64, serde_json::Value)>>,
}

impl Recorder {
    /// Entity names announced so far.
    pub fn entities(&self) -> Vec<String> {
        self.changed
            .lock()
            .unwrap()
            .iter()
            .map(|(e, _)| e.clone())
            .collect()
    }
    pub fn clear(&self) {
        self.changed.lock().unwrap().clear();
        self.published.lock().unwrap().clear();
    }
    /// The ids of the last announcement of `entity`, if any.
    pub fn last_ids(&self, entity: &str) -> Option<Vec<i64>> {
        self.changed
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|(e, _)| e == entity)
            .map(|(_, ids)| ids.clone())
    }
}

impl Publisher for Recorder {
    fn publish(&self, typ: &str, app_id: i64, data: serde_json::Value) {
        self.published
            .lock()
            .unwrap()
            .push((typ.to_string(), app_id, data));
    }
    fn changed(&self, entity: &str, ids: &[i64]) {
        self.changed
            .lock()
            .unwrap()
            .push((entity.to_string(), ids.to_vec()));
    }
}

/// A fresh data folder, an `Ops` with a recorder, one workspace and one app.
pub struct Fixture {
    pub o: Arc<Ops>,
    pub rec: Arc<Recorder>,
    pub app_id: i64,
    pub workspace_id: i64,
    pub dir: tempfile::TempDir,
    /// The app's project folder (lives as long as the fixture).
    pub project: tempfile::TempDir,
}

pub fn open_ops(dir: &std::path::Path) -> (Arc<Ops>, Arc<Recorder>) {
    let db = Arc::new(Db::open_in(dir).expect("open database"));
    let o = Arc::new(Ops::new(db));
    let rec = Arc::new(Recorder::default());
    o.set_publisher(rec.clone());
    (o, rec)
}

/// Go `setup(t)`.
pub fn setup() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let (o, rec) = open_ops(dir.path());
    let ws = o
        .workspaces_create(t::WorkspaceCreateInput {
            name: "w".into(),
            ..Default::default()
        })
        .expect("workspace");
    let project = tempfile::tempdir().unwrap();
    let app = o
        .apps_create(
            ws.id,
            t::AppCreateInput {
                name: "app".into(),
                project_path: project.path().to_string_lossy().into_owned(),
            },
        )
        .expect("app");
    Fixture {
        o,
        rec,
        app_id: app.id,
        workspace_id: ws.id,
        dir,
        project,
    }
}
