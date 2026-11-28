//! Every operation the server performs, with the validation the Wails
//! bindings used to do (port of `daemon/ops`). Handlers call these; nothing
//! here knows about the wire.
//!
//! Conventions (shared by every file in this module):
//!
//! * Operations are `impl Ops` methods named after the Go ones in snake case
//!   (`WorkspacesList` -> `workspaces_list`). They are **synchronous** and block
//!   on the database; handlers call them through `tokio::task::spawn_blocking`.
//!   Operations that drive the runner / blueprints / env providers are `async`.
//! * They return `wm_api::Result<T>`: `wm_db::Error` converts with `?` (typed
//!   errors keep their kind, everything else is `failed`, like Go's untyped
//!   `fmt.Errorf`). Messages and kinds are those of the Go code, character for
//!   character, because clients show and match them.
//! * Inputs are taken by value (`types::...Input`), slices as `&[i64]`,
//!   optional strings as `Option<&str>`.
//! * A write announces itself with `self.changed(entity, &[ids])` exactly where
//!   Go calls `o.changed(...)`.
//! * Each file of this module owns the Go file of the same name; add your
//!   `mod x;` line below once your file compiles.

use std::sync::{Arc, Mutex, RwLock};

use serde::Serialize;
use wm_db::Db;

mod apps;
mod envfields;
mod misc;
mod notes;
mod shared;
mod sharedlinks;
mod svc;
mod workspaceio;
#[cfg(test)]
mod workspacerun_tests;
mod worktreelinks;
pub(crate) use svc::build;
mod applychanges;
pub mod compare;
mod config;
mod envimport;
mod envprovider;
mod readonly;
mod runconfig;
// (add further module declarations here, one per Go file)

/// Pushes server events to clients. The daemon wires it to the RPC server;
/// tests can leave it unset.
pub trait Publisher: Send + Sync {
    /// Sends an event to subscribers. `app_id` 0 means not app-specific.
    fn publish(&self, typ: &str, app_id: i64, data: serde_json::Value);
    /// Tells clients that an entity was written, so a UI can refresh. `ids`
    /// are the app ids (workspace ids for a workspace) the write touched; with
    /// none the client reloads the entity.
    fn changed(&self, entity: &str, ids: &[i64]);
}

/// The server-side API surface.
pub struct Ops {
    pub db: Arc<Db>,
    /// Serializes note and note-image changes (Go `notesMu`).
    pub(crate) notes_mu: Mutex<()>,
    /// Logo files and `workspaces.icon` change together (Go `logosMu`).
    pub(crate) logos_mu: Mutex<()>,
    publisher: Arc<RwLock<Option<Arc<dyn Publisher>>>>,
    pub runner: wm_services::Runner,
    pub blueprints: wm_services::BlueprintRunner,
}

impl Ops {
    /// Operations over a database, with a runner that reports to nobody (tests).
    pub fn new(db: Arc<Db>) -> Ops {
        Ops::with_services(db, None, None)
    }

    /// Go `ops.New`: `broker` receives runner events (the daemon forwards
    /// them), `notify` shows OS notifications. Blueprint events go to the
    /// publisher as `blueprintEvent`.
    pub fn with_services(
        db: Arc<Db>,
        broker: Option<wm_services::Broadcast>,
        notify: Option<wm_services::NotifyFn>,
    ) -> Ops {
        let publisher: Arc<RwLock<Option<Arc<dyn Publisher>>>> = Arc::new(RwLock::new(None));
        let cell = publisher.clone();
        let blueprints = wm_services::BlueprintRunner::new(
            db.clone(),
            Some(Arc::new(move |ev: wm_api::types::BlueprintLogEvent| {
                if let Some(p) = cell.read().unwrap().clone() {
                    p.publish(
                        wm_api::EVENT_BLUEPRINT,
                        0,
                        serde_json::to_value(&ev).unwrap_or_default(),
                    );
                }
            })),
        );
        let runner = wm_services::Runner::new(db.clone(), broker, notify);
        Ops {
            db,
            notes_mu: Mutex::new(()),
            logos_mu: Mutex::new(()),
            publisher,
            runner,
            blueprints,
        }
    }

    /// Sets where events go (Go: `o.Pub = ...`).
    pub fn set_publisher(&self, p: Arc<dyn Publisher>) {
        *self.publisher.write().unwrap() = Some(p);
    }

    fn publisher(&self) -> Option<Arc<dyn Publisher>> {
        self.publisher.read().unwrap().clone()
    }

    /// Go `o.publish`.
    #[allow(dead_code)]
    pub(crate) fn publish<T: Serialize>(&self, typ: &str, app_id: i64, data: &T) {
        if let Some(p) = self.publisher() {
            p.publish(typ, app_id, serde_json::to_value(data).unwrap_or_default());
        }
    }

    /// Announces a write so clients can refresh; `ids` are the app ids
    /// (workspace ids for a workspace) it touched. A zero id means "unknown"
    /// and is dropped, so clients read an empty list as "reload the entity".
    #[allow(dead_code)]
    pub(crate) fn changed(&self, entity: &str, ids: &[i64]) {
        if let Some(p) = self.publisher() {
            let kept: Vec<i64> = ids.iter().copied().filter(|i| *i != 0).collect();
            p.changed(entity, &kept);
        }
    }
}

/// `types.Ok{Ok: true}`.
#[allow(dead_code)]
pub(crate) fn ok() -> wm_api::types::OkResult {
    wm_api::types::OkResult { ok: true }
}

#[cfg(test)]
#[allow(dead_code)]
pub(crate) mod testutil;
