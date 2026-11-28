//! A drop-down "select" built from a button and a menu: shows the current
//! choice, lists the options, and reports the index picked.

use std::rc::Rc;

use gpui::{App, SharedString, Window};

use crate::ui::prelude::*;
use crate::ui::{DropdownMenu as _, PopupMenuItem};

/// One option of a [`pick_button`].
#[derive(Clone)]
pub struct Choice {
    pub label: SharedString,
    pub checked: bool,
}

impl Choice {
    pub fn new(label: impl Into<SharedString>, checked: bool) -> Self {
        Self {
            label: label.into(),
            checked,
        }
    }
}

/// The text of a choice in the menu (a check mark on the current one).
pub fn menu_label(c: &Choice) -> String {
    if c.checked {
        format!("{} ✓", c.label)
    } else {
        c.label.to_string()
    }
}

/// A button showing `label` that opens a menu of `choices`; `on_pick` gets the
/// index of the chosen one.
pub fn pick_button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    choices: Vec<Choice>,
    disabled: bool,
    on_pick: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> impl gpui::IntoElement {
    let on_pick = Rc::new(on_pick);
    Button::new(id)
        .small()
        .outline()
        .label(label.into())
        .dropdown_caret(true)
        .disabled(disabled)
        .dropdown_menu(move |menu, _, _| {
            let mut menu = menu;
            for (i, c) in choices.iter().enumerate() {
                let on_pick = on_pick.clone();
                menu = menu.item(
                    PopupMenuItem::new(menu_label(c))
                        .on_click(move |_, window, cx| on_pick(i, window, cx)),
                );
            }
            menu
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_choice_is_marked() {
        assert_eq!(menu_label(&Choice::new("dev", true)), "dev ✓");
        assert_eq!(menu_label(&Choice::new("dev", false)), "dev");
    }
}
