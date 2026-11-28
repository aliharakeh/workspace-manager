//! One template of the list (`TemplateItem` in `templates-panel.tsx`): an
//! accordion row with the code editor, the rendered preview, the private flag
//! and save / reload / delete.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div, px,
};
use wm_api::types::{self as t, Template};

use super::logic;
use crate::state::Stores;
use crate::ui::dialogs;
use crate::ui::prelude::*;
use crate::ui::{EditorState, accordion_item, badge};

/// What the panel hears from a row.
pub enum ItemEvent {
    Deleted(i64),
}

impl EventEmitter<ItemEvent> for TemplateItem {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Edit,
    Preview,
}

/// What the preview pane shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Preview {
    /// Not requested yet, or the text changed since.
    None,
    Loading,
    Ok(String),
    Err(String),
}

pub struct TemplateItem {
    stores: Stores,
    app_id: i64,
    pub template: Template,
    editor: Entity<EditorState>,
    /// The rendered preview, read-only and highlighted like the editor.
    preview_editor: Entity<EditorState>,
    open: bool,
    mode: Mode,
    preview: Preview,
    /// Bumped on every preview request so a slow answer cannot overwrite a newer one.
    preview_seq: u64,
    saving: bool,
    reloading: bool,
    deleting: bool,
    toggling_private: bool,
    _subs: Vec<Subscription>,
}

impl TemplateItem {
    pub fn new(
        stores: Stores,
        app_id: i64,
        template: Template,
        open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let content = template.content.clone();
        let language = logic::language_for_path(&template.file_path);
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language(language)
                .default_value(content)
        });
        let preview_editor = cx.new(|cx| {
            let mut state = EditorState::new(window, cx).language(language);
            state.set_readonly(true, cx);
            state
        });
        // Typing changes the dirty flag and invalidates the preview.
        let subs = vec![cx.subscribe(&editor, |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                this.preview = Preview::None;
                cx.notify();
            }
        })];
        Self {
            stores,
            app_id,
            template,
            editor,
            preview_editor,
            open,
            mode: Mode::Edit,
            preview: Preview::None,
            preview_seq: 0,
            saving: false,
            reloading: false,
            deleting: false,
            toggling_private: false,
            _subs: subs,
        }
    }

    pub fn set_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.open = open;
        cx.notify();
    }

    #[cfg(test)]
    pub fn set_text_for_test(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = text.to_string();
        self.editor
            .update(cx, |e, cx| e.set_value(text, window, cx));
    }

    #[cfg(test)]
    pub fn save_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save(window, cx);
    }

    #[cfg(test)]
    pub fn preview_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_mode(Mode::Preview, window, cx);
    }

    #[cfg(test)]
    pub fn preview_editor_text(&self, cx: &gpui::App) -> String {
        self.preview_editor.read(cx).value().to_string()
    }

    fn content(&self, cx: &gpui::App) -> String {
        self.editor.read(cx).value().to_string()
    }

    pub fn is_dirty(&self, cx: &gpui::App) -> bool {
        self.content(cx) != self.template.content
    }

    /// Another client changed the template: take its fields, and its content
    /// unless there are unsaved edits (the `useEffect` on `template.content`
    /// resets the draft in React; here local edits win).
    pub fn apply_remote(
        &mut self,
        template: Template,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_dirty = self.is_dirty(cx);
        let content_changed = template.content != self.template.content;
        self.template = template;
        if !was_dirty && content_changed {
            let text = self.template.content.clone();
            self.editor
                .update(cx, |e, cx| e.set_value(text, window, cx));
            self.preview = Preview::None;
        }
        cx.notify();
    }

    fn request_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.preview = Preview::Loading;
        self.preview_seq += 1;
        let seq = self.preview_seq;
        let content = self.content(cx);
        let api = self.stores.api.clone();
        let set = self.template.config_set_id;
        cx.spawn_in(window, async move |this, cx| {
            let result = api.templates().render(set, &content).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.preview_seq != seq {
                    return;
                }
                this.preview = match result {
                    Ok(r) => {
                        let text = r.content.clone();
                        this.preview_editor
                            .update(cx, |e, cx| e.set_value(text, window, cx));
                        Preview::Ok(r.content)
                    }
                    Err(e) => Preview::Err(e.message),
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn set_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = mode;
        if mode == Mode::Preview && self.preview == Preview::None {
            self.request_preview(window, cx);
        }
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let content = self.content(cx);
        self.saving = true;
        cx.notify();
        let api = self.stores.api.clone();
        let id = self.template.id;
        cx.spawn_in(window, async move |this, cx| {
            let result = api
                .templates()
                .update(
                    id,
                    &t::TemplateUpdateInput {
                        content: Some(content),
                        ..Default::default()
                    },
                )
                .await;
            let _ = this.update(cx, |this, cx| {
                this.saving = false;
                match result {
                    Ok(updated) => {
                        this.template = updated;
                        this.stores.toast_success("Template saved", cx);
                    }
                    Err(e) => this.stores.toast_error(&e.message, "Failed to save", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set_private(&mut self, next: bool, cx: &mut Context<Self>) {
        if next == self.template.private {
            return;
        }
        self.toggling_private = true;
        cx.notify();
        let api = self.stores.api.clone();
        let id = self.template.id;
        cx.spawn(async move |this, cx| {
            let result = api
                .templates()
                .update(
                    id,
                    &t::TemplateUpdateInput {
                        private: Some(next),
                        ..Default::default()
                    },
                )
                .await;
            let _ = this.update(cx, |this, cx| {
                this.toggling_private = false;
                match result {
                    // Only the flag: the draft in the editor stays as typed.
                    Ok(updated) => {
                        this.template.private = updated.private;
                        this.template.updated_at = updated.updated_at;
                    }
                    Err(e) => this.stores.toast_error(&e.message, "Failed to update", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn reload_from_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reloading = true;
        cx.notify();
        let api = self.stores.api.clone();
        let (app_id, path) = (self.app_id, self.template.file_path.clone());
        cx.spawn_in(window, async move |this, cx| {
            let result = api.fs().read_app_file(app_id, &path).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.reloading = false;
                match result {
                    Ok(file) => {
                        this.editor
                            .update(cx, |e, cx| e.set_value(file.content, window, cx));
                        this.stores
                            .toast_success("Loaded current file contents", cx);
                    }
                    Err(e) => this
                        .stores
                        .toast_error(&e.message, "Failed to read file", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn confirm_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity();
        let name = logic::file_name(&self.template.file_path);
        dialogs::confirm(
            window,
            cx,
            "Delete template?",
            format!(
                "This removes the template for “{name}”. The project file on disk is not deleted."
            ),
            "Delete",
            true,
            move |_, cx| {
                this.update(cx, |this, cx| this.delete(cx));
            },
        );
    }

    fn delete(&mut self, cx: &mut Context<Self>) {
        self.deleting = true;
        cx.notify();
        let api = self.stores.api.clone();
        let id = self.template.id;
        cx.spawn(async move |this, cx| {
            let result = api.templates().delete(id).await;
            let _ = this.update(cx, |this, cx| {
                this.deleting = false;
                match result {
                    Ok(_) => {
                        this.stores.toast_success("Template deleted", cx);
                        cx.emit(ItemEvent::Deleted(id));
                    }
                    Err(e) => this.stores.toast_error(&e.message, "Failed to delete", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for TemplateItem {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let dirty = self.is_dirty(cx);
        let tpl = self.template.clone();
        let id = tpl.id;

        let trigger = h_flex()
            .gap_2()
            .items_center()
            .child(
                v_flex()
                    .min_w_0()
                    .flex_1()
                    .gap_0p5()
                    .child(
                        div()
                            .truncate()
                            .font_medium()
                            .child(SharedString::from(logic::file_name(&tpl.file_path))),
                    )
                    .child(
                        div()
                            .truncate()
                            .font_family(theme.mono_font_family.clone())
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(SharedString::from(tpl.file_path.clone())),
                    ),
            )
            .when(tpl.private, |d| d.child(badge("Private", cx)))
            .when(dirty, |d| d.child(badge("Unsaved", cx)));

        let body = self.open.then(|| {
            let busy = self.saving || self.deleting;
            let hint = match self.mode {
                Mode::Edit => "Edit the template source. Use Handlebars like {{API_URL}}.",
                Mode::Preview => "Preview with current env vars applied (as on Run).",
            };
            let lines = self.content(cx).split('\n').count();
            let main = match self.mode {
                Mode::Edit => div()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(theme.border)
                    .overflow_hidden()
                    .child(
                        crate::ui::Editor::new(&self.editor)
                            .h(px(logic::editor_height(lines)))
                            .appearance(false),
                    )
                    .into_any_element(),
                Mode::Preview => match &self.preview {
                    Preview::Err(msg) => div()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(theme.danger.opacity(0.4))
                        .bg(theme.danger.opacity(0.05))
                        .p_3()
                        .text_sm()
                        .text_color(theme.danger)
                        .child(SharedString::from(msg.clone()))
                        .into_any_element(),
                    Preview::Ok(s) if !s.is_empty() => div()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.muted.opacity(0.4))
                        .overflow_hidden()
                        .child(
                            crate::ui::Editor::new(&self.preview_editor)
                                .h(px(logic::editor_height(s.split('\n').count())))
                                .appearance(false),
                        )
                        .into_any_element(),
                    other => {
                        let text = match other {
                            Preview::Ok(s) => logic::preview_text(s).to_string(),
                            _ => "Rendering…".to_string(),
                        };
                        div()
                            .id(("template-preview", id as usize))
                            .max_h(px(320.))
                            .min_h(px(192.))
                            .overflow_y_scroll()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.muted.opacity(0.4))
                            .p_3()
                            .font_family(theme.mono_font_family.clone())
                            .text_xs()
                            .child(SharedString::from(text))
                            .into_any_element()
                    }
                },
            };
            v_flex()
                .gap_3()
                .child(
                    h_flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(hint),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap_3()
                                .child(
                                    Checkbox::new(("template-private", id as usize))
                                        .label("Private")
                                        .tooltip("Private: never shown to AI or agents")
                                        .checked(tpl.private)
                                        .disabled(self.toggling_private || self.deleting)
                                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                            this.set_private(*checked, cx)
                                        })),
                                )
                                .child(
                                    h_flex()
                                        .child(
                                            Button::new(("template-edit", id as usize))
                                                .small()
                                                .outline()
                                                .icon(IconName::Pencil)
                                                .label("Edit")
                                                .selected(self.mode == Mode::Edit)
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.set_mode(Mode::Edit, window, cx)
                                                })),
                                        )
                                        .child(
                                            Button::new(("template-preview-btn", id as usize))
                                                .small()
                                                .outline()
                                                .icon(IconName::Eye)
                                                .label("Preview")
                                                .selected(self.mode == Mode::Preview)
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.set_mode(Mode::Preview, window, cx)
                                                })),
                                        ),
                                ),
                        ),
                )
                .child(main)
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            Button::new(("template-save", id as usize))
                                .primary()
                                .label(if self.saving { "Saving…" } else { "Save" })
                                .disabled(busy || !dirty)
                                .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                        )
                        .child(
                            Button::new(("template-reload", id as usize))
                                .outline()
                                .icon(IconName::RefreshCw)
                                .label(if self.reloading {
                                    "Loading…"
                                } else {
                                    "Reload from file"
                                })
                                .disabled(self.reloading)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.reload_from_file(window, cx)
                                })),
                        )
                        .child(
                            Button::new(("template-delete", id as usize))
                                .danger()
                                .icon(IconName::Trash)
                                .label("Delete")
                                .disabled(self.deleting)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.confirm_delete(window, cx)
                                })),
                        ),
                )
                .into_any_element()
        });

        accordion_item(
            ("template-row", id as usize),
            self.open,
            trigger,
            body,
            cx.listener(|this, _, _, cx| this.set_open(!this.open, cx)),
            cx,
        )
    }
}
