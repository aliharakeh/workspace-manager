//! The worktree support methods (port of the links part of `worktree()` in
//! `handlers/runner.go`). Both are GUI-only; `runner.startIn` is registered
//! with the runner handlers.

use wm_api::methods as m;

use super::Registry;
use crate::args;

#[derive(Default, serde::Deserialize)]
#[serde(default)]
struct SaveArgs {
    #[serde(rename = "appID")]
    app_id: i64,
    #[serde(deserialize_with = "wm_api::null_vec")]
    paths: Vec<String>,
}

args!(GetArgs {
    app_id: i64 = "appID"
});

impl Registry<'_> {
    pub(crate) fn worktree(&self) {
        self.sync(m::WORKTREE_LINKS_GET, |o, _, a: GetArgs| {
            o.worktree_links_get(a.app_id)
        });
        self.sync(m::WORKTREE_LINKS_SAVE, |o, _, a: SaveArgs| {
            o.worktree_links_save(a.app_id, &a.paths)
        });
    }
}
