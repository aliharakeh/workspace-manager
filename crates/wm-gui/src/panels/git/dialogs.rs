//! The Git panel's dialogs: confirmations (remove worktree, delete branch,
//! force push, bulk delete), merge conflicts, shared files, add worktree and
//! the branch name (`git-dialogs.tsx` and the files it mounts).

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, WeakEntity, Window, div, px,
};
use wm_api::types::{GitLocalBranch, GitPullResult, GitWorktree, GitWorktreeAddInput};

use crate::state::Stores;
use crate::ui::dialogs as ui_dialogs;
use crate::ui::inputs::{Textarea, TextareaState, text_area, text_area_value};
use crate::ui::prelude::*;
use crate::ui::{DropdownMenu as _, PopupMenuItem, field};

use super::GitPanel;
use super::actions::{BulkJob, Done};
use super::model;
use super::widgets::{editor_menu, rich_text};

fn muted_text(text: impl Into<SharedString>, cx: &gpui::App) -> AnyElement {
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
        .into_any_element()
}

fn footer(buttons: impl IntoIterator<Item = AnyElement>) -> impl IntoElement {
    h_flex().justify_end().gap_2().children(buttons)
}

// ------------------------------------------------------------------ confirms

#[derive(Clone)]
enum ConfirmKind {
    RemoveWorktree(GitWorktree),
    DeleteBranch(GitLocalBranch),
    ForcePush(GitLocalBranch),
    Bulk {
        worktrees: Vec<GitWorktree>,
        branches: Vec<GitLocalBranch>,
    },
}

/// A confirmation with optional checkboxes (the `AlertDialog`s of the panel).
struct ConfirmView {
    panel: WeakEntity<GitPanel>,
    kind: ConfirmKind,
    /// The checkboxes, in the order they are shown.
    checks: Vec<(SharedString, bool)>,
    busy: bool,
}

impl ConfirmView {
    fn parts(&self) -> Vec<(String, bool)> {
        match &self.kind {
            ConfirmKind::RemoveWorktree(w) => {
                let mut v = vec![
                    ("Deletes the folder ".to_string(), false),
                    (w.path.clone(), true),
                    (". The branch".to_string(), false),
                ];
                if !w.branch.is_empty() {
                    v.push((format!(" {}", w.branch), false));
                }
                v.push((" is kept.".to_string(), false));
                v
            }
            ConfirmKind::DeleteBranch(b) => vec![
                ("Deletes the local branch ".to_string(), false),
                (b.name.clone(), true),
                (
                    ". A branch that is not fully merged is refused unless you force it. Its remote branch is not touched."
                        .to_string(),
                    false,
                ),
            ],
            ConfirmKind::ForcePush(b) => vec![
                ("The remote has commits ".to_string(), false),
                (b.name.clone(), true),
                (
                    " does not. Pull first to merge them, or force push with lease: it overwrites the remote branch, but only if nobody pushed to it since your last fetch."
                        .to_string(),
                    false,
                ),
            ],
            ConfirmKind::Bulk { worktrees, .. } => vec![(
                if worktrees.is_empty() {
                    "Deletes these local branches (their remote branches are not touched):"
                } else {
                    "Deletes these worktree folders:"
                }
                .to_string(),
                false,
            )],
        }
    }

    fn ok_label(&self) -> &'static str {
        match (&self.kind, self.busy) {
            (ConfirmKind::RemoveWorktree(_), true) => "Removing…",
            (ConfirmKind::RemoveWorktree(_), false) => "Remove",
            (ConfirmKind::ForcePush(_), true) => "Pushing…",
            (ConfirmKind::ForcePush(_), false) => "Force push",
            (_, true) => "Deleting…",
            (_, false) => "Delete",
        }
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let checked = |i: usize| self.checks.get(i).is_some_and(|c| c.1);
        let me = cx.entity().downgrade();
        let kind = self.kind.clone();
        let panel = self.panel.clone();
        // Closes the dialog and clears the busy flag once the work is done.
        let done: Done = Rc::new(move |ok, window, cx| {
            let _ = me.update(cx, |v, cx| {
                v.busy = false;
                cx.notify();
            });
            if ok {
                ui_dialogs::close(window, cx);
            }
        });
        match kind {
            ConfirmKind::RemoveWorktree(w) => {
                let force = checked(0);
                self.busy = true;
                cx.notify();
                let _ = panel.update(cx, |p, cx| p.confirm_remove(w, force, done, window, cx));
            }
            ConfirmKind::DeleteBranch(b) => {
                let force = checked(0);
                self.busy = true;
                cx.notify();
                let _ = panel.update(cx, |p, cx| {
                    p.confirm_delete_branch(b, force, done, window, cx)
                });
            }
            ConfirmKind::ForcePush(b) => {
                self.busy = true;
                cx.notify();
                let _ = panel.update(cx, |p, cx| p.handle_push(b, true, Some(done), window, cx));
            }
            ConfirmKind::Bulk {
                worktrees,
                branches,
            } => {
                // Worktrees: [also delete branches, force]; branches: [force].
                let (with_branches, force) = if worktrees.is_empty() {
                    (false, checked(0))
                } else {
                    (checked(0), checked(1))
                };
                self.busy = true;
                cx.notify();
                let _ = panel.update(cx, |p, cx| {
                    p.confirm_bulk(
                        BulkJob {
                            worktrees,
                            branches,
                            force,
                            with_branches,
                        },
                        done,
                        window,
                        cx,
                    )
                });
            }
        }
    }
}

impl Render for ConfirmView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let busy = self.busy;
        let list: Option<Vec<(String, String)>> = match &self.kind {
            ConfirmKind::Bulk {
                worktrees,
                branches,
            } => Some(if worktrees.is_empty() {
                branches
                    .iter()
                    .map(|b| (b.name.clone(), b.name.clone()))
                    .collect()
            } else {
                worktrees
                    .iter()
                    .map(|w| (model::worktree_label(w), w.path.clone()))
                    .collect()
            }),
            _ => None,
        };
        v_flex()
            .gap_3()
            .child(rich_text(&self.parts(), cx))
            .when_some(list, |d, items| {
                d.child(
                    v_flex()
                        .id("confirm-list")
                        .max_h(px(160.))
                        .overflow_y_scroll()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(theme.border)
                        .p_2()
                        .font_family(theme.mono_font_family.clone())
                        .text_xs()
                        .children(items.into_iter().enumerate().map(|(i, (label, _))| {
                            div()
                                .id(SharedString::from(format!("confirm-item-{i}")))
                                .truncate()
                                .child(SharedString::from(label))
                        })),
                )
            })
            .children(self.checks.iter().enumerate().map(|(i, (label, on))| {
                Checkbox::new(SharedString::from(format!("confirm-check-{i}")))
                    .checked(*on)
                    .label(label.clone())
                    .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                        if let Some(c) = this.checks.get_mut(i) {
                            c.1 = *checked;
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            }))
            .child(footer([
                Button::new("confirm-cancel")
                    .outline()
                    .label("Cancel")
                    .disabled(busy)
                    .on_click(|_, window, cx| ui_dialogs::close(window, cx))
                    .into_any_element(),
                Button::new("confirm-ok")
                    .danger()
                    .label(self.ok_label())
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| this.confirm(window, cx)))
                    .into_any_element(),
            ]))
    }
}

fn open_confirm(
    _panel: &mut GitPanel,
    title: &str,
    kind: ConfirmKind,
    checks: Vec<&str>,
    window: &mut Window,
    cx: &mut Context<GitPanel>,
) {
    let weak = cx.entity().downgrade();
    let view = cx.new(|_| ConfirmView {
        panel: weak,
        kind,
        checks: checks
            .into_iter()
            .map(|c| (SharedString::from(c.to_string()), false))
            .collect(),
        busy: false,
    });
    ui_dialogs::open_view_dialog(
        window,
        cx,
        Some(title.to_string().into()),
        px(448.),
        view,
        None,
    );
}

pub(super) fn open_remove_worktree(
    panel: &mut GitPanel,
    w: GitWorktree,
    window: &mut Window,
    cx: &mut Context<GitPanel>,
) {
    open_confirm(
        panel,
        "Remove worktree?",
        ConfirmKind::RemoveWorktree(w),
        vec!["Force: also discard uncommitted changes"],
        window,
        cx,
    );
}

pub(super) fn open_delete_branch(
    panel: &mut GitPanel,
    b: GitLocalBranch,
    window: &mut Window,
    cx: &mut Context<GitPanel>,
) {
    open_confirm(
        panel,
        "Delete branch?",
        ConfirmKind::DeleteBranch(b),
        vec!["Force: delete even if it has unmerged commits"],
        window,
        cx,
    );
}

pub(super) fn open_push_rejected(
    panel: &mut GitPanel,
    b: GitLocalBranch,
    window: &mut Window,
    cx: &mut Context<GitPanel>,
) {
    open_confirm(
        panel,
        "Push rejected",
        ConfirmKind::ForcePush(b),
        vec![],
        window,
        cx,
    );
}

/// The bulk delete dialog for the selected worktrees (or, with none, branches).
pub(super) fn open_bulk_delete(
    panel: &mut GitPanel,
    worktrees: Vec<GitWorktree>,
    branches: Vec<GitLocalBranch>,
    window: &mut Window,
    cx: &mut Context<GitPanel>,
) {
    let (n, noun) = if worktrees.is_empty() {
        (branches.len(), "branches")
    } else {
        (worktrees.len(), "worktrees")
    };
    if n == 0 {
        return;
    }
    let checks = if worktrees.is_empty() {
        vec!["Force: delete even if they have unmerged commits"]
    } else {
        vec![
            "Also delete their local branches",
            "Force: also discard uncommitted changes and delete unmerged branches",
        ]
    };
    open_confirm(
        panel,
        &format!("Delete {n} {noun}?"),
        ConfirmKind::Bulk {
            worktrees,
            branches,
        },
        checks,
        window,
        cx,
    );
}

// ----------------------------------------------------------------- conflicts

struct ConflictsView {
    stores: Stores,
    app_id: i64,
    result: GitPullResult,
}

impl Render for ConflictsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let path = self.result.path.clone();
        let mut rows = v_flex();
        for (i, file) in self.result.conflicts.iter().enumerate() {
            let (stores, app_id, f) = (self.stores.clone(), self.app_id, file.clone());
            rows = rows.child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .when(i > 0, |r| r.border_t_1().border_color(theme.border))
                    .child(
                        div()
                            .id(SharedString::from(format!("conflict-{i}")))
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(theme.mono_font_family.clone())
                            .text_xs()
                            .child(SharedString::from(model::relative_to(&path, file))),
                    )
                    .child(editor_menu(
                        SharedString::from(format!("conflict-editor-{i}")),
                        &self.stores,
                        cx,
                        move |editor, cx| {
                            let (stores, f, editor) =
                                (stores.clone(), f.clone(), editor.to_string());
                            cx.spawn(async move |cx| {
                                if let Err(e) = stores
                                    .api
                                    .git()
                                    .file_open_in_editor(app_id, &f, &editor)
                                    .await
                                {
                                    cx.update(|cx| {
                                        stores.toast_error(
                                            &e.message,
                                            "Failed to open the editor",
                                            cx,
                                        )
                                    });
                                }
                            })
                            .detach();
                        },
                    )),
            );
        }
        v_flex()
            .gap_3()
            .child(rich_text(
                &[
                    (
                        "The pull stopped because these files conflict. Open them in an editor, resolve the conflict markers, then commit in "
                            .to_string(),
                        false,
                    ),
                    (path.clone(), true),
                    (" to finish the merge.".to_string(), false),
                ],
                cx,
            ))
            .child(
                div()
                    .id("conflict-list")
                    .max_h(px(256.))
                    .overflow_y_scroll()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(theme.border)
                    .child(rows),
            )
            .child(footer([Button::new("conflicts-close")
                .primary()
                .label("Close")
                .on_click(|_, window, cx| ui_dialogs::close(window, cx))
                .into_any_element()]))
    }
}

pub(super) fn open_conflicts(
    panel: &mut GitPanel,
    result: GitPullResult,
    window: &mut Window,
    cx: &mut Context<GitPanel>,
) {
    let view = cx.new(|_| ConflictsView {
        stores: panel.stores().clone(),
        app_id: panel.app_id(),
        result,
    });
    ui_dialogs::open_view_dialog(
        window,
        cx,
        Some("Merge conflicts".into()),
        px(560.),
        view,
        None,
    );
}

// -------------------------------------------------------------- shared files

/// Common candidates, offered as one-click additions.
const LINK_SUGGESTIONS: [&str; 5] = ["node_modules", ".env", ".env.local", ".venv", "vendor"];

struct SharedLinksView {
    stores: Stores,
    app_id: i64,
    panel: WeakEntity<GitPanel>,
    text: Entity<TextareaState>,
    saving: bool,
    _subs: Vec<Subscription>,
}

impl SharedLinksView {
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = model::parse_paths(&text_area_value(&self.text, cx));
        self.saving = true;
        cx.notify();
        let (stores, app_id) = (self.stores.clone(), self.app_id);
        cx.spawn_in(window, async move |this, cx| {
            let res = stores.api.git().links_save(app_id, &draft).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match res {
                    Ok(saved) => {
                        let _ = this.panel.update(cx, |p, cx| {
                            p.links = saved;
                            cx.notify();
                        });
                        this.stores.toast_success("Shared files saved", cx);
                        ui_dialogs::close(window, cx);
                    }
                    Err(e) => this.stores.toast_error(&e.message, "Failed to save", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for SharedLinksView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let draft = model::parse_paths(&text_area_value(&self.text, cx));
        let mut suggestions = h_flex().flex_wrap().gap_1p5();
        for s in LINK_SUGGESTIONS
            .iter()
            .filter(|s| !draft.iter().any(|d| d == *s))
        {
            let (path, draft) = (s.to_string(), draft.clone());
            suggestions = suggestions.child(
                Button::new(SharedString::from(format!("link-suggest-{s}")))
                    .small()
                    .outline()
                    .icon(IconName::Plus)
                    .label(*s)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let mut next = draft.clone();
                        next.push(path.clone());
                        this.text
                            .update(cx, |t, cx| t.set_value(next.join("\n"), window, cx));
                        cx.notify();
                    })),
            );
        }
        v_flex()
            .gap_3()
            .child(muted_text(
                "Files and folders each worktree links to in this app's folder instead of having its own copy. They are linked when a worktree is added (unless turned off there), before Setup runs in a worktree, or with the link button on its row.",
                cx,
            ))
            .child(field("Paths, one per line", Textarea::new(&self.text)))
            .child(muted_text(
                "Relative to the app folder. A worktree that already has a real file or folder at a path keeps it: delete it there to share the app's one. Changes made through a link change the app's own copy.",
                cx,
            ))
            .child(suggestions)
            .child(footer([
                Button::new("links-cancel")
                    .outline()
                    .label("Cancel")
                    .on_click(|_, window, cx| ui_dialogs::close(window, cx))
                    .into_any_element(),
                Button::new("links-save")
                    .primary()
                    .label(if self.saving { "Saving…" } else { "Save" })
                    .disabled(self.saving)
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)))
                    .into_any_element(),
            ]))
    }
}

pub(super) fn open_shared_links(
    panel: &mut GitPanel,
    window: &mut Window,
    cx: &mut Context<GitPanel>,
) {
    let text = text_area(window, cx, "node_modules\n.env", &panel.links.join("\n"), 6);
    let panel_weak = cx.entity().downgrade();
    let (stores, app_id) = (panel.stores().clone(), panel.app_id());
    let view = cx.new(|cx| {
        let subs = vec![cx.subscribe(&text, |_, _, _: &InputEvent, cx| cx.notify())];
        SharedLinksView {
            stores,
            app_id,
            panel: panel_weak,
            text: text.clone(),
            saving: false,
            _subs: subs,
        }
    });
    let focus = text.read(cx).focus_handle(cx);
    ui_dialogs::open_view_dialog(
        window,
        cx,
        Some("Shared files".into()),
        px(520.),
        view,
        Some(focus),
    );
}

// ------------------------------------------------------------- add worktree

struct AddWorktreeView {
    stores: Stores,
    app_id: i64,
    panel: WeakEntity<GitPanel>,
    /// Known branches, for the pick menus.
    branches: Vec<String>,
    main_path: String,
    /// The app's own shared paths.
    app_links: Vec<String>,
    new_branch: bool,
    branch: Entity<InputState>,
    base: Entity<InputState>,
    path: Entity<InputState>,
    link: bool,
    link_text: Entity<TextareaState>,
    saving: bool,
    _subs: Vec<Subscription>,
}

/// A "pick one" menu button that fills `input` with the chosen branch.
fn branch_picker(
    id: &'static str,
    branches: Vec<String>,
    input: Entity<InputState>,
) -> impl IntoElement {
    Button::new(id)
        .outline()
        .icon(IconName::ChevronDown)
        .tooltip("Pick a known branch")
        .disabled(branches.is_empty())
        .dropdown_menu(move |menu, _, _| {
            let mut menu = menu.scrollable(true).max_h(px(260.));
            for b in &branches {
                let (input, name) = (input.clone(), b.clone());
                menu = menu.item(
                    PopupMenuItem::new(b.clone()).on_click(move |_, window, cx| {
                        input.update(cx, |s, cx| s.set_value(name.clone(), window, cx));
                    }),
                );
            }
            menu
        })
}

impl AddWorktreeView {
    fn link_paths(&self, cx: &gpui::App) -> Vec<String> {
        model::parse_paths(&text_area_value(&self.link_text, cx))
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let branch = input_value(&self.branch, cx).trim().to_string();
        if branch.is_empty() {
            self.stores.toast_error("Branch is required", "", cx);
            return;
        }
        let link_paths = self.link_paths(cx);
        // Paths that differ from the app's become this worktree's own list.
        let own = link_paths.join("\n") != self.app_links.join("\n");
        let input = GitWorktreeAddInput {
            branch,
            new_branch: self.new_branch,
            base: if self.new_branch {
                input_value(&self.base, cx).trim().to_string()
            } else {
                String::new()
            },
            path: input_value(&self.path, cx).trim().to_string(),
            link_shared: self.link && !link_paths.is_empty(),
            links: if self.link && own && !link_paths.is_empty() {
                link_paths
            } else {
                Vec::new()
            },
        };
        self.saving = true;
        let _ = self.panel.update(cx, |p, _| p.begin_write());
        cx.notify();
        let (stores, app_id, panel) = (self.stores.clone(), self.app_id, self.panel.clone());
        cx.spawn_in(window, async move |this, cx| {
            let res = stores.api.git().worktree_add(app_id, &input).await;
            // Through the panel, even if the dialog is gone.
            let announced = res.is_ok().into();
            let _ = panel.update(cx, |p, cx| p.end_write(announced, cx));
            let _ = this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match res {
                    Ok(r) => {
                        this.stores
                            .toast_success(format!("Worktree created at {}", r.path), cx);
                        ui_dialogs::close(window, cx);
                        let links = r.links;
                        let _ = this.panel.update(cx, |p, cx| {
                            p.reload(true, cx);
                            if !links.is_empty() {
                                p.report_link_states(&links, cx);
                            }
                        });
                    }
                    Err(e) => this
                        .stores
                        .toast_error(&e.message, "Failed to add worktree", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for AddWorktreeView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let new_branch = self.new_branch;
        let link_paths = self.link_paths(cx);
        let own = link_paths.join("\n") != self.app_links.join("\n");
        let app_links = self.app_links.join("\n");
        v_flex()
            .gap_3()
            .child(muted_text("Check out a branch into its own folder.", cx))
            .child(
                Checkbox::new("wt-new-branch")
                    .checked(new_branch)
                    .label("Create a new branch")
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.new_branch = *checked;
                        cx.notify();
                    })),
            )
            .child(field(
                if new_branch { "New branch name" } else { "Branch" },
                h_flex()
                    .gap_1()
                    .child(div().flex_1().child(Input::new(&self.branch)))
                    .when(!new_branch, |d| {
                        d.child(branch_picker(
                            "wt-pick-branch",
                            self.branches.clone(),
                            self.branch.clone(),
                        ))
                    }),
            ))
            .when(new_branch, |d| {
                d.child(field(
                    "Start from",
                    h_flex()
                        .gap_1()
                        .child(div().flex_1().child(Input::new(&self.base)))
                        .child(branch_picker(
                            "wt-pick-base",
                            self.branches.clone(),
                            self.base.clone(),
                        )),
                ))
            })
            .child(field("Folder", Input::new(&self.path)))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(div().text_sm().font_medium().child("Link shared files"))
                            .child(muted_text(
                                "Link these files and folders to the app's folder as soon as the worktree is created.",
                                cx,
                            )),
                    )
                    .child(
                        Switch::new("wt-link-shared")
                            .checked(self.link)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.link = *checked;
                                cx.notify();
                            })),
                    ),
            )
            .when(self.link, |d| {
                d.child(Textarea::new(&self.link_text))
                    .child(if own {
                        h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1()
                            .child(muted_text(
                                "This worktree keeps its own list for later setups; the app's Shared files stay unchanged.",
                                cx,
                            ))
                            .child(
                                Button::new("wt-use-app-list")
                                    .link()
                                    .xsmall()
                                    .label("Use the app's list")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let text = app_links.clone();
                                        this.link_text
                                            .update(cx, |t, cx| t.set_value(text, window, cx));
                                        cx.notify();
                                    })),
                            )
                            .into_any_element()
                    } else {
                        muted_text(
                            "One path per line, relative to the app folder. Starts as the app's Shared files; edit it to change this worktree only.",
                            cx,
                        )
                    })
            })
            .child(footer([
                Button::new("wt-cancel")
                    .outline()
                    .label("Cancel")
                    .on_click(|_, window, cx| ui_dialogs::close(window, cx))
                    .into_any_element(),
                Button::new("wt-add")
                    .primary()
                    .label(if self.saving { "Adding…" } else { "Add" })
                    .disabled(self.saving)
                    .on_click(cx.listener(|this, _, window, cx| this.add(window, cx)))
                    .into_any_element(),
            ]))
    }
}

pub(super) fn open_add_worktree(
    panel: &mut GitPanel,
    window: &mut Window,
    cx: &mut Context<GitPanel>,
) {
    let Some(info) = panel.info.clone() else {
        return;
    };
    let links = panel.links.clone();
    let main_path = info
        .worktrees
        .first()
        .map(|w| w.path.clone())
        .unwrap_or_default();
    let branch = text_input(window, cx, "feature/my-change", "");
    let base = text_input(window, cx, "HEAD", "");
    let path = text_input(window, cx, "Sibling folder <repo>-<branch>", "");
    let link_text = text_area(window, cx, "node_modules\n.env", &links.join("\n"), 4);
    let panel_weak = cx.entity().downgrade();
    let (stores, app_id) = (panel.stores().clone(), panel.app_id());
    let view = cx.new(|cx| {
        let mut subs = vec![cx.subscribe(&link_text, |_, _, _: &InputEvent, cx| cx.notify())];
        // The folder's placeholder follows the branch name, as in React.
        subs.push(cx.subscribe_in(
            &branch,
            window,
            |this: &mut AddWorktreeView, input, ev: &InputEvent, window, cx| {
                if !matches!(ev, InputEvent::Change) {
                    return;
                }
                let name = input_value(input, cx).trim().to_string();
                let text = if name.is_empty() || this.main_path.is_empty() {
                    "Sibling folder <repo>-<branch>".to_string()
                } else {
                    wm_git::default_worktree_path(&this.main_path, &name)
                };
                this.path
                    .update(cx, |p, cx| p.set_placeholder(text, window, cx));
            },
        ));
        AddWorktreeView {
            stores,
            app_id,
            panel: panel_weak,
            branches: info.branches.clone(),
            main_path,
            link: !links.is_empty(),
            app_links: links,
            new_branch: true,
            branch: branch.clone(),
            base,
            path,
            link_text,
            saving: false,
            _subs: subs,
        }
    });
    let focus = branch.read(cx).focus_handle(cx);
    ui_dialogs::open_view_dialog(
        window,
        cx,
        Some("Add worktree".into()),
        px(520.),
        view,
        Some(focus),
    );
}

// -------------------------------------------------------------- branch name

struct BranchNameView {
    stores: Stores,
    app_id: i64,
    panel: WeakEntity<GitPanel>,
    branches: Vec<String>,
    renaming: Option<GitLocalBranch>,
    name: Entity<InputState>,
    base: Entity<InputState>,
    saving: bool,
    _subs: Vec<Subscription>,
}

impl BranchNameView {
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let next = input_value(&self.name, cx).trim().to_string();
        if next.is_empty() {
            self.stores.toast_error("Branch name is required", "", cx);
            return;
        }
        let base = input_value(&self.base, cx).trim().to_string();
        self.saving = true;
        let _ = self.panel.update(cx, |p, _| p.begin_write());
        cx.notify();
        let (stores, app_id, renaming) = (self.stores.clone(), self.app_id, self.renaming.clone());
        let panel = self.panel.clone();
        cx.spawn_in(window, async move |this, cx| {
            let res = match &renaming {
                Some(b) => stores
                    .api
                    .git()
                    .branch_rename(app_id, &b.name, &next)
                    .await
                    .map(|_| format!("Renamed {} to {next}", b.name)),
                None => stores
                    .api
                    .git()
                    .branch_create(app_id, &next, &base)
                    .await
                    .map(|_| format!("Branch {next} created")),
            };
            // Through the panel, even if the dialog is gone.
            let announced = res.is_ok().into();
            let _ = panel.update(cx, |p, cx| p.end_write(announced, cx));
            let _ = this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match res {
                    Ok(message) => {
                        this.stores.toast_success(message, cx);
                        ui_dialogs::close(window, cx);
                        let _ = this.panel.update(cx, |p, cx| p.reload(true, cx));
                    }
                    Err(e) => {
                        let msg = if e.message.is_empty() {
                            "Failed".to_string()
                        } else {
                            e.message
                        };
                        let verb = if renaming.is_some() {
                            "Rename"
                        } else {
                            "Create"
                        };
                        let _ = this.panel.update(cx, |p, cx| p.set_output(msg.clone(), cx));
                        this.stores
                            .toast_error(&format!("{verb} failed: {msg}"), "", cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for BranchNameView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rename = self.renaming.clone();
        let is_rename = rename.is_some();
        v_flex()
            .gap_3()
            .child(match &rename {
                Some(b) => rich_text(
                    &[
                        ("Renames ".to_string(), false),
                        (b.name.clone(), true),
                        (
                            ". A worktree that has it checked out follows the new name; its upstream and remote branch are not renamed."
                                .to_string(),
                            false,
                        ),
                    ],
                    cx,
                ),
                None => muted_text("Creates a local branch without checking it out.", cx),
            })
            .child(field(
                if is_rename { "New name" } else { "Branch name" },
                Input::new(&self.name),
            ))
            .when(!is_rename, |d| {
                d.child(field(
                    "Start from",
                    h_flex()
                        .gap_1()
                        .child(div().flex_1().child(Input::new(&self.base)))
                        .child(branch_picker(
                            "branch-pick-base",
                            self.branches.clone(),
                            self.base.clone(),
                        )),
                ))
                .child(muted_text(
                    "A branch, tag or commit. Empty: the current HEAD of the app's folder.",
                    cx,
                ))
            })
            .child(footer([
                Button::new("branch-cancel")
                    .outline()
                    .label("Cancel")
                    .on_click(|_, window, cx| ui_dialogs::close(window, cx))
                    .into_any_element(),
                Button::new("branch-save")
                    .primary()
                    .label(match (self.saving, is_rename) {
                        (true, true) => "Renaming…",
                        (true, false) => "Creating…",
                        (false, true) => "Rename",
                        (false, false) => "Create",
                    })
                    .disabled(self.saving)
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)))
                    .into_any_element(),
            ]))
    }
}

/// Creates a local branch, or renames `renaming`.
pub(super) fn open_branch_name(
    panel: &mut GitPanel,
    renaming: Option<GitLocalBranch>,
    window: &mut Window,
    cx: &mut Context<GitPanel>,
) {
    let Some(info) = panel.info.clone() else {
        return;
    };
    let name = text_input(
        window,
        cx,
        "feature/my-change",
        renaming.as_ref().map(|b| b.name.as_str()).unwrap_or(""),
    );
    let base = text_input(window, cx, "HEAD", "");
    let panel_weak = cx.entity().downgrade();
    let (stores, app_id) = (panel.stores().clone(), panel.app_id());
    let title = if renaming.is_some() {
        "Rename branch"
    } else {
        "New branch"
    };
    let view = cx.new(|cx| {
        let subs = vec![cx.subscribe_in(
            &name,
            window,
            |this: &mut BranchNameView, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.save(window, cx);
                }
            },
        )];
        BranchNameView {
            stores,
            app_id,
            panel: panel_weak,
            branches: info.branches.clone(),
            renaming,
            name: name.clone(),
            base,
            saving: false,
            _subs: subs,
        }
    });
    let focus = name.read(cx).focus_handle(cx);
    ui_dialogs::open_view_dialog(window, cx, Some(title.into()), px(448.), view, Some(focus));
}
