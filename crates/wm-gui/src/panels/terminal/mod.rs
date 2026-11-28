//! Logs panel (`logs-panel.tsx`): the read-only terminal output of the app's
//! current run, one tab per command, with the ready URLs.
//!
//! The terminals themselves live in [`crate::state::RunnerStore`] (they keep
//! receiving output while this panel is not shown); this view picks one and
//! lays it out. Catch-up on a late open and resize reporting are handled by
//! the store.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyView, App, AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    px,
};

use super::{PanelCtx, PanelDef, Placement};
use crate::route::AppTab;
use crate::ui::prelude::*;
use crate::ui::{Tone, pill};

pub static PANEL: PanelDef = PanelDef {
    id: "terminal",
    title: "Logs",
    icon: IconName::Terminal,
    placement: Placement::AppTab(AppTab::Logs),
    build,
};

fn build(ctx: &PanelCtx, _window: &mut Window, cx: &mut App) -> AnyView {
    let ctx = ctx.clone();
    cx.new(|cx| TerminalPanel::new(ctx, cx)).into()
}

struct TerminalPanel {
    ctx: PanelCtx,
    _subs: Vec<Subscription>,
}

impl TerminalPanel {
    fn new(ctx: PanelCtx, cx: &mut Context<Self>) -> Self {
        let subs = vec![cx.observe(&ctx.stores.runner, |_, _, cx| cx.notify())];
        Self { ctx, _subs: subs }
    }
}

fn process_tone(status: &str) -> Tone {
    match status {
        "running" => Tone::Success,
        "error" | "killed" => Tone::Danger,
        _ => Tone::Neutral,
    }
}

impl Render for TerminalPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let stores = self.ctx.stores.clone();
        let app_id = self.ctx.app_id();
        let theme = cx.theme().clone();
        let (status, shown) = {
            let r = stores.runner.read(cx);
            (r.status_of(app_id).cloned(), r.shown.get(&app_id).copied())
        };
        let processes = status.as_ref().map(|s| s.processes.clone()).unwrap_or_default();
        if processes.is_empty() {
            return v_flex()
                .gap_2()
                .p_6()
                .rounded(px(10.))
                .border_1()
                .border_dashed()
                .border_color(theme.border)
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("Run, build or set up the app to see its output here.")
                .when_some(
                    status.as_ref().map(|s| s.error.clone()).filter(|e| !e.is_empty()),
                    |d, e| d.child(div().text_color(theme.danger).child(SharedString::from(e))),
                )
                .into_any_element();
        }
        let active = shown
            .filter(|c| processes.iter().any(|p| p.command_id == *c))
            .unwrap_or(processes[0].command_id);
        let terminal = {
            // A command's pane may not exist yet (its first output has not
            // arrived): create it so it joins the stream from the catch-up.
            let exists = stores.runner.read(cx).terminals.contains_key(&(app_id, active));
            if !exists {
                stores
                    .runner
                    .update(cx, |r, cx| r.show_command(app_id, active, cx));
            }
            stores.runner.read(cx).terminals.get(&(app_id, active)).cloned()
        };
        let urls = crate::app_state::ready_urls(status.as_ref());
        let running = status.as_ref().is_some_and(|s| s.running);

        v_flex()
            .size_full()
            .min_h_0()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("Read-only terminal output")
                    .when(running, |d| d.child(pill("Live").tone(Tone::Success))),
            )
            .child(h_flex().flex_wrap().gap_1().children(processes.iter().map(|p| {
                let cmd = p.command_id;
                let stores = stores.clone();
                let is_active = cmd == active;
                let name = if p.label.is_empty() { p.command.clone() } else { p.label.clone() };
                h_flex()
                    .id(("process", cmd as usize))
                    .gap_2()
                    .items_center()
                    .px_2p5()
                    .py_1()
                    .rounded(px(6.))
                    .text_sm()
                    .cursor_pointer()
                    .when(is_active, |d| d.bg(theme.muted).font_medium())
                    .hover(|d| d.bg(theme.muted))
                    .on_click(move |_, _, cx| {
                        stores
                            .runner
                            .update(cx, |r, cx| r.show_command(app_id, cmd, cx));
                    })
                    .child(div().max_w(px(160.)).truncate().child(SharedString::from(name)))
                    .child(pill(p.status.clone()).tone(process_tone(&p.status)))
            })))
            .when(!urls.is_empty(), |d| {
                d.child(
                    h_flex()
                        .flex_wrap()
                        .gap_2()
                        .items_center()
                        .child(div().text_xs().text_color(theme.muted_foreground).child("Open"))
                        .children(urls.iter().enumerate().map(|(i, url)| {
                            let u = url.clone();
                            Button::new(("ready-url", i))
                                .small()
                                .icon(IconName::ExternalLink)
                                .label(SharedString::from(u.clone()))
                                .tooltip(SharedString::from(u.clone()))
                                .on_click(move |_, _, cx| cx.open_url(&u))
                        })),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h(px(320.))
                    .rounded(px(8.))
                    .overflow_hidden()
                    .child(match terminal {
                        Some(t) => div().size_full().child(t).into_any_element(),
                        None => div().child("Loading…").into_any_element(),
                    }),
            )
            .into_any_element()
    }
}
