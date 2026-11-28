//! Git and worktrees for the desktop app (port of `gui/git`).
//!
//! Like the Go GUI, everything shells out to the `git` executable through
//! `wm_native::run`. The operations that need the daemon (the app's folder,
//! whether it runs, the shared paths, starting a run in a worktree) read it
//! through a [`Backend`], so this crate never talks to the daemon itself.
//!
//! * [`git`]: the git plumbing (worktrees, branches, push, pull, add, remove).
//! * [`links`]: shared worktree paths (links back to the app's folder).
//! * [`ops`]: the Git panel's operations over a [`Backend`].
//! * [`diff`]: changed files and a parsed unified diff, for the diff view.
//! * [`paths`]: path helpers shared by the modules above.

pub mod diff;
pub mod git;
pub mod links;
pub mod ops;
pub mod paths;

pub use git::*;
pub use links::*;
pub use ops::{Backend, Git};
pub use paths::same_path;

#[cfg(test)]
mod git_tests;
#[cfg(test)]
pub(crate) mod testutil;
