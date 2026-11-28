//! `secret-input.tsx`: an input that masks a private value until the eye is
//! toggled. The reveal lives in the input state, so it is per input and
//! forgotten when the row is dropped.

use gpui::{App, AppContext as _, Entity, Window};

use crate::ui::prelude::*;

/// A single-line input; `secret` starts it masked.
pub fn secret_state(
    window: &mut Window,
    cx: &mut App,
    placeholder: &str,
    value: &str,
    secret: bool,
) -> Entity<InputState> {
    let placeholder = placeholder.to_string();
    let value = value.to_string();
    cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(placeholder)
            .default_value(value)
            .masked(secret)
    })
}

/// Masks (a private variable) or shows (a plain one) the input. Turning
/// `secret` on re-masks it; turning it off reveals it and the eye goes away.
pub fn set_secret(state: &Entity<InputState>, secret: bool, window: &mut Window, cx: &mut App) {
    state.update(cx, |s, cx| s.set_masked(secret, window, cx));
}

/// Replaces the text of an input.
pub fn set_text(state: &Entity<InputState>, text: &str, window: &mut Window, cx: &mut App) {
    let text = text.to_string();
    state.update(cx, |s, cx| s.set_value(text, window, cx));
}

/// Renders the input, with the eye toggle when it is secret.
pub fn secret_input(
    state: &Entity<InputState>,
    secret: bool,
    disabled: bool,
    readonly: bool,
) -> Input {
    let input = Input::new(state).disabled(disabled).readonly(readonly);
    if secret { input.mask_toggle() } else { input }
}
