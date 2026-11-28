//! Workspace export and import dialogs (`workspace-transfer-dialogs.tsx`).
//!
//! Export asks how to treat secrets, then writes the bundle through a save
//! dialog. Import reads a bundle file, previews what would be created (a dry
//! run of `workspaces.import` after every change) and creates the workspace.

mod logic;

use std::collections::{BTreeMap, BTreeSet};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    px,
};
use wm_api::types::{Workspace, WorkspaceBundle, WorkspaceExportOptions, WorkspaceImportResult};

use crate::state::Stores;
use crate::ui::dialogs;
use crate::ui::prelude::*;
use crate::ui::{Radio, field};
pub use logic::*;

// ------------------------------------------------------------------ export

/// Opens the export dialog for a workspace.
pub fn open_export(ws: Workspace, stores: &Stores, window: &mut Window, cx: &mut gpui::App) {
    let view = cx.new(|_| ExportDialog {
        stores: stores.clone(),
        workspace: ws,
        secrets: SECRET_CHOICES[0].value,
        busy: false,
    });
    dialogs::open_view_dialog(
        window,
        cx,
        Some("Export workspace".into()),
        px(512.),
        view,
        None,
    );
}

pub struct ExportDialog {
    stores: Stores,
    workspace: Workspace,
    secrets: &'static str,
    busy: bool,
}

impl ExportDialog {
    fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        cx.notify();
        let stores = self.stores.clone();
        let id = self.workspace.id;
        let options = WorkspaceExportOptions {
            secrets: self.secrets.to_string(),
        };
        cx.spawn_in(window, async move |this, cx| {
            let result = crate::api::export_workspace_to_file(&stores.api, cx, id, &options).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    // The user backed out of the save dialog: stay open.
                    Ok(r) if r.cancelled => {}
                    Ok(r) => {
                        dialogs::close(window, cx);
                        this.stores.toast_success(export_message(&r), cx);
                    }
                    Err(e) => this.stores.toast_error(&e.message, "Export failed", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for ExportDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut choices = v_flex().gap_2();
        for choice in &SECRET_CHOICES {
            let value = choice.value;
            choices = choices.child(
                h_flex()
                    .id(SharedString::from(format!("secrets-{value}")))
                    .gap_2()
                    .items_start()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.secrets = value;
                        cx.notify();
                    }))
                    .child(
                        div().mt_0p5().child(
                            Radio::new(SharedString::from(format!("secrets-radio-{value}")))
                                .checked(self.secrets == value)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.secrets = value;
                                    cx.notify();
                                })),
                        ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_sm().font_medium().child(choice.label))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(choice.hint),
                            ),
                    ),
            );
        }
        v_flex()
            .gap_4()
            .child(div().text_sm().text_color(theme.muted_foreground).child(format!(
                "Writes “{}” with its apps, config sets, env vars, templates and command lists to a JSON file. App folders are stored relative to the folder they share.",
                self.workspace.name
            )))
            .child(field("Secrets", choices))
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("export-cancel")
                            .outline()
                            .label("Cancel")
                            .on_click(|_, window, cx| dialogs::close(window, cx)),
                    )
                    .child(
                        Button::new("export-go")
                            .primary()
                            .label(if self.busy { "Exporting…" } else { "Export…" })
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, window, cx| this.export(window, cx))),
                    ),
            )
    }
}

// ------------------------------------------------------------------ import

/// Opens the import dialog.
pub fn open_import(stores: &Stores, window: &mut Window, cx: &mut gpui::App) {
    let view = cx.new(|cx| ImportDialog::new(stores.clone(), window, cx));
    // Development hook: `WM_GUI_IMPORT_FILE=<bundle.json>` opens the dialog
    // with that bundle loaded (the native file picker cannot be scripted).
    if let Some(path) = std::env::var_os("WM_GUI_IMPORT_FILE")
        && let Ok(r) = crate::api::read_bundle(std::path::Path::new(&path))
        && let Some(bundle) = r.bundle
    {
        view.update(cx, |d, cx| d.load(r.path, bundle, window, cx));
    }
    dialogs::open_view_dialog(
        window,
        cx,
        Some("Import workspace".into()),
        px(672.),
        view,
        None,
    );
}

/// The folder input of one app of the preview.
struct AppFolder {
    input: Entity<InputState>,
    /// What the input was last set to by the dialog itself (a preview), so a
    /// change event can tell a typed edit from our own.
    shown: String,
}

pub struct ImportDialog {
    stores: Stores,
    file_name: String,
    bundle: Option<WorkspaceBundle>,
    name: Entity<InputState>,
    base: Entity<InputState>,
    /// Folders the user typed or picked, by app key.
    folders: BTreeMap<String, String>,
    app_inputs: BTreeMap<String, AppFolder>,
    preview: Option<WorkspaceImportResult>,
    preview_error: String,
    /// Increases with every preview request; stale answers are dropped.
    generation: u64,
    busy: bool,
    /// Inputs being filled by the dialog: their change events are not edits.
    _subs: Vec<Subscription>,
}

impl ImportDialog {
    fn new(stores: Stores, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = text_input(window, cx, "", "");
        let base = text_input(window, cx, "Folder the apps live under", "");
        let subs = vec![
            cx.subscribe_in(&name, window, |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.refresh_preview(window, cx);
                }
            }),
            cx.subscribe_in(&base, window, |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.refresh_preview(window, cx);
                }
            }),
        ];
        Self {
            stores,
            file_name: String::new(),
            bundle: None,
            name,
            base,
            folders: BTreeMap::new(),
            app_inputs: BTreeMap::new(),
            preview: None,
            preview_error: String::new(),
            generation: 0,
            busy: false,
            _subs: subs,
        }
    }

    fn choose_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let result = crate::api::open_bundle_file(cx).await;
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(r) => {
                        if let (false, Some(bundle)) = (r.cancelled, r.bundle) {
                            this.load(r.path, bundle, window, cx);
                        }
                    }
                    Err(e) => this
                        .stores
                        .toast_error(&e.message, "Could not read the file", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Starts over with a bundle: its name, no base folder, a fresh preview.
    pub fn load(
        &mut self,
        path: String,
        bundle: WorkspaceBundle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.file_name = path;
        self.folders.clear();
        self.app_inputs.clear();
        self.preview = None;
        self.preview_error.clear();
        let bundle_name = bundle.workspace.name.clone();
        self.bundle = Some(bundle);
        self.name
            .update(cx, |i, cx| i.set_value(bundle_name, window, cx));
        self.base.update(cx, |i, cx| i.set_value("", window, cx));
        self.refresh_preview(window, cx);
        cx.notify();
    }

    /// Picks a folder and hands it to `on_pick`.
    fn browse(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        start_dir: String,
        on_pick: impl FnOnce(&mut Self, String, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let stores = self.stores.clone();
        cx.spawn_in(window, async move |this, cx| {
            let picked = stores.api.fs().pick_folder(cx, Some(&start_dir)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                match picked {
                    Ok(p) if !p.cancelled && !p.path.is_empty() => {
                        on_pick(this, p.path, window, cx)
                    }
                    Ok(_) => {}
                    Err(e) => this
                        .stores
                        .toast_error(&e.message, "Could not open the picker", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks the daemon what an import with the current choices would create.
    fn refresh_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bundle) = self.bundle.clone() else {
            return;
        };
        self.generation += 1;
        let generation = self.generation;
        let options = import_options(
            &input_value(&self.name, cx),
            input_value(&self.base, cx).trim(),
            &self.folders,
            true,
        );
        let api = self.stores.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = api.workspaces().import(&bundle, &options).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.generation != generation {
                    return;
                }
                match result {
                    Ok(p) => {
                        this.preview_error.clear();
                        this.apply_preview(&p, window, cx);
                        this.preview = Some(p);
                    }
                    Err(e) => {
                        this.preview = None;
                        this.preview_error = if e.message.is_empty() {
                            "Invalid bundle".into()
                        } else {
                            e.message
                        };
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Creates the folder inputs of new apps and moves the ones the user has
    /// not edited to the previewed folder.
    fn apply_preview(
        &mut self,
        preview: &WorkspaceImportResult,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let edited: BTreeSet<String> = self.folders.keys().cloned().collect();
        for app in &preview.apps {
            match self.app_inputs.get_mut(&app.key) {
                Some(slot) => {
                    if !edited.contains(&app.key) && slot.shown != app.folder {
                        slot.shown = app.folder.clone();
                        slot.input
                            .update(cx, |i, cx| i.set_value(app.folder.clone(), window, cx));
                    }
                }
                None => {
                    let input = text_input(window, cx, "", &app.folder);
                    let key = app.key.clone();
                    let sub = cx.subscribe_in(
                        &input,
                        window,
                        move |this, state, ev: &InputEvent, window, cx| {
                            if !matches!(ev, InputEvent::Change) {
                                return;
                            }
                            let text = state.read(cx).value().to_string();
                            let Some(slot) = this.app_inputs.get(&key) else {
                                return;
                            };
                            if text == slot.shown {
                                return;
                            }
                            this.folders.insert(key.clone(), text);
                            this.refresh_preview(window, cx);
                        },
                    );
                    self._subs.push(sub);
                    self.app_inputs.insert(
                        app.key.clone(),
                        AppFolder {
                            input,
                            shown: app.folder.clone(),
                        },
                    );
                }
            }
        }
    }

    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bundle) = self.bundle.clone() else {
            return;
        };
        self.busy = true;
        cx.notify();
        let options = import_options(
            &input_value(&self.name, cx),
            input_value(&self.base, cx).trim(),
            &self.folders,
            false,
        );
        let stores = self.stores.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = stores.api.workspaces().import(&bundle, &options).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(r) => {
                        this.stores.reload_lists(cx);
                        dialogs::close(window, cx);
                        this.stores.toast_success(import_message(&r), cx);
                    }
                    Err(e) => this.stores.toast_error(&e.message, "Import failed", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for ImportDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let has_bundle = self.bundle.is_some();
        let name_text = input_value(&self.name, cx);
        let source_root = self
            .bundle
            .as_ref()
            .map(|b| b.source_root.clone())
            .unwrap_or_default();

        let mut body = v_flex()
            .gap_4()
            .child(div().text_sm().text_color(theme.muted_foreground).child(
                "Creates a new workspace from an exported bundle. Nothing existing is changed.",
            ))
            .child(field(
                "Bundle file",
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Button::new("import-choose")
                            .outline()
                            .label(if has_bundle {
                                "Choose another…"
                            } else {
                                "Choose file…"
                            })
                            .on_click(
                                cx.listener(|this, _, window, cx| this.choose_file(window, cx)),
                            ),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(SharedString::from(self.file_name.clone())),
                    ),
            ));

        if has_bundle {
            let browse_start = {
                let base = input_value(&self.base, cx);
                if base.is_empty() {
                    source_root.clone()
                } else {
                    base
                }
            };
            body = body
                .child(field("Workspace name", Input::new(&self.name)))
                .child(field(
                    "Base folder",
                    v_flex()
                        .gap_1p5()
                        .child(
                            h_flex()
                                .gap_2()
                                .child(div().flex_1().child(Input::new(&self.base)))
                                .child(
                                    Button::new("import-base-browse")
                                        .outline()
                                        .label("Browse…")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.browse(
                                                window,
                                                cx,
                                                browse_start.clone(),
                                                |this, path, window, cx| {
                                                    this.base.update(cx, |i, cx| {
                                                        i.set_value(path, window, cx)
                                                    });
                                                },
                                            )
                                        })),
                                ),
                        )
                        .child(div().text_xs().text_color(theme.muted_foreground).child(
                            "App folders are placed under it. Leave empty to keep the original location.",
                        )),
                ));
            if !self.preview_error.is_empty() {
                body = body.child(
                    div()
                        .text_sm()
                        .text_color(theme.danger)
                        .child(SharedString::from(self.preview_error.clone())),
                );
            }
            if let Some(preview) = self.preview.clone() {
                let mut list = v_flex()
                    .id("import-apps")
                    .max_h(px(256.))
                    .overflow_y_scroll()
                    .gap_2();
                for app in &preview.apps {
                    let key = app.key.clone();
                    let current = self
                        .folders
                        .get(&app.key)
                        .cloned()
                        .unwrap_or_else(|| app.folder.clone());
                    let input = self.app_inputs.get(&app.key).map(|s| s.input.clone());
                    list = list.child(
                        v_flex()
                            .gap_1()
                            .p_2()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(theme.border)
                            .text_sm()
                            .child(
                                h_flex()
                                    .items_baseline()
                                    .justify_between()
                                    .gap_2()
                                    .child(div().font_medium().child(SharedString::from(app.name.clone())))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(app_summary(app)),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .when_some(input, |d, input| {
                                        d.child(div().flex_1().child(Input::new(&input)))
                                    })
                                    .child(
                                        Button::new(SharedString::from(format!("browse-{key}")))
                                            .outline()
                                            .label("Browse…")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let key = key.clone();
                                                this.browse(
                                                    window,
                                                    cx,
                                                    current.clone(),
                                                    move |this, path, window, cx| {
                                                        this.folders.insert(key.clone(), path.clone());
                                                        if let Some(slot) = this.app_inputs.get(&key) {
                                                            slot.input.update(cx, |i, cx| {
                                                                i.set_value(path, window, cx)
                                                            });
                                                        }
                                                        this.refresh_preview(window, cx);
                                                    },
                                                )
                                            })),
                                    ),
                            )
                            .when(app.folder_missing, |d| {
                                d.child(div().text_xs().text_color(theme.warning).child(
                                    "This folder does not exist yet. The app is still imported; point it at the right folder later.",
                                ))
                            }),
                    );
                }
                body = body.child(
                    v_flex()
                        .gap_2()
                        .child(div().text_sm().font_medium().child("Apps to create"))
                        .child(list)
                        .when_some(
                            empty_values_note(empty_values(Some(&preview))),
                            |d, note| {
                                d.child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(note),
                                )
                            },
                        ),
                );
            }
        }

        let ok = can_import(self.busy, has_bundle, self.preview.is_some(), &name_text);
        body.child(
            h_flex()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("import-cancel")
                        .outline()
                        .label("Cancel")
                        .on_click(|_, window, cx| dialogs::close(window, cx)),
                )
                .child(
                    Button::new("import-go")
                        .primary()
                        .label(if self.busy { "Importing…" } else { "Import" })
                        .disabled(!ok)
                        .on_click(cx.listener(|this, _, window, cx| this.import(window, cx))),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::sync::{Arc, Mutex};

    type Calls = Arc<Mutex<Vec<(String, Value)>>>;

    fn stores(cx: &mut gpui::TestAppContext) -> (Stores, Calls, tempfile::TempDir) {
        let calls: Calls = Default::default();
        let c = calls.clone();
        let link = crate::Link::fake(move |m, p| {
            c.lock().unwrap().push((m.to_string(), p.clone()));
            Ok(match m {
                "workspaces.import" => {
                    let o = &p["options"];
                    let folder = o["folders"]["web"].as_str().unwrap_or("D:\\base\\web");
                    json!({
                        "workspace_id": if o["dry_run"] == true { 0 } else { 7 },
                        "name": o["name"],
                        "dry_run": o["dry_run"],
                        "apps": [{"key": "web", "name": "Web", "folder": folder,
                                  "folder_missing": true, "config_sets": 1, "env_vars": 2,
                                  "templates": 0, "commands": 1, "empty_env_vars": 2}],
                    })
                }
                "workspaces.list" => json!([]),
                _ => json!({}),
            })
        });
        let dir = tempfile::tempdir().unwrap();
        let local = crate::local::LocalStore::load(dir.path());
        let stores = cx.update(|cx| {
            gpui_component::init(cx);
            Stores::new(link, local, cx)
        });
        (stores, calls, dir)
    }

    fn imports(calls: &Calls) -> Vec<Value> {
        calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, _)| m == "workspaces.import")
            .map(|(_, p)| p["options"].clone())
            .collect()
    }

    fn demo_bundle() -> WorkspaceBundle {
        let mut bundle = WorkspaceBundle::default();
        bundle.workspace.name = "Demo".into();
        bundle
    }

    #[gpui::test]
    async fn import_previews_then_creates_with_edited_folders(cx: &mut gpui::TestAppContext) {
        let (stores, calls, _dir) = stores(cx);
        // Closing the dialog needs the window's `Root`.
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let s = slot.clone();
        let (_root, vcx) = cx.add_window_view(|window, cx| {
            let d = cx.new(|cx| ImportDialog::new(stores, window, cx));
            *s.borrow_mut() = Some(d.clone());
            gpui_component::Root::new(d, window, cx)
        });
        let dialog: Entity<ImportDialog> = slot.borrow().clone().unwrap();
        vcx.update(|window, cx| {
            dialog.update(cx, |d, cx| {
                d.load("demo.json".into(), demo_bundle(), window, cx)
            });
        });
        vcx.run_until_parked();

        let first = imports(&calls);
        assert!(!first.is_empty());
        assert_eq!(first[0]["dry_run"], true);
        assert_eq!(first[0]["name"], "Demo");
        vcx.update(|_, cx| {
            let d = dialog.read(cx);
            let p = d.preview.as_ref().expect("preview");
            assert_eq!(p.apps[0].folder, "D:\\base\\web");
            assert_eq!(empty_values(Some(p)), 2);
            assert!(can_import(false, true, true, "Demo"));
        });

        // Typing a folder is an edit: it is sent with the next preview.
        vcx.update(|window, cx| {
            let input = dialog.read(cx).app_inputs["web"].input.clone();
            input.update(cx, |i, cx| {
                i.set_value("E:\\mine", window, cx);
                // What typing does; `set_value` alone may not announce itself.
                cx.emit(InputEvent::Change);
            });
        });
        vcx.run_until_parked();
        let last = imports(&calls).pop().unwrap();
        assert_eq!(last["folders"]["web"], "E:\\mine");

        vcx.update(|window, cx| dialog.update(cx, |d, cx| d.import(window, cx)));
        vcx.run_until_parked();
        let done = imports(&calls).pop().unwrap();
        assert_eq!(done["dry_run"], false);
        assert_eq!(done["folders"]["web"], "E:\\mine");
        assert!(
            calls
                .lock()
                .unwrap()
                .iter()
                .any(|(m, _)| m == "workspaces.list"),
            "the lists reload after an import"
        );
    }

    #[gpui::test]
    async fn a_failing_preview_shows_the_message_and_blocks_import(cx: &mut gpui::TestAppContext) {
        let link = crate::Link::fake(|_, _| anyhow::bail!("unsupported bundle version"));
        let dir = tempfile::tempdir().unwrap();
        let local = crate::local::LocalStore::load(dir.path());
        let stores = cx.update(|cx| {
            gpui_component::init(cx);
            Stores::new(link, local, cx)
        });
        let (dialog, vcx) = cx.add_window_view(|window, cx| ImportDialog::new(stores, window, cx));
        vcx.update(|window, cx| {
            dialog.update(cx, |d, cx| {
                d.load("x.json".into(), demo_bundle(), window, cx)
            });
        });
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let d = dialog.read(cx);
            assert!(d.preview.is_none());
            assert!(d.preview_error.contains("unsupported bundle version"));
        });
    }
}
