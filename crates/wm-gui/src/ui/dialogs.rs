//! Dialogs and toasts.

use gpui::{
    App, Entity, FocusHandle, ParentElement as _, Pixels, Render, SharedString, Window, px,
};
use gpui_component::WindowExt as _;
use gpui_component::button::ButtonVariant;
use gpui_component::notification::Notification;

use crate::state::{Level, Notice};

/// Shows a view in a modal dialog. The view draws its own buttons and closes
/// the dialog with [`close`] (or the user presses Esc). `title: None` gives a
/// bare dialog (the search palette).
pub fn open_view_dialog<V: Render + 'static>(
    window: &mut Window,
    cx: &mut App,
    title: Option<SharedString>,
    width: Pixels,
    view: Entity<V>,
    focus: Option<FocusHandle>,
) {
    let first = std::cell::Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        // Focus the content once; the builder reruns while the dialog is open.
        if first.replace(false)
            && let Some(f) = &focus
        {
            f.focus(window, cx);
        }
        let dialog = dialog.w(width).child(view.clone());
        match &title {
            Some(t) => dialog.title(t.clone()),
            None => dialog.close_button(false).margin_top(px(96.)),
        }
    });
}

/// Closes the top dialog.
pub fn close(window: &mut Window, cx: &mut App) {
    window.close_dialog(cx);
}

/// An OK/Cancel confirmation (`DeleteAppDialog`, ...). `on_ok` runs when the
/// user confirms; `danger` colors the OK button red.
pub fn confirm(
    window: &mut Window,
    cx: &mut App,
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    ok_label: impl Into<SharedString>,
    danger: bool,
    on_ok: impl Fn(&mut Window, &mut App) + 'static,
) {
    let title: SharedString = title.into();
    let description: SharedString = description.into();
    let ok_label: SharedString = ok_label.into();
    let on_ok = std::rc::Rc::new(on_ok);
    window.open_alert_dialog(cx, move |alert, _, _| {
        let on_ok = on_ok.clone();
        alert
            .confirm()
            .title(title.clone())
            .description(description.clone())
            .ok_text(ok_label.clone())
            .ok_variant(if danger {
                ButtonVariant::Danger
            } else {
                ButtonVariant::Primary
            })
            .on_ok(move |_, window, cx| {
                on_ok(window, cx);
                true
            })
    });
}

/// Shows a toast (`sonner`).
pub fn toast(window: &mut Window, cx: &mut App, notice: &Notice) {
    let note = match notice.level {
        Level::Error => Notification::error(notice.message.clone()),
        Level::Success => Notification::success(notice.message.clone()),
        Level::Warning => Notification::warning(notice.message.clone()),
        Level::Info => Notification::info(notice.message.clone()),
    };
    window.push_notification(note, cx);
}
