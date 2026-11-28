//! Settings tab: the patterns that detect ready URLs in logs.
//!
//! STATUS: not yet ported (Phase 4, row 7).
//! React sources: frontend/components/ready-url-patterns-panel.tsx.
//!
//! Use `api.ready_url_patterns()`.

use super::{NotPorted, PanelCtx, PanelDef, Placement, SettingsTab};
use crate::ui::IconName;
use gpui::{AnyView, App, Window};

pub static PANEL: PanelDef = PanelDef {
    id: "ready_urls",
    title: "Log URL patterns",
    icon: IconName::Link2,
    placement: Placement::Settings(SettingsTab::ReadyUrls),
    build,
};

fn build(_ctx: &PanelCtx, _window: &mut Window, cx: &mut App) -> AnyView {
    NotPorted::view(
        "Log URL patterns",
        IconName::Link2,
        "frontend/components/ready-url-patterns-panel.tsx",
        "row 7",
        cx,
    )
}
