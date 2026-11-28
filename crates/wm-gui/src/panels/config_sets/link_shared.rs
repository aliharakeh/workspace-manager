//! Links an app config set to a shared set of its workspace
//! (`link-shared-dialog.tsx`). The Env panel opens it with
//! [`open_link_shared`].

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use wm_api::types::{SharedEnvVar, SharedLinkInput, SharedSet, SharedSetDetail};

use super::pick::{Choice, pick_button};
use super::set_dialogs::{description, footer};
use crate::state::Stores;
use crate::ui::dialogs;
use crate::ui::prelude::*;

/// What the dialog is about.
#[derive(Clone)]
pub struct LinkSharedParams {
    pub workspace_id: i64,
    /// The app config set that takes the variables.
    pub config_set_id: i64,
    pub config_set_name: String,
    /// The shared set it is linked to now (`None`: not linked yet).
    pub current_set_id: Option<i64>,
    /// Keys of the config set's own (not shared) variables.
    pub own_keys: Vec<String>,
    /// Called after a successful link, so the caller reloads its variables.
    pub on_linked: Rc<dyn Fn(&mut gpui::App)>,
}

/// The shared variables whose key the config set already has itself (they
/// clash unless the shared set is the one already linked).
pub fn clashes<'a>(
    vars: &'a [SharedEnvVar],
    own_keys: &[String],
    set_id: Option<i64>,
    current: Option<i64>,
) -> Vec<&'a SharedEnvVar> {
    if set_id == current {
        return vec![];
    }
    vars.iter().filter(|v| own_keys.contains(&v.key)).collect()
}

/// Which set is chosen first: the linked one when it still exists, else the
/// first.
pub fn initial_set(sets: &[SharedSet], current: Option<i64>) -> Option<i64> {
    match current {
        Some(c) if sets.iter().any(|s| s.id == c) => Some(c),
        _ => sets.first().map(|s| s.id),
    }
}

/// "3 variables will be linked."
pub fn link_count_text(n: usize) -> String {
    format!(
        "{n} variable{} will be linked.",
        if n == 1 { "" } else { "s" }
    )
}

/// Whether the "Link" button is enabled.
pub fn can_link(
    saving: bool,
    set_id: Option<i64>,
    current: Option<i64>,
    clash_count: usize,
    replace: bool,
) -> bool {
    !(saving || set_id.is_none() || set_id == current || (clash_count > 0 && !replace))
}

pub struct LinkSharedDialog {
    stores: Stores,
    p: LinkSharedParams,
    sets: Option<Vec<SharedSet>>,
    set_id: Option<i64>,
    detail: Option<SharedSetDetail>,
    replace: bool,
    saving: bool,
    seq: u64,
}

pub fn open_link_shared(
    stores: &Stores,
    params: LinkSharedParams,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    let title = format!("Shared variables for {}", params.config_set_name);
    let dialog = cx.new(|cx| LinkSharedDialog::new(stores, params, cx));
    dialogs::open_view_dialog(window, cx, Some(title.into()), px(576.), dialog, None);
}

impl LinkSharedDialog {
    pub fn new(stores: &Stores, params: LinkSharedParams, cx: &mut Context<Self>) -> Self {
        let mut d = LinkSharedDialog {
            stores: stores.clone(),
            p: params,
            sets: None,
            set_id: None,
            detail: None,
            replace: false,
            saving: false,
            seq: 0,
        };
        d.load_sets(cx);
        d
    }

    fn load_sets(&mut self, cx: &mut Context<Self>) {
        let api = self.stores.api.clone();
        let ws = self.p.workspace_id;
        cx.spawn(async move |this, cx| {
            let r = api.shared_sets().list(ws).await;
            let _ = this.update(cx, |this, cx| {
                match r {
                    Ok(list) => {
                        this.set_id = initial_set(&list, this.p.current_set_id);
                        this.sets = Some(list);
                        this.load_detail(cx);
                    }
                    Err(e) => {
                        this.sets = Some(vec![]);
                        this.stores
                            .toast_error(&e.message, "Failed to load shared config", cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn load_detail(&mut self, cx: &mut Context<Self>) {
        self.detail = None;
        let Some(id) = self.set_id else {
            return;
        };
        self.seq += 1;
        let seq = self.seq;
        let api = self.stores.api.clone();
        cx.spawn(async move |this, cx| {
            let r = api.shared_sets().get(id).await;
            let _ = this.update(cx, |this, cx| {
                if this.seq != seq {
                    return;
                }
                match r {
                    Ok(d) => this.detail = Some(d),
                    Err(e) => this
                        .stores
                        .toast_error(&e.message, "Failed to load variables", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(set_id) = self.set_id else {
            return;
        };
        self.saving = true;
        cx.notify();
        let stores = self.stores.clone();
        let (config_set_id, replace) = (self.p.config_set_id, self.replace);
        let first = self.p.current_set_id.is_none();
        let on_linked = self.p.on_linked.clone();
        cx.spawn_in(window, async move |this, cx| {
            let r = stores
                .api
                .shared_sets()
                .link(
                    config_set_id,
                    &SharedLinkInput {
                        shared_set_id: set_id,
                        replace,
                    },
                )
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match r {
                    Ok(_) => {
                        this.stores.toast_success(
                            if first {
                                "Shared variables linked"
                            } else {
                                "Shared set changed"
                            },
                            cx,
                        );
                        on_linked(cx);
                        dialogs::close(window, cx);
                    }
                    Err(e) => this.stores.toast_error(&e.message, "Failed to link", cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for LinkSharedDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let saving = self.saving;
        let this = cx.entity();
        let vars: Vec<SharedEnvVar> = self
            .detail
            .as_ref()
            .map(|d| d.vars.clone())
            .unwrap_or_default();
        let clash = clashes(&vars, &self.p.own_keys, self.set_id, self.p.current_set_id);
        let clash_keys: Vec<String> = clash.iter().map(|v| v.key.clone()).collect();
        let enabled = can_link(
            saving,
            self.set_id,
            self.p.current_set_id,
            clash.len(),
            self.replace,
        );
        let switching = self.p.current_set_id.is_some() && self.set_id != self.p.current_set_id;

        let body = match &self.sets {
            None => div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("Loading…")
                .into_any_element(),
            Some(sets) if sets.is_empty() => div()
                .p_4()
                .rounded(px(8.))
                .border_1()
                .border_color(theme.border)
                .text_sm()
                .text_color(theme.muted_foreground)
                .child("This workspace has no shared config yet. Open the workspace and use “Shared config” to create a set and add variables.")
                .into_any_element(),
            Some(sets) => {
                let ids: Vec<i64> = sets.iter().map(|s| s.id).collect();
                let choices: Vec<Choice> = sets
                    .iter()
                    .map(|s| Choice::new(s.name.clone(), Some(s.id) == self.set_id))
                    .collect();
                let label = sets
                    .iter()
                    .find(|s| Some(s.id) == self.set_id)
                    .map(|s| s.name.clone())
                    .unwrap_or_else(|| "Workspace config set".into());
                v_flex()
                    .gap_3()
                    .child(div().flex().child(pick_button(
                        "link-shared-set",
                        label,
                        choices,
                        saving,
                        move |ix, _, cx| {
                            if let Some(id) = ids.get(ix).copied() {
                                this.update(cx, |this, cx| {
                                    this.set_id = Some(id);
                                    this.replace = false;
                                    this.load_detail(cx);
                                    cx.notify();
                                });
                            }
                        },
                    )))
                    .when(switching, |d| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child("Switching sets replaces the variables taken from the current one."),
                        )
                    })
                    .child(if self.detail.is_none() {
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child("Loading variables…")
                            .into_any_element()
                    } else if vars.is_empty() {
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child("This set has no variables yet. Variables added to it later are linked automatically.")
                            .into_any_element()
                    } else {
                        v_flex()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(link_count_text(vars.len())),
                            )
                            .child(
                                v_flex()
                                    .id("link-shared-vars")
                                    .max_h(px(288.))
                                    .overflow_y_scroll()
                                    .gap_1()
                                    .children(vars.iter().map(|v| {
                                        let own = self.p.own_keys.contains(&v.key);
                                        h_flex()
                                            .items_center()
                                            .gap_3()
                                            .px_3()
                                            .py_2()
                                            .rounded(px(6.))
                                            .border_1()
                                            .border_color(theme.border)
                                            .child(
                                                div()
                                                    .font_family(theme.mono_font_family.clone())
                                                    .text_sm()
                                                    .child(SharedString::from(v.key.clone())),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .font_family(theme.mono_font_family.clone())
                                                    .text_xs()
                                                    .text_color(theme.muted_foreground)
                                                    .child(SharedString::from(if v.private {
                                                        "••••••".to_string()
                                                    } else {
                                                        v.value.clone()
                                                    })),
                                            )
                                            .when(own, |d| d.child(pill("already defined here")))
                                    })),
                            )
                            .when(!clash_keys.is_empty(), |d| {
                                d.child(
                                    div()
                                        .p_3()
                                        .rounded(px(6.))
                                        .border_1()
                                        .border_color(Tone::Warning.pill_colors(cx).0)
                                        .child(
                                            Checkbox::new("link-shared-replace")
                                                .checked(self.replace)
                                                .disabled(saving)
                                                .label(SharedString::from(format!(
                                                    "Replace this config set's own {} with the shared value{}.",
                                                    clash_keys.join(", "),
                                                    if clash_keys.len() == 1 { "" } else { "s" }
                                                )))
                                                .on_click(cx.listener(|this, c: &bool, _, cx| {
                                                    this.replace = *c;
                                                    cx.notify();
                                                })),
                                        ),
                                )
                            })
                            .into_any_element()
                    })
                    .into_any_element()
            }
        };

        v_flex()
            .gap_4()
            .child(description(
                "Pick a workspace config set. This config set takes all of its variables, including ones added later by its script. They are read-only here and change whenever the workspace changes them.",
                cx,
            ))
            .child(body)
            .child(footer(
                "link-shared-cancel",
                saving,
                Button::new("link-shared-ok")
                    .primary()
                    .label(if saving { "Saving…" } else { "Link" })
                    .disabled(!enabled)
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            ))
    }
}

#[cfg(test)]
impl LinkSharedDialog {
    pub(super) fn can_save_for_test(&self) -> bool {
        let vars = self
            .detail
            .as_ref()
            .map(|d| d.vars.clone())
            .unwrap_or_default();
        let n = clashes(&vars, &self.p.own_keys, self.set_id, self.p.current_set_id).len();
        can_link(
            self.saving,
            self.set_id,
            self.p.current_set_id,
            n,
            self.replace,
        )
    }

    pub(super) fn pick_for_test(&mut self, id: i64, cx: &mut Context<Self>) {
        self.set_id = Some(id);
        self.replace = false;
        self.load_detail(cx);
    }

    pub(super) fn set_replace_for_test(&mut self, v: bool, _cx: &mut Context<Self>) {
        self.replace = v;
    }

    pub(super) fn save_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn var(key: &str) -> SharedEnvVar {
        SharedEnvVar {
            key: key.into(),
            ..Default::default()
        }
    }

    fn set(id: i64) -> SharedSet {
        SharedSet {
            id,
            ..Default::default()
        }
    }

    #[test]
    fn clashes_are_own_keys_in_another_set() {
        let vars = vec![var("A"), var("B")];
        let own = vec!["B".to_string()];
        assert_eq!(clashes(&vars, &own, Some(2), Some(1)).len(), 1);
        // The set already linked: no clash.
        assert!(clashes(&vars, &own, Some(1), Some(1)).is_empty());
        // Not linked yet.
        assert_eq!(clashes(&vars, &own, Some(1), None).len(), 1);
    }

    #[test]
    fn first_choice_prefers_the_linked_set() {
        let sets = vec![set(1), set(2)];
        assert_eq!(initial_set(&sets, Some(2)), Some(2));
        assert_eq!(initial_set(&sets, Some(9)), Some(1));
        assert_eq!(initial_set(&sets, None), Some(1));
        assert_eq!(initial_set(&[], None), None);
    }

    #[test]
    fn link_button_rules() {
        assert!(can_link(false, Some(2), Some(1), 0, false));
        assert!(!can_link(true, Some(2), Some(1), 0, false));
        assert!(!can_link(false, None, None, 0, false));
        assert!(!can_link(false, Some(1), Some(1), 0, false));
        assert!(!can_link(false, Some(2), None, 1, false));
        assert!(can_link(false, Some(2), None, 1, true));
    }

    #[test]
    fn count_text() {
        assert_eq!(link_count_text(1), "1 variable will be linked.");
        assert_eq!(link_count_text(3), "3 variables will be linked.");
    }
}
