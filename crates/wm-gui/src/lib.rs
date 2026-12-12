//! The desktop app (GPUI). `run()` is the GUI mode of the `workspace-manager`
//! executable.
//!
//! Layout (see `PANELS.md` for the guide to porting a panel):
//!
//! | Module | Role |
//! |---|---|
//! | [`link`] | the connection to the daemon (dial, auto-start, resubscribe) |
//! | [`api`] | typed daemon calls, mirroring `frontend/host.ts` and `gui/bind.go` |
//! | [`state`] | stores (entities), the event pump, reload rules, notices |
//! | [`route`] | the `Route` and its text form (`lib/routes.ts`) |
//! | [`shortcuts`] | shortcut parsing, actions, keymap (`lib/shortcuts.ts`) |
//! | [`local`] | per-device JSON state (collapsed workspaces, theme) |
//! | [`ui`] | the component layer over `gpui-component`, and the theme |
//! | [`panels`] | one folder per panel, registered in one list |
//! | [`shell`] | the root view: sidebar, header, pages, palette, settings |
//! | [`term`], [`terminal_view`] | the terminal model and its GPUI element |

// The theme is one big `json!` literal.
#![recursion_limit = "1024"]

pub mod api;
pub mod app_state;
pub mod link;
pub mod local;
pub mod logo;
pub mod panels;
pub mod route;
pub mod run_controls;
pub mod shell;
pub mod shortcuts;
pub mod state;
pub mod term;
pub mod term_input;
pub mod terminal_view;
pub mod transfer;
pub mod ui;

use gpui::{AppContext, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};
use gpui_component::Root;

pub use link::{Link, LinkEvent, UiEvent, map_event};
pub use term::TermState;

/// Opens the main window and blocks until the app quits.
pub fn run() {
    panels::graphics::record_startup_preference();
    let (link, events) = Link::start();
    gpui_platform::application()
        .with_assets(ui::Assets)
        .run(move |cx| {
            gpui_component::init(cx);
            ui::fonts::install(cx);
            ui::theme::install(cx);
            shortcuts::Keymap::bind_fixed(cx);
            shell::register_global_actions(cx);

            let local = local::LocalStore::load_default();
            ui::theme::apply(local.state.theme, None, cx);

            let stores = state::Stores::new(link, local, cx);
            stores.start(events, cx);
            // Development hook: start on a route, e.g. `/w/demo-1/a/api-2/logs`.
            if let Ok(location) = std::env::var("WM_GUI_ROUTE") {
                stores.navigate(route::parse_route(&location), cx);
            }

            cx.activate(true);
            let bounds = Bounds::centered(None, size(px(1180.), px(760.)), cx);
            let opened = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Workspace Manager".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                |window, cx| {
                    let shell = cx.new(|cx| shell::Shell::new(stores, window, cx));
                    cx.new(|cx| Root::new(shell, window, cx))
                },
            );
            if let Err(e) = opened {
                eprintln!("workspace-manager: cannot open the window: {e:#}");
                cx.quit();
            }
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
        });
}
