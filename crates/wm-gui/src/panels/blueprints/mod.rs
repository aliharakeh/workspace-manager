//! Settings tab: blueprint list and editor (and the runner dialog).
//!
//! STATUS: not yet ported (Phase 4, row 9).
//! React sources: frontend/components/blueprints-panel.tsx, new-app-from-blueprint-dialog.tsx.
//!
//! Use `api.blueprints()`; logs arrive on `stores.blueprints` (`BlueprintLogEvent`). Keep the placeholder preview in sync with the daemon's placeholder set.

use super::{NotPorted, PanelCtx, PanelDef, Placement, SettingsTab};
use crate::ui::IconName;
use gpui::{AnyView, App, Window};

pub static PANEL: PanelDef = PanelDef {
    id: "blueprints",
    title: "Blueprints",
    icon: IconName::LayoutTemplate,
    placement: Placement::Settings(SettingsTab::Blueprints),
    build,
};

fn build(_ctx: &PanelCtx, _window: &mut Window, cx: &mut App) -> AnyView {
    NotPorted::view(
        "Blueprints",
        IconName::LayoutTemplate,
        "frontend/components/blueprints-panel.tsx, new-app-from-blueprint-dialog.tsx",
        "row 9",
        cx,
    )
}
