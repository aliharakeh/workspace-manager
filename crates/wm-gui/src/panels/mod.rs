//! Panels: the self-contained pieces the Phase 4 ports fill in (see
//! `crates/wm-gui/PANELS.md`).
//!
//! A panel is a GPUI view plus a [`PanelDef`]: where it goes
//! ([`Placement`]), its title and icon, and a `build` function that creates
//! the view. Every panel lives in its own folder `panels/<name>/` and is
//! registered with one name in the [`panels!`] list below. Nothing else in the
//! app needs to change to port a panel.
//!
//! Panels are built lazily, once per (app, panel), and kept alive while the
//! app is open, so state such as scroll position and unsaved edits survives
//! switching tabs. Panels refetch in place by subscribing to
//! [`crate::state::AppStore`] events.

use gpui::{
    AnyView, App, AppContext as _, Context, IntoElement, ParentElement as _, Render, Styled as _,
    Window, div,
};
use wm_api::types::{App as AppRow, Workspace};

use crate::route::AppTab;
use crate::state::Stores;
use crate::ui::prelude::*;

/// The tabs of the settings dialog (`SettingsTab` in `settings-dialog.tsx`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingsTab {
    Ports,
    ReadyUrls,
    Blueprints,
    Shortcuts,
    Notifications,
}

impl SettingsTab {
    pub const ALL: [SettingsTab; 5] = [
        SettingsTab::Ports,
        SettingsTab::ReadyUrls,
        SettingsTab::Blueprints,
        SettingsTab::Shortcuts,
        SettingsTab::Notifications,
    ];
}

/// Where a panel is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Placement {
    /// A tab of the app page. The app comes from [`PanelCtx::app_id`].
    AppTab(AppTab),
    /// The strip under the app's name (the config set switcher).
    AppHeader,
    /// A tab of the settings dialog.
    Settings(SettingsTab),
}

/// What a panel is built with.
#[derive(Clone)]
pub struct PanelCtx {
    pub stores: Stores,
    pub workspace_id: Option<i64>,
    pub app_id: Option<i64>,
}

impl PanelCtx {
    /// The app this panel is for. Panics in an app-less placement; the shell
    /// never builds an app panel without an app.
    pub fn app_id(&self) -> i64 {
        self.app_id.expect("panel built without an app")
    }

    /// A snapshot of the app row (it changes when the app is renamed or its
    /// active config set switches; re-read it after store events).
    pub fn app(&self, cx: &App) -> Option<AppRow> {
        self.stores.apps.read(cx).find(self.app_id?)
    }

    pub fn workspace(&self, cx: &App) -> Option<Workspace> {
        self.stores
            .workspaces
            .read(cx)
            .get(self.workspace_id?)
            .cloned()
    }
}

/// A registered panel.
pub struct PanelDef {
    /// Stable id (the folder name).
    pub id: &'static str,
    /// Tab or section title.
    pub title: &'static str,
    pub icon: IconName,
    pub placement: Placement,
    /// Creates the panel's view.
    pub build: fn(&PanelCtx, &mut Window, &mut App) -> AnyView,
}

/// The "not yet ported" view every placeholder panel builds.
pub struct NotPorted {
    title: &'static str,
    icon: IconName,
    /// The React sources to port, shown so the porter knows where to look.
    sources: &'static str,
    phase4_row: &'static str,
    /// A one-line note instead of a full empty state (for the header strip).
    inline: bool,
}

impl NotPorted {
    pub fn new(
        title: &'static str,
        icon: IconName,
        sources: &'static str,
        phase4_row: &'static str,
    ) -> Self {
        Self {
            title,
            icon,
            sources,
            phase4_row,
            inline: false,
        }
    }

    /// A one-line placeholder, for panels that live in a strip rather than a page.
    pub fn inline_view(
        title: &'static str,
        icon: IconName,
        sources: &'static str,
        phase4_row: &'static str,
        cx: &mut App,
    ) -> AnyView {
        cx.new(|_| NotPorted {
            inline: true,
            ..NotPorted::new(title, icon, sources, phase4_row)
        })
        .into()
    }

    /// Builds the placeholder view; what a placeholder's `build` returns.
    pub fn view(
        title: &'static str,
        icon: IconName,
        sources: &'static str,
        phase4_row: &'static str,
        cx: &mut App,
    ) -> AnyView {
        cx.new(|_| NotPorted::new(title, icon, sources, phase4_row))
            .into()
    }
}

impl Render for NotPorted {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        if self.inline {
            return h_flex()
                .gap_2()
                .items_center()
                .px_2p5()
                .py_1()
                .self_start()
                .rounded(gpui::px(8.))
                .border_1()
                .border_dashed()
                .border_color(cx.theme().border)
                .text_xs()
                .text_color(muted)
                .child(Icon::new(self.icon).size(gpui::px(14.)))
                .child(format!(
                    "{}: not yet ported (Phase 4, {})",
                    self.title, self.phase4_row
                ))
                .into_any_element();
        }
        div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .p_6()
            .text_color(muted)
            .child(empty_state(
                Some(self.icon),
                format!("{}: not yet ported", self.title),
                Some(format!(
                    "Phase 4, {}. Port from {}.",
                    self.phase4_row, self.sources
                )),
                [],
            ))
            .into_any_element()
    }
}

/// Registers panels: one name per panel. Each name is a folder
/// `panels/<name>/mod.rs` that exports `pub static PANEL: PanelDef`.
macro_rules! panels {
    ($($name:ident),* $(,)?) => {
        $(pub mod $name;)*

        /// Every registered panel.
        pub fn registry() -> &'static [&'static PanelDef] {
            static ALL: &[&PanelDef] = &[$(&$name::PANEL),*];
            ALL
        }
    };
}

panels!(
    run,
    terminal,
    env_vars,
    config_sets,
    templates,
    ready_urls,
    ports,
    git,
    notes,
    blueprints,
    notifications,
    shortcuts,
);

/// The panel registered for a placement.
pub fn find(placement: Placement) -> Option<&'static PanelDef> {
    registry()
        .iter()
        .copied()
        .find(|p| p.placement == placement)
}

/// The panel of an app tab.
pub fn for_tab(tab: AppTab) -> Option<&'static PanelDef> {
    find(Placement::AppTab(tab))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tab_and_settings_section_has_exactly_one_panel() {
        for tab in AppTab::ALL {
            let n = registry()
                .iter()
                .filter(|p| p.placement == Placement::AppTab(tab))
                .count();
            assert_eq!(n, 1, "tab {tab:?}");
        }
        for tab in SettingsTab::ALL {
            let n = registry()
                .iter()
                .filter(|p| p.placement == Placement::Settings(tab))
                .count();
            assert_eq!(n, 1, "settings tab {tab:?}");
        }
        assert_eq!(
            registry()
                .iter()
                .filter(|p| p.placement == Placement::AppHeader)
                .count(),
            1
        );
    }

    #[test]
    fn ids_are_unique() {
        let mut ids: Vec<&str> = registry().iter().map(|p| p.id).collect();
        ids.sort_unstable();
        let n = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), n);
    }
}
