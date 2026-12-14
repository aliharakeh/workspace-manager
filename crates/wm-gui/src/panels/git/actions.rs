//! What the panel's buttons do (the handlers of `use-git-panel.ts`). Each one
//! calls `api.git()`, reports the outcome in a toast and/or the "Last git
//! output" box, and reloads, exactly as the React handlers do.

use std::rc::Rc;

use gpui::{App, Context, Window};
use wm_api::types::{GitLocalBranch, GitPullResult, GitWorktree};

use super::GitPanel;
use super::dialogs;
use super::model::{self, Level};
use super::widgets::toast;

/// Called when the work behind a dialog's button finished: `true` closes the
/// dialog, `false` leaves it open (the operation failed).
pub type Done = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// What a confirmed bulk delete removes.
pub struct BulkJob {
    /// The worktrees to remove; empty means the branches are the target.
    pub worktrees: Vec<GitWorktree>,
    pub branches: Vec<GitLocalBranch>,
    pub force: bool,
    /// Also delete the local branches of the removed worktrees.
    pub with_branches: bool,
}

impl GitPanel {
    pub(super) fn set_output(&mut self, output: impl Into<String>, cx: &mut Context<Self>) {
        self.output = Some(output.into());
        cx.notify();
    }

    /// Shows the outcome of linking shared paths in the output box and a toast
    /// (`reportLinkStates`).
    pub(super) fn report_link_states(
        &mut self,
        states: &[wm_api::types::WorktreeLinkState],
        cx: &mut Context<Self>,
    ) {
        self.output = Some(model::format_link_states(states));
        let (level, message) = model::link_summary(states);
        toast(self.stores(), level, &message, cx);
        cx.notify();
    }

    pub(super) fn handle_fetch(&mut self, cx: &mut Context<Self>) {
        self.fetching = true;
        cx.notify();
        let api = self.stores().api.clone();
        let app_id = self.app_id();
        cx.spawn(async move |this, cx| {
            let res = api.git().fetch_all(app_id).await;
            let _ = this.update(cx, |this, cx| {
                this.fetching = false;
                match res {
                    Ok(r) => {
                        this.output = Some(r.output);
                        this.stores().toast_success("Fetched all remotes", cx);
                        this.reload(true, cx);
                    }
                    Err(e) => {
                        this.output = Some(if e.message.is_empty() {
                            "Fetch failed".into()
                        } else {
                            e.message
                        });
                        this.stores().toast_error("Fetch failed", "", cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn handle_prune(&mut self, cx: &mut Context<Self>) {
        self.pruning = true;
        self.begin_write();
        cx.notify();
        let api = self.stores().api.clone();
        let app_id = self.app_id();
        cx.spawn(async move |this, cx| {
            let res = api.git().worktree_prune(app_id).await;
            let _ = this.update(cx, |this, cx| {
                this.pruning = false;
                this.end_write(res.is_ok().into(), cx);
                match res {
                    Ok(r) => {
                        this.output = Some(r.output);
                        this.stores().toast_success("Pruned worktrees", cx);
                        this.reload(true, cx);
                    }
                    Err(e) => {
                        this.output = Some(if e.message.is_empty() {
                            "Prune failed".into()
                        } else {
                            e.message
                        });
                        this.stores().toast_error("Prune failed", "", cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Runs configuration `kind` in worktree `w` (`handleStart`).
    pub(super) fn handle_start(
        &mut self,
        w: GitWorktree,
        kind: String,
        label: String,
        cx: &mut Context<Self>,
    ) {
        self.starting = true;
        cx.notify();
        let api = self.stores().api.clone();
        let app_id = self.app_id();
        cx.spawn(async move |this, cx| {
            let res = api.git().worktree_start(app_id, &w.path, &kind, 0).await;
            let _ = this.update(cx, |this, cx| {
                this.starting = false;
                match res {
                    Ok(status) => {
                        let active = this.ctx.app(cx).and_then(|a| a.active_config_set_id);
                        this.stores()
                            .runner
                            .update(cx, |r, cx| r.on_status(status, cx));
                        let set = this
                            .set_name(active)
                            .unwrap_or_else(|| "the active set".into());
                        this.stores().toast_success(
                            format!(
                                "{label} started in {} with {set}",
                                model::worktree_label(&w)
                            ),
                            cx,
                        );
                    }
                    Err(e) => this.stores().toast_error(
                        &e.message,
                        &format!("Failed to start {kind}"),
                        cx,
                    ),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Links the shared paths into worktree `w` (`handleLink`).
    pub(super) fn handle_link(&mut self, w: GitWorktree, cx: &mut Context<Self>) {
        self.linking = true;
        cx.notify();
        let api = self.stores().api.clone();
        let app_id = self.app_id();
        cx.spawn(async move |this, cx| {
            let res = api.git().worktree_links(app_id, &w.path, true).await;
            let _ = this.update(cx, |this, cx| {
                this.linking = false;
                match res {
                    Ok(states) => this.report_link_states(&states, cx),
                    Err(e) => this.stores().toast_error(&e.message, "Failed to link", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn handle_stop(&mut self, cx: &mut Context<Self>) {
        self.starting = true;
        cx.notify();
        let api = self.stores().api.clone();
        let app_id = self.app_id();
        cx.spawn(async move |this, cx| {
            let res = api.runner().stop(app_id).await;
            let _ = this.update(cx, |this, cx| {
                this.starting = false;
                match res {
                    Ok(status) => this
                        .stores()
                        .runner
                        .update(cx, |r, cx| r.on_status(status, cx)),
                    Err(e) => this.stores().toast_error(&e.message, "Failed to stop", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn handle_checkout(&mut self, b: GitLocalBranch, cx: &mut Context<Self>) {
        self.checking_out = true;
        self.begin_write();
        cx.notify();
        let api = self.stores().api.clone();
        let app_id = self.app_id();
        cx.spawn(async move |this, cx| {
            let res = api.git().branch_checkout(app_id, &b.name).await;
            let _ = this.update(cx, |this, cx| {
                this.checking_out = false;
                this.end_write(res.is_ok().into(), cx);
                match res {
                    Ok(_) => {
                        this.stores()
                            .toast_success(format!("Switched to {}", b.name), cx);
                        this.reload(true, cx);
                    }
                    Err(e) => {
                        this.output = Some(if e.message.is_empty() {
                            "Checkout failed".into()
                        } else {
                            e.message
                        });
                        this.stores()
                            .toast_error("Checkout failed, see the output", "", cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Pushes (or publishes) branch `b`; a rejected push offers a force
    /// (`handlePush`). `done` belongs to the force dialog, when it is open.
    pub(super) fn handle_push(
        &mut self,
        b: GitLocalBranch,
        force: bool,
        done: Option<Done>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pushing = Some(b.name.clone());
        self.begin_write();
        cx.notify();
        let api = self.stores().api.clone();
        let app_id = self.app_id();
        cx.spawn_in(window, async move |this, cx| {
            let res = api.git().branch_push(app_id, &b.name, force).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.pushing = None;
                this.end_write(res.is_ok().into(), cx);
                match res {
                    Ok(r) => {
                        this.output = Some(r.output);
                        let verb = if !b.upstream.is_empty() && !b.gone {
                            "Pushed"
                        } else {
                            "Published"
                        };
                        this.stores()
                            .toast_success(format!("{verb} {}", b.name), cx);
                        if let Some(done) = &done {
                            done(true, window, cx);
                        }
                        this.reload(true, cx);
                    }
                    Err(e) => {
                        let msg = if e.message.is_empty() {
                            "Push failed".to_string()
                        } else {
                            e.message
                        };
                        this.output = Some(msg.clone());
                        // A non-fast-forward push is the one failure a force can fix.
                        if !force && model::is_push_rejected(&msg) {
                            this.stores().toast_error(
                                &format!("Push of {} was rejected", b.name),
                                "",
                                cx,
                            );
                            dialogs::open_push_rejected(this, b.clone(), window, cx);
                        } else {
                            this.stores()
                                .toast_error("Push failed, see the output", "", cx);
                            if let Some(done) = &done {
                                done(false, window, cx);
                            }
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn handle_pull(
        &mut self,
        b: GitLocalBranch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pulling = Some(b.name.clone());
        self.begin_write();
        cx.notify();
        let api = self.stores().api.clone();
        let app_id = self.app_id();
        cx.spawn_in(window, async move |this, cx| {
            let res = api.git().branch_pull(app_id, &b.name).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.pulling = None;
                this.end_write(res.is_ok().into(), cx);
                match res {
                    Ok(r) => this.pull_finished(&b, r, window, cx),
                    Err(e) => {
                        this.output = Some(if e.message.is_empty() {
                            "Pull failed".into()
                        } else {
                            e.message
                        });
                        this.stores()
                            .toast_error("Pull failed, see the output", "", cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn pull_finished(
        &mut self,
        b: &GitLocalBranch,
        res: GitPullResult,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.output = Some(res.output.clone());
        if res.conflicts.is_empty() {
            self.stores()
                .toast_success(format!("Pulled {} into {}", b.upstream, b.name), cx);
        } else {
            toast(
                self.stores(),
                Level::Warning,
                &model::conflicts_message(&b.name, res.conflicts.len()),
                cx,
            );
            dialogs::open_conflicts(self, res, window, cx);
        }
        self.reload(true, cx);
    }

    /// The confirmed removal of one worktree (`handleConfirmRemove`).
    pub(super) fn confirm_remove(
        &mut self,
        w: GitWorktree,
        force: bool,
        done: Done,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.removing = true;
        self.begin_write();
        cx.notify();
        let api = self.stores().api.clone();
        let app_id = self.app_id();
        cx.spawn_in(window, async move |this, cx| {
            let res = api.git().worktree_remove(app_id, &w.path, force).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.removing = false;
                this.end_write(res.is_ok().into(), cx);
                match res {
                    Ok(_) => {
                        this.stores().toast_success("Worktree removed", cx);
                        done(true, window, cx);
                        this.reload(true, cx);
                    }
                    Err(e) => {
                        this.stores()
                            .toast_error(&e.message, "Failed to remove", cx);
                        done(false, window, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The confirmed deletion of one local branch (`handleConfirmDeleteBranch`).
    pub(super) fn confirm_delete_branch(
        &mut self,
        b: GitLocalBranch,
        force: bool,
        done: Done,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.deleting = true;
        self.begin_write();
        cx.notify();
        let api = self.stores().api.clone();
        let app_id = self.app_id();
        cx.spawn_in(window, async move |this, cx| {
            let res = api.git().branch_delete(app_id, &b.name, force).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.deleting = false;
                this.end_write(res.is_ok().into(), cx);
                match res {
                    Ok(_) => {
                        this.stores()
                            .toast_success(format!("Branch {} deleted", b.name), cx);
                        done(true, window, cx);
                        this.reload(true, cx);
                    }
                    Err(e) => {
                        this.output = Some(if e.message.is_empty() {
                            "Failed to delete branch".into()
                        } else {
                            e.message
                        });
                        this.stores().toast_error(
                            "Failed to delete branch, see the output",
                            "",
                            cx,
                        );
                        done(false, window, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The confirmed bulk delete of the selected worktrees or branches
    /// (`handleBulkConfirm`). Failures are collected, not fatal.
    pub(super) fn confirm_bulk(
        &mut self,
        job: BulkJob,
        done: Done,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let BulkJob {
            worktrees,
            branches,
            force,
            with_branches,
        } = job;
        self.bulk_busy = true;
        // One write for the whole job: its announcements are absorbed and it
        // reloads once at the end.
        self.begin_write();
        cx.notify();
        let api = self.stores().api.clone();
        let app_id = self.app_id();
        let worktree_mode = !worktrees.is_empty();
        cx.spawn_in(window, async move |this, cx| {
            let mut out = model::BulkOutcome::default();
            // Each successful removal or deletion announces itself once.
            let mut announced: u32 = 0;
            if worktree_mode {
                for w in &worktrees {
                    match api.git().worktree_remove(app_id, &w.path, force).await {
                        Ok(_) => {
                            out.ok += 1;
                            announced += 1;
                        }
                        Err(e) => {
                            out.failed.push(format!(
                                "{}: {}",
                                model::worktree_label(w),
                                failed_text(&e.message)
                            ));
                            continue;
                        }
                    }
                    if with_branches && !w.branch.is_empty() {
                        match api.git().branch_delete(app_id, &w.branch, force).await {
                            Ok(_) => announced += 1,
                            Err(e) => out.failed.push(format!(
                                "branch {}: {}",
                                w.branch,
                                failed_text(&e.message)
                            )),
                        }
                    }
                }
            } else {
                for b in &branches {
                    match api.git().branch_delete(app_id, &b.name, force).await {
                        Ok(_) => {
                            out.ok += 1;
                            announced += 1;
                        }
                        Err(e) => {
                            out.failed
                                .push(format!("{}: {}", b.name, failed_text(&e.message)))
                        }
                    }
                }
            }
            let noun = if worktree_mode { "worktree" } else { "branch" };
            let _ = this.update_in(cx, |this, window, cx| {
                this.end_write(announced, cx);
                if out.ok > 0 {
                    this.stores()
                        .toast_success(model::bulk_deleted_message(out.ok, noun), cx);
                }
                if !out.failed.is_empty() {
                    let n = out.failed.len();
                    this.output = Some(out.failed.join("\n"));
                    this.stores()
                        .toast_error(&format!("{n} failed, see the output"), "", cx);
                }
                this.sel_worktrees.clear();
                this.sel_branches.clear();
                this.bulk_busy = false;
                done(true, window, cx);
                this.reload(true, cx);
                cx.notify();
            });
        })
        .detach();
    }
}

fn failed_text(message: &str) -> &str {
    if message.is_empty() {
        "failed"
    } else {
        message
    }
}
