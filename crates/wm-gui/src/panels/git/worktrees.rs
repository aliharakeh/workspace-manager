//! The Worktrees section (`worktrees-section.tsx`).

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window, div, px,
};
use wm_api::types::GitWorktree;

use crate::ui::prelude::*;
use crate::ui::{DropdownMenu as _, PopupMenuItem, Tone, tooltip_text};

use super::dialogs;
use super::model;
use super::widgets::{bulk_bar, editor_menu, icon_action};
use super::{GitPanel, list_box, row_id, skeleton};

impl GitPanel {
    pub(super) fn render_worktrees(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let app_id = self.app_id();
        let stores = self.stores().clone();
        let status = stores.runner.read(cx).status_of(app_id).cloned();
        let running = status.as_ref().is_some_and(|s| s.running);
        let configs = stores
            .runner
            .read(cx)
            .run_configs
            .get(&app_id)
            .map(|e| e.configs.clone())
            .unwrap_or_default();
        let worktrees = self
            .info
            .as_ref()
            .map(|i| i.worktrees.clone())
            .unwrap_or_default();
        let removable: Vec<GitWorktree> = model::removable_worktrees(&worktrees, status.as_ref())
            .into_iter()
            .cloned()
            .collect();
        let selected: Vec<GitWorktree> = removable
            .iter()
            .filter(|w| self.sel_worktrees.contains(&w.path))
            .cloned()
            .collect();
        let have_info = self.info.is_some();

        let header = h_flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(section_title("Worktrees"))
                    .child(pill(worktrees.len().to_string())),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("git-refresh")
                            .outline()
                            .icon(IconName::RefreshCw)
                            .label("Refresh")
                            .disabled(self.loading)
                            .on_click(cx.listener(|this, _, _, cx| this.reload(true, cx))),
                    )
                    .child(
                        Button::new("git-shared-files")
                            .outline()
                            .icon(IconName::Link2)
                            .label(if self.links.is_empty() {
                                "Shared files".to_string()
                            } else {
                                format!("Shared files · {}", self.links.len())
                            })
                            .tooltip(
                                "Files and folders worktrees link to from this app's folder, e.g. node_modules",
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                dialogs::open_shared_links(this, window, cx)
                            })),
                    )
                    .child(
                        Button::new("git-prune")
                            .outline()
                            .icon(IconName::Eraser)
                            .label(if self.pruning { "Pruning…" } else { "Prune" })
                            .disabled(self.pruning || !have_info)
                            .tooltip("git worktree prune: forget worktrees whose folder was deleted")
                            .on_click(cx.listener(|this, _, _, cx| this.handle_prune(cx))),
                    )
                    .child(
                        Button::new("git-add-worktree")
                            .outline()
                            .icon(IconName::Plus)
                            .label("Add worktree")
                            .disabled(!have_info)
                            .on_click(cx.listener(|this, _, window, cx| {
                                dialogs::open_add_worktree(this, window, cx)
                            })),
                    ),
            );

        let mut section = v_flex().gap_3().child(header);
        if !have_info {
            return section
                .child(v_flex().gap_2().child(skeleton(cx)).child(skeleton(cx)))
                .into_any_element();
        }

        if !removable.is_empty() {
            let panel = cx.entity().downgrade();
            let panel2 = panel.clone();
            let all_paths: Vec<String> = removable.iter().map(|w| w.path.clone()).collect();
            let to_delete = selected.clone();
            section = section.child(bulk_bar(
                "git-bulk-wt",
                "worktrees",
                removable.len(),
                selected.len(),
                move |all, _, cx| {
                    let paths = if all { all_paths.clone() } else { Vec::new() };
                    let _ = panel.update(cx, |p, cx| {
                        p.sel_worktrees = paths;
                        cx.notify();
                    });
                },
                move |window, cx| {
                    let to_delete = to_delete.clone();
                    let _ = panel2.update(cx, |p, cx| {
                        dialogs::open_bulk_delete(p, to_delete, Vec::new(), window, cx)
                    });
                },
                cx,
            ));
        }

        let selectable = !removable.is_empty();
        let mut list = list_box(cx);
        for (i, w) in worktrees.iter().enumerate() {
            let is_removable = removable.iter().any(|r| r.path == w.path);
            let running_here = model::running_in(status.as_ref(), w);
            let title = model::worktree_title(w);
            let paths_of_row = w.shared_links.clone();
            let has_links = !(if paths_of_row.is_empty() {
                &self.links
            } else {
                &paths_of_row
            })
            .is_empty();

            let mut badges = h_flex().flex_wrap().items_center().gap_1p5();
            badges = badges
                .child(
                    Icon::new(IconName::GitBranch)
                        .size(px(14.))
                        .text_color(theme.muted_foreground),
                )
                .child(
                    div()
                        .text_sm()
                        .font_medium()
                        .child(SharedString::from(title)),
                );
            if w.main {
                badges = badges.child(pill("main"));
            }
            if w.current {
                badges = badges.child(pill("this app").tone(Tone::Success));
            }
            if w.locked {
                badges = badges.child(pill("locked"));
            }
            if !w.shared_links.is_empty() {
                badges = badges.child(tooltip_text(
                    div()
                        .id(row_id("wt-own-links", i))
                        .child(pill("own shared files")),
                    format!(
                        "Shared files for this worktree only: {}",
                        w.shared_links.join(", ")
                    ),
                ));
            }
            if w.prunable {
                badges = badges.child(pill("missing").tone(Tone::Danger));
            }
            if running_here {
                let label = [
                    status.as_ref().map(|s| s.config_name.clone()),
                    self.set_name(status.as_ref().map(|s| s.config_set_id)),
                ]
                .into_iter()
                .flatten()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
                badges = badges.child(
                    pill(if label.is_empty() {
                        "Running".to_string()
                    } else {
                        label
                    })
                    .tone(Tone::Success)
                    .with_dot(),
                );
            }

            let mut actions = h_flex().flex_wrap().items_center().gap_2();
            if !w.current && !w.bare && !w.prunable {
                if has_links {
                    let wt = w.clone();
                    actions = actions.child(
                        icon_action(row_id("wt-link", i), IconName::Link2, "Link shared files")
                            .disabled(self.linking || running_here)
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.handle_link(wt.clone(), cx)),
                            ),
                    );
                }
                if running_here {
                    actions = actions.child(
                        icon_action(row_id("wt-stop", i), IconName::Square, "Stop")
                            .danger()
                            .disabled(self.starting)
                            .on_click(cx.listener(|this, _, _, cx| this.handle_stop(cx))),
                    );
                } else {
                    let panel = cx.entity().downgrade();
                    let wt = w.clone();
                    let configs = configs.clone();
                    actions = actions.child(
                        Button::new(row_id("wt-run", i))
                            .small()
                            .success()
                            .icon(IconName::Play)
                            .label("Run")
                            .disabled(self.starting || running || configs.is_empty())
                            .dropdown_menu(move |menu, _, _| {
                                let mut menu = menu.label("Run in this worktree");
                                for c in &configs {
                                    let (panel, wt, kind, name) =
                                        (panel.clone(), wt.clone(), c.kind.clone(), c.name.clone());
                                    menu = menu.item(
                                        PopupMenuItem::new(c.name.clone())
                                            .disabled(c.commands.is_empty())
                                            .on_click(move |_, _, cx| {
                                                let (wt, kind, name) =
                                                    (wt.clone(), kind.clone(), name.clone());
                                                let _ = panel.update(cx, |p, cx| {
                                                    p.handle_start(wt, kind, name, cx)
                                                });
                                            }),
                                    );
                                }
                                menu
                            }),
                    );
                }
            }
            if !w.bare && !w.prunable {
                let api = stores.api.clone();
                let path = (!w.current).then(|| w.path.clone());
                let folder = icon_action(
                    row_id("wt-folder", i),
                    IconName::FolderOpen,
                    "Open the folder",
                )
                .on_click({
                    let (stores, path) = (stores.clone(), path.clone());
                    move |_, _, cx| {
                        let (stores, path) = (stores.clone(), path.clone());
                        cx.spawn(async move |cx| {
                            let res = match &path {
                                Some(p) => stores.api.git().worktree_open_folder(app_id, p).await,
                                None => stores.api.apps().open_folder(app_id).await,
                            };
                            if let Err(e) = res {
                                cx.update(|cx| {
                                    stores.toast_error(&e.message, "Failed to open the folder", cx)
                                });
                            }
                        })
                        .detach();
                    }
                });
                let _ = api;
                let editor = editor_menu(row_id("wt-editor", i), &stores, cx, {
                    let (stores, path) = (stores.clone(), path.clone());
                    move |editor, cx| {
                        let (stores, path, editor) =
                            (stores.clone(), path.clone(), editor.to_string());
                        cx.spawn(async move |cx| {
                            let res = match &path {
                                Some(p) => {
                                    stores
                                        .api
                                        .git()
                                        .worktree_open_in_editor(app_id, p, &editor)
                                        .await
                                }
                                None => stores.api.apps().open_in_editor(app_id, &editor).await,
                            };
                            if let Err(e) = res {
                                cx.update(|cx| {
                                    stores.toast_error(&e.message, "Failed to open the editor", cx)
                                });
                            }
                        })
                        .detach();
                    }
                });
                let wt = w.clone();
                actions = actions.child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(
                            icon_action(row_id("wt-diff", i), IconName::GitCompare, "Show changes")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    super::diff_view::open_worktree_diff(
                                        this,
                                        wt.clone(),
                                        window,
                                        cx,
                                    )
                                })),
                        )
                        .child(folder)
                        .child(editor),
                );
            }
            if !w.main && !w.current {
                let wt = w.clone();
                actions = actions.child(
                    icon_action(row_id("wt-remove", i), IconName::Trash, "Remove worktree")
                        .ghost()
                        .disabled(running_here)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            dialogs::open_remove_worktree(this, wt.clone(), window, cx)
                        })),
                );
            }

            let path = w.path.clone();
            let mut row = h_flex()
                .flex_wrap()
                .items_center()
                .gap_3()
                .px_3()
                .py_2()
                .when(i > 0, |r| r.border_t_1().border_color(theme.border));
            if selectable {
                row = row.child(
                    Checkbox::new(row_id("wt-sel", i))
                        .checked(self.sel_worktrees.contains(&w.path))
                        .disabled(!is_removable)
                        .on_click(cx.listener({
                            let path = path.clone();
                            move |this, checked: &bool, _, cx| {
                                this.sel_worktrees.retain(|p| p != &path);
                                if *checked {
                                    this.sel_worktrees.push(path.clone());
                                }
                                cx.notify();
                            }
                        })),
                );
            }
            row = row
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(192.))
                        .gap_0p5()
                        .child(badges)
                        .child(tooltip_text(
                            div()
                                .id(row_id("wt-path", i))
                                .truncate()
                                .font_family(theme.mono_font_family.clone())
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(SharedString::from(path.clone())),
                            path,
                        )),
                )
                .child(actions);
            list = list.child(row);
        }
        section.child(list).into_any_element()
    }
}
