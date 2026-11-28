//! Notes panel (`notes-panel.tsx`): the app's notes as cards with markdown
//! text, an optional image and a checklist; an editor dialog; delete.
//!
//! Files: `model.rs` (pure decisions), `markdown.rs` (pulldown-cmark to
//! elements), `image.rs` (attachments, picker, paste), `editor.rs` (dialog).

mod editor;
mod image;
mod markdown;
mod model;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyView, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div, px,
};
use wm_api::types::Note;

use super::{PanelCtx, PanelDef, Placement};
use crate::route::AppTab;
use crate::state::AppStoreEvent;
use crate::ui::prelude::*;
use image::NoteImage;

pub static PANEL: PanelDef = PanelDef {
    id: "notes",
    title: "Notes",
    icon: IconName::Notebook,
    placement: Placement::AppTab(AppTab::Notes),
    build,
};

fn build(ctx: &PanelCtx, _window: &mut Window, cx: &mut App) -> AnyView {
    let ctx = ctx.clone();
    cx.new(|cx| NotesPanel::new(ctx, cx)).into()
}

/// A note's image view, kept while the note's image file name stays.
struct Attachment {
    key: String,
    view: Entity<NoteImage>,
}

pub struct NotesPanel {
    ctx: PanelCtx,
    notes: Vec<Note>,
    loading: bool,
    error: String,
    busy: bool,
    attachments: std::collections::HashMap<i64, Attachment>,
    /// Bumped by each fetch so an older answer cannot overwrite a newer one.
    generation: u64,
    _subs: Vec<Subscription>,
}

impl NotesPanel {
    fn new(ctx: PanelCtx, cx: &mut Context<Self>) -> Self {
        let subs = vec![
            cx.subscribe(&ctx.stores.apps, |this, _, ev: &AppStoreEvent, cx| {
                if let AppStoreEvent::AppDataChanged { entity } = ev
                    && entity == "note"
                {
                    this.reload(cx);
                }
            }),
        ];
        let mut this = Self {
            ctx,
            notes: Vec::new(),
            loading: true,
            error: String::new(),
            busy: false,
            attachments: Default::default(),
            generation: 0,
            _subs: subs,
        };
        this.reload(cx);
        this
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        let api = self.ctx.stores.api.clone();
        let app_id = self.ctx.app_id();
        cx.spawn(async move |this, cx| {
            let result = api.notes().list(app_id).await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.loading = false;
                match result {
                    Ok(list) => {
                        this.notes = list;
                        this.error.clear();
                    }
                    Err(e) => this.error = e.message,
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A saved note replaces its row and goes to the top.
    pub fn saved(&mut self, note: Note, cx: &mut Context<Self>) {
        model::upsert(&mut self.notes, note);
        cx.notify();
    }

    fn attachment(&mut self, note: &Note, cx: &mut Context<Self>) -> Option<Entity<NoteImage>> {
        if note.image_path.is_empty() {
            self.attachments.remove(&note.id);
            return None;
        }
        let stale = self
            .attachments
            .get(&note.id)
            .is_none_or(|a| a.key != note.image_path);
        if stale {
            let api = self.ctx.stores.api.clone();
            let (app, id, title) = (note.app_id, note.id, note.title.clone());
            let view = cx.new(|cx| NoteImage::new(api, app, id, &title, cx));
            self.attachments.insert(
                note.id,
                Attachment {
                    key: note.image_path.clone(),
                    view,
                },
            );
        }
        self.attachments.get(&note.id).map(|a| a.view.clone())
    }

    fn toggle(&mut self, note: &Note, index: usize, done: bool, cx: &mut Context<Self>) {
        self.busy = true;
        cx.notify();
        let api = self.ctx.stores.api.clone();
        let app_id = self.ctx.app_id();
        let body = wm_api::types::NoteSaveInput {
            title: note.title.clone(),
            content: note.content.clone(),
            items: model::toggled(&note.items, index, done),
            image_data: None,
        };
        let id = note.id;
        cx.spawn(async move |this, cx| {
            let result = api.notes().save(app_id, id, &body).await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(n) => model::upsert(&mut this.notes, n),
                    Err(e) => this
                        .ctx
                        .stores
                        .toast_error(&e.message, "Failed to save", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn confirm_delete(&mut self, note: Note, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        let api = self.ctx.stores.api.clone();
        let stores = self.ctx.stores.clone();
        let app_id = self.ctx.app_id();
        confirm(
            window,
            cx,
            "Delete note?",
            format!(
                "“{}” and its saved image will be permanently deleted.",
                note.title
            ),
            "Delete note",
            true,
            move |_, cx| {
                let (this, api, stores) = (this.clone(), api.clone(), stores.clone());
                let _ = this.update(cx, |t, cx| {
                    t.busy = true;
                    cx.notify();
                });
                let id = note.id;
                cx.spawn(async move |cx| {
                    let result = api.notes().delete(app_id, id).await;
                    let _ = this.update(cx, |t, cx| {
                        t.busy = false;
                        if result.is_ok() {
                            t.notes.retain(|n| n.id != id);
                            t.attachments.remove(&id);
                        }
                        cx.notify();
                    });
                    cx.update(|cx| match result {
                        Ok(_) => stores.toast_success("Note deleted", cx),
                        Err(e) => stores.toast_error(&e.message, "Failed to delete", cx),
                    });
                })
                .detach();
            },
        );
    }

    fn open_editor(&mut self, note: Option<Note>, window: &mut Window, cx: &mut Context<Self>) {
        editor::open(
            &self.ctx.stores,
            self.ctx.app_id(),
            note,
            cx.entity().downgrade(),
            window,
            cx,
        );
    }

    fn card(
        &mut self,
        note: &Note,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let theme = cx.theme().clone();
        let busy = self.busy;
        let id = note.id as usize;
        let attachment = self.attachment(note, cx);
        let blocks = (!note.content.is_empty()).then(|| markdown::parse(&note.content));
        let _ = window;

        let mut body = v_flex().gap_3().px_4().min_w_0();
        if let Some(blocks) = &blocks {
            body = body.child(markdown::render(blocks, &format!("note-{id}"), cx));
        }
        if !note.items.is_empty() {
            let mut list = v_flex().gap_2();
            for (index, item) in note.items.iter().enumerate() {
                let n = note.clone();
                list = list.child(
                    h_flex()
                        .gap_3()
                        .items_start()
                        .child(
                            Checkbox::new(("note-item", id * 1000 + index))
                                .checked(item.done)
                                .disabled(busy)
                                .on_click(cx.listener(move |this, done: &bool, _, cx| {
                                    this.toggle(&n, index, *done, cx);
                                })),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .when(item.done, |d| {
                                    d.text_color(theme.muted_foreground).line_through()
                                })
                                .child(SharedString::from(item.text.clone())),
                        ),
                );
            }
            body = body.child(list);
        }

        let edit = note.clone();
        let delete = note.clone();
        v_flex()
            .id(("note", id))
            .min_w(px(256.))
            .flex_1()
            .flex_basis(px(288.))
            .gap_3()
            .py_3()
            .rounded(px(10.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .overflow_hidden()
            .when_some(attachment, |d, a| d.child(div().px_4().child(a)))
            .child(
                div()
                    .px_4()
                    .font_medium()
                    .child(SharedString::from(note.title.clone())),
            )
            .when(blocks.is_some() || !note.items.is_empty(), |d| {
                d.child(body)
            })
            .child(
                h_flex()
                    .px_4()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(SharedString::from(model::footer(note))),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Button::new(("note-edit", id))
                                    .ghost()
                                    .small()
                                    .icon(IconName::Pencil)
                                    .tooltip(SharedString::from(format!("Edit {}", note.title)))
                                    .disabled(busy)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_editor(Some(edit.clone()), window, cx)
                                    })),
                            )
                            .child(
                                Button::new(("note-delete", id))
                                    .ghost()
                                    .small()
                                    .icon(IconName::Trash)
                                    .tooltip(SharedString::from(format!("Delete {}", note.title)))
                                    .disabled(busy)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.confirm_delete(delete.clone(), window, cx)
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }
}

impl Render for NotesPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let notes = self.notes.clone();
        let mut cards = Vec::new();
        for n in &notes {
            cards.push(self.card(n, window, cx));
        }
        v_flex()
            .gap_4()
            .pb_4()
            .child(
                h_flex().justify_end().child(
                    Button::new("add-note")
                        .primary()
                        .small()
                        .icon(IconName::Plus)
                        .label("Add note")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.open_editor(None, window, cx)),
                        ),
                ),
            )
            .when(!self.error.is_empty(), |d| {
                d.child(
                    h_flex()
                        .gap_3()
                        .items_center()
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme.danger)
                                .child(SharedString::from(self.error.clone())),
                        )
                        .child(
                            Button::new("retry-notes")
                                .outline()
                                .small()
                                .label("Retry")
                                .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                        ),
                )
            })
            .when(self.loading, |d| {
                d.child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child("Loading notes…"),
                )
            })
            .when(
                !self.loading && self.error.is_empty() && self.notes.is_empty(),
                |d| {
                    d.child(empty_state(
                        Some(IconName::StickyNote),
                        "No notes yet",
                        Some("Add a note to keep ideas, screenshots and checklists with this app."),
                        [],
                    ))
                },
            )
            .child(h_flex().flex_wrap().items_start().gap_4().children(cards))
    }
}

#[cfg(test)]
mod tests;
