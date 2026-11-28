//! Notes panel: notes with markdown, checklists and an image.
//!
//! STATUS: not yet ported (Phase 4, row 10).
//! React sources: frontend/components/notes-panel.tsx.
//!
//! Use `api.notes()`; refetch on `AppDataChanged { entity: "note" }`.

use super::{NotPorted, PanelCtx, PanelDef, Placement};
use crate::route::AppTab;
use crate::ui::IconName;
use gpui::{AnyView, App, Window};

pub static PANEL: PanelDef = PanelDef {
    id: "notes",
    title: "Notes",
    icon: IconName::Notebook,
    placement: Placement::AppTab(AppTab::Notes),
    build,
};

fn build(_ctx: &PanelCtx, _window: &mut Window, cx: &mut App) -> AnyView {
    NotPorted::view(
        "Notes",
        IconName::Notebook,
        "frontend/components/notes-panel.tsx",
        "row 10",
        cx,
    )
}
