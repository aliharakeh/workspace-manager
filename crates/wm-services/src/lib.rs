//! The daemon's services (port of `daemon/services`): the runner (PTY
//! sessions, ready-URL and idle detection, diagnostics, template apply and
//! restore), templates, the blueprint runner, dynamic env providers and the
//! notification settings.
//!
//! Everything here is **blocking**: database access is synchronous and the
//! runners wait on processes and file system calls. Async handlers must call
//! it from `tokio::task::spawn_blocking`. The long-running calls are
//! [`BlueprintRunner::run`] (until the blueprint finishes),
//! [`EnvProviders::run`] (until the script ends) and [`Runner::stop`] /
//! [`Runner::reload`] (they kill the process tree and restore templates,
//! typically well under a second). Everything else returns promptly, and
//! `Runner::start*` only prepares the session: the commands run on threads of
//! the runner.
//!
//! Callbacks (`broadcast`, `notify`, `emit`) run on those threads, outside the
//! runner's locks; they must not block for long.

mod blueprints;
mod diagnostics;
mod envprovider;
mod notifier;
mod readyurl;
mod runner;
mod signal;
mod templates;
mod terminal;

#[cfg(test)]
mod templates_golden;
#[cfg(test)]
mod testutil;

pub use blueprints::{
    BlueprintRunner, CANCELLED_MESSAGE, EmitFn, is_cancelled, render_blueprint_command,
    validate_folder_name,
};
pub use envprovider::EnvProviders;
pub use notifier::*;
pub use readyurl::{
    ReadyUrlMatch, compile_js_regexp, invalidate_ready_url_patterns_cache, match_ready_url,
    validate_ready_url_pattern,
};
pub use runner::{Broadcast, NotifyFn, Runner, RunnerEvent};
pub use signal::Signal;
pub use templates::{apply_templates, render_handlebars, render_template, restore_templates};

use wm_db::{Db, Q};

/// Runs a database closure and converts its error to the typed API error
/// (kind `failed` unless the error is already typed), as `api.KindOf` does for
/// plain Go errors.
pub(crate) fn db_call<T>(db: &Db, f: impl FnOnce(&Q<'_>) -> wm_db::Result<T>) -> wm_api::Result<T> {
    db.with(f).map_err(Into::into)
}
