//! Config set switcher shown under the app's name (and its compare, copy-from, shared-config dialogs).
//!
//! STATUS: not yet ported (Phase 4, row 5).
//! React sources: frontend/components/config-set-switcher.tsx, config-set-picker.tsx, config-set-compare-dialog.tsx, config-sets/*, link-shared-dialog.tsx, shared-config-dialog.tsx.
//!
//! Use `api.config_sets()`, `api.shared_sets()`; after `activate` upsert the returned app into `AppStore` so the route follows the active set. The workspace's shared config dialog listens to `AppStoreEvent::SharedChanged`.

use super::{NotPorted, PanelCtx, PanelDef, Placement};
use crate::ui::IconName;
use gpui::{AnyView, App, Window};

pub static PANEL: PanelDef = PanelDef {
    id: "config_sets",
    title: "Config sets",
    icon: IconName::Layers,
    placement: Placement::AppHeader,
    build,
};

fn build(_ctx: &PanelCtx, _window: &mut Window, cx: &mut App) -> AnyView {
    NotPorted::inline_view(
        "Config sets",
        IconName::Layers,
        "frontend/components/config-set-switcher.tsx, config-set-picker.tsx, config-set-compare-dialog.tsx, config-sets/*, link-shared-dialog.tsx, shared-config-dialog.tsx",
        "row 5",
        cx,
    )
}
