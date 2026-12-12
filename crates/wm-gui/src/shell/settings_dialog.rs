//! The settings dialog (`settings-dialog.tsx`): a vertical list of the
//! settings panels. The panels are the registered ones with a
//! [`Placement::Settings`] placement.

use std::collections::HashMap;

use gpui::{
    AnyView, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use crate::panels::{self, PanelCtx, Placement, SettingsTab};
use crate::state::Stores;
use crate::ui::prelude::*;

pub struct SettingsDialog {
    stores: Stores,
    tab: SettingsTab,
    built: HashMap<SettingsTab, AnyView>,
}

impl SettingsDialog {
    pub fn new(stores: Stores, tab: SettingsTab) -> Self {
        Self {
            stores,
            tab,
            built: HashMap::new(),
        }
    }

    /// Panels reload each time their tab is shown (`active` in React), so a
    /// tab is built afresh when it is selected or the dialog opens.
    pub fn set_tab(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        if self.tab != tab {
            self.tab = tab;
            self.built.remove(&tab);
            cx.notify();
        }
    }

    /// The dialog is about to open: drop the built panels so they reload.
    pub fn reset(&mut self) {
        self.built.clear();
    }
}

impl Render for SettingsDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut nav = v_flex()
            .w(px(192.))
            .flex_shrink_0()
            .gap_0p5()
            .p_2()
            .border_r_1()
            .border_color(theme.border);
        for tab in SettingsTab::ALL {
            let Some(def) = panels::find(Placement::Settings(tab)) else {
                continue;
            };
            let selected = tab == self.tab;
            nav = nav.child(
                h_flex()
                    .id(SharedString::from(format!("settings-tab-{}", def.id)))
                    .gap_2()
                    .px_2()
                    .py_1p5()
                    .items_center()
                    .rounded(px(6.))
                    .text_sm()
                    .cursor_pointer()
                    .when(selected, |d| d.bg(theme.accent).font_medium())
                    .hover(|d| d.bg(theme.accent))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_tab(tab, cx)))
                    .child(Icon::new(def.icon).size(px(16.)))
                    .child(def.title),
            );
        }

        let body = panels::find(Placement::Settings(self.tab)).map(|def| {
            self.built
                .entry(self.tab)
                .or_insert_with(|| {
                    let ctx = PanelCtx {
                        stores: self.stores.clone(),
                        workspace_id: None,
                        app_id: None,
                    };
                    (def.build)(&ctx, window, cx)
                })
                .clone()
        });

        v_flex()
            .h(px(560.))
            .w_full()
            .child(
                div()
                    .px_4()
                    .pb_3()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child("Manage listening ports, app blueprints, keyboard shortcuts, system notifications, the rendering GPU, and how Workspace Manager detects ready URLs from logs."),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .border_t_1()
                    .border_color(theme.border)
                    .child(nav)
                    .child(
                        div()
                            .id("settings-body")
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .overflow_y_scroll()
                            .p_4()
                            .children(body),
                    ),
            )
    }
}

use gpui::prelude::FluentBuilder as _;
