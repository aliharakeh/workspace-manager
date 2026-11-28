//! Shared harness for the end-to-end tests: a daemon running in the test
//! process on a fresh data folder, reached through a real socket.

#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use wm_api::types as t;
use wm_daemon::Daemon;
use wm_db::Db;
use wm_rpc::{CancellationToken, Client, Options, RpcError, Transport};

pub struct TestServer {
    pub daemon: Arc<Daemon>,
    pub dir: tempfile::TempDir,
    pub socket: PathBuf,
    cancel: CancellationToken,
    task: Option<tokio::task::JoinHandle<std::io::Result<()>>>,
}

impl TestServer {
    pub async fn start() -> TestServer {
        // Short path: AF_UNIX paths are limited to ~108 characters.
        let dir = tempfile::Builder::new().prefix("wm").tempdir().unwrap();
        let db = Arc::new(Db::open_in(dir.path()).expect("open database"));
        let daemon = Daemon::new(db, None).expect("new daemon");
        daemon.set_idle_exit(Duration::from_secs(120));
        let cancel = CancellationToken::new();
        let task = tokio::spawn({
            let (d, c) = (daemon.clone(), cancel.clone());
            async move { d.run(c).await }
        });
        let socket = daemon.socket_path();
        let s = TestServer {
            daemon,
            dir,
            socket,
            cancel,
            task: Some(task),
        };
        // Wait for the socket.
        for _ in 0..100 {
            if Client::dial(s.options("agent")).await.is_ok() {
                return s;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the daemon did not come up");
    }

    pub fn options(&self, kind: &str) -> Options {
        Options {
            kind: kind.into(),
            version: "test".into(),
            socket: Some(self.socket.clone()),
            transport: Transport::Unix,
            ..Default::default()
        }
    }

    pub async fn dial(&self, kind: &str) -> Client {
        Client::dial(self.options(kind)).await.expect("dial")
    }

    /// Stops the daemon and waits for it.
    pub async fn stop(mut self) {
        self.daemon.stop();
        self.cancel.cancel();
        if let Some(t) = self.task.take() {
            let _ = tokio::time::timeout(Duration::from_secs(10), t).await;
        }
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.daemon.stop();
        self.cancel.cancel();
    }
}

pub async fn call<R: DeserializeOwned>(
    c: &Client,
    method: &str,
    params: Value,
) -> Result<R, RpcError> {
    c.call::<R, Value>(method, &params).await
}

/// Calls and unwraps.
pub async fn ok<R: DeserializeOwned>(c: &Client, method: &str, params: Value) -> R {
    match call(c, method, params).await {
        Ok(r) => r,
        Err(e) => panic!("{method}: {e}"),
    }
}

/// Creates a workspace and an app in the data folder.
pub async fn make_app(c: &Client) -> (t::App, tempfile::TempDir) {
    let ws: t::Workspace = ok(c, "workspaces.create", json!({"name": "test"})).await;
    let proj = tempfile::tempdir().unwrap();
    let app: t::App = ok(
        c,
        "apps.create",
        json!({"workspaceID": ws.id, "body": {"name": "app", "project_path": proj.path()}}),
    )
    .await;
    (app, proj)
}
