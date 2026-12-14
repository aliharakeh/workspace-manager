//! Git panel (`git-panel.tsx`, `git/*`): worktrees, local branches, shared
//! files, merge conflicts, bulk delete, the branch date filter, and a diff
//! view (new in the Rust app).
//!
//! The git work runs in this process through the `wm-git` crate
//! (`api.git()`); what it needs from the daemon (the app, whether it runs,
//! the shared paths, starting a run in a worktree) goes through the daemon API.
//! Writes are announced as `dataChanged { entity: "git" }` through
//! [`crate::api::git::install_announcer`], so every panel refreshes the way it
//! does when another client writes.
//!
//! * `model.rs`: the decisions (what a row offers, filters, messages).
//! * `actions.rs`: the operations a button runs.
//! * `worktrees.rs`, `branches.rs`: the two sections.
//! * `dialogs.rs`, `diff_view.rs`: the dialogs.

mod actions;
mod branches;
mod dialogs;
mod diff_view;
pub mod model;
mod widgets;
mod worktrees;

#[cfg(test)]
mod tests;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyView, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, Window, div, px,
};
use wm_api::types::{ConfigSet, GitInfo};

use super::{PanelCtx, PanelDef, Placement};
use crate::route::AppTab;
use crate::state::{AppStoreEvent, Stores};
use crate::ui::inputs::{DatePickerEvent, DatePickerState, TimePrecision};
use crate::ui::prelude::*;

use model::DateRange;

pub static PANEL: PanelDef = PanelDef {
    id: "git",
    title: "Git",
    icon: IconName::GitBranch,
    placement: Placement::AppTab(AppTab::Git),
    build,
};

fn build(ctx: &PanelCtx, window: &mut Window, cx: &mut App) -> AnyView {
    let ctx = ctx.clone();
    cx.new(|cx| GitPanel::new(ctx, window, cx)).into()
}

/// The panel's state (`useGitPanel`).
pub struct GitPanel {
    ctx: PanelCtx,
    info: Option<GitInfo>,
    sets: Vec<ConfigSet>,
    /// The app's shared worktree paths.
    links: Vec<String>,
    loading: bool,
    fetching: bool,
    pruning: bool,
    linking: bool,
    starting: bool,
    checking_out: bool,
    /// The branch being pulled / pushed.
    pulling: Option<String>,
    pushing: Option<String>,
    removing: bool,
    deleting: bool,
    bulk_busy: bool,
    /// "Last git output".
    output: Option<String>,
    /// Bulk selection: worktree paths and branch names.
    sel_worktrees: Vec<String>,
    sel_branches: Vec<String>,
    range: DateRange,
    date: Entity<DatePickerState>,
    /// Bumped per load, so a slow answer never overwrites a newer one.
    load_seq: u64,
    /// A load is running; `reload_pending` asks for one more after it.
    in_flight: bool,
    reload_pending: bool,
    /// Git writes of this panel in flight. Their own `git` announcements
    /// are absorbed: the write reloads once when it ends.
    own_writes: u32,
    /// Announcements absorbed while writes ran.
    absorbed: u32,
    /// Announcements of finished writes still to come (they may arrive after
    /// the write's answer), skipped when they do.
    echoes: u32,
    /// Whether the Git tab of this app was showing at the last route change;
    /// coming back to it reloads everything.
    shown: bool,
    _subs: Vec<Subscription>,
}

impl GitPanel {
    fn new(ctx: PanelCtx, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let app_id = ctx.app_id();
        let stores = ctx.stores.clone();
        stores
            .runner
            .update(cx, |r, cx| r.ensure_run_configs(app_id, cx));

        let date =
            cx.new(|cx| DatePickerState::range(window, cx).time_precision(TimePrecision::Minute));
        let mut subs = vec![
            cx.observe(&stores.runner, |_, _, cx| cx.notify()),
            cx.observe(&stores.apps, |_, _, cx| cx.notify()),
            // Returning to the Git tab (after another tab) reloads its data.
            cx.observe(&stores.nav, |this: &mut Self, _, cx| {
                let shown = this.is_shown(cx);
                if shown && !this.shown {
                    // Changes while hidden were skipped (see `reload`).
                    this.echoes = 0;
                    this.reload(false, cx);
                }
                this.shown = shown;
            }),
            // Another client wrote this app's data: reload it (`dataEpoch`).
            cx.subscribe(&stores.apps, |this, _, ev: &AppStoreEvent, cx| {
                if let AppStoreEvent::AppDataChanged { entity } = ev {
                    this.on_app_data(entity, cx);
                }
            }),
            cx.subscribe(&date, |this, _, ev: &DatePickerEvent, cx| {
                let DatePickerEvent::Change(value) = ev;
                this.range = diff_range(value);
                cx.notify();
            }),
        ];
        subs.push(Self::listen_for_git_writes(&stores, cx));

        let mut panel = Self {
            ctx,
            info: None,
            sets: Vec::new(),
            links: Vec::new(),
            loading: false,
            fetching: false,
            pruning: false,
            linking: false,
            starting: false,
            checking_out: false,
            pulling: None,
            pushing: None,
            removing: false,
            deleting: false,
            bulk_busy: false,
            output: None,
            sel_worktrees: Vec::new(),
            sel_branches: Vec::new(),
            range: DateRange::default(),
            date,
            load_seq: 0,
            in_flight: false,
            reload_pending: false,
            own_writes: 0,
            absorbed: 0,
            echoes: 0,
            shown: true,
            _subs: subs,
        };
        panel.start_load(cx);
        panel
    }

    /// The data this panel shows comes from these entities' writes (git,
    /// shared paths, config sets, the app's folder).
    fn affects_panel(entity: &str) -> bool {
        matches!(entity, "git" | "worktreeLinks" | "configSet" | "app")
    }

    /// Another writer changed this app's data.
    fn on_app_data(&mut self, entity: &str, cx: &mut Context<Self>) {
        if !Self::affects_panel(entity) {
            return;
        }
        if entity == "git" {
            if self.own_writes > 0 {
                self.absorbed += 1;
                return;
            }
            if self.echoes > 0 {
                self.echoes -= 1;
                return;
            }
        }
        self.reload(false, cx);
    }

    /// A git write of this panel starts (see [`end_write`](Self::end_write)).
    pub(super) fn begin_write(&mut self) {
        self.own_writes += 1;
    }

    /// A git write ends; `announced` is how many `git` announcements it made
    /// (one per successful write). A successful caller reloads; announcements
    /// absorbed beyond the writes' own (another write) reload here.
    pub(super) fn end_write(&mut self, announced: u32, cx: &mut Context<Self>) {
        self.own_writes = self.own_writes.saturating_sub(1);
        let seen = self.absorbed.min(announced);
        self.absorbed -= seen;
        self.echoes += announced - seen;
        if self.own_writes == 0 && self.absorbed > 0 {
            self.absorbed = 0;
            self.reload(false, cx);
        }
    }

    /// `gitBackend.Changed`: git writes made in this process reach the stores
    /// as `dataChanged` events, like any other writer's.
    fn listen_for_git_writes(stores: &Stores, cx: &mut Context<Self>) -> Subscription {
        use futures::StreamExt as _;
        let mut rx = crate::api::install_git_announcer();
        let stores = stores.clone();
        let task = cx.spawn(async move |_, cx| {
            while let Some(changed) = rx.next().await {
                let stores = stores.clone();
                cx.update(|cx| {
                    stores.dispatch(
                        vec![crate::link::LinkEvent::Daemon(
                            crate::link::UiEvent::DataChanged(changed),
                        )],
                        cx,
                    )
                });
            }
        });
        Subscription::new(move || drop(task))
    }

    /// Whether the route shows this app's Git tab.
    fn is_shown(&self, cx: &App) -> bool {
        let route = self.stores().route(cx);
        route.app_id == Some(self.app_id()) && route.tab_or_default() == AppTab::Git
    }

    fn stores(&self) -> &Stores {
        &self.ctx.stores
    }

    fn app_id(&self) -> i64 {
        self.ctx.app_id()
    }

    /// Loads git, config sets and shared paths. `show` also raises the
    /// "loading" flag (the Refresh button).
    ///
    /// Reloads coalesce: while one runs, any number of requests make one more
    /// once it ends. A background reload (`show` false) of a hidden panel is
    /// skipped: showing the tab again reloads.
    fn reload(&mut self, show: bool, cx: &mut Context<Self>) {
        if show {
            self.loading = true;
            cx.notify();
        } else if !self.is_shown(cx) {
            return;
        }
        if self.in_flight {
            self.reload_pending = true;
            return;
        }
        self.start_load(cx);
    }

    /// Starts one load now.
    fn start_load(&mut self, cx: &mut Context<Self>) {
        let api = self.stores().api.clone();
        let app_id = self.app_id();
        self.load_seq += 1;
        let seq = self.load_seq;
        self.in_flight = true;
        cx.spawn(async move |this, cx| {
            let (git, config_sets) = (api.git(), api.config_sets());
            let (info, sets, links) = futures::join!(
                git.info(app_id),
                config_sets.list(app_id),
                git.links_get(app_id),
            );
            let _ = this.update(cx, |this, cx| {
                if seq != this.load_seq {
                    return;
                }
                this.in_flight = false;
                if std::mem::take(&mut this.reload_pending) {
                    // Something changed during the load: its answer may be
                    // stale, so load again (keeping `loading` up).
                    this.start_load(cx);
                    return;
                }
                this.loading = false;
                match (info, sets, links) {
                    (Ok(info), Ok(sets), Ok(links)) => {
                        // Selections of rows that are gone are dropped.
                        this.sel_worktrees
                            .retain(|p| info.worktrees.iter().any(|w| &w.path == p));
                        this.sel_branches
                            .retain(|n| info.local_branches.iter().any(|b| &b.name == n));
                        this.info = Some(info);
                        this.sets = sets;
                        this.links = links;
                    }
                    (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => {
                        this.stores()
                            .toast_error(&e.message, "Failed to read git", cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The config set's name (`setName`).
    fn set_name(&self, id: Option<i64>) -> Option<String> {
        let id = id?;
        self.sets
            .iter()
            .find(|s| s.id == id)
            .map(|s| s.name.clone())
    }

    fn running(&self, cx: &App) -> bool {
        self.stores()
            .runner
            .read(cx)
            .status_of(self.app_id())
            .is_some_and(|s| s.running)
    }
}

/// The branch filter's range from the picker's value, in the local zone.
fn diff_range(value: &crate::ui::inputs::DateTime) -> DateRange {
    model::range_from_civil(value.start(), value.end(), &jiff::tz::TimeZone::system())
}
impl Render for GitPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        if let Some(info) = &self.info
            && !info.is_repo
        {
            return div()
                .p_4()
                .child(empty_state(
                    Some(IconName::FolderGit2),
                    "Not a git repository",
                    Some("The project path is not inside a git repository."),
                    [Button::new("git-check-again")
                        .outline()
                        .icon(IconName::RefreshCw)
                        .label("Check again")
                        .on_click(cx.listener(|this, _, _, cx| this.reload(true, cx)))
                        .into_any_element()],
                ))
                .into_any_element();
        }

        let fetching = self.fetching;
        let loading = self.loading;
        v_flex()
            .gap_6()
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(section_title("Remotes"))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("git-refresh")
                                    .outline()
                                    .icon(IconName::RefreshCw)
                                    .label(if loading { "Refreshing…" } else { "Refresh" })
                                    .tooltip("Reload worktrees, branches and shared files")
                                    .disabled(loading)
                                    .on_click(cx.listener(|this, _, _, cx| this.reload(true, cx))),
                            )
                            .child(
                                Button::new("git-fetch")
                                    .primary()
                                    .icon(IconName::CloudDownload)
                                    .label(if fetching {
                                        "Fetching…"
                                    } else {
                                        "Fetch all & prune"
                                    })
                                    .disabled(fetching)
                                    .on_click(cx.listener(|this, _, _, cx| this.handle_fetch(cx))),
                            ),
                    ),
            )
            .child(self.render_worktrees(window, cx))
            .child(self.render_branches(window, cx))
            .when_some(self.output.clone(), |d, out| {
                d.child(
                    v_flex()
                        .gap_2()
                        .child(section_title("Last git output"))
                        .child(widgets::output_box(&out, cx)),
                )
            })
            .text_color(theme.foreground)
            .into_any_element()
    }
}

/// A grey placeholder bar while the lists load.
fn skeleton(cx: &App) -> impl IntoElement {
    div()
        .h(px(56.))
        .w_full()
        .rounded(px(8.))
        .bg(cx.theme().muted)
}

/// A bordered list container (`divide-y rounded-lg border`).
fn list_box(cx: &App) -> gpui::Div {
    v_flex()
        .rounded(px(8.))
        .border_1()
        .border_color(cx.theme().border)
        .overflow_hidden()
}

fn row_id(prefix: &str, i: usize) -> SharedString {
    SharedString::from(format!("{prefix}-{i}"))
}
