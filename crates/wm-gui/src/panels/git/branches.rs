//! The Local branches section (`branches-section.tsx`, `date-range-filter.tsx`).

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window, div, px,
};
use wm_api::types::GitLocalBranch;

use crate::ui::inputs::DatePicker;
use crate::ui::prelude::*;
use crate::ui::{Tone, tooltip_text};

use super::model;
use super::widgets::{bulk_bar, icon_action};
use super::{GitPanel, dialogs, diff_view, list_box, row_id, skeleton};

impl GitPanel {
    pub(super) fn render_branches(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let running = self.running(cx);
        let have_info = self.info.is_some();
        let all: Vec<GitLocalBranch> = self
            .info
            .as_ref()
            .map(|i| i.local_branches.clone())
            .unwrap_or_default();
        let shown = self.range.apply(&all);
        let filtering = self.range.is_active();
        let current_branch = self
            .info
            .as_ref()
            .and_then(|i| i.worktrees.iter().find(|w| w.current))
            .map(|w| w.branch.clone())
            .unwrap_or_default();
        let deletable: Vec<GitLocalBranch> = model::deletable_branches(&shown)
            .into_iter()
            .cloned()
            .collect();
        let selected: Vec<GitLocalBranch> = deletable
            .iter()
            .filter(|b| self.sel_branches.contains(&b.name))
            .cloned()
            .collect();

        let header = h_flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(section_title("Local branches"))
                    .child(pill(model::branches_count_label(
                        shown.len(),
                        all.len(),
                        filtering,
                    ))),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div().w(px(300.)).child(
                            DatePicker::new(&self.date)
                                .placeholder("Filter by date")
                                .cleanable(true)
                                .disabled(!have_info || all.is_empty()),
                        ),
                    )
                    .child(
                        Button::new("git-new-branch")
                            .outline()
                            .icon(IconName::Plus)
                            .label("New branch")
                            .disabled(!have_info)
                            .on_click(cx.listener(|this, _, window, cx| {
                                dialogs::open_branch_name(this, None, window, cx)
                            })),
                    ),
            );

        let mut section = v_flex().gap_3().child(header);
        if !have_info {
            return section.child(skeleton(cx)).into_any_element();
        }
        if shown.is_empty() {
            return section
                .child(
                    div()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(theme.border)
                        .px_3()
                        .py_2()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(if filtering {
                            "No branches have a last commit in this range."
                        } else {
                            "No local branches yet."
                        }),
                )
                .into_any_element();
        }

        if !deletable.is_empty() {
            let panel = cx.entity().downgrade();
            let panel2 = panel.clone();
            let names: Vec<String> = deletable.iter().map(|b| b.name.clone()).collect();
            let to_delete = selected.clone();
            section = section.child(bulk_bar(
                "git-bulk-br",
                "branches",
                deletable.len(),
                selected.len(),
                move |all, _, cx| {
                    let names = if all { names.clone() } else { Vec::new() };
                    let _ = panel.update(cx, |p, cx| {
                        p.sel_branches = names;
                        cx.notify();
                    });
                },
                move |window, cx| {
                    let to_delete = to_delete.clone();
                    let _ = panel2.update(cx, |p, cx| {
                        dialogs::open_bulk_delete(p, Vec::new(), to_delete, window, cx)
                    });
                },
                cx,
            ));
        }

        let selectable = !deletable.is_empty();
        let mut list = list_box(cx);
        for (i, b) in shown.iter().enumerate() {
            let actions = model::branch_actions(b, running);
            let mut badges = h_flex()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .child(
                    Icon::new(IconName::GitBranch)
                        .size(px(14.))
                        .text_color(theme.muted_foreground),
                )
                .child(
                    div()
                        .text_sm()
                        .font_medium()
                        .child(SharedString::from(b.name.clone())),
                );
            if b.name == current_branch {
                badges = badges.child(tooltip_text(
                    div()
                        .id(row_id("br-this", i))
                        .child(pill("this app").tone(Tone::Success)),
                    b.worktree.clone(),
                ));
            } else if !b.worktree.is_empty() {
                badges = badges.child(tooltip_text(
                    div().id(row_id("br-co", i)).child(pill("checked out")),
                    b.worktree.clone(),
                ));
            }
            if let Some(text) = model::upstream_badge(b) {
                badges = badges.child(tooltip_text(
                    div().id(row_id("br-up", i)).child(pill(text)),
                    if b.gone {
                        "Upstream branch was deleted"
                    } else {
                        ""
                    },
                ));
            }

            let mut buttons = h_flex().items_center().gap_2();
            if let Some(label) = actions.push {
                let br = b.clone();
                buttons = buttons.child(
                    icon_action(row_id("br-push", i), IconName::ArrowUpFromLine, label)
                        .disabled(self.pushing.is_some())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.handle_push(br.clone(), false, None, window, cx)
                        })),
                );
            }
            if let Some(label) = actions.pull {
                let br = b.clone();
                buttons = buttons.child(
                    icon_action(row_id("br-pull", i), IconName::ArrowDownToLine, label)
                        .disabled(self.pulling.is_some() || running)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.handle_pull(br.clone(), window, cx)
                        })),
                );
            }
            if let Some(label) = actions.checkout {
                let br = b.clone();
                buttons = buttons.child(
                    icon_action(row_id("br-checkout", i), IconName::Check, label)
                        .disabled(self.checking_out || running)
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.handle_checkout(br.clone(), cx)),
                        ),
                );
            }
            {
                let br = b.clone();
                buttons = buttons.child(
                    icon_action(
                        row_id("br-diff", i),
                        IconName::GitCompare,
                        "Show what this branch changed",
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        diff_view::open_branch_diff(this, br.clone(), window, cx)
                    })),
                );
            }
            {
                let br = b.clone();
                buttons = buttons.child(
                    icon_action(row_id("br-rename", i), IconName::Pencil, "Rename branch")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            dialogs::open_branch_name(this, Some(br.clone()), window, cx)
                        })),
                );
            }
            {
                let br = b.clone();
                buttons = buttons.child(
                    icon_action(
                        row_id("br-delete", i),
                        IconName::Trash,
                        actions.delete.clone(),
                    )
                    .ghost()
                    .disabled(!b.worktree.is_empty())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        dialogs::open_delete_branch(this, br.clone(), window, cx)
                    })),
                );
            }

            let date = (b.date != 0).then(|| format_date(b.date));
            let mut row = h_flex()
                .flex_wrap()
                .items_center()
                .gap_3()
                .px_3()
                .py_2()
                .when(i > 0, |r| r.border_t_1().border_color(theme.border));
            if selectable {
                let name = b.name.clone();
                row = row.child(
                    Checkbox::new(row_id("br-sel", i))
                        .checked(self.sel_branches.contains(&b.name))
                        .disabled(!b.worktree.is_empty())
                        .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                            this.sel_branches.retain(|n| n != &name);
                            if *checked {
                                this.sel_branches.push(name.clone());
                            }
                            cx.notify();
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
                        .child(
                            div()
                                .truncate()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(SharedString::from(date.unwrap_or_default())),
                        ),
                )
                .child(buttons);
            list = list.child(row);
        }
        section.child(list).into_any_element()
    }
}

/// A commit time as the local date and time (`toLocaleString`).
fn format_date(unix: i64) -> String {
    use jiff::{Timestamp, tz::TimeZone};
    match Timestamp::from_second(unix) {
        Ok(ts) => ts
            .to_zoned_datetime(TimeZone::system())
            .strftime("%Y-%m-%d %H:%M")
            .to_string(),
        Err(_) => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::format_date;

    #[test]
    fn dates_are_formatted_in_local_time() {
        let s = format_date(1_700_000_000);
        // 2023-11-14 22:13 UTC; the local zone shifts it by at most a day.
        assert!(s.starts_with("2023-11-1"), "{s}");
        assert_eq!(s.len(), "2023-11-14 22:13".len());
        assert_eq!(format_date(i64::MAX), "");
    }
}
