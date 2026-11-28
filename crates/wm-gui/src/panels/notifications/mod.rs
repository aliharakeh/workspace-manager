//! Settings tab: which runner events raise OS notifications.
//!
//! STATUS: not yet ported (Phase 4, row 12).
//! React sources: frontend/components/notifications-panel.tsx.
//!
//! Use `stores.settings` with the `NOTIFY_*` keys of `crate::state`.

use super::{NotPorted, PanelCtx, PanelDef, Placement, SettingsTab};
use crate::ui::IconName;
use gpui::{AnyView, App, Window};

pub static PANEL: PanelDef = PanelDef {
    id: "notifications",
    title: "Notifications",
    icon: IconName::BellRing,
    placement: Placement::Settings(SettingsTab::Notifications),
    build,
};

fn build(_ctx: &PanelCtx, _window: &mut Window, cx: &mut App) -> AnyView {
    NotPorted::view(
        "Notifications",
        IconName::BellRing,
        "frontend/components/notifications-panel.tsx",
        "row 12",
        cx,
    )
}
