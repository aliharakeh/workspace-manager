//! The desktop app (GPUI). `run()` is the GUI mode of the `workspace-manager`
//! executable.

mod link;
mod shell;
mod term;
mod terminal_view;

use std::time::Instant;

use gpui::{AppContext, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};
use gpui_component::{Root, Theme};

pub use link::{Link, LinkEvent, UiEvent, map_event};
pub use term::TermState;

/// Opens the main window and blocks until the app quits.
pub fn run() {
    let started = Instant::now();
    let (link, events) = Link::start();
    gpui_platform::application().run(move |cx| {
        gpui_component::init(cx);
        Theme::sync_system_appearance(None, cx);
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
                window
                    .observe_window_appearance(|window, cx| {
                        Theme::sync_system_appearance(Some(window), cx)
                    })
                    .detach();
                let shell = cx.new(|cx| shell::Shell::new(link, events, started, cx));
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
