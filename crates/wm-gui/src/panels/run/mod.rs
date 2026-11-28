//! Run panel (`run-configurations-panel.tsx`): the app's run configurations
//! and the controls to start, stop and restart one.
//!
//! STATUS: start/stop and the configuration choice work; the configurations
//! are read-only here. Editing, creating, duplicating and deleting them
//! (`command-config-panel.tsx`, Phase 4 row 2) is still to port; use
//! `api.run_config().save(..)` / `delete(..)`.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyView, App, AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    px,
};

use super::{PanelCtx, PanelDef, Placement};
use crate::route::AppTab;
use crate::run_controls::{RunControls, RunVariant};
use crate::ui::prelude::*;
use crate::ui::Tone;

pub static PANEL: PanelDef = PanelDef {
    id: "run",
    title: "Run config",
    icon: IconName::Play,
    placement: Placement::AppTab(AppTab::Run),
    build,
};

fn build(ctx: &PanelCtx, _window: &mut Window, cx: &mut App) -> AnyView {
    let ctx = ctx.clone();
    cx.new(|cx| RunPanel::new(ctx, cx)).into()
}

struct RunPanel {
    ctx: PanelCtx,
    _subs: Vec<Subscription>,
}

impl RunPanel {
    fn new(ctx: PanelCtx, cx: &mut Context<Self>) -> Self {
        let app_id = ctx.app_id();
        ctx.stores
            .runner
            .update(cx, |r, cx| r.ensure_run_configs(app_id, cx));
        let subs = vec![
            cx.observe(&ctx.stores.runner, |_, _, cx| cx.notify()),
            cx.observe(&ctx.stores.local, |_, _, cx| cx.notify()),
        ];
        Self { ctx, _subs: subs }
    }
}

impl Render for RunPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let stores = self.ctx.stores.clone();
        let app_id = self.ctx.app_id();
        let theme = cx.theme().clone();
        let runner = stores.runner.read(cx);
        let entry = runner.run_configs.get(&app_id).cloned().unwrap_or_default();
        let selected = runner.selected_run_config(app_id, cx).map(|c| c.kind);
        let status = runner.status_of(app_id).cloned();

        if !entry.loaded {
            return div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("Loading configurations…")
                .into_any_element();
        }
        if let Some(err) = entry.error {
            return div()
                .text_sm()
                .text_color(theme.danger)
                .child(SharedString::from(err))
                .into_any_element();
        }

        let mut list = v_flex().gap_3();
        if entry.configs.is_empty() {
            list = list.child(empty_state(
                Some(IconName::Play),
                "No run configurations",
                Some("Add a run configuration to start this app. Editing is not yet ported (Phase 4, row 2)."),
                [],
            ));
        }
        for c in &entry.configs {
            let is_selected = selected.as_deref() == Some(c.kind.as_str());
            let kind = c.kind.clone();
            let stores2 = stores.clone();
            let mut commands = v_flex().gap_1();
            for cmd in &c.commands {
                commands = commands.child(
                    h_flex()
                        .gap_2()
                        .min_w_0()
                        .items_baseline()
                        .when_some(cmd.label.clone().filter(|l| !l.is_empty()), |d, l| {
                            d.child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(SharedString::from(l)),
                            )
                        })
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(theme.mono_font_family.clone())
                                .text_xs()
                                .child(SharedString::from(cmd.command.clone())),
                        ),
                );
            }
            if c.commands.is_empty() {
                commands = commands.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("No commands"),
                );
            }
            list = list.child(
                v_flex()
                    .id(SharedString::from(format!("run-config-{}", c.kind)))
                    .gap_2()
                    .p_3()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(if is_selected { theme.ring } else { theme.border })
                    .cursor_pointer()
                    .on_click(cx.listener(move |_, _, _, cx| {
                        stores2
                            .runner
                            .update(cx, |r, cx| r.select_run_config(app_id, &kind, cx));
                    }))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().font_medium().child(SharedString::from(c.name.clone())))
                            .child(pill(c.kind.clone()))
                            .child(pill(c.mode.clone()))
                            .when(c.detect_ready, |d| {
                                d.child(pill("ready detection").tone(Tone::Success))
                            })
                            .when(is_selected, |d| d.child(pill("selected")))
                            .child(div().flex_1()),
                    )
                    .child(commands),
            );
        }

        v_flex()
            .gap_5()
            .when_some(
                status.as_ref().filter(|s| s.running),
                |d, s| {
                    d.child(
                        div().text_sm().child(SharedString::from(format!(
                            "Running {}",
                            if s.config_name.is_empty() { &s.kind } else { &s.config_name }
                        ))),
                    )
                },
            )
            .child(
                RunControls::new("run-panel", app_id)
                    .variant(RunVariant::Default)
                    .go_logs(),
            )
            .child(list)
            .into_any_element()
    }
}
