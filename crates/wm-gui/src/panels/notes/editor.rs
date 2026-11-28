//! The note editor dialog (`NoteEditor` of `notes-panel.tsx`): title,
//! content, an optional image (file picker, paste or remove) and a checklist.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, Entity, FocusHandle, Focusable as _, Image, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, WeakEntity, Window, div, px,
};
use wm_api::types::Note;

use super::NotesPanel;
use super::image::{NoteImage, Picked, from_clipboard, pick_file, preview};
use super::model::{Form, MAX_ITEMS, build_input, image_to_base64};
use crate::state::Stores;
use crate::ui::dialogs;
use crate::ui::prelude::*;
use crate::ui::{Textarea, TextareaState, field};

/// What the form will send for the image.
enum ImageEdit {
    /// Keep the stored image (or have none).
    Keep,
    /// Remove it.
    Remove,
    /// Replace it with these bytes.
    New { base64: String, image: Arc<Image> },
}

struct ItemRow {
    key: u64,
    text: Entity<InputState>,
    done: bool,
}

pub struct NoteEditor {
    stores: Stores,
    app_id: i64,
    note: Option<Note>,
    panel: WeakEntity<NotesPanel>,
    title: Entity<InputState>,
    content: Entity<TextareaState>,
    items: Vec<ItemRow>,
    next_key: u64,
    image: ImageEdit,
    stored_image: Option<Entity<NoteImage>>,
    reading: bool,
    saving: bool,
    error: String,
    focus: FocusHandle,
}

/// Opens the dialog for a new note (`None`) or an existing one.
pub fn open(
    stores: &Stores,
    app_id: i64,
    note: Option<Note>,
    panel: WeakEntity<NotesPanel>,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    let heading = if note.is_some() {
        "Edit note"
    } else {
        "New note"
    };
    let view = cx.new(|cx| NoteEditor::new(stores.clone(), app_id, note, panel, window, cx));
    let focus = view.read(cx).focus.clone();
    dialogs::open_view_dialog(
        window,
        cx,
        Some(heading.into()),
        px(576.),
        view,
        Some(focus),
    );
}

impl NoteEditor {
    fn new(
        stores: Stores,
        app_id: i64,
        note: Option<Note>,
        panel: WeakEntity<NotesPanel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let title = text_input(
            window,
            cx,
            "Give this note a title",
            note.as_ref().map(|n| n.title.as_str()).unwrap_or(""),
        );
        let initial = note.as_ref().map(|n| n.content.clone()).unwrap_or_default();
        let content = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Ideas, context, links…")
                .rows(5)
                .default_value(initial)
        });
        let focus = title.read(cx).focus_handle(cx);
        cx.subscribe_in(
            &title,
            window,
            |this, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::PressEnter { .. } => this.save(window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            },
        )
        .detach();
        let mut this = Self {
            stored_image: None,
            image: ImageEdit::Keep,
            items: Vec::new(),
            next_key: 0,
            reading: false,
            saving: false,
            error: String::new(),
            focus,
            stores,
            app_id,
            panel,
            title,
            content,
            note: None,
        };
        if let Some(n) = &note {
            for item in &n.items {
                this.push_item(&item.text, item.done, window, cx);
            }
            if !n.image_path.is_empty() {
                let api = this.stores.api.clone();
                let (app, id, t) = (n.app_id, n.id, n.title.clone());
                this.stored_image = Some(cx.new(|cx| NoteImage::new(api, app, id, &t, cx)));
            }
        }
        this.note = note;
        this
    }

    fn push_item(&mut self, text: &str, done: bool, window: &mut Window, cx: &mut Context<Self>) {
        let input = text_input(window, cx, "", text);
        let key = self.next_key;
        self.next_key += 1;
        self.items.push(ItemRow {
            key,
            text: input,
            done,
        });
    }

    fn has_image(&self) -> bool {
        match self.image {
            ImageEdit::Keep => self.note.as_ref().is_some_and(|n| !n.image_path.is_empty()),
            ImageEdit::Remove => false,
            ImageEdit::New { .. } => true,
        }
    }

    fn busy(&self) -> bool {
        self.saving || self.reading
    }

    /// Takes a picked or pasted image, or shows why it was refused.
    pub fn set_image(&mut self, picked: Result<Picked, String>, cx: &mut Context<Self>) {
        match picked.and_then(|p| image_to_base64(&p.bytes).map(|b| (b, p.image))) {
            Ok((base64, image)) => {
                self.error.clear();
                self.image = ImageEdit::New { base64, image };
            }
            Err(e) => self.error = e,
        }
        cx.notify();
    }

    fn choose_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.error.clear();
        self.reading = true;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let picked = pick_file(cx).await;
            let _ = this.update(cx, |this, cx| {
                this.reading = false;
                match picked {
                    Ok(Some(p)) => this.set_image(Ok(p), cx),
                    Ok(None) => cx.notify(),
                    Err(e) => this.set_image(Err(e), cx),
                }
            });
        })
        .detach();
    }

    fn paste_image(&mut self, cx: &mut Context<Self>) {
        match cx.read_from_clipboard().as_ref().and_then(from_clipboard) {
            Some(result) => self.set_image(result, cx),
            None => {
                self.error = "The clipboard has no image.".into();
                cx.notify();
            }
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let items: Vec<(String, bool)> = self
            .items
            .iter()
            .map(|r| (input_value(&r.text, cx), r.done))
            .collect();
        let title = input_value(&self.title, cx);
        let content = self.content.read(cx).value().to_string();
        let image_data = match &self.image {
            ImageEdit::Keep => None,
            ImageEdit::Remove => Some(String::new()),
            ImageEdit::New { base64, .. } => Some(base64.clone()),
        };
        let body = match build_input(Form {
            title: &title,
            content: &content,
            items: &items,
            image_data,
        }) {
            Ok(b) => b,
            Err(e) => {
                self.error = e;
                cx.notify();
                return;
            }
        };
        self.saving = true;
        self.error.clear();
        cx.notify();
        let api = self.stores.api.clone();
        let (app_id, id) = (self.app_id, self.note.as_ref().map_or(0, |n| n.id));
        cx.spawn_in(window, async move |this, cx| {
            let result = api.notes().save(app_id, id, &body).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match result {
                    Ok(note) => {
                        let _ = this.panel.update(cx, |panel, cx| panel.saved(note, cx));
                        this.stores.toast_success("Note saved", cx);
                        dialogs::close(window, cx);
                    }
                    Err(e) => this.error = e.message,
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for NoteEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let busy = self.busy();
        let view = cx.entity().downgrade();

        let mut rows = v_flex().gap_2();
        for (index, row) in self.items.iter().enumerate() {
            let key = row.key;
            rows = rows.child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Checkbox::new(("item-done", key as usize))
                            .checked(row.done)
                            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                if let Some(r) = this.items.iter_mut().find(|r| r.key == key) {
                                    r.done = *checked;
                                }
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1().min_w_0().child(Input::new(&row.text)))
                    .child(
                        Button::new(("item-remove", key as usize))
                            .ghost()
                            .small()
                            .icon(IconName::X)
                            .tooltip(SharedString::from(format!("Remove item {}", index + 1)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.items.retain(|r| r.key != key);
                                cx.notify();
                            })),
                    ),
            );
        }

        let image_block = {
            let mut col = v_flex().gap_2().child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("choose-image")
                            .small()
                            .outline()
                            .icon(IconName::ImageUp)
                            .label(if self.reading {
                                "Reading image…"
                            } else {
                                "Choose image…"
                            })
                            .disabled(busy)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.choose_image(window, cx)),
                            ),
                    )
                    .child(
                        Button::new("paste-image")
                            .small()
                            .outline()
                            .icon(IconName::ClipboardPaste)
                            .label("Paste image")
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| this.paste_image(cx))),
                    ),
            );
            col = col.child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("PNG, JPEG or GIF, up to 5 MB. A copy is saved with the app. You can also paste an image into the content."),
            );
            if self.has_image() {
                let shown = match &self.image {
                    ImageEdit::New { image, .. } => {
                        Some(preview(image.clone(), "Selected attachment"))
                    }
                    _ => self.stored_image.clone().map(|v| v.into_any_element()),
                };
                if let Some(shown) = shown {
                    col = col.child(shown);
                }
                col = col.child(
                    div().child(
                        Button::new("remove-image")
                            .small()
                            .outline()
                            .icon(IconName::X)
                            .label("Remove image")
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.image = ImageEdit::Remove;
                                cx.notify();
                            })),
                    ),
                );
            }
            col
        };

        let can_save = !busy && !input_value(&self.title, cx).trim().is_empty();
        let _ = window;
        v_flex()
            .gap_4()
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child("Add text, an image, a checklist, or a mix of all three. The content supports markdown."),
            )
            .child(
                v_flex()
                    .id("note-editor-body")
                    .gap_4()
                    .max_h(px(520.))
                    .overflow_y_scroll()
                    .child(field("Title", Input::new(&self.title)))
                    .child(field(
                        "Content",
                        Textarea::new(&self.content).h(px(120.)).on_paste(
                            move |item, _window, cx| match from_clipboard(item) {
                                Some(result) => {
                                    let _ = view.update(cx, |this, cx| this.set_image(result, cx));
                                    true
                                }
                                None => false,
                            },
                        ),
                    ))
                    .child(field("Image (optional)", image_block))
                    .child(field(
                        "Checklist (optional)",
                        v_flex().gap_2().child(rows).child(
                            div().child(
                                Button::new("add-item")
                                    .small()
                                    .outline()
                                    .icon(IconName::Plus)
                                    .label("Add item")
                                    .disabled(self.items.len() >= MAX_ITEMS)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.push_item("", false, window, cx);
                                        cx.notify();
                                    })),
                            ),
                        ),
                    )),
            )
            .when(!self.error.is_empty(), |d| {
                d.child(
                    div()
                        .text_sm()
                        .text_color(theme.danger)
                        .child(SharedString::from(self.error.clone())),
                )
            })
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("cancel")
                            .outline()
                            .label("Cancel")
                            .disabled(busy)
                            .on_click(|_, window, cx| dialogs::close(window, cx)),
                    )
                    .child(
                        Button::new("save")
                            .primary()
                            .label(if self.saving {
                                "Saving…"
                            } else if self.reading {
                                "Reading image…"
                            } else {
                                "Save note"
                            })
                            .disabled(!can_save)
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
            )
    }
}
