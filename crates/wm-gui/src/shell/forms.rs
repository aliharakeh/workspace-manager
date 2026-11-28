//! Workspace and app dialogs (`workspace-dialogs.tsx`, `app-dialogs.tsx`):
//! create, edit and delete; [`open`] also routes export, import, "from
//! blueprint" and shared config to their own dialogs.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, Entity, Image, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    div, img, px,
};
use wm_api::types::{self as t, App as AppRow, Workspace};

use crate::route::AppTab;
use crate::shell::workspace_detail::WORKSPACE_COLORS;
use crate::state::{DialogKind, Stores, parse_data_url};
use crate::ui::dialogs;
use crate::ui::prelude::*;
use crate::ui::{Tooltip, field, theme};

/// Last path segment, e.g. `C:\code\my-app\` -> `my-app`.
pub fn folder_name(path: &str) -> String {
    path.split(['\\', '/'])
        .rfind(|p| !p.is_empty())
        .unwrap_or(path)
        .to_string()
}

/// Opens the dialog for a request. Returns false for dialogs not built yet.
pub fn open(
    kind: DialogKind,
    workspace_id: Option<i64>,
    app_id: Option<i64>,
    stores: &Stores,
    window: &mut Window,
    cx: &mut gpui::App,
) -> bool {
    match kind {
        DialogKind::NewWorkspace => {
            open_workspace_form(None, stores, window, cx);
            true
        }
        DialogKind::EditWorkspace => {
            let ws = workspace_id.and_then(|id| stores.workspaces.read(cx).get(id).cloned());
            match ws {
                Some(ws) => open_workspace_form(Some(ws), stores, window, cx),
                None => return false,
            }
            true
        }
        DialogKind::DeleteWorkspace => {
            let ws = workspace_id.and_then(|id| stores.workspaces.read(cx).get(id).cloned());
            match ws {
                Some(ws) => delete_workspace(ws, stores, window, cx),
                None => return false,
            }
            true
        }
        DialogKind::NewApp => match workspace_id {
            Some(ws) => {
                open_app_form(ws, None, stores, window, cx);
                true
            }
            None => false,
        },
        DialogKind::EditApp => {
            let app = app_id.and_then(|id| stores.apps.read(cx).find(id));
            match app {
                Some(app) => open_app_form(app.workspace_id, Some(app), stores, window, cx),
                None => return false,
            }
            true
        }
        DialogKind::DeleteApp => {
            let app = app_id.and_then(|id| stores.apps.read(cx).find(id));
            match app {
                Some(app) => delete_app(app, stores, window, cx),
                None => return false,
            }
            true
        }
        DialogKind::SharedConfig => match workspace_id {
            Some(ws) => crate::panels::config_sets::shared_config::open_shared_config(
                stores, ws, window, cx,
            ),
            None => false,
        },
        DialogKind::NewAppFromBlueprint => match workspace_id {
            Some(ws) => crate::panels::blueprints::run_dialog::open(stores, ws, window, cx),
            None => false,
        },
        DialogKind::ExportWorkspace => {
            let ws = workspace_id.and_then(|id| stores.workspaces.read(cx).get(id).cloned());
            match ws {
                Some(ws) => crate::transfer::open_export(ws, stores, window, cx),
                None => return false,
            }
            true
        }
        DialogKind::ImportWorkspace => {
            crate::transfer::open_import(stores, window, cx);
            true
        }
    }
}

fn delete_workspace(ws: Workspace, stores: &Stores, window: &mut Window, cx: &mut gpui::App) {
    let stores = stores.clone();
    dialogs::confirm(
        window,
        cx,
        "Delete workspace?",
        format!(
            "This will permanently delete “{}” and all of its apps, env vars, templates, and run configurations.",
            ws.name
        ),
        "Delete",
        true,
        move |_, cx| {
            let stores = stores.clone();
            let id = ws.id;
            cx.spawn(
                async move |cx| match stores.api.workspaces().delete(id).await {
                    Ok(_) => {
                        cx.update(|cx| {
                            stores.workspaces.update(cx, |w, cx| w.remove(id, cx));
                            stores.apps.update(cx, |a, cx| a.remove_workspace(id, cx));
                            if stores.route(cx).workspace_id == Some(id) {
                                stores.go_home(cx);
                            }
                            stores.toast_success("Workspace deleted", cx);
                        });
                    }
                    Err(e) => {
                        cx.update(|cx| stores.toast_error(&e.message, "Failed to delete", cx));
                    }
                },
            )
            .detach();
        },
    );
}

fn delete_app(app: AppRow, stores: &Stores, window: &mut Window, cx: &mut gpui::App) {
    let stores = stores.clone();
    dialogs::confirm(
        window,
        cx,
        "Delete app?",
        format!(
            "This will permanently delete “{}” and all of its config sets (env vars, templates, and run configurations).",
            app.name
        ),
        "Delete",
        true,
        move |_, cx| {
            let stores = stores.clone();
            let (id, ws) = (app.id, app.workspace_id);
            cx.spawn(async move |cx| match stores.api.apps().delete(id).await {
                Ok(_) => {
                    cx.update(|cx| {
                        stores.apps.update(cx, |a, cx| a.remove(ws, id, cx));
                        stores.toast_success("App deleted", cx);
                    });
                }
                Err(e) => {
                    cx.update(|cx| stores.toast_error(&e.message, "Failed to delete", cx));
                }
            })
            .detach();
        },
    );
}

// ----------------------------------------------------------- workspace form

/// What the logo field will send on save.
#[derive(Clone)]
enum Logo {
    /// Leave the stored logo as it is.
    Keep,
    /// Remove it (`logo_data: ""`).
    Remove,
    /// Replace it with this data URL.
    New(String, Arc<Image>),
}

struct WorkspaceForm {
    stores: Stores,
    existing: Option<Workspace>,
    name: Entity<InputState>,
    color: Option<String>,
    logo: Logo,
    saving: bool,
    _sub: gpui::Subscription,
}

fn open_workspace_form(
    ws: Option<Workspace>,
    stores: &Stores,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    let title = if ws.is_some() {
        "Edit workspace"
    } else {
        "New workspace"
    };
    let name = text_input(
        window,
        cx,
        "My projects",
        ws.as_ref().map(|w| w.name.as_str()).unwrap_or(""),
    );
    let focus = gpui::Focusable::focus_handle(name.read(cx), cx);
    let form = cx.new(|cx| {
        let sub = cx.subscribe_in(
            &name,
            window,
            |form: &mut WorkspaceForm, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    form.save(window, cx);
                }
            },
        );
        WorkspaceForm {
            stores: stores.clone(),
            color: ws.as_ref().and_then(|w| w.color.clone()),
            existing: ws,
            name,
            logo: Logo::Keep,
            saving: false,
            _sub: sub,
        }
    });
    dialogs::open_view_dialog(window, cx, Some(title.into()), px(448.), form, Some(focus));
}

impl WorkspaceForm {
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = input_value(&self.name, cx).trim().to_string();
        if name.is_empty() {
            self.stores.toast_error("Name is required", "", cx);
            return;
        }
        self.saving = true;
        cx.notify();
        let stores = self.stores.clone();
        let existing = self.existing.clone();
        let color = self.color.clone();
        let logo = self.logo.clone();
        let logo_data = match &logo {
            Logo::Keep => None,
            Logo::Remove => Some(String::new()),
            Logo::New(data, _) => Some(data.clone()),
        };
        cx.spawn_in(window, async move |this, cx| {
            let result = match &existing {
                None => {
                    stores
                        .api
                        .workspaces()
                        .create(&t::WorkspaceCreateInput {
                            name,
                            color,
                            logo_data,
                        })
                        .await
                }
                Some(w) => {
                    stores
                        .api
                        .workspaces()
                        .update(
                            w.id,
                            &t::WorkspaceUpdateInput {
                                name: Some(name),
                                // An empty color clears it.
                                color: Some(color.unwrap_or_default()),
                                logo_data,
                            },
                        )
                        .await
                }
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match result {
                    Ok(w) => {
                        let id = w.id;
                        let is_new = existing.is_none();
                        this.stores.workspaces.update(cx, |s, cx| s.upsert(w, cx));
                        if is_new {
                            this.stores
                                .apps
                                .update(cx, |a, cx| a.set_workspace(id, vec![], cx));
                        }
                        this.stores.go_workspace(id, cx);
                        this.stores.toast_success(
                            if is_new {
                                "Workspace created"
                            } else {
                                "Workspace updated"
                            },
                            cx,
                        );
                        dialogs::close(window, cx);
                    }
                    Err(e) => this.stores.toast_error(&e.message, "Failed to save", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn pick_logo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let picked = crate::api::pick_logo(cx).await;
            let _ = this.update(cx, |this, cx| {
                match picked {
                    Ok(Some(data)) => {
                        if let Some((format, bytes)) = parse_data_url(&data) {
                            this.logo = Logo::New(data, Arc::new(Image::from_bytes(format, bytes)));
                        }
                    }
                    Ok(None) => {}
                    Err(e) => {
                        this.stores
                            .toast_error(&e.message, "That image could not be read", cx)
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for WorkspaceForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let color = self.color.clone();
        let mut swatches = h_flex().flex_wrap().gap_2();
        swatches = swatches.child(
            div()
                .id("form-color-none")
                .size(px(20.))
                .rounded_full()
                .border_1()
                .border_color(if color.is_none() {
                    theme.foreground
                } else {
                    theme.border
                })
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(theme.muted_foreground)
                .cursor_pointer()
                .child("×")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.color = None;
                    cx.notify();
                })),
        );
        for (cname, hex) in WORKSPACE_COLORS {
            let selected = color.as_deref() == Some(hex);
            swatches = swatches.child(
                div()
                    .id(SharedString::from(format!("form-color-{hex}")))
                    .size(px(20.))
                    .rounded_full()
                    .when_some(theme::workspace_color(hex), |d, c| d.bg(c))
                    .border_2()
                    .border_color(if selected {
                        theme.foreground
                    } else {
                        theme::transparent()
                    })
                    .cursor_pointer()
                    .tooltip(move |window, cx| Tooltip::new(cname).build(window, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.color = Some(hex.to_string());
                        cx.notify();
                    })),
            );
        }

        let preview: Option<Arc<Image>> = match &self.logo {
            Logo::New(_, image) => Some(image.clone()),
            Logo::Keep => self
                .existing
                .clone()
                .and_then(|w| self.stores.workspaces.update(cx, |s, cx| s.logo(&w, cx))),
            Logo::Remove => None,
        };
        let has_logo = preview.is_some();
        let logo = h_flex()
            .gap_3()
            .items_center()
            .child(
                div()
                    .size(px(48.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.))
                    .border_1()
                    .border_dashed()
                    .border_color(theme.border)
                    .bg(theme.muted)
                    .child(match preview {
                        Some(image) => img(image).size(px(40.)).into_any_element(),
                        None => Icon::new(IconName::Folder)
                            .size(px(20.))
                            .when_some(color.as_deref().and_then(theme::workspace_color), |i, c| {
                                i.text_color(c)
                            })
                            .into_any_element(),
                    }),
            )
            .child(
                Button::new("pick-logo")
                    .small()
                    .outline()
                    .icon(IconName::ImageUp)
                    .label(if has_logo {
                        "Change image…"
                    } else {
                        "Upload image…"
                    })
                    .disabled(self.saving)
                    .on_click(cx.listener(|this, _, window, cx| this.pick_logo(window, cx))),
            )
            .when(has_logo, |d| {
                d.child(
                    Button::new("remove-logo")
                        .small()
                        .ghost()
                        .icon(IconName::X)
                        .label("Remove")
                        .disabled(self.saving)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.logo = Logo::Remove;
                            cx.notify();
                        })),
                )
            });
        let _ = window;

        v_flex()
            .gap_4()
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child("Workspaces group related apps you want to run together."),
            )
            .child(field("Name", Input::new(&self.name)))
            .child(field("Color", swatches))
            .child(field("Logo", logo))
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("cancel")
                            .outline()
                            .label("Cancel")
                            .on_click(|_, window, cx| dialogs::close(window, cx)),
                    )
                    .child(
                        Button::new("save")
                            .primary()
                            .label(if self.saving { "Saving…" } else { "Save" })
                            .disabled(self.saving)
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
            )
    }
}

// ----------------------------------------------------------------- app form

struct AppForm {
    stores: Stores,
    workspace_id: i64,
    existing: Option<AppRow>,
    name: Entity<InputState>,
    path: Entity<InputState>,
    saving: bool,
    browsing: bool,
}

fn open_app_form(
    workspace_id: i64,
    app: Option<AppRow>,
    stores: &Stores,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    let title = if app.is_some() { "Edit app" } else { "New app" };
    let name = text_input(
        window,
        cx,
        "API server",
        app.as_ref().map(|a| a.name.as_str()).unwrap_or(""),
    );
    let path = text_input(
        window,
        cx,
        "C:\\Projects\\my-app",
        app.as_ref().map(|a| a.project_path.as_str()).unwrap_or(""),
    );
    let focus = gpui::Focusable::focus_handle(name.read(cx), cx);
    let form = cx.new(|_| AppForm {
        stores: stores.clone(),
        workspace_id,
        existing: app,
        name,
        path,
        saving: false,
        browsing: false,
    });
    dialogs::open_view_dialog(window, cx, Some(title.into()), px(448.), form, Some(focus));
}

impl AppForm {
    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.browsing = true;
        cx.notify();
        let stores = self.stores.clone();
        cx.spawn_in(window, async move |this, cx| {
            let picked = stores.api.fs().pick_folder(cx, None).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.browsing = false;
                match picked {
                    Ok(p) if !p.cancelled && !p.path.is_empty() => {
                        this.path
                            .update(cx, |i, cx| i.set_value(p.path.clone(), window, cx));
                        if input_value(&this.name, cx).trim().is_empty() {
                            let folder = folder_name(&p.path);
                            if !folder.is_empty() {
                                this.name
                                    .update(cx, |i, cx| i.set_value(folder, window, cx));
                            }
                        }
                    }
                    Ok(_) => {}
                    Err(e) => this.stores.toast_error(&e.message, "Failed to browse", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = input_value(&self.name, cx).trim().to_string();
        let path = input_value(&self.path, cx).trim().to_string();
        if name.is_empty() || path.is_empty() {
            self.stores
                .toast_error("Name and project path are required", "", cx);
            return;
        }
        self.saving = true;
        cx.notify();
        let stores = self.stores.clone();
        let ws = self.workspace_id;
        let existing = self.existing.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = match &existing {
                Some(a) => {
                    stores
                        .api
                        .apps()
                        .update(
                            a.id,
                            &t::AppUpdateInput {
                                name: Some(name),
                                project_path: Some(path),
                                exclude_from_start_all: None,
                            },
                        )
                        .await
                }
                None => {
                    stores
                        .api
                        .apps()
                        .create(
                            ws,
                            &t::AppCreateInput {
                                name,
                                project_path: path,
                            },
                        )
                        .await
                }
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match result {
                    Ok(app) => {
                        let (ws, id) = (app.workspace_id, app.id);
                        this.stores.apps.update(cx, |a, cx| a.upsert(app, cx));
                        this.stores.go_app(ws, id, AppTab::Env, cx);
                        this.stores.toast_success(
                            if existing.is_some() {
                                "App updated"
                            } else {
                                "App created"
                            },
                            cx,
                        );
                        dialogs::close(window, cx);
                    }
                    Err(e) => this.stores.toast_error(&e.message, "Failed to save", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for AppForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        v_flex()
            .gap_4()
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child("Point at a local project directory this runner can use as cwd."),
            )
            .child(field("Name", Input::new(&self.name)))
            .child(field(
                "Project path",
                h_flex()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(Input::new(&self.path)))
                    .child(
                        Button::new("browse")
                            .outline()
                            .icon(IconName::FolderOpen)
                            .label(if self.browsing {
                                "Browsing…"
                            } else {
                                "Browse"
                            })
                            .disabled(self.browsing || self.saving)
                            .on_click(cx.listener(|this, _, window, cx| this.browse(window, cx))),
                    ),
            ))
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("cancel")
                            .outline()
                            .label("Cancel")
                            .on_click(|_, window, cx| dialogs::close(window, cx)),
                    )
                    .child(
                        Button::new("save")
                            .primary()
                            .label(if self.saving { "Saving…" } else { "Save" })
                            .disabled(self.saving || self.browsing)
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names() {
        assert_eq!(folder_name("C:\\code\\my-app\\"), "my-app");
        assert_eq!(folder_name("/home/me/proj"), "proj");
        assert_eq!(folder_name("C:\\"), "C:");
        assert_eq!(folder_name("x"), "x");
    }
}
