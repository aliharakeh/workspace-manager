//! The component layer: a thin wrapper over `gpui-component` (plan §4.1).
//!
//! Views and panels import widgets from here and never from `gpui_component`
//! directly, so a GPUI or component-library upgrade (or swap) touches this
//! module only. It has three parts:
//!
//! * re-exports of the library types a panel needs (buttons, inputs, select,
//!   checkbox, switch, tabs, tables, virtual lists, popover, menus, tooltip,
//!   icons, layout helpers);
//! * app-flavoured widgets built on them ([`pill`], [`status_dot`], [`kbd`],
//!   [`empty_state`], [`tab_strip`], [`tooltip_text`], ...);
//! * [`dialogs`] and [`toast`] helpers, and the [`theme`] with the CSS tokens.
//!
//! `use crate::ui::prelude::*;` brings in everything a panel typically needs.

pub mod dialogs;
pub mod fonts;
pub mod inputs;
pub mod theme;
mod widgets;

pub use widgets::*;

// Layout, styling and sizing.
pub use gpui_component::{
    ActiveTheme, Disableable, Icon, Selectable, Sizable, Size, StyledExt, h_flex, v_flex,
};
// Bundled Lucide icons (`IconName::Search`, ...).
pub use gpui_kit_assets::AllAssets as Assets;
pub use gpui_kit_assets::Assets as DefaultAssets;
pub use gpui_kit_assets::IconName;

// Controls.
pub use gpui_component::IndexPath;
pub use gpui_component::button::{Button, ButtonVariants};
pub use gpui_component::checkbox::Checkbox;
pub use gpui_component::input::{Input, InputEvent, InputState, MoveDown, MoveUp};
pub use gpui_component::input::{Textarea, TextareaState};
pub use gpui_component::radio::Radio;
pub use gpui_component::searchable_list::SearchableListItem;
pub use gpui_component::select::{Select, SelectEvent, SelectState};
pub use gpui_component::switch::Switch;

// Overlays and menus.
pub use gpui_component::WindowExt;
pub use gpui_component::menu::{DropdownMenu, PopupMenu, PopupMenuItem};
pub use gpui_component::popover::Popover;
pub use gpui_component::tooltip::Tooltip;

// Collections.
pub use gpui_component::table::{Table, TableBody, TableCell, TableHead, TableHeader, TableRow};
pub use gpui_component::{VirtualListScrollHandle, v_virtual_list};

// Tabs.
pub use gpui_component::tab::{Tab, TabBar};

/// Everything a panel normally imports.
pub mod prelude {
    pub use super::dialogs::{confirm, open_view_dialog};
    pub use super::{
        ActiveTheme as _, Button, ButtonVariants as _, Checkbox, Disableable as _, Icon, IconName,
        Input, InputEvent, InputState, Select, SelectEvent, SelectState, Selectable as _,
        Sizable as _, Size, StyledExt as _, Switch, Tone, empty_state, h_flex, input_value, kbd,
        kbd_row, pill, section_title, status_dot, tab_strip, text_input, tooltip_text, v_flex,
    };
}

mod accordion;
mod confirm_details;
pub use accordion::{accordion_item, badge};
pub use confirm_details::confirm_with_details;

// Multi-line editing: the code editor and the plain textarea.
pub use gpui_component::input::{Editor, EditorState};
