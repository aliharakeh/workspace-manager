//! The search palette (`command-palette.tsx`): workspaces and apps, filtered
//! as you type, arrow keys and Enter to open.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Context, Entity, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div, px,
};

use crate::route::AppTab;
use crate::shortcuts::shortcut_parts;
use crate::state::Stores;
use crate::ui::dialogs;
use crate::ui::prelude::*;
use crate::ui::{MoveDown, MoveUp};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaletteKind {
    Workspace,
    App,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteItem {
    pub kind: PaletteKind,
    /// Workspace id for workspaces, app id for apps.
    pub id: i64,
    pub workspace_id: Option<i64>,
    pub title: String,
    pub subtitle: Option<String>,
}

/// All workspaces, then all apps with their workspace as the subtitle (the
/// `paletteItems` of `App.tsx`).
pub fn palette_items(stores: &Stores, cx: &gpui::App) -> Vec<PaletteItem> {
    let workspaces = stores.workspaces.read(cx).workspaces.clone();
    let apps = stores.apps.read(cx);
    let mut items: Vec<PaletteItem> = workspaces
        .iter()
        .map(|w| PaletteItem {
            kind: PaletteKind::Workspace,
            id: w.id,
            workspace_id: None,
            title: w.name.clone(),
            subtitle: Some("Workspace".into()),
        })
        .collect();
    for w in &workspaces {
        items.extend(apps.apps(w.id).into_iter().map(|a| PaletteItem {
            kind: PaletteKind::App,
            id: a.id,
            workspace_id: Some(w.id),
            title: a.name,
            subtitle: Some(w.name.clone()),
        }));
    }
    items
}

fn matches(item: &PaletteItem, q: &str) -> bool {
    q.is_empty()
        || item.title.to_lowercase().contains(q)
        || item
            .subtitle
            .as_ref()
            .is_some_and(|s| s.to_lowercase().contains(q))
}

/// Filters and orders the items for a query: title prefix matches first, then
/// subtitle prefix, then the rest, each group alphabetical (`results` in
/// `command-palette.tsx`).
pub fn filter_items(items: &[PaletteItem], query: &str) -> Vec<PaletteItem> {
    let q = query.trim().to_lowercase();
    let mut scored: Vec<(u8, &PaletteItem)> = items
        .iter()
        .filter(|i| matches(i, &q))
        .map(|i| {
            let score = if q.is_empty() || i.title.to_lowercase().starts_with(&q) {
                0
            } else if i
                .subtitle
                .as_ref()
                .is_some_and(|s| s.to_lowercase().starts_with(&q))
            {
                1
            } else {
                2
            };
            (score, i)
        })
        .collect();
    scored.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.title.to_lowercase().cmp(&b.1.title.to_lowercase()))
    });
    scored.into_iter().map(|(_, i)| i.clone()).collect()
}

/// Splits `text` around the first case-insensitive occurrence of `query`:
/// (before, matched, after).
pub fn highlight_parts(text: &str, query: &str) -> (String, String, String) {
    if query.is_empty() {
        return (text.to_string(), String::new(), String::new());
    }
    let lower = text.to_lowercase();
    let q = query.to_lowercase();
    // Lowercasing can change byte lengths; only highlight when it did not.
    match lower.find(&q) {
        Some(i)
            if lower.len() == text.len()
                && text.is_char_boundary(i)
                && text.is_char_boundary(i + q.len()) =>
        {
            (
                text[..i].to_string(),
                text[i..i + q.len()].to_string(),
                text[i + q.len()..].to_string(),
            )
        }
        _ => (text.to_string(), String::new(), String::new()),
    }
}

pub struct Palette {
    stores: Stores,
    input: Entity<InputState>,
    items: Vec<PaletteItem>,
    active: usize,
    scroll: gpui::ScrollHandle,
    shortcut: String,
    _subs: Vec<Subscription>,
}

impl Palette {
    pub fn new(
        stores: Stores,
        shortcut: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let items = palette_items(&stores, cx);
        let input = text_input(window, cx, "Search workspaces and apps…", "");
        let subs =
            vec![cx.subscribe_in(
                &input,
                window,
                |this, _, ev: &InputEvent, window, cx| match ev {
                    InputEvent::Change => {
                        this.active = 0;
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => this.select(this.active, window, cx),
                    _ => {}
                },
            )];
        Self {
            stores,
            input,
            items,
            active: 0,
            scroll: gpui::ScrollHandle::new(),
            shortcut,
            _subs: subs,
        }
    }

    pub fn input_focus(&self, cx: &gpui::App) -> FocusHandle {
        self.input.focus_handle(cx)
    }

    fn results(&self, cx: &gpui::App) -> Vec<PaletteItem> {
        filter_items(&self.items, &input_value(&self.input, cx))
    }

    /// Opens a result and closes the palette (`handlePaletteSelect`). The
    /// list is shown workspaces first, then apps; `index` counts in that
    /// order.
    fn select(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let results = self.ordered(cx);
        let Some(item) = results.get(index).cloned() else {
            return;
        };
        dialogs::close(window, cx);
        match item.kind {
            PaletteKind::Workspace => self.stores.go_workspace(item.id, cx),
            PaletteKind::App => {
                if let Some(ws) = item.workspace_id {
                    self.stores.go_app(ws, item.id, AppTab::Env, cx);
                }
            }
        }
    }

    /// The results in display order: workspaces section, then apps section.
    fn ordered(&self, cx: &gpui::App) -> Vec<PaletteItem> {
        let results = self.results(cx);
        let mut out: Vec<PaletteItem> = results
            .iter()
            .filter(|r| r.kind == PaletteKind::Workspace)
            .cloned()
            .collect();
        out.extend(results.into_iter().filter(|r| r.kind == PaletteKind::App));
        out
    }

    fn move_active(&mut self, delta: isize, cx: &mut Context<Self>) {
        let ordered = self.ordered(cx);
        let n = ordered.len();
        if n == 0 {
            return;
        }
        self.active = (self.active as isize + delta).clamp(0, n as isize - 1) as usize;
        // Section headers are children of the list too.
        let workspaces = ordered
            .iter()
            .filter(|r| r.kind == PaletteKind::Workspace)
            .count();
        let child = self.active
            + if self.active >= workspaces && workspaces > 0 {
                2
            } else {
                1
            };
        self.scroll.scroll_to_item(child);
        cx.notify();
    }
}

impl Render for Palette {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let query = input_value(&self.input, cx).trim().to_string();
        let ordered = self.ordered(cx);
        let active = self.active.min(ordered.len().saturating_sub(1));

        let mut list = v_flex()
            .id("palette-list")
            .max_h(px(416.))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .p_1p5();
        if ordered.is_empty() {
            list = list.child(
                div()
                    .px_3()
                    .py_8()
                    .text_center()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(SharedString::from(format!("No results for “{query}”."))),
            );
        } else {
            let mut last_kind = None;
            for (i, item) in ordered.iter().enumerate() {
                if last_kind != Some(item.kind) {
                    last_kind = Some(item.kind);
                    list = list.child(
                        div()
                            .px_3()
                            .py_1()
                            .text_xs()
                            .font_medium()
                            .text_color(theme.muted_foreground)
                            .child(match item.kind {
                                PaletteKind::Workspace => "WORKSPACES",
                                PaletteKind::App => "APPS",
                            }),
                    );
                }
                let (pre, hit, post) = highlight_parts(&item.title, &query);
                let is_active = i == active;
                list = list.child(
                    h_flex()
                        .id(("palette-item", i))
                        .w_full()
                        .gap_2p5()
                        .px_3()
                        .py_2()
                        .items_center()
                        .rounded(px(6.))
                        .text_sm()
                        .cursor_pointer()
                        .when(is_active, |d| {
                            d.bg(theme.accent).text_color(theme.accent_foreground)
                        })
                        .on_hover(cx.listener(move |this, hovered, _, cx| {
                            if *hovered && this.active != i {
                                this.active = i;
                                cx.notify();
                            }
                        }))
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.select(i, window, cx)),
                        )
                        .child(
                            Icon::new(match item.kind {
                                PaletteKind::Workspace => IconName::Folder,
                                PaletteKind::App => IconName::AppWindow,
                            })
                            .size(px(16.))
                            .text_color(theme.muted_foreground),
                        )
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w_0()
                                .child(SharedString::from(pre))
                                .child(
                                    div()
                                        .font_medium()
                                        .text_color(theme.foreground)
                                        .child(SharedString::from(hit)),
                                )
                                .child(SharedString::from(post)),
                        )
                        .when_some(item.subtitle.clone(), |d, s| {
                            d.child(
                                div()
                                    .max_w(px(224.))
                                    .truncate()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(SharedString::from(s)),
                            )
                        }),
                );
            }
        }

        let hint = |keys: &[&str], text: &str| {
            h_flex()
                .gap_2()
                .items_center()
                .children(keys.iter().map(|k| kbd(k.to_string())))
                .child(SharedString::from(text.to_string()))
        };

        v_flex()
            .w_full()
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| this.move_active(1, cx)))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| this.move_active(-1, cx)))
            .child(
                h_flex()
                    .gap_2p5()
                    .px_4()
                    .py_3()
                    .items_center()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        Icon::new(IconName::Search)
                            .size(px(16.))
                            .text_color(theme.muted_foreground),
                    )
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&self.input).appearance(false).cleanable(false)),
                    ),
            )
            .child(list)
            .child(
                h_flex()
                    .justify_between()
                    .gap_2()
                    .px_4()
                    .py_2()
                    .border_t_1()
                    .border_color(theme.border)
                    .bg(theme.muted.opacity(0.4))
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(hint(&["↑", "↓"], "to navigate"))
                            .child(hint(&["↵"], "to open"))
                            .child(hint(&["esc"], "to close")),
                    )
                    .when(!self.shortcut.is_empty(), |d| {
                        d.child(
                            h_flex()
                                .gap_1()
                                .items_center()
                                .child("Shortcut")
                                .child(kbd_row(shortcut_parts(&self.shortcut))),
                        )
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ws(id: i64, title: &str) -> PaletteItem {
        PaletteItem {
            kind: PaletteKind::Workspace,
            id,
            workspace_id: None,
            title: title.into(),
            subtitle: Some("Workspace".into()),
        }
    }

    fn app(id: i64, title: &str, ws: &str) -> PaletteItem {
        PaletteItem {
            kind: PaletteKind::App,
            id,
            workspace_id: Some(1),
            title: title.into(),
            subtitle: Some(ws.into()),
        }
    }

    fn titles(v: &[PaletteItem]) -> Vec<&str> {
        v.iter().map(|i| i.title.as_str()).collect()
    }

    #[test]
    fn empty_query_lists_everything_alphabetically() {
        let items = [ws(1, "Zeta"), app(2, "beta", "Zeta"), ws(3, "alpha")];
        assert_eq!(
            titles(&filter_items(&items, "  ")),
            ["alpha", "beta", "Zeta"]
        );
    }

    #[test]
    fn prefix_title_beats_subtitle_beats_substring() {
        let items = [
            app(1, "my-web", "Other"),
            app(2, "web-app", "Other"),
            app(3, "api", "Webstuff"),
            ws(4, "Webshop"),
        ];
        let out = filter_items(&items, "web");
        // title prefix: web-app, Webshop (alphabetical); subtitle prefix: api;
        // then the substring match: my-web.
        assert_eq!(titles(&out), ["web-app", "Webshop", "api", "my-web"]);
    }

    #[test]
    fn matches_subtitle_and_ignores_case() {
        let items = [app(1, "svc", "Production"), app(2, "db", "Staging")];
        assert_eq!(titles(&filter_items(&items, "PROD")), ["svc"]);
        assert!(filter_items(&items, "nothing").is_empty());
    }

    #[test]
    fn highlights_the_first_match() {
        assert_eq!(
            highlight_parts("My Web App", "web"),
            ("My ".to_string(), "Web".to_string(), " App".to_string())
        );
        assert_eq!(
            highlight_parts("abc", ""),
            ("abc".into(), String::new(), String::new())
        );
        assert_eq!(highlight_parts("abc", "zz").1, "");
    }
}
