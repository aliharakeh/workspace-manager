//! Templates panel (`templates-panel.tsx`, `template-editor.tsx`): files
//! written before a run, with a code editor (highlighted by the file's
//! extension) and a preview rendered by the daemon (`templates.render`).

mod item;
pub mod logic;
#[cfg(test)]
mod view_tests;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyView, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, Window, div, px,
};

use super::{PanelCtx, PanelDef, Placement};
use crate::route::AppTab;
use crate::state::{AppStoreEvent, Stores};
use crate::ui::prelude::*;
use item::{ItemEvent, TemplateItem};

pub static PANEL: PanelDef = PanelDef {
    id: "templates",
    title: "Templates",
    icon: IconName::FileCode,
    placement: Placement::AppTab(AppTab::Templates),
    build,
};

fn build(ctx: &PanelCtx, window: &mut Window, cx: &mut App) -> AnyView {
    let ctx = ctx.clone();
    cx.new(|cx| TemplatesPanel::new(ctx, window, cx)).into()
}

struct Row {
    item: Entity<TemplateItem>,
    _sub: Subscription,
}

struct TemplatesPanel {
    stores: Stores,
    app_id: i64,
    rows: Vec<Row>,
    query: Entity<InputState>,
    loading: bool,
    adding: bool,
    _subs: Vec<Subscription>,
}

impl TemplatesPanel {
    fn new(ctx: PanelCtx, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let app_id = ctx.app_id();
        let query = text_input(window, cx, "Search file path…", "");
        let subs = vec![
            cx.subscribe_in(&query, window, |_, _, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }),
            // Another client wrote a template of this app.
            cx.subscribe_in(
                &ctx.stores.apps,
                window,
                |this, _, ev: &AppStoreEvent, window, cx| {
                    if let AppStoreEvent::AppDataChanged { entity } = ev
                        && entity == "template"
                    {
                        this.load(window, cx);
                    }
                },
            ),
        ];
        let mut panel = Self {
            stores: ctx.stores,
            app_id,
            rows: Vec::new(),
            query,
            loading: true,
            adding: false,
            _subs: subs,
        };
        panel.load(window, cx);
        panel
    }

    fn make_row(
        &self,
        template: wm_api::types::Template,
        open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Row {
        let stores = self.stores.clone();
        let app_id = self.app_id;
        let item = cx.new(|cx| TemplateItem::new(stores, app_id, template, open, window, cx));
        let sub = cx.subscribe(&item, |this, _, ev: &ItemEvent, cx| match ev {
            ItemEvent::Deleted(id) => {
                this.rows.retain(|r| r.item.read(cx).template.id != *id);
                cx.notify();
            }
        });
        Row { item, _sub: sub }
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let api = self.stores.api.clone();
        let app_id = self.app_id;
        cx.spawn_in(window, async move |this, cx| {
            let result = api.templates().list(app_id).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.loading = false;
                match result {
                    Ok(list) => this.apply_list(list, window, cx),
                    Err(e) => this
                        .stores
                        .toast_error(&e.message, "Failed to load templates", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Keeps the rows (and their unsaved edits) of templates that still exist.
    fn apply_list(
        &mut self,
        list: Vec<wm_api::types::Template>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut old = std::mem::take(&mut self.rows);
        for template in list {
            match old
                .iter()
                .position(|r| r.item.read(cx).template.id == template.id)
            {
                Some(ix) => {
                    let row = old.remove(ix);
                    row.item
                        .update(cx, |i, cx| i.apply_remote(template, window, cx));
                    self.rows.push(row);
                }
                None => {
                    let row = self.make_row(template, false, window, cx);
                    self.rows.push(row);
                }
            }
        }
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.adding = true;
        cx.notify();
        let api = self.stores.api.clone();
        let app_id = self.app_id;
        cx.spawn_in(window, async move |this, cx| {
            let picked = api.fs().pick_app_file(cx, app_id).await;
            let created = match picked {
                Ok(p) if !p.cancelled && !p.relative_path.is_empty() => Some(
                    api.templates()
                        .create(
                            app_id,
                            &wm_api::types::TemplateCreateInput {
                                file_path: p.relative_path,
                                content: Some(p.content),
                                private: None,
                            },
                        )
                        .await,
                ),
                Ok(_) => None,
                Err(e) => Some(Err(e)),
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.adding = false;
                match created {
                    Some(Ok(template)) => {
                        // Keep the list sorted by path, close the others, open the new one.
                        for r in &this.rows {
                            r.item.update(cx, |i, cx| i.set_open(false, cx));
                        }
                        let paths: Vec<String> = this
                            .rows
                            .iter()
                            .map(|r| r.item.read(cx).template.file_path.clone())
                            .collect();
                        let at = logic::insert_index(
                            paths.iter().map(String::as_str),
                            &template.file_path,
                        );
                        let row = this.make_row(template, true, window, cx);
                        this.rows.insert(at, row);
                        this.stores.toast_success("Template created from file", cx);
                    }
                    Some(Err(e)) => {
                        this.stores
                            .toast_error(&e.message, "Failed to add template", cx)
                    }
                    None => {}
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for TemplatesPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        if self.loading {
            return div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("Loading…")
                .into_any_element();
        }
        let query = input_value(&self.query, cx);
        let total = self.rows.len();
        let visible: Vec<&Row> = self
            .rows
            .iter()
            .filter(|r| logic::matches_query(&r.item.read(cx).template.file_path, &query))
            .collect();

        let add_label = if self.adding {
            "Browsing…"
        } else {
            "Add template"
        };
        let top = h_flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap_2()
            .child(
                Button::new("template-add")
                    .primary()
                    .icon(IconName::Plus)
                    .label(add_label)
                    .disabled(self.adding)
                    .on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
            );

        let search = (total > 0).then(|| {
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    div().max_w(px(384.)).flex_1().child(
                        Input::new(&self.query)
                            .prefix(Icon::new(IconName::Search).size(px(16.)))
                            .cleanable(true)
                            .aria_label("Search templates"),
                    ),
                )
                .child(div().text_xs().text_color(theme.muted_foreground).child(
                    SharedString::from(format!("{} of {}", visible.len(), total)),
                ))
        });

        let list = if total == 0 {
            div()
                .rounded(px(10.))
                .border_1()
                .border_color(theme.border)
                .p_6()
                .child(empty_state(
                    Some(IconName::FileCode),
                    "No templates",
                    Some("Browse a file from the project. We’ll load its contents so you can turn values into {{env}} variables."),
                    [Button::new("template-choose")
                        .outline()
                        .icon(IconName::FolderOpen)
                        .label(if self.adding { "Browsing…" } else { "Choose a file" })
                        .disabled(self.adding)
                        .on_click(cx.listener(|this, _, window, cx| this.add(window, cx)))
                        .into_any_element()],
                ))
                .into_any_element()
        } else if visible.is_empty() {
            div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(SharedString::from(format!(
                    "No templates match “{}”.",
                    query.trim()
                )))
                .into_any_element()
        } else {
            v_flex()
                .gap_2()
                .children(visible.iter().map(|r| r.item.clone()))
                .into_any_element()
        };

        v_flex()
            .gap_4()
            .child(top)
            .when_some(search, |d, s| d.child(s))
            .child(list)
            .into_any_element()
    }
}
