//! Settings tab: which GPU renders the app. The choice is the Windows per-app
//! GPU preference of this executable (`wm_native::gpu`), stored in the
//! registry rather than the daemon because it must be known before the first
//! window opens; it applies the next time the app starts.

use gpui::{
    AnyView, App, AppContext as _, Context, IntoElement, ParentElement as _, Render,
    Styled as _, Window, div, px,
};
use gpui_component::radio::{Radio, RadioGroup};
use wm_native::GpuPreference;

use super::{PanelCtx, PanelDef, Placement, SettingsTab};
use crate::ui::prelude::*;

pub static PANEL: PanelDef = PanelDef {
    id: "graphics",
    title: "Graphics",
    icon: IconName::Cpu,
    placement: Placement::Settings(SettingsTab::Graphics),
    build,
};

fn build(ctx: &PanelCtx, _: &mut Window, cx: &mut App) -> AnyView {
    let ctx = ctx.clone();
    cx.new(|_| GraphicsPanel::new(ctx)).into()
}

/// The label and description of each choice, in [`GpuPreference::ALL`] order.
pub fn choice_text(pref: GpuPreference) -> (&'static str, &'static str) {
    match pref {
        GpuPreference::Auto => ("Let Windows decide", "Use the system's default GPU."),
        GpuPreference::PowerSaving => (
            "Power saving",
            "Prefer the integrated GPU for longer battery life.",
        ),
        GpuPreference::HighPerformance => (
            "High performance",
            "Prefer the dedicated GPU for smoother rendering.",
        ),
    }
}

pub struct GraphicsPanel {
    ctx: PanelCtx,
    /// The preference this process started with.
    started_with: GpuPreference,
    selected: GpuPreference,
}

impl GraphicsPanel {
    fn new(ctx: PanelCtx) -> Self {
        let pref = wm_native::gpu_preference();
        Self {
            ctx,
            started_with: startup_preference().unwrap_or(pref),
            selected: pref,
        }
    }

    fn select(&mut self, pref: GpuPreference, cx: &mut Context<Self>) {
        if pref == self.selected {
            return;
        }
        match wm_native::set_gpu_preference(pref) {
            Ok(()) => self.selected = pref,
            Err(e) => self.ctx.stores.notices.update(cx, |n, cx| {
                n.error(format!("Failed to save the GPU preference: {e}"), cx)
            }),
        }
        cx.notify();
    }
}

/// The preference read once at startup, so the panel can say a restart is
/// needed after a change.
static STARTUP: std::sync::OnceLock<GpuPreference> = std::sync::OnceLock::new();

/// Records the preference the process starts with; call before the first
/// window opens.
pub fn record_startup_preference() {
    STARTUP.get_or_init(wm_native::gpu_preference);
}

fn startup_preference() -> Option<GpuPreference> {
    STARTUP.get().copied()
}

impl Render for GraphicsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let supported = wm_native::gpu_preference_supported();
        let selected = GpuPreference::ALL.iter().position(|p| *p == self.selected);
        let me = cx.entity().downgrade();

        let mut group = RadioGroup::vertical("gpu-preference")
            .selected_index(selected)
            .disabled(!supported)
            .on_change(move |index, _, cx| {
                if let Some(pref) = GpuPreference::ALL.get(*index).copied() {
                    me.update(cx, |this, cx| this.select(pref, cx)).ok();
                }
            });
        for pref in GpuPreference::ALL {
            let (label, description) = choice_text(pref);
            group = group.child(
                Radio::new(label).label(format!("{label} — {description}")),
            );
        }

        let note = if !supported {
            Some("GPU selection is only available on Windows.")
        } else if self.selected != self.started_with {
            Some("Restart Workspace Manager to apply the change.")
        } else {
            None
        };

        v_flex()
            .flex_1()
            .min_h_0()
            .gap_4()
            .child(div().text_sm().font_medium().child("Rendering GPU"))
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("Choose which graphics card draws the app's windows. This is the same per-app setting as Windows' Graphics settings page."),
            )
            .child(
                div()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(theme.border)
                    .p_3()
                    .child(group),
            )
            .children(note.map(|text| {
                div()
                    .text_xs()
                    .text_color(theme.warning)
                    .child(text)
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_choice_has_text() {
        for pref in GpuPreference::ALL {
            let (label, description) = choice_text(pref);
            assert!(!label.is_empty() && !description.is_empty());
        }
    }
}
