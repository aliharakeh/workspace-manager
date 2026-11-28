//! Maps API methods to operations, applying the client-kind rules (port of
//! `daemon/handlers`): GUI-only methods are refused to agents by the server's
//! permit function, and env var values and template contents marked private are
//! hidden from agent clients here.
//!
//! One file per Go handler file; each adds an `impl Registry` method named like
//! the Go one (`workspaces`, `apps`, ...), and `register_all` calls it. Add your
//! `mod x;` and your `self.x();` call once your file compiles.
//!
//! Wire parameter names are the Go json tags (`workspaceID`, `appID`, `setID`,
//! `id`, `body`, ...): declare params with [`args!`] so the key is explicit.

use std::sync::Arc;

use serde::Serialize;
use serde::de::DeserializeOwned;
use wm_api::{Error, Result};
use wm_rpc::{Ctx, Handler, Registerer, typed};

use crate::ops::Ops;

mod compare;
mod config;
mod envprovider;
mod notes;
mod runconfig;
mod runner;
mod shared;
mod system;
mod workspaceio;
mod workspaces;
mod worktree;
// (module declarations are added here, one per Go handler file)

pub use wm_api::CLIENT_AGENT;
pub use wm_api::CLIENT_GUI;

/// Declares a handler parameter struct whose fields carry explicit JSON keys:
///
/// ```ignore
/// args!(Update { id: i64 = "id", body: types::WorkspaceUpdateInput = "body" });
/// ```
///
/// Every field defaults when missing (Go decoded missing keys as zero values).
/// For slice fields Go also accepted `null`; use `wm_api::null_vec` via
/// `#[serde(deserialize_with = ...)]` by writing the struct by hand when that
/// matters.
#[macro_export]
macro_rules! args {
    ($(#[$meta:meta])* $name:ident { $($field:ident : $ty:ty = $key:literal),* $(,)? }) => {
        #[derive(Default, serde::Deserialize)]
        #[serde(default)]
        struct $name {
            $(
                #[serde(rename = $key)]
                $field: $ty,
            )*
        }
    };
}

/// The method table the daemon serves.
pub struct Registry<'a> {
    pub ops: Arc<Ops>,
    srv: &'a dyn Registerer,
}

impl<'a> Registry<'a> {
    pub fn new(ops: Arc<Ops>, srv: &'a dyn Registerer) -> Self {
        Registry { ops, srv }
    }

    /// Wires every domain into the server. The caller then runs the server's
    /// `check_registration()`.
    pub fn register_all(&self) {
        self.runner();
        self.blueprints();
        self.config_sets();
        self.config_set_compare();
        self.env_vars();
        self.env_provider();
        self.templates();
        self.scripts();
        self.run_configs();
        self.workspaces();
        self.apps();
        self.notes();
        self.workspace_io();
        self.shared_config();
        self.worktree();
        self.system();
        // (one call per domain, in Go's order: workspaces, apps, notes,
        // configSets, configSetCompare, envVars, sharedConfig, envProvider,
        // templates, scripts, runner, workspaceRun, worktree, system,
        // blueprints, workspaceIO)
    }

    /// Registers one method with a raw handler.
    pub fn handle(&self, method: &str, h: Handler) {
        self.srv.handle(method, h);
    }

    /// Registers a typed handler whose operation blocks on the database: it
    /// runs on the blocking pool. `f` gets the operations, the request context
    /// (client kind) and the decoded params.
    pub fn sync<P, R, F>(&self, method: &str, f: F)
    where
        P: DeserializeOwned + Default + Send + 'static,
        R: Serialize + Send + 'static,
        F: Fn(&Ops, &Ctx, P) -> Result<R> + Send + Sync + 'static,
    {
        let ops = self.ops.clone();
        let f = Arc::new(f);
        self.handle(
            method,
            typed(move |ctx: Ctx, p: P| {
                let ops = ops.clone();
                let f = f.clone();
                async move {
                    tokio::task::spawn_blocking(move || f(&ops, &ctx, p))
                        .await
                        .map_err(|e| Error::failed(format!("handler panicked: {e}")))?
                }
            }),
        );
    }

    /// Registers a typed handler whose operation is async (runner, blueprints,
    /// env providers).
    pub fn asynch<P, R, F, Fut>(&self, method: &str, f: F)
    where
        P: DeserializeOwned + Default + Send + 'static,
        R: Serialize + Send + 'static,
        F: Fn(Arc<Ops>, Ctx, P) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Result<R>> + Send + 'static,
    {
        let ops = self.ops.clone();
        self.handle(method, typed(move |ctx: Ctx, p: P| f(ops.clone(), ctx, p)));
    }
}
