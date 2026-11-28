//! The "Options" menu of the workspace's Start all button
//! (`workspace-run-controls.tsx`): which apps Start all includes, and whether
//! it starts them one after another.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{IntoElement, SharedString};
use wm_api::types::{self as t, App as AppRow};

use crate::state::Stores;
use crate::ui::prelude::*;
use crate::ui::{DropdownMenu as _, PopupMenuItem};

/// Saves an app's "exclude from Start all" flag and updates the store.
pub fn set_excluded(stores: &Stores, app: &AppRow, excluded: bool, cx: &mut gpui::App) {
    let stores = stores.clone();
    let id = app.id;
    cx.spawn(async move |cx| {
        let result = stores
            .api
            .apps()
            .update(
                id,
                &t::AppUpdateInput {
                    exclude_from_start_all: Some(excluded),
                    ..Default::default()
                },
            )
            .await;
        cx.update(|cx| match result {
            Ok(app) => stores.apps.update(cx, |a, cx| a.upsert(app, cx)),
            Err(e) => stores.toast_error(&e.message, "Failed to save the preference", cx),
        });
    })
    .detach();
}

/// The Options button. `apps` are the workspace's apps (in their saved order);
/// `sequential` is the "Start one after another" choice, shared with the Start
/// all button.
pub fn options_button(
    stores: Stores,
    apps: Vec<AppRow>,
    sequential: Rc<Cell<bool>>,
) -> impl IntoElement {
    Button::new("start-all-options")
        .ghost()
        .small()
        .label("Options")
        .icon(IconName::ChevronDown)
        .tooltip("Start all options")
        .dropdown_menu(move |menu, _, _| {
            let mut menu = menu.item(PopupMenuItem::label("Include in Start all"));
            for app in &apps {
                let (s, a) = (stores.clone(), app.clone());
                let included = !app.exclude_from_start_all;
                menu = menu.item(
                    PopupMenuItem::new(SharedString::from(app.name.clone()))
                        .checked(included)
                        .on_click(move |_, _, cx| set_excluded(&s, &a, included, cx)),
                );
            }
            let seq = sequential.clone();
            menu.item(PopupMenuItem::separator()).item(
                PopupMenuItem::new("Start one after another")
                    .checked(sequential.get())
                    .on_click(move |_, _, _| seq.set(!seq.get())),
            )
        })
}
