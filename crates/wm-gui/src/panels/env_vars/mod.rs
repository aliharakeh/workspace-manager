//! Env vars panel: the app's variables per config set, options, private values, env provider script, import.
//!
//! STATUS: not yet ported (Phase 4, row 4).
//! React sources: frontend/components/env-vars-panel.tsx, env-vars/*, env-var-options-dialog.tsx, secret-input.tsx, env-provider-editor.tsx.
//!
//! Use `api.env_vars()`, `api.env_provider()`, `api.fs().import_env(..)`; refetch on `AppStoreEvent::AppDataChanged { entity: "envVar" | "configSet" }`.

use super::{NotPorted, PanelCtx, PanelDef, Placement};
use crate::route::AppTab;
use crate::ui::IconName;
use gpui::{AnyView, App, Window};

pub static PANEL: PanelDef = PanelDef {
    id: "env_vars",
    title: "Env",
    icon: IconName::Variable,
    placement: Placement::AppTab(AppTab::Env),
    build,
};

fn build(_ctx: &PanelCtx, _window: &mut Window, cx: &mut App) -> AnyView {
    NotPorted::view(
        "Env",
        IconName::Variable,
        "frontend/components/env-vars-panel.tsx, env-vars/*, env-var-options-dialog.tsx, secret-input.tsx, env-provider-editor.tsx",
        "row 4",
        cx,
    )
}
