//! Config sets: the switcher shown under the app's name and its dialogs (new,
//! rename, copy into, compare), the link-to-shared dialog, the workspace's
//! shared config dialog and the compact picker of the workspace page.
//!
//! Ported from `config-set-switcher.tsx`, `config-set-picker.tsx`,
//! `config-set-compare-dialog.tsx`, `config-sets/*`, `link-shared-dialog.tsx`
//! and `shared-config-dialog.tsx`.
//!
//! Entry points for other panels: [`link_shared::open_link_shared`] (the Env
//! panel's "link shared variables" button), [`shared_config::open_shared_config`]
//! (the workspace page, via `DialogKind::SharedConfig`) and
//! [`picker::ConfigSetPicker`] (a workspace app row).

pub mod compare;
pub mod link_shared;
pub mod parts_picker;
pub mod pick;
pub mod picker;
pub mod selection;
pub mod set_dialogs;
pub mod shared_config;
pub mod switcher;

#[cfg(test)]
mod tests;

use super::{PanelCtx, PanelDef, Placement};
use crate::ui::IconName;
use gpui::{AnyView, App, AppContext as _, Window};

pub static PANEL: PanelDef = PanelDef {
    id: "config_sets",
    title: "Config sets",
    icon: IconName::Layers,
    placement: Placement::AppHeader,
    build,
};

fn build(ctx: &PanelCtx, _window: &mut Window, cx: &mut App) -> AnyView {
    let ctx = ctx.clone();
    cx.new(|cx| switcher::ConfigSetSwitcher::new(&ctx, cx))
        .into()
}
