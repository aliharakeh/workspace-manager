//! The bundled UI font. The web app uses Geist Variable (SIL OFL 1.1, see
//! `assets/fonts/OFL.txt`); GPUI cannot pick weights out of a variable font,
//! so the Regular, Medium and SemiBold instances of the latin subset of
//! `@fontsource-variable/geist` are embedded as static TrueType files.

use std::borrow::Cow;

use gpui::App;

/// The family name the theme asks for.
pub const FAMILY: &str = "Geist";

const REGULAR: &[u8] = include_bytes!("../../assets/fonts/Geist-Regular.ttf");
const MEDIUM: &[u8] = include_bytes!("../../assets/fonts/Geist-Medium.ttf");
const SEMIBOLD: &[u8] = include_bytes!("../../assets/fonts/Geist-SemiBold.ttf");

/// Registers Geist with GPUI's text system. Returns false when the platform
/// refused the fonts (the theme then falls back to the system font).
pub fn install(cx: &mut App) -> bool {
    let fonts = vec![
        Cow::Borrowed(REGULAR),
        Cow::Borrowed(MEDIUM),
        Cow::Borrowed(SEMIBOLD),
    ];
    match cx.text_system().add_fonts(fonts) {
        Ok(()) => true,
        Err(e) => {
            tracing::warn!("cannot load the Geist font: {e}");
            false
        }
    }
}
