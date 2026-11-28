//! Templates panel: files written before a run, with an editor and a rendered preview.
//!
//! STATUS: not yet ported (Phase 4, row 6).
//! React sources: frontend/components/templates-panel.tsx, template-editor.tsx.
//!
//! Use `api.templates()` (including `render`); refetch on `AppDataChanged { entity: "template" }`.

use super::{NotPorted, PanelCtx, PanelDef, Placement};
use crate::route::AppTab;
use crate::ui::IconName;
use gpui::{AnyView, App, Window};

pub static PANEL: PanelDef = PanelDef {
    id: "templates",
    title: "Templates",
    icon: IconName::FileCode,
    placement: Placement::AppTab(AppTab::Templates),
    build,
};

fn build(_ctx: &PanelCtx, _window: &mut Window, cx: &mut App) -> AnyView {
    NotPorted::view(
        "Templates",
        IconName::FileCode,
        "frontend/components/templates-panel.tsx, template-editor.tsx",
        "row 6",
        cx,
    )
}
