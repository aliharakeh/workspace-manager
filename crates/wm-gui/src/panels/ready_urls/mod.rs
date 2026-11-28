//! Settings tab: the regexes that find a server address in a run's output
//! (`ready-url-patterns-panel.tsx`).

mod row;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyView, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, Window, div, px,
};
use wm_api::types::{self as t, ReadyUrlPattern};

use super::{PanelCtx, PanelDef, Placement, SettingsTab};
use crate::state::Stores;
use crate::ui::confirm_with_details;
use crate::ui::prelude::*;
use crate::ui::{Textarea, TextareaState};
use row::{PatternRow, RowEvent};

pub static PANEL: PanelDef = PanelDef {
    id: "ready_urls",
    title: "Ready URL patterns",
    icon: IconName::Link2,
    placement: Placement::Settings(SettingsTab::ReadyUrls),
    build,
};

fn build(ctx: &PanelCtx, window: &mut Window, cx: &mut App) -> AnyView {
    let ctx = ctx.clone();
    cx.new(|cx| ReadyUrlsPanel::new(ctx, window, cx)).into()
}

/// `matchesQuery`: label, pattern or key contains the (trimmed) query.
pub fn matches_query(item: &ReadyUrlPattern, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    item.label.to_lowercase().contains(&q)
        || item.pattern.to_lowercase().contains(&q)
        || item
            .key
            .as_ref()
            .is_some_and(|k| k.to_lowercase().contains(&q))
}

/// What a label and a pattern must satisfy before they are sent: both are
/// trimmed and neither may be empty. Returns the trimmed pair or the toast.
pub fn validate(label: &str, pattern: &str) -> Result<(String, String), &'static str> {
    let label = label.trim();
    let pattern = pattern.trim();
    if label.is_empty() {
        return Err("Label is required");
    }
    if pattern.is_empty() {
        return Err("Pattern is required");
    }
    Ok((label.to_string(), pattern.to_string()))
}

struct Entry {
    row: Entity<PatternRow>,
    _sub: Subscription,
}

struct ReadyUrlsPanel {
    stores: Stores,
    entries: Vec<Entry>,
    label: Entity<InputState>,
    pattern: Entity<TextareaState>,
    query: Entity<InputState>,
    loading: bool,
    adding: bool,
    show_add: bool,
    /// The pattern being deleted (so its row shows as busy).
    deleting: Option<i64>,
    _subs: Vec<Subscription>,
}

impl ReadyUrlsPanel {
    fn new(ctx: PanelCtx, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = text_input(window, cx, "Search label, key, or regex…", "");
        let label = text_input(window, cx, "Vite", "");
        let pattern = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(3)
                .placeholder(r"\bLocal:\s+(?<url>https?:\/\/\S+)")
        });
        let subs = vec![
            cx.subscribe_in(&query, window, |_, _, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }),
        ];
        let mut panel = Self {
            stores: ctx.stores,
            entries: Vec::new(),
            label,
            pattern,
            query,
            loading: true,
            adding: false,
            show_add: false,
            deleting: None,
            _subs: subs,
        };
        panel.load(window, cx);
        panel
    }

    fn make_entry(
        &self,
        item: ReadyUrlPattern,
        open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entry {
        let stores = self.stores.clone();
        let row = cx.new(|cx| PatternRow::new(stores, item, open, window, cx));
        let sub = cx.subscribe_in(
            &row,
            window,
            |this, _, ev: &RowEvent, window, cx| match ev {
                RowEvent::Delete(item) => this.request_delete(item.clone(), window, cx),
            },
        );
        Entry { row, _sub: sub }
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let api = self.stores.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = api.ready_url_patterns().list().await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.loading = false;
                match result {
                    Ok(list) => {
                        this.entries = list
                            .into_iter()
                            .map(|p| this.make_entry(p, false, window, cx))
                            .collect();
                    }
                    Err(e) => this
                        .stores
                        .toast_error(&e.message, "Failed to load patterns", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let label = input_value(&self.label, cx);
        let pattern = self.pattern.read(cx).value().to_string();
        let (label, pattern) = match validate(&label, &pattern) {
            Ok(v) => v,
            Err(msg) => {
                self.stores.toast_error(msg, "", cx);
                return;
            }
        };
        self.adding = true;
        cx.notify();
        let api = self.stores.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = api
                .ready_url_patterns()
                .create(&t::ReadyUrlPatternCreateInput {
                    label,
                    pattern,
                    flags: None,
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.adding = false;
                match result {
                    Ok(created) => {
                        for e in &this.entries {
                            e.row.update(cx, |r, cx| r.set_open(false, cx));
                        }
                        let entry = this.make_entry(created, true, window, cx);
                        this.entries.push(entry);
                        this.label.update(cx, |s, cx| s.set_value("", window, cx));
                        this.pattern.update(cx, |s, cx| s.set_value("", window, cx));
                        this.query.update(cx, |s, cx| s.set_value("", window, cx));
                        this.show_add = false;
                        this.stores.toast_success("Pattern added", cx);
                    }
                    Err(e) => this.stores.toast_error(&e.message, "Failed to add", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn request_delete(
        &mut self,
        item: ReadyUrlPattern,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let this = cx.entity();
        let mut rows = vec![(
            SharedString::from("Label"),
            SharedString::from(item.label.clone()),
            false,
        )];
        if let Some(key) = item.key.clone().filter(|k| !k.is_empty()) {
            rows.push((SharedString::from("Key"), SharedString::from(key), true));
        }
        rows.push((
            SharedString::from("Pattern"),
            SharedString::from(item.pattern.clone()),
            true,
        ));
        let id = item.id;
        confirm_with_details(
            window,
            cx,
            "Delete pattern?",
            "This removes the pattern from ready-URL detection. This cannot be undone.",
            rows,
            "Delete pattern",
            move |_, cx| {
                this.update(cx, |this, cx| this.delete(id, cx));
            },
        );
    }

    fn delete(&mut self, id: i64, cx: &mut Context<Self>) {
        self.deleting = Some(id);
        cx.notify();
        let api = self.stores.api.clone();
        cx.spawn(async move |this, cx| {
            let result = api.ready_url_patterns().delete(id).await;
            let _ = this.update(cx, |this, cx| {
                this.deleting = None;
                match result {
                    Ok(_) => {
                        this.entries.retain(|e| e.row.read(cx).id() != id);
                        this.stores.toast_success("Pattern deleted", cx);
                    }
                    Err(e) => this.stores.toast_error(&e.message, "Failed to delete", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for ReadyUrlsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        if self.loading {
            return v_flex()
                .gap_3()
                .child(div().h(px(32.)).w_full().rounded(px(6.)).bg(theme.muted))
                .children((0..3).map(|_| div().h(px(64.)).w_full().rounded(px(6.)).bg(theme.muted)))
                .into_any_element();
        }
        let query = input_value(&self.query, cx);
        let q = query.trim().to_string();
        let total = self.entries.len();
        let visible: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|e| matches_query(&e.row.read(cx).item, &q))
            .collect();
        for e in &self.entries {
            let id = e.row.read(cx).id();
            let busy = self.deleting == Some(id);
            e.row.update(cx, |r, _| r.set_deleting(busy));
        }

        let header = h_flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(div().text_sm().font_medium().child("Log URL patterns"))
            .child(pill(total.to_string()));

        let toolbar = h_flex()
            .gap_2()
            .items_center()
            .child(
                div().flex_1().child(
                    Input::new(&self.query)
                        .prefix(Icon::new(IconName::Search).size(px(16.)))
                        .cleanable(true)
                        .aria_label("Search patterns"),
                ),
            )
            .child({
                let b = Button::new("pattern-toggle-add")
                    .icon(IconName::Plus)
                    .label(if self.show_add {
                        "Cancel"
                    } else {
                        "Add pattern"
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_add = !this.show_add;
                        cx.notify();
                    }));
                if self.show_add { b } else { b.primary() }
            });

        let add_form = self.show_add.then(|| {
            v_flex()
                .gap_3()
                .rounded(px(8.))
                .border_1()
                .border_color(theme.border)
                .bg(theme.muted.opacity(0.3))
                .p_3()
                .child(crate::ui::field("Label", Input::new(&self.label)))
                .child(crate::ui::field(
                    "Pattern",
                    v_flex()
                        .gap_1p5()
                        .child(Textarea::new(&self.pattern).h(px(72.)))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child("Include a named group url or port."),
                        ),
                ))
                .child(
                    h_flex().justify_end().child(
                        Button::new("pattern-add")
                            .primary()
                            .icon(IconName::Plus)
                            .label(if self.adding {
                                "Adding…"
                            } else {
                                "Add pattern"
                            })
                            .disabled(self.adding)
                            .on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
                    ),
                )
        });

        let list = if total == 0 {
            div()
                .rounded(px(10.))
                .border_1()
                .border_color(theme.border)
                .p_6()
                .child(empty_state(
                    Some(IconName::Link2),
                    "No URL patterns",
                    Some("Add a regex with a named url or port group to detect server addresses in logs."),
                    [],
                ))
                .into_any_element()
        } else if visible.is_empty() {
            div()
                .rounded(px(10.))
                .border_1()
                .border_color(theme.border)
                .p_6()
                .child(empty_state(
                    Some(IconName::Search),
                    "No matches",
                    Some(format!("Nothing matches “{q}”. Try another search.")),
                    [],
                ))
                .into_any_element()
        } else {
            v_flex()
                .gap_2()
                .children(visible.iter().map(|e| e.row.clone()))
                .into_any_element()
        };

        v_flex()
            .gap_4()
            .child(header)
            .child(toolbar)
            .when_some(add_form, |d, f| d.child(f))
            .child(list)
            .when(total > 0 && !q.is_empty(), |d| {
                d.child(div().text_xs().text_color(theme.muted_foreground).child(
                    SharedString::from(format!("Showing {} of {}", visible.len(), total)),
                ))
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pat(label: &str, pattern: &str, key: Option<&str>) -> ReadyUrlPattern {
        ReadyUrlPattern {
            id: 1,
            key: key.map(String::from),
            label: label.into(),
            pattern: pattern.into(),
            ..Default::default()
        }
    }

    #[test]
    fn query_matches_label_pattern_or_key() {
        let p = pat("Vite", r"Local:\s+(?<url>\S+)", Some("vite"));
        assert!(matches_query(&p, ""));
        assert!(matches_query(&p, "VIT"));
        assert!(matches_query(&p, "local:"));
        assert!(!matches_query(&p, "webpack"));
        let custom = pat("Mine", "x", None);
        assert!(matches_query(&custom, "mine"));
        assert!(!matches_query(&custom, "vite"));
    }

    #[test]
    fn validation_trims_and_requires_both_fields() {
        assert_eq!(validate("  A ", " b "), Ok(("A".into(), "b".into())));
        assert_eq!(validate("  ", "x"), Err("Label is required"));
        assert_eq!(validate("A", " \n"), Err("Pattern is required"));
        // The label is checked first, as in React.
        assert_eq!(validate("", ""), Err("Label is required"));
    }
}
