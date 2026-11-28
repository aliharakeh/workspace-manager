//! "What to copy" picker (`config-sets/parts-picker.tsx`,
//! `category-picker.tsx`): tabs for env vars, templates and run
//! configurations, each with a search box, a "Select all" box and a list.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};
use wm_api::types::ConfigSetDetail;

use super::selection::{CategoryItem, CategorySel, CopySel, filter_items};
use crate::api::Api;
use crate::ui::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cat {
    Env,
    Templates,
    RunConfigs,
}

const CATS: [(Cat, &str); 3] = [
    (Cat::Env, "Env vars"),
    (Cat::Templates, "Templates"),
    (Cat::RunConfigs, "Run configurations"),
];

/// The items of each category of a source set.
fn category_items(detail: &ConfigSetDetail, cat: Cat) -> Vec<CategoryItem> {
    match cat {
        Cat::Env => detail
            .env_vars
            .iter()
            .map(|v| CategoryItem {
                id: v.key.clone(),
                title: v.key.clone(),
                sub: Some(v.value.clone()),
            })
            .collect(),
        Cat::Templates => detail
            .templates
            .iter()
            .map(|t| CategoryItem {
                id: t.file_path.clone(),
                title: t.file_path.clone(),
                sub: None,
            })
            .collect(),
        Cat::RunConfigs => detail
            .run_configs
            .iter()
            .map(|c| CategoryItem {
                id: c.kind.clone(),
                title: c.name.clone(),
                sub: Some(format!("{} commands · {}", c.commands.len(), c.mode)),
            })
            .collect(),
    }
}

pub struct PartsPicker {
    api: Api,
    id: SharedString,
    detail: Option<ConfigSetDetail>,
    loading: bool,
    error: Option<String>,
    sel: CopySel,
    tab: usize,
    query: Entity<InputState>,
    /// The source set being fetched (a late answer for another one is dropped).
    request: Option<i64>,
    _subs: Vec<Subscription>,
}

impl PartsPicker {
    pub fn new(
        api: Api,
        id: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let query = text_input(window, cx, "Search…", "");
        let sub = cx.subscribe(&query, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            api,
            id: id.into(),
            detail: None,
            loading: false,
            error: None,
            sel: CopySel::default(),
            tab: 0,
            query,
            request: None,
            _subs: vec![sub],
        }
    }

    pub fn sel(&self) -> &CopySel {
        &self.sel
    }

    /// Forgets the source (`resetSource` plus a blank selection).
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.request = None;
        self.detail = None;
        self.loading = false;
        self.error = None;
        self.sel = CopySel::default();
        cx.notify();
    }

    /// Loads the source set (`loadSourceDetail`), with a blank selection.
    pub fn load(&mut self, id: i64, cx: &mut Context<Self>) {
        self.clear(cx);
        self.request = Some(id);
        self.loading = true;
        let api = self.api.clone();
        cx.spawn(async move |this, cx| {
            let result = api.config_sets().detail(id).await;
            let _ = this.update(cx, |this, cx| {
                if this.request != Some(id) {
                    return;
                }
                this.loading = false;
                match result {
                    Ok(d) => this.detail = Some(d),
                    Err(e) => {
                        this.detail = None;
                        this.error = Some(if e.message.is_empty() {
                            "Failed to load source set".into()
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

    fn sel_mut(&mut self, cat: Cat) -> &mut CategorySel {
        match cat {
            Cat::Env => &mut self.sel.env,
            Cat::Templates => &mut self.sel.templates,
            Cat::RunConfigs => &mut self.sel.run_configs,
        }
    }

    fn sel_of(&self, cat: Cat) -> &CategorySel {
        match cat {
            Cat::Env => &self.sel.env,
            Cat::Templates => &self.sel.templates,
            Cat::RunConfigs => &self.sel.run_configs,
        }
    }

    fn category(
        &self,
        cat: Cat,
        detail: &ConfigSetDetail,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let items = category_items(detail, cat);
        let count = items.len();
        let sel = self.sel_of(cat).clone();
        let query = input_value(&self.query, cx);
        let visible: Vec<CategoryItem> =
            filter_items(&items, &query).into_iter().cloned().collect();
        let all_checked = sel.all_checked(count);
        let id = self.id.clone();

        v_flex()
            .min_w_0()
            .gap_2()
            .when(count > 0, |d| {
                d.child(
                    Input::new(&self.query)
                        .prefix(Icon::new(IconName::Search))
                        .cleanable(true),
                )
            })
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Checkbox::new(SharedString::from(format!("{id}-all")))
                            .checked(all_checked)
                            .label("Select all")
                            .disabled(count == 0)
                            .on_click(cx.listener(move |this, _: &bool, _, cx| {
                                this.sel_mut(cat).toggle_all(count);
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(sel.summary(count)),
                    ),
            )
            .when(count > 0 && !sel.all, |d| {
                d.child(
                    v_flex()
                        .id(SharedString::from(format!("{id}-list")))
                        .max_h(px(208.))
                        .min_w_0()
                        .gap_1()
                        .p_2()
                        .overflow_y_scroll()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(theme.border)
                        .text_sm()
                        .when(visible.is_empty(), |d| {
                            d.child(
                                div()
                                    .px_1()
                                    .py_2()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(format!("No items match “{}”.", query.trim())),
                            )
                        })
                        .children(visible.into_iter().enumerate().map(|(i, item)| {
                            let checked = sel.has(&item.id);
                            let item_id = item.id.clone();
                            Checkbox::new(SharedString::from(format!("{id}-item-{i}")))
                                .checked(checked)
                                .label(SharedString::from(item.title.clone()))
                                .on_click(cx.listener(move |this, c: &bool, _, cx| {
                                    this.sel_mut(cat).set_item(&item_id, *c, count);
                                    cx.notify();
                                }))
                        })),
                )
            })
    }
}

impl Render for PartsPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        if self.loading {
            return div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("Loading source set…")
                .into_any_element();
        }
        if let Some(e) = &self.error {
            return div()
                .text_xs()
                .text_color(theme.danger)
                .child(SharedString::from(e.clone()))
                .into_any_element();
        }
        let Some(detail) = self.detail.clone() else {
            return div().into_any_element();
        };
        let (cat, _) = CATS[self.tab.min(CATS.len() - 1)];
        let this = cx.entity();
        let body = self.category(cat, &detail, cx);
        v_flex()
            .w_full()
            .min_w_0()
            .gap_3()
            .child(div().flex().child(tab_strip(
                SharedString::from(format!("{}-tabs", self.id)),
                CATS.iter().map(|(_, l)| SharedString::from(*l)),
                self.tab,
                move |ix, window, cx| {
                    this.update(cx, |this, cx| {
                        this.tab = ix;
                        let q = this.query.clone();
                        q.update(cx, |q, cx| q.set_value("", window, cx));
                        cx.notify();
                    });
                },
            )))
            .child(body)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wm_api::types::{ConfigSet, EnvVar, RunCommand, RunConfig, Template};

    #[test]
    fn items_per_category() {
        let detail = ConfigSetDetail {
            config_set: ConfigSet::default(),
            env_vars: vec![EnvVar {
                key: "PORT".into(),
                value: "3000".into(),
                ..Default::default()
            }],
            templates: vec![Template {
                file_path: ".env".into(),
                ..Default::default()
            }],
            run_configs: vec![RunConfig {
                kind: "dev".into(),
                name: "Dev".into(),
                mode: "sequential".into(),
                commands: vec![RunCommand::default(), RunCommand::default()],
                ..Default::default()
            }],
            ..Default::default()
        };
        let env = category_items(&detail, Cat::Env);
        assert_eq!(env[0].id, "PORT");
        assert_eq!(env[0].sub.as_deref(), Some("3000"));
        assert_eq!(category_items(&detail, Cat::Templates)[0].id, ".env");
        let runs = category_items(&detail, Cat::RunConfigs);
        assert_eq!(runs[0].id, "dev");
        assert_eq!(runs[0].title, "Dev");
        assert_eq!(runs[0].sub.as_deref(), Some("2 commands · sequential"));
    }
}
