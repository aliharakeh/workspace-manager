//! Settings tab: rebinding of the search and theme shortcuts.
//!
//! STATUS: not yet ported (Phase 4, row 12).
//! React sources: frontend/components/keyboard-shortcuts-panel.tsx.
//!
//! The parsing, recording (`keystroke_to_shortcut`) and keymap (`Keymap::apply`) live in `crate::shortcuts`; save through `stores.settings` (`SEARCH_SHORTCUT_KEY`, `THEME_SHORTCUT_KEY`).

use super::{NotPorted, PanelCtx, PanelDef, Placement, SettingsTab};
use crate::ui::IconName;
use gpui::{AnyView, App, Window};

pub static PANEL: PanelDef = PanelDef {
    id: "shortcuts",
    title: "Keyboard shortcuts",
    icon: IconName::Keyboard,
    placement: Placement::Settings(SettingsTab::Shortcuts),
    build,
};

fn build(_ctx: &PanelCtx, _window: &mut Window, cx: &mut App) -> AnyView {
    NotPorted::view(
        "Keyboard shortcuts",
        IconName::Keyboard,
        "frontend/components/keyboard-shortcuts-panel.tsx",
        "row 12",
        cx,
    )
}
