//! Compare two config sets of an app (`config-set-compare-dialog.tsx`): env
//! vars, templates and each run configuration side by side, with a
//! "Replace" button per section that copies that part into the current set.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use serde_json::json;
use wm_api::types::{ConfigSet, ConfigSetCompare};

use super::pick::{Choice, pick_button};
use super::selection::only_parts;
use super::set_dialogs::description;
use crate::state::Stores;
use crate::ui::dialogs;
use crate::ui::prelude::*;

/// The label of a status (`STATUS_LABEL`).
pub fn status_label(status: &str) -> &'static str {
    match status {
        "only_left" => "only here",
        "only_right" => "only there",
        "same" => "same",
        "different" => "different",
        "changed" => "changed",
        _ => "",
    }
}

/// The set compared with the current one: the picked one when it is still a
/// valid other set, else the first other set.
pub fn resolve_other(sets: &[ConfigSet], current_id: i64, picked: Option<i64>) -> Option<i64> {
    picked
        .filter(|p| *p != current_id && sets.iter().any(|s| s.id == *p))
        .or_else(|| sets.iter().find(|s| s.id != current_id).map(|s| s.id))
}

/// Entries that differ (`count`).
pub fn diff_count<'a>(statuses: impl IntoIterator<Item = &'a str>) -> usize {
    statuses.into_iter().filter(|s| *s != "same").count()
}

/// Whether a row shows with "only differences" on (`show`).
pub fn shown(only_diff: bool, status: &str) -> bool {
    !only_diff || status != "same"
}

/// "shared", "shared (left)" or "shared (right)" (empty when neither).
pub fn shared_tag(left: bool, right: bool) -> Option<&'static str> {
    match (left, right) {
        (false, false) => None,
        (true, true) => Some("shared"),
        (true, false) => Some("shared (left)"),
        (false, true) => Some("shared (right)"),
    }
}

/// One row to draw, whatever section it is from.
struct RowData {
    title: String,
    status: String,
    left: Option<String>,
    right: Option<String>,
    redacted: bool,
    shared: Option<&'static str>,
}

/// A tab of the dialog.
#[derive(Clone, PartialEq)]
enum Section {
    Env,
    Templates,
    Run(String),
}

pub struct CompareDialog {
    stores: Stores,
    sets: Vec<ConfigSet>,
    current: ConfigSet,
    picked: Option<i64>,
    result: Option<ConfigSetCompare>,
    error: Option<String>,
    loading: bool,
    only_diff: bool,
    copying: bool,
    tab: usize,
    /// The section whose "Replace" button was pressed once (asks to confirm).
    armed: Option<usize>,
    seq: u64,
}

/// Opens "Compare with…".
pub fn open(
    stores: &Stores,
    sets: Vec<ConfigSet>,
    current: ConfigSet,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    let title = format!("Compare “{}” with…", current.name);
    let dialog = cx.new(|cx| {
        let mut d = CompareDialog {
            stores: stores.clone(),
            sets,
            current,
            picked: None,
            result: None,
            error: None,
            loading: false,
            only_diff: true,
            copying: false,
            tab: 0,
            armed: None,
            seq: 0,
        };
        d.fetch(cx);
        d
    });
    dialogs::open_view_dialog(window, cx, Some(title.into()), px(768.), dialog, None);
}

impl CompareDialog {
    fn other(&self) -> Option<i64> {
        resolve_other(&self.sets, self.current.id, self.picked)
    }

    fn fetch(&mut self, cx: &mut Context<Self>) {
        let Some(other) = self.other() else {
            return;
        };
        self.seq += 1;
        let seq = self.seq;
        self.loading = true;
        self.error = None;
        let api = self.stores.api.clone();
        let current = self.current.id;
        cx.spawn(async move |this, cx| {
            let r = api.config_sets().compare(current, other).await;
            let _ = this.update(cx, |this, cx| {
                if this.seq != seq {
                    return;
                }
                this.loading = false;
                match r {
                    Ok(r) => {
                        this.result = Some(r);
                        this.error = None;
                    }
                    Err(e) => {
                        this.result = None;
                        this.error = Some(if e.message.is_empty() {
                            "Failed to compare".into()
                        } else {
                            e.message
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn sections(&self) -> Vec<(Section, String)> {
        let Some(r) = &self.result else {
            return vec![];
        };
        let mut v = vec![
            (
                Section::Env,
                format!(
                    "Env ({})",
                    diff_count(r.env.iter().map(|e| e.status.as_str()))
                ),
            ),
            (
                Section::Templates,
                format!(
                    "Templates ({})",
                    diff_count(r.templates.iter().map(|e| e.status.as_str()))
                ),
            ),
        ];
        for c in &r.commands {
            let name = if c.name.is_empty() { &c.kind } else { &c.name };
            v.push((
                Section::Run(c.kind.clone()),
                format!("{name} ({})", usize::from(c.status != "same")),
            ));
        }
        v
    }

    /// Copies one part of the other set into the current one (`copyPart`).
    fn copy_part(&mut self, section: Section, cx: &mut Context<Self>) {
        let Some(other) = self.other() else {
            return;
        };
        let (parts, what) = match &section {
            Section::Env => (
                only_parts(|p| p.env = Some(json!(true))),
                "env vars".to_string(),
            ),
            Section::Templates => (
                only_parts(|p| p.templates = Some(json!(true))),
                "templates".to_string(),
            ),
            Section::Run(kind) => {
                let name = self
                    .result
                    .as_ref()
                    .and_then(|r| r.commands.iter().find(|c| &c.kind == kind))
                    .map(|c| {
                        if c.name.is_empty() {
                            c.kind.clone()
                        } else {
                            c.name.clone()
                        }
                    })
                    .unwrap_or_else(|| kind.clone());
                let kind = kind.clone();
                (
                    only_parts(|p| p.run_configs = Some(json!([kind]))),
                    format!("{name} commands"),
                )
            }
        };
        self.copying = true;
        cx.notify();
        let stores = self.stores.clone();
        let current = self.current.clone();
        cx.spawn(async move |this, cx| {
            let r = stores
                .api
                .config_sets()
                .copy_from(current.id, other, Some(&parts))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.copying = false;
                match r {
                    Ok(_) => {
                        this.stores
                            .toast_success(format!("Replaced {what} in “{}”", current.name), cx);
                        this.fetch(cx);
                    }
                    Err(e) => this.stores.toast_error(&e.message, "Failed to copy", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn section_header(
        &self,
        index: usize,
        section: Section,
        disabled: bool,
        left: &str,
        right: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let armed = self.armed == Some(index);
        let label = if armed {
            "Confirm: replace".to_string()
        } else {
            format!("Replace with “{right}”")
        };
        h_flex()
            .items_center()
            .gap_3()
            .pb_2()
            .border_b_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .w_full()
                    .gap_3()
                    .items_center()
                    .text_xs()
                    .font_medium()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(SharedString::from(left.to_string())),
                    )
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .child(SharedString::from(right.to_string())),
                            )
                            .child(
                                Button::new(SharedString::from(format!("replace-{index}")))
                                    .xsmall()
                                    .when(armed, |b| b.danger())
                                    .when(!armed, |b| b.outline())
                                    .label(SharedString::from(label))
                                    .disabled(disabled || self.copying)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.armed == Some(index) {
                                            this.armed = None;
                                            this.copy_part(section.clone(), cx);
                                        } else {
                                            this.armed = Some(index);
                                        }
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn row(&self, i: usize, row: &RowData, cx: &gpui::App) -> AnyElement {
        let theme = cx.theme();
        let status_color = match row.status.as_str() {
            "only_left" => Tone::Warning.pill_colors(cx).2,
            "only_right" => theme.info,
            "different" | "changed" => Tone::Danger.pill_colors(cx).2,
            _ => theme.muted_foreground,
        };
        let side = |v: &Option<String>| -> AnyElement {
            if row.redacted {
                return div()
                    .flex_1()
                    .min_w_0()
                    .italic()
                    .text_color(theme.muted_foreground)
                    .child("hidden")
                    .into_any_element();
            }
            match v {
                None => div()
                    .flex_1()
                    .min_w_0()
                    .text_color(theme.muted_foreground)
                    .child("—")
                    .into_any_element(),
                Some(s) => div()
                    .flex_1()
                    .min_w_0()
                    .overflow_x_hidden()
                    .font_family(theme.mono_font_family.clone())
                    .text_xs()
                    .when(s.is_empty(), |d| {
                        d.text_color(theme.muted_foreground).child("(empty)")
                    })
                    .when(!s.is_empty(), |d| d.child(SharedString::from(s.clone())))
                    .into_any_element(),
            }
        };
        v_flex()
            .id(("cmp-row", i))
            .gap_1()
            .py_2()
            .border_b_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(theme.mono_font_family.clone())
                            .text_xs()
                            .font_medium()
                            .child(SharedString::from(row.title.clone())),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(status_color)
                            .child(status_label(&row.status)),
                    )
                    .when_some(row.shared, |d, s| {
                        d.child(div().text_xs().text_color(theme.muted_foreground).child(s))
                    }),
            )
            .child(
                h_flex()
                    .gap_3()
                    .items_start()
                    .child(side(&row.left))
                    .child(side(&row.right)),
            )
            .into_any_element()
    }

    fn body(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(result) = self.result.clone() else {
            return div().into_any_element();
        };
        let sections = self.sections();
        let index = self.tab.min(sections.len().saturating_sub(1));
        let Some((section, _)) = sections.get(index).cloned() else {
            return div().into_any_element();
        };
        let (left, right) = (result.left.name.clone(), result.right.name.clone());
        let only = self.only_diff;
        let empty = |cx: &gpui::App| {
            div()
                .py_3()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child("No differences.")
                .into_any_element()
        };
        let mut rows: Vec<RowData> = vec![];
        let (disabled, mut extra, show_empty): (bool, Option<AnyElement>, bool) = match &section {
            Section::Env => {
                for e in result.env.iter().filter(|e| shown(only, &e.status)) {
                    rows.push(RowData {
                        title: e.key.clone(),
                        status: e.status.clone(),
                        left: e.left.clone(),
                        right: e.right.clone(),
                        redacted: e.redacted,
                        shared: shared_tag(e.left_shared, e.right_shared),
                    });
                }
                (
                    diff_count(result.env.iter().map(|e| e.status.as_str())) == 0,
                    None,
                    rows.is_empty(),
                )
            }
            Section::Templates => {
                for t in result.templates.iter().filter(|t| shown(only, &t.status)) {
                    rows.push(RowData {
                        title: t.file_path.clone(),
                        status: t.status.clone(),
                        left: t.left.clone(),
                        right: t.right.clone(),
                        redacted: t.redacted,
                        shared: None,
                    });
                }
                (
                    diff_count(result.templates.iter().map(|e| e.status.as_str())) == 0,
                    None,
                    rows.is_empty(),
                )
            }
            Section::Run(kind) => {
                let list = result.commands.iter().find(|c| &c.kind == kind);
                let mut mode = None;
                let mut same_mode = true;
                let mut dis = true;
                if let Some(list) = list {
                    dis = list.status == "same";
                    same_mode = list.left_mode == list.right_mode;
                    if !same_mode {
                        let show = |m: &str| {
                            if m.is_empty() {
                                "—".to_string()
                            } else {
                                m.to_string()
                            }
                        };
                        mode = Some(
                            div()
                                .py_2()
                                .text_xs()
                                .child(format!(
                                    "Mode: {} vs {}",
                                    show(&list.left_mode),
                                    show(&list.right_mode)
                                ))
                                .into_any_element(),
                        );
                    }
                    for (i, c) in list.commands.iter().enumerate() {
                        if shown(only, &c.status) {
                            rows.push(RowData {
                                title: if c.label.is_empty() {
                                    format!("#{}", i + 1)
                                } else {
                                    c.label.clone()
                                },
                                status: c.status.clone(),
                                left: c.left.clone(),
                                right: c.right.clone(),
                                redacted: false,
                                shared: None,
                            });
                        }
                    }
                }
                (dis, mode, rows.is_empty() && same_mode)
            }
        };
        let header = self.section_header(index, section, disabled, &left, &right, cx);
        let tab_labels: Vec<SharedString> =
            sections.iter().map(|(_, l)| l.clone().into()).collect();
        let this = cx.entity();
        v_flex()
            .gap_3()
            .child(div().flex().child(tab_strip(
                "compare-tabs",
                tab_labels,
                index,
                move |ix, _, cx| {
                    this.update(cx, |this, cx| {
                        this.tab = ix;
                        this.armed = None;
                        cx.notify();
                    });
                },
            )))
            .child(
                v_flex()
                    .id("compare-body")
                    .max_h(px(420.))
                    .overflow_y_scroll()
                    .child(header)
                    .children(extra.take())
                    .children(rows.iter().enumerate().map(|(i, r)| self.row(i, r, cx)))
                    .when(show_empty, |d| d.child(empty(cx))),
            )
            .text_color(theme.foreground)
            .into_any_element()
    }
}

impl Render for CompareDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let this = cx.entity();
        let other = self.other();
        let others: Vec<&ConfigSet> = self
            .sets
            .iter()
            .filter(|s| s.id != self.current.id)
            .collect();
        let ids: Vec<i64> = others.iter().map(|s| s.id).collect();
        let choices: Vec<Choice> = others
            .iter()
            .map(|s| Choice::new(s.name.clone(), Some(s.id) == other))
            .collect();
        let current = others
            .iter()
            .find(|s| Some(s.id) == other)
            .map(|s| s.name.clone())
            .unwrap_or_default();
        let only_diff = self.only_diff;
        let loading = self.loading && self.result.is_none();
        let error = self.error.clone();
        let body = self.body(cx);
        v_flex()
            .gap_3()
            .child(description(
                "Left is the current set, right is the one you pick. Sets of the same app only.",
                cx,
            ))
            .child(
                h_flex()
                    .items_center()
                    .gap_3()
                    .child(pick_button(
                        "compare-other",
                        current,
                        choices,
                        false,
                        move |ix, _, cx| {
                            this.update(cx, |this, cx| {
                                this.picked = ids.get(ix).copied();
                                this.armed = None;
                                this.fetch(cx);
                            });
                        },
                    ))
                    .child(
                        Checkbox::new("compare-only-diff")
                            .checked(only_diff)
                            .label("Show only differences")
                            .on_click(cx.listener(|this, c: &bool, _, cx| {
                                this.only_diff = *c;
                                cx.notify();
                            })),
                    ),
            )
            .when(loading, |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("Comparing…"),
                )
            })
            .when_some(error, |d, e| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(theme.danger)
                        .child(SharedString::from(e)),
                )
            })
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(id: i64) -> ConfigSet {
        ConfigSet {
            id,
            name: format!("s{id}"),
            ..Default::default()
        }
    }

    #[test]
    fn other_is_the_pick_or_the_first_other_set() {
        let sets = vec![set(1), set(2), set(3)];
        assert_eq!(resolve_other(&sets, 1, None), Some(2));
        assert_eq!(resolve_other(&sets, 1, Some(3)), Some(3));
        // The current set, or a deleted one, falls back.
        assert_eq!(resolve_other(&sets, 1, Some(1)), Some(2));
        assert_eq!(resolve_other(&sets, 1, Some(9)), Some(2));
        assert_eq!(resolve_other(&[set(1)], 1, None), None);
    }

    #[test]
    fn counts_and_filters_differences() {
        assert_eq!(diff_count(["same", "different", "only_left"]), 2);
        assert!(shown(false, "same"));
        assert!(!shown(true, "same"));
        assert!(shown(true, "changed"));
    }

    #[test]
    fn labels_and_shared_tags() {
        assert_eq!(status_label("only_left"), "only here");
        assert_eq!(status_label("only_right"), "only there");
        assert_eq!(status_label("changed"), "changed");
        assert_eq!(shared_tag(false, false), None);
        assert_eq!(shared_tag(true, true), Some("shared"));
        assert_eq!(shared_tag(true, false), Some("shared (left)"));
        assert_eq!(shared_tag(false, true), Some("shared (right)"));
    }
}
