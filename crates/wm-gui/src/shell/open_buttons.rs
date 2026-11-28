//! "Open folder" and "Open in editor" buttons (`open-folder-button.tsx`,
//! `open-editor-button.tsx`).

use gpui::{App, IntoElement, RenderOnce, SharedString, Window};

use crate::state::Stores;
use crate::ui::prelude::*;
use crate::ui::{DropdownMenu as _, PopupMenuItem};

/// Opens the app's folder in the file manager.
#[derive(IntoElement)]
pub struct OpenFolderButton {
    app_id: i64,
    ghost: bool,
}

impl OpenFolderButton {
    pub fn new(app_id: i64) -> Self {
        Self {
            app_id,
            ghost: false,
        }
    }

    pub fn ghost(mut self) -> Self {
        self.ghost = true;
        self
    }
}

impl RenderOnce for OpenFolderButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let stores = cx.global::<Stores>().clone();
        let app_id = self.app_id;
        let b = Button::new(SharedString::from(format!("open-folder-{app_id}")))
            .small()
            .icon(IconName::FolderOpen)
            .tooltip("Open the app's folder");
        let b = if self.ghost { b.ghost() } else { b };
        b.on_click(move |_, _, cx| {
            let stores = stores.clone();
            cx.spawn(async move |cx| {
                if let Err(e) = stores.api.apps().open_folder(app_id).await {
                    cx.update(|cx| stores.toast_error(&e.message, "Failed to open the folder", cx));
                }
            })
            .detach();
        })
    }
}

/// Opens the app in one of the installed editors.
#[derive(IntoElement)]
pub struct OpenEditorButton {
    app_id: i64,
    ghost: bool,
}

impl OpenEditorButton {
    pub fn new(app_id: i64) -> Self {
        Self {
            app_id,
            ghost: false,
        }
    }

    pub fn ghost(mut self) -> Self {
        self.ghost = true;
        self
    }
}

impl RenderOnce for OpenEditorButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let stores = cx.global::<Stores>().clone();
        let api = stores.api.clone();
        stores.editors.update(cx, |e, cx| e.ensure(api, cx));
        let editors = stores.editors.read(cx).editors.clone();
        let app_id = self.app_id;
        let b = Button::new(SharedString::from(format!("open-editor-{app_id}")))
            .small()
            .icon(IconName::FileCode)
            .disabled(editors.is_empty())
            .tooltip(if editors.is_empty() {
                "No code editor found"
            } else {
                "Open in an editor"
            });
        let b = if self.ghost { b.ghost() } else { b };
        b.dropdown_menu(move |menu, _, _| {
            let mut menu = menu;
            for e in &editors {
                let stores = stores.clone();
                let id = e.id.clone();
                menu = menu.item(
                    PopupMenuItem::new(e.name.clone()).on_click(move |_, _, cx| {
                        let stores = stores.clone();
                        let id = id.clone();
                        cx.spawn(async move |cx| {
                            if let Err(err) = stores.api.apps().open_in_editor(app_id, &id).await {
                                cx.update(|cx| {
                                    stores.toast_error(
                                        &err.message,
                                        "Failed to open the editor",
                                        cx,
                                    )
                                });
                            }
                        })
                        .detach();
                    }),
                );
            }
            menu
        })
    }
}
