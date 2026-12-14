//! The Git panel's operations (port of `gui/git/operations.go`). They run in
//! the GUI process, never in the daemon; what they need from the daemon (the
//! app's folder, whether it is running, the shared paths, starting a run in a
//! worktree) comes through a [`Backend`].

use std::path::Path;
use std::sync::Arc;

use wm_api::types::{
    self as t, App, GitInfo, GitOutput, GitPullResult, GitWorktreeAddInput, GitWorktreeAddResult,
    OkResult, StatusEvent, WorktreeLinkState,
};
use wm_api::{Error, Result, errf};

use crate::diff::{self, GitDiff};
use crate::git::*;
use crate::links::*;
use crate::paths::{same_dir, same_path};

/// The daemon side of the git operations. Calls may block: operations run on a
/// background thread.
pub trait Backend: Send + Sync {
    /// Reads one app.
    fn app(&self, app_id: i64) -> Result<App>;
    /// Reports whether the app has a runner session.
    fn running(&self, app_id: i64) -> bool;
    /// The app's shared worktree paths.
    fn links(&self, app_id: i64) -> Result<Vec<String>>;
    /// Starts a run in the app's folder inside a worktree.
    fn start_in(
        &self,
        app_id: i64,
        kind: &str,
        app_dir: &str,
        worktree: &str,
        config_set_id: i64,
    ) -> Result<StatusEvent>;
    /// Tells the UI that an entity was written, so it reloads it.
    fn changed(&self, entity: &str, ids: &[i64]);
}

/// The set of git operations the app's Git panel uses.
#[derive(Clone)]
pub struct Git {
    pub b: Arc<dyn Backend>,
}

fn ok() -> OkResult {
    OkResult { ok: true }
}

fn check_config_kind(kind: &str) -> Result<()> {
    if kind.trim().is_empty() {
        return Err(Error::failed("select a run configuration"));
    }
    Ok(())
}

impl Git {
    pub fn new(b: Arc<dyn Backend>) -> Self {
        Self { b }
    }

    /// The validated project path of an app.
    fn app_project_dir(&self, app_id: i64) -> Result<String> {
        let app = self.b.app(app_id)?;
        wm_api::util::fs::validate_project_path(&app.project_path)
            .map(|p| p.to_string_lossy().into_owned())
            .map_err(Error::failed)
    }

    fn changed_git(&self, app_id: i64) {
        self.b.changed("git", &[app_id]);
    }

    pub fn info(&self, app_id: i64) -> Result<GitInfo> {
        git_info(&self.app_project_dir(app_id)?)
    }

    pub fn fetch_all(&self, app_id: i64) -> Result<GitOutput> {
        let dir = self.app_project_dir(app_id)?;
        Ok(GitOutput {
            output: git_fetch_all(&dir)?,
        })
    }

    /// Creates a local branch at `base` (default HEAD), not checked out.
    pub fn branch_create(&self, app_id: i64, name: &str, base: &str) -> Result<OkResult> {
        let dir = self.app_project_dir(app_id)?;
        git_branch_create(&dir, name, base)?;
        self.changed_git(app_id);
        Ok(ok())
    }

    pub fn branch_rename(&self, app_id: i64, old: &str, new: &str) -> Result<OkResult> {
        let dir = self.app_project_dir(app_id)?;
        git_branch_rename(&dir, old, new)?;
        self.changed_git(app_id);
        Ok(ok())
    }

    /// Switches the app's own folder to a local branch. Refused while the app
    /// has a runner session, which works in that folder.
    pub fn branch_checkout(&self, app_id: i64, name: &str) -> Result<OkResult> {
        let dir = self.app_project_dir(app_id)?;
        if self.b.running(app_id) {
            return Err(errf!(
                Conflict,
                "stop the running app before switching branches"
            ));
        }
        git_branch_checkout(&dir, name)?;
        self.changed_git(app_id);
        Ok(ok())
    }

    /// Pulls a local branch's upstream in the worktree that has it checked
    /// out. Merge conflicts come back in the result, not as an error. Refused
    /// while the app has a runner session.
    pub fn branch_pull(&self, app_id: i64, name: &str) -> Result<GitPullResult> {
        let dir = self.app_project_dir(app_id)?;
        if self.b.running(app_id) {
            return Err(errf!(Conflict, "stop the running app before pulling"));
        }
        let res = git_branch_pull(&dir, name)?;
        self.changed_git(app_id);
        Ok(res)
    }

    /// Pushes a local branch to its upstream, or publishes it when it has
    /// none; `force` uses `--force-with-lease`.
    pub fn branch_push(&self, app_id: i64, name: &str, force: bool) -> Result<GitOutput> {
        let dir = self.app_project_dir(app_id)?;
        let out = git_branch_push(&dir, name, force)?;
        self.changed_git(app_id);
        Ok(GitOutput { output: out })
    }

    /// Opens a file of one of the repo's worktrees (e.g. a conflicted one) in
    /// an editor (an id from `apps.editors`).
    pub fn file_open_in_editor(&self, app_id: i64, file: &str, editor: &str) -> Result<OkResult> {
        let dir = self.app_project_dir(app_id)?;
        let file = find_worktree_file(&dir, file)?;
        wm_native::open_in_editor(editor, &file).map_err(|e| Error::failed(e.to_string()))?;
        Ok(ok())
    }

    /// Deletes a local branch; `force` also deletes an unmerged one.
    pub fn branch_delete(&self, app_id: i64, name: &str, force: bool) -> Result<OkResult> {
        let dir = self.app_project_dir(app_id)?;
        git_branch_delete(&dir, name, force)?;
        self.changed_git(app_id);
        Ok(ok())
    }

    pub fn worktree_add(
        &self,
        app_id: i64,
        body: &GitWorktreeAddInput,
    ) -> Result<GitWorktreeAddResult> {
        let dir = self.app_project_dir(app_id)?;
        let (path, top) = crate::git::git_worktree_add_in(&dir, body.clone())?;
        let mut res = GitWorktreeAddResult {
            path: path.clone(),
            links: Vec::new(),
        };
        if !body.link_shared {
            self.changed_git(app_id);
            return Ok(res);
        }
        // The worktree exists now, so a link that fails is reported in links
        // instead of failing the add.
        let linked = crate::git::worktree_app_dir_in(&dir, &top, &path)
            .and_then(|(app_dir, root)| self.link_worktree(app_id, &dir, &app_dir, &root));
        self.changed_git(app_id);
        match linked {
            Ok(states) => {
                res.links = states;
                Ok(res)
            }
            Err(e) => Err(Error::failed(format!(
                "worktree created at {path}, but shared paths were not linked: {e}"
            ))),
        }
    }

    pub fn worktree_remove(&self, app_id: i64, path: &str, force: bool) -> Result<OkResult> {
        let dir = self.app_project_dir(app_id)?;
        // Drop the shared links first so deleting the worktree cannot reach
        // into the app's own copies through them.
        if let Ok((app_dir, root)) = worktree_app_dir(&dir, path) {
            let mut links = self.b.links(app_id)?;
            // The worktree's own list too: it may link paths the app's does not.
            if let Some(own) = worktree_links_override(&root) {
                links.extend(own);
            }
            unlink_worktree(&app_dir, &links)
                .map_err(|e| Error::failed(format!("removing shared links: {e}")))?;
        }
        git_worktree_remove(&dir, path, force)?;
        self.changed_git(app_id);
        Ok(ok())
    }

    pub fn worktree_prune(&self, app_id: i64) -> Result<GitOutput> {
        let dir = self.app_project_dir(app_id)?;
        let out = git_worktree_prune(&dir)?;
        self.changed_git(app_id);
        Ok(GitOutput { output: out })
    }

    /// Runs the app's configuration `kind` inside the worktree at `path`, with
    /// config set `config_set_id` (0: the app's active set). The daemon starts
    /// it: it is the app's one runner session.
    pub fn worktree_start(
        &self,
        app_id: i64,
        path: &str,
        kind: &str,
        config_set_id: i64,
    ) -> Result<StatusEvent> {
        check_config_kind(kind)?;
        let dir = self.app_project_dir(app_id)?;
        let (app_dir, root) = worktree_app_dir(&dir, path)?;
        if kind == t::KIND_SETUP && !same_dir(&app_dir, &dir) {
            // Setup links the shared paths first, so e.g. an install reuses them.
            let states = self.link_worktree(app_id, &dir, &app_dir, &root)?;
            let failed: Vec<String> = states
                .iter()
                .filter(|s| s.state == LINK_FAILED)
                .map(|s| format!("{}: {}", s.path, s.message))
                .collect();
            if !failed.is_empty() {
                return Err(Error::failed(format!(
                    "could not link shared paths, setup not started:\n{}",
                    failed.join("\n")
                )));
            }
        }
        self.b
            .start_in(app_id, kind, &app_dir, &root, config_set_id)
    }

    fn link_worktree(
        &self,
        app_id: i64,
        dir: &str,
        app_dir: &str,
        root: &str,
    ) -> Result<Vec<WorktreeLinkState>> {
        let links = self.worktree_link_paths(app_id, root)?;
        Ok(link_worktree(dir, app_dir, root, &links))
    }

    /// The shared paths of the worktree at `root`: its own list if it was
    /// given one when added, otherwise the app's.
    fn worktree_link_paths(&self, app_id: i64, root: &str) -> Result<Vec<String>> {
        match worktree_links_override(root) {
            Some(own) => Ok(own),
            None => self.b.links(app_id),
        }
    }

    /// Reports each shared path in the worktree at `path`; with `create` it
    /// first links the ones that are missing there. Existing files and folders
    /// are never replaced.
    pub fn worktree_links(
        &self,
        app_id: i64,
        path: &str,
        create: bool,
    ) -> Result<Vec<WorktreeLinkState>> {
        let dir = self.app_project_dir(app_id)?;
        let (app_dir, root) = worktree_app_dir(&dir, path)?;
        if same_dir(&app_dir, &dir) {
            return Err(Error::failed(
                "this is the app's own folder: its worktrees link to it",
            ));
        }
        if create {
            let states = self.link_worktree(app_id, &dir, &app_dir, &root)?;
            self.changed_git(app_id);
            return Ok(states);
        }
        let links = self.worktree_link_paths(app_id, &root)?;
        Ok(worktree_link_states(&dir, &app_dir, &links))
    }

    /// The app's folder inside the worktree at `path`.
    fn worktree_app_dir_of(&self, app_id: i64, path: &str) -> Result<String> {
        let dir = self.app_project_dir(app_id)?;
        Ok(worktree_app_dir(&dir, path)?.0)
    }

    /// Opens the app's folder inside the worktree at `path`.
    pub fn worktree_open_folder(&self, app_id: i64, path: &str) -> Result<OkResult> {
        let app_dir = self.worktree_app_dir_of(app_id, path)?;
        wm_native::open_folder(&app_dir).map_err(|e| Error::failed(e.to_string()))?;
        Ok(ok())
    }

    /// Opens the app's folder inside the worktree at `path` in an editor.
    pub fn worktree_open_in_editor(
        &self,
        app_id: i64,
        path: &str,
        editor: &str,
    ) -> Result<OkResult> {
        let app_dir = self.worktree_app_dir_of(app_id, path)?;
        wm_native::open_in_editor(editor, &app_dir).map_err(|e| Error::failed(e.to_string()))?;
        Ok(ok())
    }

    /// The uncommitted changes of the worktree at `path` (against HEAD).
    pub fn worktree_diff(&self, app_id: i64, path: &str) -> Result<GitDiff> {
        let dir = self.app_project_dir(app_id)?;
        let wts = git_worktrees(&dir)?;
        let Some(w) = wts.iter().find(|w| same_path(&w.path, path)) else {
            return Err(Error::failed(format!("no worktree at {path}")));
        };
        if w.bare || w.prunable {
            return Err(Error::failed(format!(
                "worktree {} has no checked-out folder",
                w.path
            )));
        }
        diff::working_diff(Path::new(&w.path))
    }

    /// What local branch `name` changed since it diverged from the app's own
    /// HEAD (`git diff HEAD...name`).
    pub fn branch_diff(&self, app_id: i64, name: &str) -> Result<GitDiff> {
        let dir = self.app_project_dir(app_id)?;
        diff::branch_diff(Path::new(&dir), name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::init_repo;
    use std::sync::Mutex;

    struct Fake {
        project: String,
        running: bool,
        links: Vec<String>,
        changes: Mutex<Vec<(String, Vec<i64>)>>,
        started: Mutex<Vec<(String, String, String)>>,
    }

    impl Fake {
        fn new(project: &str) -> Arc<Self> {
            Arc::new(Self {
                project: project.to_string(),
                running: false,
                links: vec![],
                changes: Mutex::new(vec![]),
                started: Mutex::new(vec![]),
            })
        }
    }

    impl Backend for Fake {
        fn app(&self, app_id: i64) -> Result<App> {
            Ok(App {
                id: app_id,
                project_path: self.project.clone(),
                ..Default::default()
            })
        }
        fn running(&self, _: i64) -> bool {
            self.running
        }
        fn links(&self, _: i64) -> Result<Vec<String>> {
            Ok(self.links.clone())
        }
        fn start_in(&self, _: i64, kind: &str, dir: &str, wt: &str, _: i64) -> Result<StatusEvent> {
            self.started
                .lock()
                .unwrap()
                .push((kind.into(), dir.into(), wt.into()));
            Ok(StatusEvent::default())
        }
        fn changed(&self, entity: &str, ids: &[i64]) {
            self.changes
                .lock()
                .unwrap()
                .push((entity.to_string(), ids.to_vec()));
        }
    }

    #[test]
    fn writes_are_announced_and_own_worktrees_protected() {
        let Some(repo) = init_repo() else { return };
        let fake = Fake::new(repo.dir());
        let g = Git::new(fake.clone());
        g.branch_create(7, "feat/q", "").unwrap();
        assert_eq!(
            fake.changes.lock().unwrap().last().unwrap(),
            &("git".to_string(), vec![7])
        );
        let res = g
            .worktree_add(
                7,
                &GitWorktreeAddInput {
                    branch: "feat/q".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        let info = g.info(7).unwrap();
        assert_eq!(info.worktrees.len(), 2);
        // The main worktree is also the app's own: never removable.
        let err = g.worktree_remove(7, repo.dir(), true).unwrap_err();
        assert!(err.message.contains("main worktree"), "{err}");
        g.worktree_remove(7, &res.path, false).unwrap();
        assert_eq!(g.info(7).unwrap().worktrees.len(), 1);
    }

    #[test]
    fn app_own_worktree_cannot_be_removed() {
        let Some(repo) = init_repo() else { return };
        let g0 = Git::new(Fake::new(repo.dir()));
        let wt = g0
            .worktree_add(
                1,
                &GitWorktreeAddInput {
                    branch: "other".into(),
                    new_branch: true,
                    ..Default::default()
                },
            )
            .unwrap()
            .path;
        // An app whose project path is the linked worktree: its worktree is
        // "current", the main one is main; neither can go.
        let g = Git::new(Fake::new(&wt));
        let err = g.worktree_remove(1, &wt, true).unwrap_err();
        assert!(err.message.contains("own worktree"), "{err}");
        let err = g.worktree_remove(1, repo.dir(), true).unwrap_err();
        assert!(err.message.contains("main worktree"), "{err}");
    }

    #[test]
    fn running_app_blocks_checkout_and_pull() {
        let Some(repo) = init_repo() else { return };
        let fake = Arc::new(Fake {
            project: repo.dir().to_string(),
            running: true,
            links: vec![],
            changes: Mutex::new(vec![]),
            started: Mutex::new(vec![]),
        });
        let g = Git::new(fake.clone());
        assert_eq!(
            g.branch_checkout(1, "main").unwrap_err().kind,
            wm_api::Kind::Conflict
        );
        assert_eq!(
            g.branch_pull(1, "main").unwrap_err().kind,
            wm_api::Kind::Conflict
        );
        assert!(fake.changes.lock().unwrap().is_empty());
    }

    #[test]
    fn worktree_start_asks_the_daemon_and_links_for_setup() {
        let Some(repo) = init_repo() else { return };
        std::fs::write(Path::new(repo.dir()).join(".env"), "A=1").unwrap();
        let fake = Arc::new(Fake {
            project: repo.dir().to_string(),
            running: false,
            links: vec![".env".into()],
            changes: Mutex::new(vec![]),
            started: Mutex::new(vec![]),
        });
        let g = Git::new(fake.clone());
        let wt = g
            .worktree_add(
                1,
                &GitWorktreeAddInput {
                    branch: "w".into(),
                    new_branch: true,
                    ..Default::default()
                },
            )
            .unwrap()
            .path;
        assert!(g.worktree_start(1, &wt, "", 0).is_err());
        g.worktree_start(1, &wt, "setup", 0).unwrap();
        let started = fake.started.lock().unwrap().clone();
        assert_eq!(started.len(), 1);
        assert_eq!(started[0].0, "setup");
        assert!(same_path(&started[0].2, &wt));
        let states = g.worktree_links(1, &wt, false).unwrap();
        assert_eq!(states[0].state, LINK_LINKED, "{states:?}");
        assert!(g.worktree_links(1, repo.dir(), false).is_err());
    }
}
