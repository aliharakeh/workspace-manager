//! The root view (`App.tsx`): sidebar, header, the page for the current route,
//! the palette and settings dialogs, toasts, theme switching and the global
//! keyboard actions.

mod app_detail;
mod forms;
mod open_buttons;
mod palette;
mod run_options;
mod settings_dialog;
mod sidebar;
mod sidebar_rail;
mod status;
mod workspace_detail;

use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Action, AppContext as _, Context, Entity, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div,
    px,
};

use crate::local::ThemePref;
use crate::panels::SettingsTab;
use crate::shortcuts::{
    Keymap, OpenSearch, OpenSettings, SEARCH_SHORTCUT_KEY, ToggleSidebar, ToggleTheme,
    default_shortcut, shortcut_parts,
};
use crate::state::{Notice, RouteChanged, SettingsChanged, ShellRequest, Stores};
use crate::ui::dialogs;
use crate::ui::prelude::*;
use crate::ui::theme;

use app_detail::AppDetail;
use palette::Palette;
use settings_dialog::SettingsDialog;
use sidebar::Sidebar;
use workspace_detail::WorkspaceDetail;

pub use forms::folder_name;
pub use palette::{PaletteItem, PaletteKind, filter_items, highlight_parts, palette_items};
pub use workspace_detail::{WORKSPACE_COLORS, summarize_run};

pub struct Shell {
    stores: Stores,
    keymap: Keymap,
    sidebar: Entity<Sidebar>,
    settings: Entity<SettingsDialog>,
    app_page: Option<(i64, Entity<AppDetail>)>,
    workspace_page: Option<Entity<WorkspaceDetail>>,
    focus: FocusHandle,
    _subs: Vec<Subscription>,
}

impl Shell {
    pub fn new(stores: Stores, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut subs = Vec::new();

        // Toasts: stores and panels push notices; only the shell has the window.
        subs.push(cx.subscribe_in(
            &stores.notices,
            window,
            |_, _, notice: &Notice, window, cx| dialogs::toast(window, cx, notice),
        ));
        // Requests from widgets without a window (dialogs, settings, search).
        subs.push(cx.subscribe_in(
            &stores.shell,
            window,
            |this, _, req: &ShellRequest, window, cx| this.handle_request(req.clone(), window, cx),
        ));
        // Re-render on anything that changes the header or the page choice.
        for _ in 0..1 {
            subs.push(cx.observe(&stores.workspaces, |_, _, cx| cx.notify()));
            subs.push(cx.observe(&stores.apps, |_, _, cx| cx.notify()));
            subs.push(cx.observe(&stores.nav, |_, _, cx| cx.notify()));
            subs.push(cx.observe(&stores.settings, |_, _, cx| cx.notify()));
            subs.push(cx.observe(&stores.local, |_, _, cx| cx.notify()));
        }
        // Rebind the configurable shortcuts when the settings change.
        subs.push(
            cx.subscribe(&stores.settings, |this, store, _: &SettingsChanged, cx| {
                let values = store.read(cx).settings.clone();
                this.keymap.apply(&values, cx);
            }),
        );
        // Follow the OS light/dark setting while the preference is "system".
        let s = stores.clone();
        subs.push(window.observe_window_appearance(move |window, cx| {
            if s.local.read(cx).state.theme == ThemePref::System {
                theme::apply(ThemePref::System, Some(window), cx);
                s.runner.update(cx, |r, cx| r.apply_theme(cx));
            }
        }));
        // Pages are created per workspace/app; a new route may need a new one.
        subs.push(cx.subscribe(&stores.nav, |_, _, _: &RouteChanged, cx| cx.notify()));

        let mut keymap = Keymap::default();
        let values = stores.settings.read(cx).settings.clone();
        keymap.apply(&values, cx);

        let sidebar = cx.new(|cx| Sidebar::new(stores.clone(), cx));
        let settings = cx.new(|_| SettingsDialog::new(stores.clone(), SettingsTab::Ports));

        // Development hook: open a dialog shortly after start (screenshots).
        if let Ok(what) = std::env::var("WM_GUI_OPEN") {
            let s = stores.clone();
            cx.spawn(async move |_, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(1500))
                    .await;
                let req = match what.as_str() {
                    "palette" => Some(ShellRequest::Search),
                    "settings" => Some(ShellRequest::Settings(Some(SettingsTab::Ports))),
                    w => w
                        .strip_prefix("settings:")
                        .and_then(|t| {
                            SettingsTab::ALL.into_iter().find(|s| {
                                crate::panels::find(crate::panels::Placement::Settings(*s))
                                    .is_some_and(|d| d.id == t)
                            })
                        })
                        .map(|t| ShellRequest::Settings(Some(t))),
                };
                if let Some(req) = req {
                    cx.update(|cx| s.request(req, cx));
                }
            })
            .detach();
        }

        Self {
            stores,
            keymap,
            sidebar,
            settings,
            app_page: None,
            workspace_page: None,
            focus: cx.focus_handle(),
            _subs: subs,
        }
    }

    fn handle_request(&mut self, req: ShellRequest, window: &mut Window, cx: &mut Context<Self>) {
        match req {
            ShellRequest::Search => self.open_palette(window, cx),
            ShellRequest::ToggleTheme => self.toggle_theme(window, cx),
            ShellRequest::Settings(tab) => self.open_settings(tab, window, cx),
            ShellRequest::Dialog {
                kind,
                workspace_id,
                app_id,
            } => {
                let stores = self.stores.clone();
                if !forms::open(kind, workspace_id, app_id, &stores, window, cx) {
                    // The workspace or app the dialog is about is gone.
                    stores.toast_info(
                        format!("{}: the workspace or app no longer exists", kind.title()),
                        cx,
                    );
                }
            }
        }
    }

    fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shortcut = {
            let s = self.stores.settings.read(cx);
            s.get_or(
                SEARCH_SHORTCUT_KEY,
                default_shortcut(SEARCH_SHORTCUT_KEY).unwrap_or(""),
            )
            .to_string()
        };
        let stores = self.stores.clone();
        let palette = cx.new(|cx| Palette::new(stores, shortcut, window, cx));
        let focus = palette.read(cx).input_focus(cx);
        dialogs::open_view_dialog(window, cx, None, px(672.), palette, Some(focus));
    }

    fn open_settings(
        &mut self,
        tab: Option<SettingsTab>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings.update(cx, |s, _| s.reset());
        if let Some(tab) = tab {
            self.settings.update(cx, |s, cx| s.set_tab(tab, cx));
        }
        dialogs::open_view_dialog(
            window,
            cx,
            Some("Settings".into()),
            px(896.),
            self.settings.clone(),
            None,
        );
    }

    /// `toggleTheme`: dark and light swap; "system" becomes the opposite of
    /// the OS appearance.
    fn toggle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pref = self.stores.local.read(cx).state.theme;
        let system_dark = matches!(
            window.appearance(),
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
        );
        let next = theme::toggled(pref, system_dark);
        self.stores.local.update(cx, |l, cx| {
            l.set_theme(next);
            cx.notify();
        });
        theme::apply(next, Some(window), cx);
        self.stores.runner.update(cx, |r, cx| r.apply_theme(cx));
    }

    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.stores.local.update(cx, |l, cx| {
            let now = l.state.sidebar_collapsed;
            l.set_sidebar_collapsed(!now);
            cx.notify();
        });
    }

    fn header(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = cx.theme().clone();
        let stores = self.stores.clone();
        let route = stores.route(cx);
        let ws = route
            .workspace_id
            .and_then(|id| stores.workspaces.read(cx).get(id).cloned());
        let app = match (route.workspace_id, route.app_id) {
            (Some(w), Some(a)) => stores.apps.read(cx).find_in(w, a).cloned(),
            _ => None,
        };
        let search = stores
            .settings
            .read(cx)
            .get_or(
                SEARCH_SHORTCUT_KEY,
                default_shortcut(SEARCH_SHORTCUT_KEY).unwrap_or(""),
            )
            .to_string();
        let title: SharedString = match (&ws, &app) {
            (Some(w), Some(a)) => format!("{} / {}", w.name, a.name).into(),
            (Some(w), None) => w.name.clone().into(),
            _ => "Workspace Manager".into(),
        };
        let ws_page = ws.is_some() && app.is_none();
        let ws_id = ws.as_ref().map(|w| w.id);
        let s_search = stores.clone();
        let s_bp = stores.clone();
        let s_add = stores.clone();
        let collapsed = stores.local.read(cx).state.sidebar_collapsed;

        h_flex()
            .h(px(48.))
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .px_3()
            .border_b_1()
            .border_color(theme.border)
            .child(
                Button::new("sidebar-toggle")
                    .ghost()
                    .small()
                    .icon(if collapsed {
                        IconName::PanelLeftOpen
                    } else {
                        IconName::PanelLeftClose
                    })
                    .tooltip("Toggle sidebar")
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx))),
            )
            .child(div().w(px(1.)).h(px(16.)).bg(theme.border))
            .child(
                div()
                    .min_w_0()
                    .text_sm()
                    .truncate()
                    .when(ws.is_none(), |d| d.text_color(theme.muted_foreground))
                    .child(title),
            )
            .child(div().flex_1())
            .child(
                Button::new("search")
                    .outline()
                    .small()
                    .icon(IconName::Search)
                    .label("Search")
                    .child(kbd_row(shortcut_parts(&search)))
                    .tooltip(format!("Search ({})", shortcut_parts(&search).join(" ")))
                    .on_click(move |_, _, cx| s_search.request(ShellRequest::Search, cx)),
            )
            .when(ws_page, |d| {
                d.child(
                    Button::new("from-blueprint")
                        .outline()
                        .small()
                        .icon(IconName::LayoutTemplate)
                        .label("From blueprint")
                        .on_click(move |_, _, cx| {
                            s_bp.request(
                                ShellRequest::Dialog {
                                    kind: crate::state::DialogKind::NewAppFromBlueprint,
                                    workspace_id: ws_id,
                                    app_id: None,
                                },
                                cx,
                            )
                        }),
                )
                .child(
                    Button::new("add-app")
                        .primary()
                        .small()
                        .icon(IconName::Plus)
                        .label("Add app")
                        .on_click(move |_, _, cx| {
                            s_add.request(
                                ShellRequest::Dialog {
                                    kind: crate::state::DialogKind::NewApp,
                                    workspace_id: ws_id,
                                    app_id: None,
                                },
                                cx,
                            )
                        }),
                )
            })
            .into_any_element()
    }

    fn content(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let stores = self.stores.clone();
        let theme = cx.theme().clone();
        let (loading, error, connecting) = {
            let w = stores.workspaces.read(cx);
            (w.loading, w.server_error.clone(), w.connecting)
        };
        let route = stores.route(cx);

        if let Some(error) = error {
            let s = stores.clone();
            return div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .p_6()
                .child(empty_state(
                    Some(IconName::RefreshCw),
                    "Could not load your workspaces",
                    Some(error),
                    [Button::new("retry")
                        .primary()
                        .label(if connecting { "Loading…" } else { "Retry" })
                        .disabled(connecting)
                        .on_click(move |_, _, cx| s.retry(cx))
                        .into_any_element()],
                ))
                .into_any_element();
        }
        if loading {
            return div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("Loading…")
                .into_any_element();
        }

        let app = match (route.workspace_id, route.app_id) {
            (Some(w), Some(a)) => stores.apps.read(cx).find_in(w, a).cloned(),
            _ => None,
        };
        if let Some(app) = app {
            // A page per app: switching apps starts a fresh one (`key={app.id}`).
            if self.app_page.as_ref().map(|p| p.0) != Some(app.id) {
                let s = stores.clone();
                let ws = app.workspace_id;
                let id = app.id;
                self.app_page = Some((id, cx.new(|cx| AppDetail::new(s, ws, id, cx))));
            }
            return self
                .app_page
                .as_ref()
                .map(|p| p.1.clone())
                .into_any_element_or_empty();
        }
        self.app_page = None;

        let has_ws = route
            .workspace_id
            .is_some_and(|id| stores.workspaces.read(cx).get(id).is_some());
        if has_ws {
            let page = self
                .workspace_page
                .get_or_insert_with(|| {
                    let s = stores.clone();
                    cx.new(|cx| WorkspaceDetail::new(s, cx))
                })
                .clone();
            return div().flex_1().min_h_0().child(page).into_any_element();
        }

        let s = stores.clone();
        div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .p_6()
            .child(empty_state(
                Some(IconName::Folder),
                "Create a workspace",
                Some("Workspaces hold the apps you configure and run locally."),
                [Button::new("new-workspace-empty")
                    .primary()
                    .icon(IconName::Plus)
                    .label("New workspace")
                    .on_click(move |_, _, cx| {
                        s.request(
                            ShellRequest::Dialog {
                                kind: crate::state::DialogKind::NewWorkspace,
                                workspace_id: None,
                                app_id: None,
                            },
                            cx,
                        )
                    })
                    .into_any_element()],
            ))
            .into_any_element()
    }
}

trait OptionViewExt {
    fn into_any_element_or_empty(self) -> gpui::AnyElement;
}

impl<V: gpui::Render> OptionViewExt for Option<Entity<V>> {
    fn into_any_element_or_empty(self) -> gpui::AnyElement {
        match self {
            Some(v) => div().flex_1().min_h_0().child(v).into_any_element(),
            None => div().into_any_element(),
        }
    }
}

impl Focusable for Shell {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let header = self.header(cx);
        let content = self.content(cx);
        let _ = window;
        // Cached: a frame driven by another view (a terminal chunk, a hover in
        // the page) reuses the sidebar's last paint. The sidebar re-renders
        // when it is notified (it observes its stores and the theme) or on a
        // window refresh. The outer style gives the cache its size.
        let sidebar_w = if self.stores.local.read(cx).state.sidebar_collapsed {
            sidebar_rail::WIDTH
        } else {
            sidebar::WIDTH
        };
        let sidebar = gpui::AnyView::from(self.sidebar.clone()).cached(
            gpui::StyleRefinement::default()
                .w(px(sidebar_w))
                .h_full()
                .flex_shrink_0(),
        );

        h_flex()
            .id("shell")
            .key_context("WmShell")
            .track_focus(&self.focus)
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| this.toggle_sidebar(cx)))
            // The mouse's back and forward buttons walk the route history.
            .on_mouse_down(
                gpui::MouseButton::Navigate(gpui::NavigationDirection::Back),
                cx.listener(|this, _, _, cx| this.stores.nav.update(cx, |n, cx| n.back(cx))),
            )
            .on_mouse_down(
                gpui::MouseButton::Navigate(gpui::NavigationDirection::Forward),
                cx.listener(|this, _, _, cx| this.stores.nav.update(cx, |n, cx| n.forward(cx))),
            )
            // Folders dropped from the file manager become apps.
            .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, _, cx| {
                this.stores.drop_paths(paths.paths().to_vec(), cx)
            }))
            .child(sidebar)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(header)
                    .child(content),
            )
    }
}

/// Registers the app-wide actions. They work wherever the focus is, so they
/// go through the [`ShellBus`](crate::state::ShellBus) rather than a view.
pub fn register_global_actions(cx: &mut gpui::App) {
    fn bind<A: Action>(cx: &mut gpui::App, req: fn() -> ShellRequest) {
        cx.on_action(move |_: &A, cx| {
            if let Some(stores) = cx.try_global::<Stores>().cloned() {
                stores.request(req(), cx);
            }
        });
    }
    bind::<OpenSearch>(cx, || ShellRequest::Search);
    bind::<ToggleTheme>(cx, || ShellRequest::ToggleTheme);
    bind::<OpenSettings>(cx, || ShellRequest::Settings(None));
    cx.on_action(|_: &crate::shortcuts::Quit, cx| cx.quit());
    // The per-device state is saved on a background thread: finish it first.
    cx.on_app_quit(|cx| {
        if let Some(stores) = cx.try_global::<Stores>() {
            stores.local.read(cx).flush();
        }
        async {}
    })
    .detach();
}
