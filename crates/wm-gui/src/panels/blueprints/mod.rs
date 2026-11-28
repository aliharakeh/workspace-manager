//! Settings tab "Blueprints" (blueprints-panel.tsx): the list of blueprints
//! and their editor; and the "New app from blueprint" dialog
//! (new-app-from-blueprint-dialog.tsx) in [run_dialog].
//!
//! draft.rs holds the pure rules (input building, ordering, the placeholder
//! preview), tested without a window.

pub mod draft;
pub mod run_dialog;
#[cfg(test)]
mod tests;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyView, App, AppContext as _, Context, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Window, div, px,
};
use wm_api::types::Blueprint;

use super::{PanelCtx, PanelDef, Placement, SettingsTab};
use crate::state::Stores;
use crate::ui::field;
use crate::ui::prelude::*;

pub static PANEL: PanelDef = PanelDef {
    id: "blueprints",
    title: "Blueprints",
    icon: IconName::LayoutTemplate,
    placement: Placement::Settings(SettingsTab::Blueprints),
    build,
};

fn build(ctx: &PanelCtx, _window: &mut Window, cx: &mut App) -> AnyView {
    let stores = ctx.stores.clone();
    cx.new(|cx| BlueprintsPanel::new(stores, cx)).into()
}

struct Row {
    key: usize,
    label: gpui::Entity<InputState>,
    command: gpui::Entity<InputState>,
}

/// The editor's fields (Draft).
struct Draft {
    id: Option<i64>,
    name: gpui::Entity<InputState>,
    description: gpui::Entity<InputState>,
    sample_name: gpui::Entity<InputState>,
    create_folder: bool,
    rows: Vec<Row>,
}

pub struct BlueprintsPanel {
    stores: Stores,
    blueprints: Vec<Blueprint>,
    loaded: bool,
    draft: Option<Draft>,
    next_key: usize,
    saving: bool,
}

impl BlueprintsPanel {
    fn new(stores: Stores, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            stores,
            blueprints: Vec::new(),
            loaded: false,
            draft: None,
            next_key: 0,
            saving: false,
        };
        this.reload(cx);
        this
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let api = self.stores.api.clone();
        cx.spawn(async move |this, cx| {
            let result = api.blueprints().list().await;
            let _ = this.update(cx, |this, cx| {
                this.loaded = true;
                match result {
                    Ok(list) => this.blueprints = list,
                    Err(e) => this
                        .stores
                        .toast_error(&e.message, "Failed to load blueprints", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn new_row(
        &mut self,
        label: &str,
        command: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Row {
        let key = self.next_key;
        self.next_key += 1;
        Row {
            key,
            label: text_input(window, cx, "Label", label),
            command: text_input(window, cx, "bun install", command),
        }
    }

    fn start_edit(
        &mut self,
        blueprint: Option<Blueprint>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let b = blueprint.as_ref();
        let rows = draft::initial_rows(b)
            .into_iter()
            .map(|(l, c)| self.new_row(&l, &c, window, cx))
            .collect();
        let name = text_input(
            window,
            cx,
            "Vite + React",
            b.map_or("", |b| b.name.as_str()),
        );
        let focus = gpui::Focusable::focus_handle(name.read(cx), cx);
        focus.focus(window, cx);
        self.draft = Some(Draft {
            id: b.map(|b| b.id),
            name,
            description: text_input(
                window,
                cx,
                "Optional",
                b.map_or("", |b| b.description.as_str()),
            ),
            sample_name: text_input(
                window,
                cx,
                "my-vite-app",
                b.map_or("", |b| b.sample_name.as_str()),
            ),
            create_folder: b.is_none_or(|b| b.create_folder),
            rows,
        });
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(d) = &self.draft else { return };
        let name = input_value(&d.name, cx);
        if let Err(msg) = draft::validate(&name) {
            self.stores.toast_error(msg, msg, cx);
            return;
        }
        let rows: Vec<(String, String)> = d
            .rows
            .iter()
            .map(|r| (input_value(&r.label, cx), input_value(&r.command, cx)))
            .collect();
        let body = draft::to_input(
            &name,
            &input_value(&d.description, cx),
            &input_value(&d.sample_name, cx),
            d.create_folder,
            &rows,
        );
        let id = d.id;
        self.saving = true;
        cx.notify();
        let api = self.stores.api.clone();
        cx.spawn(async move |this, cx| {
            let saved = match id {
                None => api.blueprints().create(&body).await,
                Some(id) => api.blueprints().update(id, &body).await,
            };
            let _ = this.update(cx, |this, cx| {
                this.saving = false;
                match saved {
                    Ok(b) => {
                        match id {
                            None => this.blueprints.push(b),
                            Some(_) => {
                                for x in this.blueprints.iter_mut().filter(|x| x.id == b.id) {
                                    *x = b.clone();
                                }
                            }
                        }
                        draft::sort_by_name(&mut this.blueprints);
                        this.draft = None;
                        this.stores.toast_success("Blueprint saved", cx);
                    }
                    Err(e) => this.stores.toast_error(&e.message, "Failed to save", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn confirm_delete(
        &mut self,
        blueprint: Blueprint,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let this = cx.entity().downgrade();
        let api = self.stores.api.clone();
        let stores = self.stores.clone();
        confirm(
            window,
            cx,
            "Delete blueprint?",
            format!(
                "This removes “{}”. Apps already created from it are not affected.",
                blueprint.name
            ),
            "Delete",
            true,
            move |_, cx| {
                let (this, api, stores) = (this.clone(), api.clone(), stores.clone());
                let id = blueprint.id;
                cx.spawn(async move |cx| {
                    let result = api.blueprints().delete(id).await;
                    cx.update(|cx| match result {
                        Ok(_) => {
                            let _ = this.update(cx, |t, cx| {
                                t.blueprints.retain(|b| b.id != id);
                                cx.notify();
                            });
                            stores.toast_success("Blueprint deleted", cx);
                        }
                        Err(e) => stores.toast_error(&e.message, "Failed to delete", cx),
                    });
                })
                .detach();
            },
        );
    }

    fn editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = cx.theme().clone();
        let _ = window;
        let saving = self.saving;
        let Some(d) = &self.draft else {
            return div().into_any_element();
        };
        let n = d.rows.len();
        let mut rows = v_flex().gap_2();
        for (index, row) in d.rows.iter().enumerate() {
            let key = row.key;
            rows = rows.child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .child(
                        div()
                            .w(px(128.))
                            .flex_shrink_0()
                            .child(Input::new(&row.label)),
                    )
                    .child(div().flex_1().min_w_0().child(Input::new(&row.command)))
                    .child(
                        Button::new(("bp-up", key))
                            .ghost()
                            .small()
                            .icon(IconName::ArrowUp)
                            .tooltip("Move up")
                            .disabled(index == 0)
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.move_row(index, -1, cx)),
                            ),
                    )
                    .child(
                        Button::new(("bp-down", key))
                            .ghost()
                            .small()
                            .icon(IconName::ArrowDown)
                            .tooltip("Move down")
                            .disabled(index + 1 == n)
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.move_row(index, 1, cx)),
                            ),
                    )
                    .child(
                        Button::new(("bp-remove", key))
                            .ghost()
                            .small()
                            .icon(IconName::X)
                            .tooltip("Remove command")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(d) = &mut this.draft {
                                    d.rows.retain(|r| r.key != key);
                                }
                                cx.notify();
                            })),
                    ),
            );
        }
        let muted = |t: &str| {
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(SharedString::from(t.to_string()))
        };
        let create_folder = d.create_folder;
        v_flex()
            .gap_4()
            .child(
                v_flex()
                    .gap_4()
                    .child(field("Name", Input::new(&d.name)))
                    .child(field("Description", Input::new(&d.description)))
                    .child(field(
                        "Sample app name",
                        v_flex()
                            .gap_1p5()
                            .child(Input::new(&d.sample_name))
                            .child(muted("Optional. The new-app dialog starts with this name.")),
                    ))
                    .child(
                        h_flex()
                            .items_start()
                            .gap_2()
                            .child(
                                Checkbox::new("bp-create-folder")
                                    .checked(create_folder)
                                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                        if let Some(d) = &mut this.draft {
                                            d.create_folder = *checked;
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_1()
                                    .child(div().text_sm().font_medium().child("Create a folder for the app"))
                                    .child(muted("On: the folder is created inside the parent folder and the commands run inside it. Off: the commands run in the parent folder and must create the app folder themselves, e.g. bun create vite {{folder_name}}. You can change this each time you use the blueprint.")),
                            ),
                    )
                    .child(field(
                        "Commands",
                        v_flex()
                            .gap_2()
                            .child(muted("Run in order after the folder is ready; the first failure stops the run. Then git init runs if the folder isn’t a repository. Available: {{app_name}}, {{folder_name}}, {{app_dir}}. Values are inserted as-is, so quote them if they may contain spaces. Commands must not wait for input."))
                            .child(rows)
                            .child(
                                div().child(
                                    Button::new("bp-add-command")
                                        .outline()
                                        .small()
                                        .icon(IconName::Plus)
                                        .label("Add command")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            let row = this.new_row("", "", window, cx);
                                            if let Some(d) = &mut this.draft {
                                                d.rows.push(row);
                                            }
                                            cx.notify();
                                        })),
                                ),
                            ),
                    )),
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("bp-back")
                            .outline()
                            .label("Back")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.draft = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("bp-save")
                            .primary()
                            .label(if saving { "Saving…" } else { "Save" })
                            .disabled(saving)
                            .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                    ),
            )
            .into_any_element()
    }

    #[cfg(test)]
    fn set_name_for_test(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = &self.draft {
            d.name
                .update(cx, |i, cx| i.set_value(name.to_string(), window, cx));
        }
    }

    fn move_row(&mut self, index: usize, delta: isize, cx: &mut Context<Self>) {
        if let Some(d) = &mut self.draft
            && let Some(target) = draft::move_target(d.rows.len(), index, delta)
        {
            d.rows.swap(index, target);
            cx.notify();
        }
    }

    fn list(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = cx.theme().clone();
        if !self.loaded {
            return div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("Loading…")
                .into_any_element();
        }
        if self.blueprints.is_empty() {
            return empty_state(
                Some(IconName::LayoutTemplate),
                "No blueprints",
                Some("A blueprint creates a new app: it runs your shell commands, then runs git init."),
                [],
            )
            .into_any_element();
        }
        let mut col = v_flex().gap_2();
        for b in &self.blueprints {
            let (edit, delete) = (b.clone(), b.clone());
            col = col.child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .px_3()
                    .py_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .font_medium()
                                            .truncate()
                                            .child(SharedString::from(b.name.clone())),
                                    )
                                    .child(pill(draft::count_label(b.commands.len()))),
                            )
                            .when(!b.description.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .truncate()
                                        .child(SharedString::from(b.description.clone())),
                                )
                            }),
                    )
                    .child(
                        Button::new(("bp-edit", b.id as usize))
                            .ghost()
                            .small()
                            .icon(IconName::Pencil)
                            .tooltip(SharedString::from(format!("Edit {}", b.name)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.start_edit(Some(edit.clone()), window, cx)
                            })),
                    )
                    .child(
                        Button::new(("bp-delete", b.id as usize))
                            .ghost()
                            .small()
                            .icon(IconName::Trash)
                            .tooltip(SharedString::from(format!("Delete {}", b.name)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.confirm_delete(delete.clone(), window, cx)
                            })),
                    ),
            );
        }
        col.into_any_element()
    }
}

impl Render for BlueprintsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let editing = self.draft.is_some();
        let body = if editing {
            self.editor(window, cx)
        } else {
            self.list(cx)
        };
        v_flex()
            .gap_4()
            .when(!editing, |d| {
                d.child(
                    h_flex().justify_end().child(
                        Button::new("bp-new")
                            .primary()
                            .icon(IconName::Plus)
                            .label("New blueprint")
                            .on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.start_edit(None, window, cx)
                                }),
                            ),
                    ),
                )
            })
            .child(body)
    }
}
