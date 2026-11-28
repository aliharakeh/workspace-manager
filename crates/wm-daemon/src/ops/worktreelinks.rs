//! Shared worktree paths (port of `worktreelinks.go`).

use wm_api::util::worktreelinks::normalize_worktree_links;
use wm_api::{Error, Result};

use super::Ops;

impl Ops {
    /// The app's shared worktree paths: files and folders, relative to the app
    /// folder, that its worktrees link to instead of copying.
    pub fn worktree_links_get(&self, app_id: i64) -> Result<Vec<String>> {
        Ok(self.db.with(|q| q.list_worktree_links_t(app_id))?)
    }

    /// Replaces the app's shared worktree paths and returns them cleaned up.
    pub fn worktree_links_save(&self, app_id: i64, paths: &[String]) -> Result<Vec<String>> {
        let clean = normalize_worktree_links(paths).map_err(Error::failed)?;
        self.db.with(|q| q.set_worktree_links_t(app_id, &clean))?;
        self.changed("worktreeLinks", &[app_id]);
        Ok(clean)
    }
}
