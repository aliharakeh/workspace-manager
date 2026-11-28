//! Git and worktrees (the `git` group of `host.ts`).
//!
//! The Go GUI ran these in its own process (`gui/git`); here the `wm-git`
//! crate does, on a helper thread per call so the UI thread never waits for a
//! `git` process. What the operations need from the daemon goes through
//! [`GuiBackend`]; the writes they make are announced as `dataChanged` events
//! through [`install_announcer`] (what `gitBackend.Changed` did).

use std::sync::{Arc, Mutex};

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use serde_json::json;
use wm_api::DataChanged;
use wm_api::methods as m;
use wm_api::types as t;

use super::{Api, ApiError, Result};

/// Where `Backend::changed` sends the writes made here. One consumer: the
/// Git panel installs itself and forwards them to the stores.
static ANNOUNCER: Mutex<Option<UnboundedSender<DataChanged>>> = Mutex::new(None);

/// Tests that install the announcer (here and in the Git panel's) share the
/// one global listener, so they run one at a time.
#[cfg(test)]
pub(crate) static ANNOUNCER_TEST_LOCK: Mutex<()> = Mutex::new(());

/// Starts listening for the `dataChanged` announcements of git writes. A new
/// call replaces the previous listener (whose receiver then ends).
pub fn install_announcer() -> UnboundedReceiver<DataChanged> {
    let (tx, rx) = unbounded();
    *ANNOUNCER.lock().unwrap() = Some(tx);
    rx
}

/// Git operations of one app (`gui/git` over the daemon).
pub struct Git(pub(super) Api);

/// The daemon side of the git operations, over [`Api`].
struct GuiBackend {
    api: Api,
}

fn to_wm(e: ApiError) -> wm_api::Error {
    wm_api::Error::new(e.kind, e.message)
}

impl wm_git::Backend for GuiBackend {
    fn app(&self, app_id: i64) -> wm_api::Result<t::App> {
        futures::executor::block_on(self.api.apps().get(app_id)).map_err(to_wm)
    }

    fn running(&self, app_id: i64) -> bool {
        futures::executor::block_on(self.api.runner().status(app_id)).running
    }

    fn links(&self, app_id: i64) -> wm_api::Result<Vec<String>> {
        futures::executor::block_on(self.api.git().links_get(app_id)).map_err(to_wm)
    }

    fn start_in(
        &self,
        app_id: i64,
        kind: &str,
        app_dir: &str,
        worktree: &str,
        config_set_id: i64,
    ) -> wm_api::Result<t::StatusEvent> {
        futures::executor::block_on(self.api.runner().start_in(
            app_id,
            kind,
            app_dir,
            worktree,
            config_set_id,
        ))
        .map_err(to_wm)
    }

    fn changed(&self, entity: &str, ids: &[i64]) {
        if let Some(tx) = ANNOUNCER.lock().unwrap().as_ref() {
            let _ = tx.unbounded_send(DataChanged {
                entity: entity.to_string(),
                ids: ids.to_vec(),
            });
        }
    }
}

/// Runs `f` on its own thread and awaits the result without blocking the
/// caller's executor.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = futures::channel::oneshot::channel();
    std::thread::Builder::new()
        .name("wm-git".into())
        .spawn(move || {
            let _ = tx.send(f());
        })
        .expect("spawn git thread");
    rx.await.expect("git thread ended without a result")
}

impl Git {
    fn ops(&self) -> wm_git::Git {
        wm_git::Git::new(Arc::new(GuiBackend {
            api: self.0.clone(),
        }))
    }

    /// Runs one `wm-git` operation off-thread.
    async fn run<T: Send + 'static>(
        &self,
        f: impl FnOnce(wm_git::Git) -> wm_api::Result<T> + Send + 'static,
    ) -> Result<T> {
        let ops = self.ops();
        blocking(move || f(ops))
            .await
            .map_err(|e| ApiError::new(e.kind, e.message))
    }

    pub async fn info(&self, app_id: i64) -> Result<t::GitInfo> {
        self.run(move |g| g.info(app_id)).await
    }
    pub async fn fetch_all(&self, app_id: i64) -> Result<t::GitOutput> {
        self.run(move |g| g.fetch_all(app_id)).await
    }
    /// Creates a local branch at `base` (empty: HEAD) without checking it out.
    pub async fn branch_create(&self, app_id: i64, name: &str, base: &str) -> Result<t::OkResult> {
        let (name, base) = (name.to_string(), base.to_string());
        self.run(move |g| g.branch_create(app_id, &name, &base))
            .await
    }
    pub async fn branch_checkout(&self, app_id: i64, name: &str) -> Result<t::OkResult> {
        let name = name.to_string();
        self.run(move |g| g.branch_checkout(app_id, &name)).await
    }
    pub async fn branch_pull(&self, app_id: i64, name: &str) -> Result<t::GitPullResult> {
        let name = name.to_string();
        self.run(move |g| g.branch_pull(app_id, &name)).await
    }
    pub async fn branch_push(&self, app_id: i64, name: &str, force: bool) -> Result<t::GitOutput> {
        let name = name.to_string();
        self.run(move |g| g.branch_push(app_id, &name, force)).await
    }
    pub async fn branch_rename(&self, app_id: i64, old: &str, new: &str) -> Result<t::OkResult> {
        let (old, new) = (old.to_string(), new.to_string());
        self.run(move |g| g.branch_rename(app_id, &old, &new)).await
    }
    pub async fn branch_delete(&self, app_id: i64, name: &str, force: bool) -> Result<t::OkResult> {
        let name = name.to_string();
        self.run(move |g| g.branch_delete(app_id, &name, force))
            .await
    }
    pub async fn file_open_in_editor(
        &self,
        app_id: i64,
        file: &str,
        editor: &str,
    ) -> Result<t::OkResult> {
        let (file, editor) = (file.to_string(), editor.to_string());
        self.run(move |g| g.file_open_in_editor(app_id, &file, &editor))
            .await
    }
    pub async fn worktree_add(
        &self,
        app_id: i64,
        body: &t::GitWorktreeAddInput,
    ) -> Result<t::GitWorktreeAddResult> {
        let body = body.clone();
        self.run(move |g| g.worktree_add(app_id, &body)).await
    }
    pub async fn worktree_remove(
        &self,
        app_id: i64,
        path: &str,
        force: bool,
    ) -> Result<t::OkResult> {
        let path = path.to_string();
        self.run(move |g| g.worktree_remove(app_id, &path, force))
            .await
    }
    pub async fn worktree_prune(&self, app_id: i64) -> Result<t::GitOutput> {
        self.run(move |g| g.worktree_prune(app_id)).await
    }
    pub async fn worktree_open_folder(&self, app_id: i64, path: &str) -> Result<t::OkResult> {
        let path = path.to_string();
        self.run(move |g| g.worktree_open_folder(app_id, &path))
            .await
    }
    pub async fn worktree_open_in_editor(
        &self,
        app_id: i64,
        path: &str,
        editor: &str,
    ) -> Result<t::OkResult> {
        let (path, editor) = (path.to_string(), editor.to_string());
        self.run(move |g| g.worktree_open_in_editor(app_id, &path, &editor))
            .await
    }
    pub async fn worktree_start(
        &self,
        app_id: i64,
        path: &str,
        kind: &str,
        config_set_id: i64,
    ) -> Result<t::StatusEvent> {
        let (path, kind) = (path.to_string(), kind.to_string());
        self.run(move |g| g.worktree_start(app_id, &path, &kind, config_set_id))
            .await
    }
    pub async fn worktree_links(
        &self,
        app_id: i64,
        path: &str,
        create: bool,
    ) -> Result<Vec<t::WorktreeLinkState>> {
        let path = path.to_string();
        self.run(move |g| g.worktree_links(app_id, &path, create))
            .await
    }
    /// The uncommitted changes of the worktree at `path` (diff view).
    pub async fn worktree_diff(&self, app_id: i64, path: &str) -> Result<wm_git::diff::GitDiff> {
        let path = path.to_string();
        self.run(move |g| g.worktree_diff(app_id, &path)).await
    }
    /// What local branch `name` changed since it left the app's HEAD.
    pub async fn branch_diff(&self, app_id: i64, name: &str) -> Result<wm_git::diff::GitDiff> {
        let name = name.to_string();
        self.run(move |g| g.branch_diff(app_id, &name)).await
    }
    /// The app's shared worktree paths (a daemon call, `worktreeLinks.get`).
    pub async fn links_get(&self, app_id: i64) -> Result<Vec<String>> {
        self.0
            .call(m::WORKTREE_LINKS_GET, json!({"appID": app_id}))
            .await
    }
    /// Replaces the app's shared worktree paths; returns them cleaned up.
    pub async fn links_save(&self, app_id: i64, paths: &[String]) -> Result<Vec<String>> {
        self.0
            .call(
                m::WORKTREE_LINKS_SAVE,
                json!({"appID": app_id, "paths": paths}),
            )
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link::Link;
    use serde_json::{Value, json};

    fn api_for(project: String, calls: Arc<Mutex<Vec<String>>>) -> Api {
        Api::new(Link::fake(move |method, _| {
            calls.lock().unwrap().push(method.to_string());
            Ok(match method {
                "apps.get" => json!({"id": 4, "project_path": project}),
                "runner.status" => json!({"running": true, "app_id": 4}),
                "worktreeLinks.get" => json!(["node_modules"]),
                _ => Value::Null,
            })
        }))
    }

    #[test]
    fn info_runs_through_the_backend_and_reports_not_a_repo() {
        let tmp = tempfile::tempdir().unwrap();
        let calls = Arc::new(Mutex::new(vec![]));
        let api = api_for(tmp.path().to_string_lossy().into_owned(), calls.clone());
        let info = futures::executor::block_on(api.git().info(4));
        // A plain folder is not a repo, or git is missing: never an error
        // when the folder exists.
        assert!(!info.unwrap().is_repo);
        assert_eq!(calls.lock().unwrap().as_slice(), ["apps.get"]);
    }

    #[test]
    fn running_app_refuses_a_checkout_before_touching_git() {
        let tmp = tempfile::tempdir().unwrap();
        let api = api_for(
            tmp.path().to_string_lossy().into_owned(),
            Arc::new(Mutex::new(vec![])),
        );
        let err = futures::executor::block_on(api.git().branch_checkout(4, "main")).unwrap_err();
        assert_eq!(err.kind, wm_api::Kind::Conflict);
        assert!(err.message.contains("stop the running app"));
    }

    #[test]
    fn a_missing_project_folder_is_reported() {
        let tmp = tempfile::tempdir().unwrap();
        let gone = tmp.path().join("nope");
        let api = api_for(gone.to_string_lossy().into_owned(), Default::default());
        let err = futures::executor::block_on(api.git().info(4)).unwrap_err();
        assert!(err.message.contains("does not exist"), "{err}");
    }

    #[test]
    fn writes_are_announced_to_the_installed_listener() {
        let _serial = ANNOUNCER_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        if std::process::Command::new("git")
            .arg("--version")
            .output()
            .map(|o| !o.status.success())
            .unwrap_or(true)
        {
            return;
        }
        let dir = tmp.path().to_string_lossy().into_owned();
        wm_git::git::git(&dir, &["init", "-b", "main"]).unwrap();
        wm_git::git::git(
            &dir,
            &[
                "-c",
                "user.email=t@t",
                "-c",
                "user.name=t",
                "commit",
                "--allow-empty",
                "-m",
                "i",
            ],
        )
        .unwrap();
        // The api fake answers runner.status as running only for checkouts.
        let api = api_for(dir, Default::default());
        let mut rx = install_announcer();
        futures::executor::block_on(api.git().branch_create(4, "feat/z", "")).unwrap();
        let d = rx.try_recv().expect("an announcement");
        assert_eq!((d.entity.as_str(), d.ids.as_slice()), ("git", &[4][..]));
    }
}
