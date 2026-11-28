//! The diff view: the uncommitted changes of a worktree, or what a branch
//! changed since it left the app's HEAD. New in the Rust app; the parsing is
//! `wm_git::diff`.

use std::collections::HashSet;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use wm_api::types::{GitLocalBranch, GitWorktree};
use wm_git::diff::{FileDiff, FileStatus, GitDiff, LineKind};

use crate::state::Stores;
use crate::ui::Tone;
use crate::ui::dialogs as ui_dialogs;
use crate::ui::prelude::*;

use super::GitPanel;
use super::model;

/// Files with at most this many lines start expanded.
const AUTO_EXPAND_LINES: usize = 400;

/// What the view shows.
enum State {
    Loading,
    Failed(String),
    Loaded(GitDiff),
}

struct DiffView {
    state: State,
    expanded: HashSet<usize>,
}

impl DiffView {
    fn loaded(&mut self, res: Result<GitDiff, crate::api::ApiError>) {
        match res {
            Ok(d) => {
                self.expanded = auto_expanded(&d);
                self.state = State::Loaded(d);
            }
            Err(e) => self.state = State::Failed(e.message),
        }
    }
}

/// Which files start expanded: all of them while the diff is small, else
/// only the first.
pub fn auto_expanded(d: &GitDiff) -> HashSet<usize> {
    let total: usize = d.files.iter().map(|f| f.lines.len()).sum();
    if total <= AUTO_EXPAND_LINES {
        (0..d.files.len()).collect()
    } else if d.files.is_empty() {
        HashSet::new()
    } else {
        HashSet::from([0])
    }
}

fn status_tone(s: FileStatus) -> Tone {
    match s {
        FileStatus::Added => Tone::Success,
        FileStatus::Deleted => Tone::Danger,
        FileStatus::Modified => Tone::Warning,
        FileStatus::Renamed => Tone::Neutral,
    }
}

fn file_title(f: &FileDiff) -> String {
    if f.status == FileStatus::Renamed && f.old_path != f.path {
        format!("{} → {}", f.old_path, f.path)
    } else {
        f.path.clone()
    }
}

impl Render for DiffView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let muted = theme.muted_foreground;
        let body: AnyElement = match &self.state {
            State::Loading => div()
                .p_4()
                .text_sm()
                .text_color(muted)
                .child("Reading the changes…")
                .into_any_element(),
            State::Failed(msg) => div()
                .p_4()
                .text_sm()
                .text_color(theme.danger)
                .child(SharedString::from(msg.clone()))
                .into_any_element(),
            State::Loaded(d) if d.files.is_empty() => div()
                .p_4()
                .text_sm()
                .text_color(muted)
                .child("No changes.")
                .into_any_element(),
            State::Loaded(d) => {
                let (add_fill, del_fill) = (
                    Tone::Success.pill_colors(cx).1,
                    Tone::Danger.pill_colors(cx).1,
                );
                let mut files = v_flex().gap_2();
                for (i, f) in d.files.iter().enumerate() {
                    let open = self.expanded.contains(&i);
                    let header = h_flex()
                        .id(SharedString::from(format!("diff-file-{i}")))
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_1p5()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.expanded.remove(&i) {
                                this.expanded.insert(i);
                            }
                            cx.notify();
                        }))
                        .child(
                            Icon::new(if open {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            })
                            .size(px(14.)),
                        )
                        .child(pill(f.status.letter()).tone(status_tone(f.status)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_family(theme.mono_font_family.clone())
                                .text_xs()
                                .child(SharedString::from(file_title(f))),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(Tone::Success.pill_colors(cx).2)
                                .child(format!("+{}", f.additions)),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(Tone::Danger.pill_colors(cx).2)
                                .child(format!("−{}", f.deletions)),
                        );
                    let mut card = v_flex()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(theme.border)
                        .overflow_hidden()
                        .child(header);
                    if open {
                        card = card.child(file_body(f, add_fill, del_fill, cx));
                    }
                    files = files.child(card);
                }
                files.into_any_element()
            }
        };
        let summary = match &self.state {
            State::Loaded(d) if !d.files.is_empty() => Some(format!(
                "{} file{} changed, +{} −{}",
                d.files.len(),
                if d.files.len() == 1 { "" } else { "s" },
                d.additions(),
                d.deletions()
            )),
            _ => None,
        };
        v_flex()
            .gap_3()
            .when_some(summary, |d, s| {
                d.child(div().text_sm().text_color(muted).child(s))
            })
            .child(
                div()
                    .id("diff-scroll")
                    .max_h(px(520.))
                    .overflow_y_scroll()
                    .child(body),
            )
            .child(
                h_flex().justify_end().child(
                    Button::new("diff-close")
                        .primary()
                        .label("Close")
                        .on_click(|_, window, cx| ui_dialogs::close(window, cx)),
                ),
            )
    }
}

/// The lines of one expanded file.
fn file_body(
    f: &FileDiff,
    add_fill: gpui::Hsla,
    del_fill: gpui::Hsla,
    cx: &gpui::App,
) -> AnyElement {
    let theme = cx.theme();
    if f.binary {
        return div()
            .px_3()
            .py_2()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child("Binary file not shown.")
            .into_any_element();
    }
    let mono = theme.mono_font_family.clone();
    let mut rows = v_flex()
        .border_t_1()
        .border_color(theme.border)
        .font_family(mono)
        .text_xs();
    for (i, l) in f.lines.iter().enumerate() {
        let (bg, sign) = match l.kind {
            LineKind::Add => (Some(add_fill), "+"),
            LineKind::Del => (Some(del_fill), "-"),
            LineKind::Hunk => (Some(theme.muted), ""),
            LineKind::Context => (None, " "),
            LineKind::Note => (None, ""),
        };
        let num = |n: Option<u32>| n.map(|n| n.to_string()).unwrap_or_default();
        let text = match l.kind {
            LineKind::Hunk | LineKind::Note => l.text.clone(),
            _ => format!("{sign}{}", l.text),
        };
        rows = rows.child(
            h_flex()
                .id(SharedString::from(format!("diff-line-{i}")))
                .items_start()
                .when_some(bg, |d, c| d.bg(c))
                .child(
                    div()
                        .w(px(44.))
                        .flex_shrink_0()
                        .px_1()
                        .text_right()
                        .text_color(theme.muted_foreground)
                        .child(num(l.old_no)),
                )
                .child(
                    div()
                        .w(px(44.))
                        .flex_shrink_0()
                        .px_1()
                        .text_right()
                        .text_color(theme.muted_foreground)
                        .child(num(l.new_no)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px_2()
                        .whitespace_nowrap()
                        .text_color(match l.kind {
                            LineKind::Hunk | LineKind::Note => theme.muted_foreground,
                            _ => theme.foreground,
                        })
                        .child(SharedString::from(text)),
                ),
        );
    }
    if f.truncated {
        rows = rows.child(
            div()
                .px_3()
                .py_1()
                .text_color(theme.muted_foreground)
                .child(format!(
                    "Only the first {} lines are shown.",
                    wm_git::diff::MAX_LINES_PER_FILE
                )),
        );
    }
    div()
        .id("diff-lines")
        .overflow_x_scroll()
        .child(rows)
        .into_any_element()
}

fn open_diff(
    title: String,
    stores: Stores,
    load: impl FnOnce(
        crate::api::Api,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<GitDiff, crate::api::ApiError>>>,
    > + 'static,
    window: &mut Window,
    cx: &mut Context<GitPanel>,
) {
    let api = stores.api.clone();
    let view = cx.new(|_| DiffView {
        state: State::Loading,
        expanded: HashSet::new(),
    });
    ui_dialogs::open_view_dialog(window, cx, Some(title.into()), px(860.), view.clone(), None);
    let fut = load(api);
    cx.spawn(async move |_, cx| {
        let res = fut.await;
        view.update(cx, |v, cx| {
            v.loaded(res);
            cx.notify();
        });
    })
    .detach();
}

/// The uncommitted changes of worktree `w`.
pub(super) fn open_worktree_diff(
    panel: &mut GitPanel,
    w: GitWorktree,
    window: &mut Window,
    cx: &mut Context<GitPanel>,
) {
    let app_id = panel.app_id();
    let path = w.path.clone();
    open_diff(
        format!("Changes in {}", model::worktree_label(&w)),
        panel.stores().clone(),
        move |api| Box::pin(async move { api.git().worktree_diff(app_id, &path).await }),
        window,
        cx,
    );
}

/// What branch `b` changed since it left the app's HEAD.
pub(super) fn open_branch_diff(
    panel: &mut GitPanel,
    b: GitLocalBranch,
    window: &mut Window,
    cx: &mut Context<GitPanel>,
) {
    let app_id = panel.app_id();
    let name = b.name.clone();
    open_diff(
        format!("Changes on {}", b.name),
        panel.stores().clone(),
        move |api| Box::pin(async move { api.git().branch_diff(app_id, &name).await }),
        window,
        cx,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use wm_git::diff::parse_diff;

    #[test]
    fn small_diffs_start_expanded_and_big_ones_collapsed() {
        let small = parse_diff(
            "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-x\n+y\ndiff --git a/b b/b\n--- a/b\n+++ b/b\n@@ -1 +1 @@\n-x\n+y\n",
        );
        assert_eq!(auto_expanded(&small).len(), 2);
        let mut big = small.clone();
        big.files[0].lines = (0..AUTO_EXPAND_LINES + 1)
            .map(|i| wm_git::diff::DiffLine {
                kind: LineKind::Context,
                old_no: Some(i as u32),
                new_no: Some(i as u32),
                text: String::new(),
            })
            .collect();
        assert_eq!(auto_expanded(&big), HashSet::from([0]));
        assert!(auto_expanded(&GitDiff::default()).is_empty());
    }

    #[test]
    fn renames_show_both_names() {
        let d = parse_diff(
            "diff --git a/o.txt b/n.txt\nsimilarity index 100%\nrename from o.txt\nrename to n.txt\n",
        );
        assert_eq!(file_title(&d.files[0]), "o.txt → n.txt");
    }
}
