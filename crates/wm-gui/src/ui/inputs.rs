//! Multi-line text and date-range inputs (`Textarea`, `DatePicker`), kept in
//! their own module so panels import them from `crate::ui::inputs`.

use gpui::{App, AppContext as _, Entity, Window};

pub use gpui_component::date_picker::{DatePicker, DatePickerEvent, DatePickerState, DateTime};
pub use gpui_component::input::{Textarea, TextareaState};
pub use gpui_component::time_field::TimePrecision;

/// A multi-line input with a placeholder and an initial value; `rows` is its
/// minimum height in lines. Render it with `Textarea::new(&state)`.
pub fn text_area(
    window: &mut Window,
    cx: &mut App,
    placeholder: &str,
    value: &str,
    rows: usize,
) -> Entity<TextareaState> {
    let placeholder = placeholder.to_string();
    let value = value.to_string();
    cx.new(|cx| {
        let mut state = TextareaState::new(window, cx).rows(rows);
        state.set_placeholder(placeholder, window, cx);
        state.set_value(value, window, cx);
        state
    })
}

/// The current text of a multi-line input.
pub fn text_area_value(state: &Entity<TextareaState>, cx: &App) -> String {
    state.read(cx).value().to_string()
}
