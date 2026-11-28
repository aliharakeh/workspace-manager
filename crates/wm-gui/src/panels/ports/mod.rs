//! Settings tab: processes listening in the watched port range, with kill.
//!
//! STATUS: not yet ported (Phase 4, row 7).
//! React sources: frontend/components/ports-panel.tsx.
//!
//! Use `api.ports()`.

use super::{NotPorted, PanelCtx, PanelDef, Placement, SettingsTab};
use crate::ui::IconName;
use gpui::{AnyView, App, Window};

pub static PANEL: PanelDef = PanelDef {
    id: "ports",
    title: "Listening ports",
    icon: IconName::Network,
    placement: Placement::Settings(SettingsTab::Ports),
    build,
};

fn build(_ctx: &PanelCtx, _window: &mut Window, cx: &mut App) -> AnyView {
    NotPorted::view(
        "Listening ports",
        IconName::Network,
        "frontend/components/ports-panel.tsx",
        "row 7",
        cx,
    )
}
