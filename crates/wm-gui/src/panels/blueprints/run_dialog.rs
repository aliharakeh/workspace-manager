//! "New app from blueprint" (`new-app-from-blueprint-dialog.tsx`): choose a
//! blueprint, name the app and its folder, preview the commands, then run
//! them in a live terminal. A failed command pauses the run (skip or stop);
//! keystrokes go to the running command; a failed run can be registered as an
//! app anyway.

use std::cell::Cell;
use std::rc::Rc;

use base64::Engine as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, Entity, FocusHandle, Focusable as _, IntoElement, ParentElement as _,
    Render, SharedString, Styled as _, Subscription, Window, div, px,
};
use wm_api::types::{self as t, Blueprint, BlueprintLogEvent};

use super::draft;
use crate::panels::SettingsTab;
use crate::route::AppTab;
use crate::state::{ShellRequest, Stores};
use crate::terminal_view::{TerminalEvent, TerminalInput, TerminalView};
use crate::ui::dialogs;
use crate::ui::prelude::*;
use crate::ui::{WindowExt as _, field, theme};

/// One entry of the blueprint select.
#[derive(Clone)]
struct Item {
    id: i64,
    name: SharedString,
}

impl crate::ui::SearchableListItem for Item {
    type Value = i64;
    fn title(&self) -> SharedString {
        self.name.clone()
    }
    fn value(&self) -> &i64 {
        &self.id
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Phase {
    Form,
    Running,
    Failed,
}

pub struct RunDialog {
    stores: Stores,
    workspace: t::Workspace,
    /// `None` while loading.
    blueprints: Option<Vec<Blueprint>>,
    blueprint_id: Option<i64>,
    select: Entity<SelectState<Vec<Item>>>,
    name: Entity<InputState>,
    parent: Entity<InputState>,
    folder: Entity<InputState>,
    folder_touched: bool,
    create_folder: bool,
    browsing: bool,
    phase: Phase,
    error: String,
    /// A command failed and the run waits for skip or stop.
    failure: String,
    adding: bool,
    run_id: String,
    terminal: Option<Entity<TerminalView>>,
    /// The latest size of the terminal, re-sent once the run exists.
    size: Option<(u16, u16)>,
    resent_size: bool,
    /// Shared with the dialog builder: true while it must not be dismissed.
    locked: Rc<Cell<bool>>,
    focus: FocusHandle,
    _subs: Vec<Subscription>,
}

/// Opens the dialog for a workspace. False when the workspace is unknown.
pub fn open(stores: &Stores, workspace_id: i64, window: &mut Window, cx: &mut gpui::App) -> bool {
    let Some(ws) = stores.workspaces.read(cx).get(workspace_id).cloned() else {
        return false;
    };
    let view = cx.new(|cx| RunDialog::new(stores.clone(), ws, window, cx));
    let (focus, locked) = {
        let v = view.read(cx);
        (v.focus.clone(), v.locked.clone())
    };
    let first = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            focus.focus(window, cx);
        }
        let open = !locked.get();
        dialog
            .w(px(720.))
            .overlay_closable(open)
            .keyboard(open)
            .close_button(open)
            .title("New app from blueprint")
            .child(view.clone())
    });
    true
}

impl RunDialog {
    pub(super) fn new(
        stores: Stores,
        workspace: t::Workspace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let parent_default = stores.local.read(cx).state.blueprint_parent.clone();
        let name = text_input(window, cx, "API server", "");
        let parent = text_input(window, cx, "C:\\Projects", &parent_default);
        let folder = text_input(window, cx, "api-server", "");
        let select = cx.new(|cx| SelectState::new(Vec::<Item>::new(), None, window, cx));
        let focus = name.read(cx).focus_handle(cx);

        let mut subs = Vec::new();
        subs.push(cx.subscribe_in(
            &select,
            window,
            |this, _, ev: &SelectEvent<Vec<Item>>, window, cx| {
                if let SelectEvent::Confirm(Some(id)) = ev {
                    this.select_blueprint(*id, window, cx);
                }
            },
        ));
        subs.push(
            cx.subscribe_in(&name, window, |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.name_changed(window, cx);
                }
            }),
        );
        subs.push(
            cx.subscribe_in(&folder, window, |_, _, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }),
        );
        subs.push(
            cx.subscribe_in(&parent, window, |_, _, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }),
        );
        subs.push(
            cx.subscribe(&stores.blueprints, |this, _, ev: &BlueprintLogEvent, cx| {
                this.on_log(ev, cx);
            }),
        );

        let this = Self {
            stores,
            workspace,
            blueprints: None,
            blueprint_id: None,
            select,
            name,
            parent,
            folder,
            folder_touched: false,
            create_folder: true,
            browsing: false,
            phase: Phase::Form,
            error: String::new(),
            failure: String::new(),
            adding: false,
            run_id: String::new(),
            terminal: None,
            size: None,
            resent_size: false,
            locked: Rc::new(Cell::new(false)),
            focus,
            _subs: subs,
        };
        this.load(window, cx);
        this
    }

    fn load(&self, window: &mut Window, cx: &mut Context<Self>) {
        let api = self.stores.api.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = api.blueprints().list().await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(list) => this.loaded(list, window, cx),
                Err(e) => {
                    this.blueprints = Some(Vec::new());
                    this.stores
                        .toast_error(&e.message, "Failed to load blueprints", cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

impl RunDialog {
    fn blueprint(&self) -> Option<&Blueprint> {
        let id = self.blueprint_id?;
        self.blueprints.as_ref()?.iter().find(|b| b.id == id)
    }

    /// The list arrived: the first blueprint is chosen and its sample name
    /// fills the (just reset) name.
    fn loaded(&mut self, list: Vec<Blueprint>, window: &mut Window, cx: &mut Context<Self>) {
        let first = list.first().cloned();
        self.blueprint_id = first.as_ref().map(|b| b.id);
        self.create_folder = first.as_ref().is_none_or(|b| b.create_folder);
        let items: Vec<Item> = list
            .iter()
            .map(|b| Item {
                id: b.id,
                name: b.name.clone().into(),
            })
            .collect();
        let sample = first.map(|b| b.sample_name).unwrap_or_default();
        self.blueprints = Some(list);
        let id = self.blueprint_id;
        self.select.update(cx, |s, cx| {
            s.set_items(items, window, cx);
            if let Some(id) = id {
                s.set_selected_value(&id, window, cx);
            }
        });
        if !sample.is_empty() {
            let folder = draft::folder_for(&sample);
            self.name
                .update(cx, |n, cx| n.set_value(sample, window, cx));
            self.folder
                .update(cx, |f, cx| f.set_value(folder, window, cx));
        }
        cx.notify();
    }

    fn select_blueprint(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let prev_sample = self.blueprint().map(|b| b.sample_name.clone());
        let Some(next) = self
            .blueprints
            .as_ref()
            .and_then(|l| l.iter().find(|b| b.id == id))
            .cloned()
        else {
            return;
        };
        self.blueprint_id = Some(id);
        self.create_folder = next.create_folder;
        // Swap the sample name unless the user typed their own name.
        let name = input_value(&self.name, cx);
        if name.trim().is_empty() || Some(&name) == prev_sample.as_ref() {
            self.name.update(cx, |n, cx| {
                n.set_value(next.sample_name.clone(), window, cx)
            });
            if !self.folder_touched {
                let f = draft::folder_for(&next.sample_name);
                self.folder.update(cx, |n, cx| n.set_value(f, window, cx));
            }
        }
        cx.notify();
    }

    fn name_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.folder_touched {
            let f = draft::folder_for(&input_value(&self.name, cx));
            if input_value(&self.folder, cx) != f {
                self.folder.update(cx, |n, cx| n.set_value(f, window, cx));
            }
        }
        cx.notify();
    }

    fn plan(&self, cx: &gpui::App) -> draft::Plan {
        draft::plan(
            self.blueprint(),
            &input_value(&self.name, cx),
            &input_value(&self.folder, cx),
            &input_value(&self.parent, cx),
            self.create_folder,
        )
    }

    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.browsing = true;
        cx.notify();
        let api = self.stores.api.clone();
        let start = input_value(&self.parent, cx);
        cx.spawn_in(window, async move |this, cx| {
            let start = Some(start.trim().to_string()).filter(|s| !s.is_empty());
            let picked = api.fs().pick_folder(cx, start.as_deref()).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.browsing = false;
                match picked {
                    Ok(p) if !p.cancelled && !p.path.is_empty() => {
                        this.parent
                            .update(cx, |i, cx| i.set_value(p.path.clone(), window, cx));
                        this.stores
                            .local
                            .update(cx, |l, _| l.set_blueprint_parent(&p.path));
                    }
                    Ok(_) => {}
                    Err(e) => this.stores.toast_error(&e.message, "Failed to browse", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ------------------------------------------------------------ the run

    fn on_log(&mut self, ev: &BlueprintLogEvent, cx: &mut Context<Self>) {
        if self.run_id.is_empty() || ev.run_id != self.run_id {
            return;
        }
        match ev.stream.as_str() {
            "failed" => {
                self.failure = ev.text.clone();
                cx.notify();
            }
            "data" => {
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(ev.data.as_bytes())
                    .unwrap_or_default();
                if let Some(term) = &self.terminal {
                    term.update(cx, |t, cx| {
                        t.state.feed(&bytes);
                        cx.notify();
                    });
                }
                // The terminal may have been measured before the run
                // existed (the daemon would have dropped that size).
                if !self.resent_size {
                    self.resent_size = true;
                    if let Some((cols, rows)) = self.size {
                        self.send_resize(cols, rows, cx);
                    }
                }
            }
            _ => {}
        }
    }

    fn send_resize(&self, cols: u16, rows: u16, cx: &mut Context<Self>) {
        let api = self.stores.api.clone();
        let id = self.run_id.clone();
        cx.spawn(async move |_, _| {
            api.blueprints().resize(&id, cols, rows).await;
        })
        .detach();
    }

    pub(super) fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bp) = self.blueprint().cloned() else {
            return;
        };
        let plan = self.plan(cx);
        let name = input_value(&self.name, cx).trim().to_string();
        if !draft::can_run(true, &name, &plan, self.browsing) {
            return;
        }
        let run_id = new_run_id();
        self.run_id = run_id.clone();
        self.error.clear();
        self.failure.clear();
        self.resent_size = false;
        self.phase = Phase::Running;
        self.locked.set(true);

        let dark = cx.theme().is_dark();
        let term = cx.new(|cx| {
            let mut t = TerminalView::new(theme::terminal_palette(dark), cx);
            t.interactive = true;
            t
        });
        self._subs
            .push(cx.subscribe(&term, |this, _, ev: &TerminalEvent, cx| {
                let TerminalEvent::Resized { cols, rows } = *ev;
                this.size = Some((cols, rows));
                if !this.run_id.is_empty() {
                    this.send_resize(cols, rows, cx);
                }
            }));
        self._subs
            .push(cx.subscribe(&term, |this, _, ev: &TerminalInput, cx| {
                // Keystrokes only matter while a command runs.
                if this.phase == Phase::Running {
                    let api = this.stores.api.clone();
                    let (id, data) = (this.run_id.clone(), ev.0.clone());
                    cx.spawn(async move |_, _| {
                        let _ = api.blueprints().send_input(&id, &data).await;
                    })
                    .detach();
                }
            }));
        term.read(cx).focus_handle(cx).focus(window, cx);
        self.terminal = Some(term);
        cx.notify();

        let api = self.stores.api.clone();
        let body = t::BlueprintRunInput {
            run_id,
            blueprint_id: bp.id,
            workspace_id: self.workspace.id,
            name,
            parent_path: plan.parent.clone(),
            folder_name: plan.folder.clone(),
            create_folder: self.create_folder,
            ask_on_error: true,
        };
        cx.spawn_in(window, async move |this, cx| {
            let result = api.blueprints().create_app(&body).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.locked.set(false);
                match result {
                    Ok(r) => {
                        this.stores
                            .local
                            .update(cx, |l, _| l.set_blueprint_parent(&body.parent_path));
                        this.stores.toast_success("App created", cx);
                        if !r.warning.is_empty() {
                            this.stores.toast_warning(r.warning.clone(), cx);
                        }
                        this.created(r.app, window, cx);
                    }
                    Err(e) => {
                        this.error = if e.message.is_empty() {
                            "Failed to create app".into()
                        } else {
                            e.message
                        };
                        this.failure.clear();
                        this.phase = Phase::Failed;
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// The app exists: show it and close.
    fn created(&mut self, app: t::App, window: &mut Window, cx: &mut Context<Self>) {
        let (ws, id) = (app.workspace_id, app.id);
        self.stores.apps.update(cx, |a, cx| a.upsert(app, cx));
        self.stores.go_app(ws, id, AppTab::Env, cx);
        dialogs::close(window, cx);
    }

    pub(super) fn resolve(&mut self, action: &'static str, cx: &mut Context<Self>) {
        self.failure.clear();
        let api = self.stores.api.clone();
        let id = self.run_id.clone();
        cx.spawn(async move |_, _| {
            api.blueprints().resolve(&id, action).await;
        })
        .detach();
        cx.notify();
    }

    fn cancel_run(&mut self, cx: &mut Context<Self>) {
        let api = self.stores.api.clone();
        let id = self.run_id.clone();
        cx.spawn(async move |_, _| {
            api.blueprints().cancel(&id).await;
        })
        .detach();
    }

    /// "Add app anyway": registers the folder without running anything else.
    pub(super) fn add_anyway(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let plan = self.plan(cx);
        let name = input_value(&self.name, cx).trim().to_string();
        self.adding = true;
        cx.notify();
        let api = self.stores.api.clone();
        let ws = self.workspace.id;
        cx.spawn_in(window, async move |this, cx| {
            let result = api
                .apps()
                .create(
                    ws,
                    &t::AppCreateInput {
                        name,
                        project_path: plan.app_dir,
                    },
                )
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.adding = false;
                match result {
                    Ok(app) => {
                        this.stores.toast_success("App added", cx);
                        this.created(app, window, cx);
                    }
                    Err(e) => {
                        this.stores.toast_error(&e.message, "Failed to add app", cx);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn manage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        dialogs::close(window, cx);
        self.stores
            .request(ShellRequest::Settings(Some(SettingsTab::Blueprints)), cx);
    }
}

/// A run id that is unique across runs of this process and (practically)
/// across processes.
fn new_run_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!("bp-{nanos:x}-{}", N.fetch_add(1, Ordering::Relaxed))
}

impl Render for RunDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let description = format!(
            "Creates an app in {} by running the blueprint’s commands, then git init.",
            self.workspace.name
        );
        let head = div()
            .text_sm()
            .text_color(theme.muted_foreground)
            .child(SharedString::from(description));

        let body = match (&self.blueprints, self.phase) {
            (None, _) => div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("Loading…")
                .into_any_element(),
            (Some(list), _) if list.is_empty() => v_flex()
                .gap_3()
                .child(empty_state(
                    Some(IconName::LayoutTemplate),
                    "No blueprints yet",
                    Some("Create a blueprint with the shell commands that scaffold your app."),
                    [Button::new("bp-create")
                        .primary()
                        .label("Create a blueprint")
                        .on_click(cx.listener(|this, _, window, cx| this.manage(window, cx)))
                        .into_any_element()],
                ))
                .into_any_element(),
            (Some(_), Phase::Form) => self.form(cx),
            (Some(_), _) => self.running(cx),
        };
        v_flex().gap_4().child(head).child(body)
    }
}

impl RunDialog {
    fn form(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = cx.theme().clone();
        let plan = self.plan(cx);
        let name = input_value(&self.name, cx);
        let can_run = draft::can_run(self.blueprint().is_some(), &name, &plan, self.browsing);
        let description = self
            .blueprint()
            .map(|b| b.description.clone())
            .filter(|d| !d.is_empty());
        let muted = |t: &'static str| div().text_xs().text_color(theme.muted_foreground).child(t);
        let mono = theme.mono_font_family.clone();

        let mut commands = v_flex().gap_0p5().mt_1().font_family(mono.clone());
        if plan.commands.is_empty() {
            commands = v_flex().child(
                div()
                    .text_color(theme.muted_foreground)
                    .child("This blueprint has no commands."),
            );
        } else {
            for c in &plan.commands {
                commands = commands.child(
                    h_flex()
                        .gap_1()
                        .items_start()
                        .child(div().text_color(theme.muted_foreground).child("$"))
                        .child(div().min_w_0().child(SharedString::from(c.clone()))),
                );
            }
        }
        let dash = |s: &str| -> SharedString {
            if s.is_empty() {
                "—".into()
            } else {
                s.to_string().into()
            }
        };

        let preview = v_flex()
            .gap_1p5()
            .p_3()
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.muted.opacity(0.3))
            .text_xs()
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_color(theme.muted_foreground)
                            .child("App folder:"),
                    )
                    .child(
                        div()
                            .font_family(mono.clone())
                            .min_w_0()
                            .child(dash(&plan.app_dir)),
                    ),
            )
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_color(theme.muted_foreground)
                            .child("Commands run in:"),
                    )
                    .child(
                        div()
                            .font_family(mono.clone())
                            .min_w_0()
                            .child(dash(&plan.cwd)),
                    ),
            )
            .child(commands)
            .child(
                div()
                    .text_color(theme.muted_foreground)
                    .child("Then git init runs in the app folder if it isn’t a repository yet."),
            );

        v_flex()
            .gap_4()
            .child(
                v_flex()
                    .gap_4()
                    .child(field(
                        "Blueprint",
                        v_flex()
                            .gap_1p5()
                            .child(Select::new(&self.select).placeholder("Choose a blueprint…"))
                            .when_some(description, |d, text| {
                                d.child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(SharedString::from(text)),
                                )
                            }),
                    ))
                    .child(field("App name", Input::new(&self.name)))
                    .child(field(
                        "Parent folder",
                        h_flex()
                            .gap_2()
                            .child(div().flex_1().min_w_0().child(Input::new(&self.parent)))
                            .child(
                                Button::new("bp-browse")
                                    .outline()
                                    .icon(IconName::FolderOpen)
                                    .label(if self.browsing { "Browsing…" } else { "Browse" })
                                    .disabled(self.browsing)
                                    .on_click(cx.listener(|this, _, window, cx| this.browse(window, cx))),
                            ),
                    ))
                    .child(
                        h_flex()
                            .items_start()
                            .gap_2()
                            .child(
                                Checkbox::new("bp-run-create-folder")
                                    .checked(self.create_folder)
                                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                        this.create_folder = *checked;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_1()
                                    .child(div().text_sm().font_medium().child("Create a folder for the app"))
                                    .child(muted("Off: the commands run in the parent folder and must create the app folder themselves.")),
                            ),
                    )
                    .child(field(
                        "Folder name",
                        div().font_family(mono.clone()).child(Input::new(&self.folder)),
                    ))
                    .child(preview),
            )
            .child(
                h_flex()
                    .justify_between()
                    .child(
                        Button::new("bp-manage")
                            .ghost()
                            .label("Manage blueprints")
                            .on_click(cx.listener(|this, _, window, cx| this.manage(window, cx))),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("bp-cancel")
                                    .outline()
                                    .label("Cancel")
                                    .on_click(|_, window, cx| dialogs::close(window, cx)),
                            )
                            .child(
                                Button::new("bp-run")
                                    .primary()
                                    .label("Create app")
                                    .disabled(!can_run)
                                    .on_click(cx.listener(|this, _, window, cx| this.run(window, cx))),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn running(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = cx.theme().clone();
        let running = self.phase == Phase::Running;
        let plan = self.plan(cx);
        let danger_box = |text: SharedString| {
            div()
                .p_3()
                .rounded(px(8.))
                .border_1()
                .border_color(theme.danger.opacity(0.4))
                .bg(theme.danger.opacity(0.05))
                .text_sm()
                .text_color(theme.danger)
                .child(text)
        };
        let status = if self.phase == Phase::Failed {
            danger_box(self.error.clone().into()).into_any_element()
        } else if !self.failure.is_empty() {
            danger_box(self.failure.clone().into())
                .child(
                    div()
                        .mt_1()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("Skip it to continue with the next command, or stop here."),
                )
                .into_any_element()
        } else {
            h_flex()
                .gap_1()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("Running commands in")
                .child(
                    div()
                        .font_family(theme.mono_font_family.clone())
                        .child(SharedString::from(plan.cwd.clone())),
                )
                .child("…")
                .into_any_element()
        };

        let footer = if running && !self.failure.is_empty() {
            h_flex()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("bp-stop")
                        .outline()
                        .label("Stop")
                        .on_click(cx.listener(|this, _, _, cx| this.resolve("abort", cx))),
                )
                .child(
                    Button::new("bp-skip")
                        .primary()
                        .label("Skip and continue")
                        .on_click(cx.listener(|this, _, _, cx| this.resolve("skip", cx))),
                )
        } else if running {
            h_flex().justify_end().child(
                Button::new("bp-cancel-run")
                    .outline()
                    .label("Cancel")
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_run(cx))),
            )
        } else {
            h_flex()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("bp-close")
                        .outline()
                        .label("Close")
                        .on_click(|_, window, cx| dialogs::close(window, cx)),
                )
                .child(
                    Button::new("bp-back-form")
                        .outline()
                        .label("Back")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.phase = Phase::Form;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("bp-add-anyway")
                        .label(if self.adding {
                            "Adding…"
                        } else {
                            "Add app anyway"
                        })
                        .tooltip("Register the folder as an app without running anything else")
                        .disabled(self.adding)
                        .on_click(cx.listener(|this, _, window, cx| this.add_anyway(window, cx))),
                )
        };

        v_flex()
            .gap_3()
            .child(status)
            .child(
                div()
                    .h(px(320.))
                    .w_full()
                    .rounded(px(8.))
                    .overflow_hidden()
                    .children(self.terminal.clone()),
            )
            .child(footer)
            .into_any_element()
    }
}

/// Accessors for the tests (`tests.rs`).
#[cfg(test)]
impl RunDialog {
    pub(super) fn blueprint_id(&self) -> Option<i64> {
        self.blueprint_id
    }
    pub(super) fn create_folder(&self) -> bool {
        self.create_folder
    }
    pub(super) fn name(&self, cx: &gpui::App) -> String {
        input_value(&self.name, cx)
    }
    pub(super) fn folder(&self, cx: &gpui::App) -> String {
        input_value(&self.folder, cx)
    }
    pub(super) fn pick(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.select_blueprint(id, window, cx);
    }
    pub(super) fn set_parent(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.parent
            .update(cx, |i, cx| i.set_value(path.to_string(), window, cx));
    }
    pub(super) fn plan_for_test(&self, cx: &gpui::App) -> draft::Plan {
        self.plan(cx)
    }
    pub(super) fn phase(&self) -> Phase {
        self.phase
    }
    pub(super) fn is_locked(&self) -> bool {
        self.locked.get()
    }
    pub(super) fn run_id(&self) -> &str {
        &self.run_id
    }
    pub(super) fn failure(&self) -> &str {
        &self.failure
    }
    pub(super) fn error(&self) -> &str {
        &self.error
    }
    pub(super) fn terminal_row(&self, row: usize, cx: &gpui::App) -> String {
        self.terminal
            .as_ref()
            .map(|t| t.read(cx).state.row_text(row).trim_end().to_string())
            .unwrap_or_default()
    }
    /// What the terminal emits for typed keys.
    pub(super) fn type_into_terminal(&mut self, data: &str, cx: &mut Context<Self>) {
        if let Some(t) = &self.terminal {
            t.update(cx, |_, cx| cx.emit(TerminalInput(data.to_string())));
        }
    }
}
