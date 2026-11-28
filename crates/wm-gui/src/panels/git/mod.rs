//! Git panel: worktrees, branches, shared links, conflicts, bulk delete.
//!
//! STATUS: not yet ported (Phase 4, row 8).
//! React sources: frontend/components/git-panel.tsx, git/* and gui/git (to become the wm-git crate).
//!
//! `api.git()` is a set of `unavailable` stubs today; wire them to `wm-git` first. Refetch on `AppDataChanged { entity: "git" | "worktreeLinks" }`.

use super::{NotPorted, PanelCtx, PanelDef, Placement};
use crate::route::AppTab;
use crate::ui::IconName;
use gpui::{AnyView, App, Window};

pub static PANEL: PanelDef = PanelDef {
    id: "git",
    title: "Git",
    icon: IconName::GitBranch,
    placement: Placement::AppTab(AppTab::Git),
    build,
};

fn build(_ctx: &PanelCtx, _window: &mut Window, cx: &mut App) -> AnyView {
    NotPorted::view(
        "Git",
        IconName::GitBranch,
        "frontend/components/git-panel.tsx, git/* and gui/git (to become the wm-git crate)",
        "row 8",
        cx,
    )
}
