//! The theme: the CSS tokens of `frontend/index.css` (shadcn "neutral" in
//! OKLCH, `--radius: 0.625rem`, light and `.dark`) turned into a
//! gpui-component theme, plus light/dark/system switching.
//!
//! The token table below is the CSS text, copied verbatim; [`parse_color`]
//! understands the `oklch(L C H / A)` form so the table stays diffable
//! against the stylesheet. Colors go into the theme as hex strings
//! (`#rrggbbaa`).
//!
//! Fonts: the web app uses Geist Variable; the UI uses the bundled static
//! Geist instances (`ui::fonts`) and the terminal keeps its monospace font.

use gpui::{App, Hsla, Window, WindowAppearance, hsla};
use gpui_component::{Theme, ThemeMode, ThemeRegistry};

use crate::local::ThemePref;
use crate::terminal_view::Palette;

/// `--radius` in pixels (0.625rem at 16px).
pub const RADIUS: usize = 10;
/// `--radius-xl` (1.4 x radius), used by dialogs and cards.
pub const RADIUS_LG: usize = 14;
/// Base font size (the rem): 16px, the web default. Text, icons and
/// rem-based spacing scale with it.
pub const FONT_SIZE: f32 = 16.0;

pub const LIGHT_NAME: &str = "Workspace Manager Light";
pub const DARK_NAME: &str = "Workspace Manager Dark";

/// A CSS token: (name without `--`, `:root` value, `.dark` value).
type Token = (&'static str, &'static str, &'static str);

/// The shadcn tokens of `frontend/index.css`, verbatim.
pub const TOKENS: &[Token] = &[
    ("background", "oklch(1 0 0)", "oklch(0.145 0 0)"),
    ("foreground", "oklch(0.145 0 0)", "oklch(0.985 0 0)"),
    ("card", "oklch(1 0 0)", "oklch(0.205 0 0)"),
    ("card-foreground", "oklch(0.145 0 0)", "oklch(0.985 0 0)"),
    ("popover", "oklch(1 0 0)", "oklch(0.205 0 0)"),
    ("popover-foreground", "oklch(0.145 0 0)", "oklch(0.985 0 0)"),
    ("primary", "oklch(0.205 0 0)", "oklch(0.922 0 0)"),
    ("primary-foreground", "oklch(0.985 0 0)", "oklch(0.205 0 0)"),
    ("secondary", "oklch(0.97 0 0)", "oklch(0.269 0 0)"),
    (
        "secondary-foreground",
        "oklch(0.205 0 0)",
        "oklch(0.985 0 0)",
    ),
    ("muted", "oklch(0.97 0 0)", "oklch(0.269 0 0)"),
    ("muted-foreground", "oklch(0.556 0 0)", "oklch(0.708 0 0)"),
    ("accent", "oklch(0.97 0 0)", "oklch(0.269 0 0)"),
    ("accent-foreground", "oklch(0.205 0 0)", "oklch(0.985 0 0)"),
    (
        "destructive",
        "oklch(0.577 0.245 27.325)",
        "oklch(0.704 0.191 22.216)",
    ),
    ("border", "oklch(0.922 0 0)", "oklch(1 0 0 / 10%)"),
    ("input", "oklch(0.922 0 0)", "oklch(1 0 0 / 15%)"),
    ("ring", "oklch(0.708 0 0)", "oklch(0.556 0 0)"),
    ("chart-1", "oklch(0.87 0 0)", "oklch(0.87 0 0)"),
    ("chart-2", "oklch(0.556 0 0)", "oklch(0.556 0 0)"),
    ("chart-3", "oklch(0.439 0 0)", "oklch(0.439 0 0)"),
    ("chart-4", "oklch(0.371 0 0)", "oklch(0.371 0 0)"),
    ("chart-5", "oklch(0.269 0 0)", "oklch(0.269 0 0)"),
    ("sidebar", "oklch(0.985 0 0)", "oklch(0.205 0 0)"),
    ("sidebar-foreground", "oklch(0.145 0 0)", "oklch(0.985 0 0)"),
    (
        "sidebar-primary",
        "oklch(0.205 0 0)",
        "oklch(0.488 0.243 264.376)",
    ),
    (
        "sidebar-primary-foreground",
        "oklch(0.985 0 0)",
        "oklch(0.985 0 0)",
    ),
    ("sidebar-accent", "oklch(0.97 0 0)", "oklch(0.269 0 0)"),
    (
        "sidebar-accent-foreground",
        "oklch(0.205 0 0)",
        "oklch(0.985 0 0)",
    ),
    ("sidebar-border", "oklch(0.922 0 0)", "oklch(1 0 0 / 10%)"),
    ("sidebar-ring", "oklch(0.708 0 0)", "oklch(0.556 0 0)"),
];

/// Tailwind palette values the components use directly (`emerald-500`,
/// `amber-500`, `red-500`, `blue-500`).
pub const EMERALD_500: &str = "#10b981";
pub const AMBER_500: &str = "#f59e0b";
pub const RED_500: &str = "#ef4444";
pub const BLUE_500: &str = "#3b82f6";

/// A parsed color: sRGB channels 0..=255 and alpha 0..=1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: f32,
}

impl Rgba8 {
    /// `#rrggbb`, or `#rrggbbaa` when not opaque.
    pub fn hex(self) -> String {
        if self.a >= 0.999 {
            format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
        } else {
            format!(
                "#{:02x}{:02x}{:02x}{:02x}",
                self.r,
                self.g,
                self.b,
                (self.a * 255.0).round() as u8
            )
        }
    }

    pub fn with_alpha(self, a: f32) -> Rgba8 {
        Rgba8 { a, ..self }
    }

    pub fn to_hsla(self) -> Hsla {
        let rgba = gpui::Rgba {
            r: self.r as f32 / 255.0,
            g: self.g as f32 / 255.0,
            b: self.b as f32 / 255.0,
            a: self.a,
        };
        rgba.into()
    }
}

fn oklch_to_srgb(l: f64, c: f64, h_deg: f64) -> (u8, u8, u8) {
    let h = h_deg.to_radians();
    let (a, b) = (c * h.cos(), c * h.sin());
    let l_ = (l + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
    let m_ = (l - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
    let s_ = (l - 0.089_484_177_5 * a - 1.291_485_548_0 * b).powi(3);
    let lin = [
        4.076_741_662_1 * l_ - 3.307_711_591_3 * m_ + 0.230_969_929_2 * s_,
        -1.268_438_004_6 * l_ + 2.609_757_401_1 * m_ - 0.341_319_396_5 * s_,
        -0.004_196_086_3 * l_ - 0.703_418_614_7 * m_ + 1.707_614_701_0 * s_,
    ];
    let enc = |v: f64| {
        let v = v.clamp(0.0, 1.0);
        let g = if v <= 0.003_130_8 {
            12.92 * v
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        };
        (g * 255.0).round().clamp(0.0, 255.0) as u8
    };
    (enc(lin[0]), enc(lin[1]), enc(lin[2]))
}

/// Parses `oklch(L C H [/ A])` (A a number or a percentage) or `#rrggbb[aa]`.
pub fn parse_color(s: &str) -> Option<Rgba8> {
    let s = s.trim();
    if let Some(hex) = s.strip_prefix('#') {
        let n = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
        return match hex.len() {
            6 => Some(Rgba8 {
                r: n(0)?,
                g: n(2)?,
                b: n(4)?,
                a: 1.0,
            }),
            8 => Some(Rgba8 {
                r: n(0)?,
                g: n(2)?,
                b: n(4)?,
                a: n(6)? as f32 / 255.0,
            }),
            _ => None,
        };
    }
    let inner = s.strip_prefix("oklch(")?.strip_suffix(')')?;
    let (color, alpha) = match inner.split_once('/') {
        Some((c, a)) => (c, Some(a.trim())),
        None => (inner, None),
    };
    let mut it = color.split_whitespace().map(|v| v.parse::<f64>());
    let (l, c, h) = (it.next()?.ok()?, it.next()?.ok()?, it.next()?.ok()?);
    let a = match alpha {
        None => 1.0,
        Some(a) => match a.strip_suffix('%') {
            Some(p) => p.trim().parse::<f32>().ok()? / 100.0,
            None => a.parse::<f32>().ok()?,
        },
    };
    let (r, g, b) = oklch_to_srgb(l, c, h);
    Some(Rgba8 { r, g, b, a })
}

/// A token's color in one mode.
pub fn token(name: &str, dark: bool) -> Rgba8 {
    let (_, light, dk) = TOKENS
        .iter()
        .find(|(n, _, _)| *n == name)
        .unwrap_or_else(|| panic!("unknown token {name}"));
    parse_color(if dark { dk } else { light }).expect("token color")
}

/// `workspaceTint`: the color at `percent` strength over whatever is behind
/// it (`color-mix(in oklab, <color> N%, transparent)`), a soft tint in both
/// themes. `color` is "#rrggbb"; unparsable colors give `None`.
pub fn workspace_tint(color: &str, percent: f32) -> Option<Hsla> {
    Some(parse_color(color)?.with_alpha(percent / 100.0).to_hsla())
}

/// A "#rrggbb" workspace color as an opaque color.
pub fn workspace_color(color: &str) -> Option<Hsla> {
    Some(parse_color(color)?.to_hsla())
}

/// The theme JSON (a gpui-component `ThemeSet`) for both modes.
pub fn theme_set_json() -> String {
    serde_json::json!({
        "name": "Workspace Manager",
        "themes": [theme_config(false), theme_config(true)],
    })
    .to_string()
}

fn theme_config(dark: bool) -> serde_json::Value {
    let t = |n: &str| token(n, dark);
    let hex = |c: Rgba8| c.hex();
    // shadcn's `bg-primary/90`-style hover and active states.
    let hover = |c: Rgba8| c.with_alpha(0.9).hex();
    let active = |c: Rgba8| c.with_alpha(0.8).hex();
    let hover_bg = |c: Rgba8| c.with_alpha(0.8).hex();

    let primary = t("primary");
    let secondary = t("secondary");
    let destructive = t("destructive");
    let accent = t("accent");
    let muted = t("muted");
    let danger_fg = parse_color("#fafafa").unwrap();

    serde_json::json!({
        "name": if dark { DARK_NAME } else { LIGHT_NAME },
        "mode": if dark { "dark" } else { "light" },
        "font.size": FONT_SIZE,
        "font.family": super::fonts::FAMILY,
        "radius": RADIUS,
        "radius.lg": RADIUS_LG,
        "shadow": false,
        "colors": {
            "background": hex(t("background")),
            "foreground": hex(t("foreground")),
            "border": hex(t("border")),
            "input.border": hex(t("input")),
            "ring": hex(t("ring")),
            "caret": hex(t("foreground")),
            "selection.background": primary.with_alpha(0.25).hex(),
            "primary.background": hex(primary),
            "primary.foreground": hex(t("primary-foreground")),
            "primary.hover.background": hover(primary),
            "primary.active.background": active(primary),
            "secondary.background": hex(secondary),
            "secondary.foreground": hex(t("secondary-foreground")),
            "secondary.hover.background": hover_bg(secondary),
            "secondary.active.background": hover_bg(secondary),
            "muted.background": hex(muted),
            "muted.foreground": hex(t("muted-foreground")),
            "accent.background": hex(accent),
            "accent.foreground": hex(t("accent-foreground")),
            "popover.background": hex(t("popover")),
            "popover.foreground": hex(t("popover-foreground")),
            "danger.background": hex(destructive),
            "danger.foreground": hex(danger_fg),
            "danger.hover.background": hover(destructive),
            "danger.active.background": active(destructive),
            "success.background": EMERALD_500,
            "success.foreground": "#ffffff",
            "success.hover.background": "#10b981e6",
            "success.active.background": "#10b981cc",
            "warning.background": AMBER_500,
            "warning.foreground": "#ffffff",
            "warning.hover.background": "#f59e0be6",
            "warning.active.background": "#f59e0bcc",
            "info.background": BLUE_500,
            "info.foreground": "#ffffff",
            "info.hover.background": "#3b82f6e6",
            "info.active.background": "#3b82f6cc",
            "link": BLUE_500,
            "list.background": hex(t("background")),
            "list.hover.background": hex(accent),
            "list.active.background": hex(accent),
            "list.even.background": hex(t("background")),
            "list.head.background": hex(muted),
            "table.background": hex(t("background")),
            "table.head.background": hex(muted),
            "table.head.foreground": hex(t("muted-foreground")),
            "table.hover.background": muted.with_alpha(0.5).hex(),
            "table.active.background": hex(accent),
            "table.row.border": hex(t("border")),
            "tab_bar.background": hex(muted),
            "tab_bar.segmented.background": hex(muted),
            "tab.background": "#00000000",
            "tab.foreground": hex(t("muted-foreground")),
            "tab.active.background": hex(t("background")),
            "tab.active.foreground": hex(t("foreground")),
            "sidebar.background": hex(t("sidebar")),
            "sidebar.foreground": hex(t("sidebar-foreground")),
            "sidebar.primary.background": hex(t("sidebar-primary")),
            "sidebar.primary.foreground": hex(t("sidebar-primary-foreground")),
            "sidebar.accent.background": hex(t("sidebar-accent")),
            "sidebar.accent.foreground": hex(t("sidebar-accent-foreground")),
            "sidebar.border": hex(t("sidebar-border")),
            "chart.1": hex(t("chart-1")),
            "chart.2": hex(t("chart-2")),
            "chart.3": hex(t("chart-3")),
            "chart.4": hex(t("chart-4")),
            "chart.5": hex(t("chart-5")),
            "drag.border": hex(t("ring")),
            "drop_target.background": accent.with_alpha(0.6).hex(),
            "switch.background": hex(t("input")),
            "scrollbar.thumb.background": hex(t("muted-foreground")),
        },
        // Without a `highlight` section gpui-component keeps its startup
        // highlight theme (its default light one) in both modes, so the code
        // editors need their own per mode. The editor background is left out:
        // it falls back to the input background like every other field.
        "highlight": { "syntax": syntax_colors(dark) },
    })
}

/// Code colors for the editors (template editor and preview): GitHub's
/// Primer light and dark syntax palettes, which are made for white and
/// near-black neutral backgrounds like ours. The names are the highlight
/// names gpui-component maps grammar scopes onto; a dotted name with no entry
/// falls back to its first segment (`comment.doc` to `comment`).
fn syntax_colors(dark: bool) -> serde_json::Value {
    struct Palette {
        comment: &'static str,
        keyword: &'static str,
        string: &'static str,
        escape: &'static str,
        constant: &'static str,
        function: &'static str,
        type_: &'static str,
        tag: &'static str,
    }
    let p = if dark {
        Palette {
            comment: "#8b949e",
            keyword: "#ff7b72",
            string: "#a5d6ff",
            escape: "#7ee787",
            constant: "#79c0ff",
            function: "#d2a8ff",
            type_: "#ffa657",
            tag: "#7ee787",
        }
    } else {
        Palette {
            comment: "#6e7781",
            keyword: "#cf222e",
            string: "#0a3069",
            escape: "#116329",
            constant: "#0550ae",
            function: "#8250df",
            type_: "#953800",
            tag: "#116329",
        }
    };
    let c = |color: &str| serde_json::json!({ "color": color });
    serde_json::json!({
        "comment": { "color": p.comment, "font_style": "italic" },
        "keyword": c(p.keyword),
        "operator": c(p.keyword),
        "preproc": c(p.keyword),
        "string": c(p.string),
        "string.escape": c(p.escape),
        "string.regex": c(p.escape),
        "string.special": c(p.escape),
        "text.literal": c(p.string),
        "text.code.span": c(p.string),
        "link_uri": { "color": p.string, "font_style": "italic" },
        "number": c(p.constant),
        "boolean": c(p.constant),
        "constant": c(p.constant),
        "attribute": c(p.constant),
        "property": c(p.constant),
        "variable.special": c(p.constant),
        "title": { "color": p.constant, "font_weight": 600 },
        "function": c(p.function),
        "constructor": c(p.function),
        "type": c(p.type_),
        "label": c(p.type_),
        // Dotenv keys and other assigned names: they carry the template.
        "variable": c(p.type_),
        "tag": c(p.tag),
        "emphasis": { "font_style": "italic" },
        "emphasis.strong": { "font_weight": 700 },
    })
}

/// Registers the themes with gpui-component. Call once after
/// `gpui_component::init`.
pub fn install(cx: &mut App) {
    let json = theme_set_json();
    let registry = ThemeRegistry::global_mut(cx);
    if let Err(e) = registry.load_themes_from_str(&json) {
        tracing::error!("loading the Workspace Manager theme: {e}");
        return;
    }
    let light = registry.themes().get(LIGHT_NAME).cloned();
    let dark = registry.themes().get(DARK_NAME).cloned();
    if let (Some(light), Some(dark)) = (light, dark) {
        let theme = Theme::global_mut(cx);
        theme.light_theme = light;
        theme.dark_theme = dark;
    }
}

/// The mode a preference resolves to under the given OS appearance.
pub fn resolve(pref: ThemePref, system: WindowAppearance) -> ThemeMode {
    match pref {
        ThemePref::Light => ThemeMode::Light,
        ThemePref::Dark => ThemeMode::Dark,
        ThemePref::System => match system {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => ThemeMode::Dark,
            _ => ThemeMode::Light,
        },
    }
}

/// Applies a preference to the app (and every window).
pub fn apply(pref: ThemePref, window: Option<&mut Window>, cx: &mut App) {
    let appearance = window
        .as_ref()
        .map(|w| w.appearance())
        .unwrap_or_else(|| cx.window_appearance());
    Theme::change(resolve(pref, appearance), None, cx);
}

/// What `toggleTheme` switches to: dark becomes light, light becomes dark,
/// and "system" becomes the opposite of the current OS appearance.
pub fn toggled(pref: ThemePref, system_dark: bool) -> ThemePref {
    match pref {
        ThemePref::Dark => ThemePref::Light,
        ThemePref::Light => ThemePref::Dark,
        ThemePref::System => {
            if system_dark {
                ThemePref::Light
            } else {
                ThemePref::Dark
            }
        }
    }
}

/// The terminal palette that goes with a mode.
pub fn terminal_palette(dark: bool) -> Palette {
    if dark {
        Palette::dark()
    } else {
        Palette::light()
    }
}

/// Transparent black, for borders and backgrounds that should vanish.
pub fn transparent() -> Hsla {
    hsla(0., 0., 0., 0.)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex_of(s: &str) -> String {
        parse_color(s).unwrap().hex()
    }

    #[test]
    fn oklch_matches_the_known_neutral_scale() {
        // shadcn's neutral palette: white, neutral-950, neutral-50, ... neutral-400.
        assert_eq!(hex_of("oklch(1 0 0)"), "#ffffff");
        assert_eq!(hex_of("oklch(0.145 0 0)"), "#0a0a0a");
        assert_eq!(hex_of("oklch(0.985 0 0)"), "#fafafa");
        assert_eq!(hex_of("oklch(0.97 0 0)"), "#f5f5f5");
        assert_eq!(hex_of("oklch(0.922 0 0)"), "#e5e5e5");
        assert_eq!(hex_of("oklch(0.205 0 0)"), "#171717");
        assert_eq!(hex_of("oklch(0.269 0 0)"), "#262626");
        assert_eq!(hex_of("oklch(0.556 0 0)"), "#737373");
        assert_eq!(hex_of("oklch(0.708 0 0)"), "#a1a1a1");
    }

    #[test]
    fn chromatic_and_alpha_tokens() {
        // Tailwind red-600 (the light destructive) is #dc2626-ish.
        let c = parse_color("oklch(0.577 0.245 27.325)").unwrap();
        assert!(c.r > 200 && c.g < 60 && c.b < 60, "{c:?}");
        let a = parse_color("oklch(1 0 0 / 10%)").unwrap();
        assert_eq!(a.hex(), "#ffffff1a");
        assert!((a.a - 0.1).abs() < 1e-6);
        assert!(parse_color("oklch(1 0)").is_none());
        assert!(parse_color("rgb(1,2,3)").is_none());
        assert_eq!(parse_color("#3b82f6").unwrap().hex(), "#3b82f6");
    }

    #[test]
    fn every_token_parses_and_the_set_is_valid_theme_json() {
        for (name, light, dark) in TOKENS {
            assert!(parse_color(light).is_some(), "{name} light");
            assert!(parse_color(dark).is_some(), "{name} dark");
        }
        let set: gpui_component::ThemeSet = serde_json::from_str(&theme_set_json()).unwrap();
        assert_eq!(set.themes.len(), 2);
        assert!(!set.themes[0].mode.is_dark());
        assert!(set.themes[1].mode.is_dark());
        assert_eq!(set.themes[0].radius, Some(RADIUS));
        assert!(set.themes[1].colors.background.is_some());
    }

    /// The code editors follow the mode: each theme carries its own syntax
    /// colors, and switching modes swaps them (without a `highlight` section
    /// gpui-component kept its light ones in dark mode).
    #[gpui::test]
    fn code_colors_follow_the_mode(cx: &mut gpui::TestAppContext) {
        let keyword = |cx: &mut gpui::TestAppContext| {
            cx.update(|cx| {
                let theme = Theme::global(cx);
                let style = theme.highlight_theme.style("keyword").expect("keyword");
                (
                    theme.highlight_theme.appearance,
                    style.color.expect("color"),
                )
            })
        };
        cx.update(|cx| {
            gpui_component::init(cx);
            install(cx);
            Theme::change(ThemeMode::Dark, None, cx);
        });
        let (mode, dark) = keyword(cx);
        assert!(mode.is_dark());
        assert_eq!(dark, parse_color("#ff7b72").unwrap().to_hsla());
        // A dotted name without its own entry uses its first segment.
        cx.update(|cx| {
            let theme = Theme::global(cx);
            assert_eq!(
                theme.highlight_theme.style("comment.doc"),
                theme.highlight_theme.style("comment")
            );
        });

        cx.update(|cx| Theme::change(ThemeMode::Light, None, cx));
        let (mode, light) = keyword(cx);
        assert!(!mode.is_dark());
        assert_eq!(light, parse_color("#cf222e").unwrap().to_hsla());
    }

    #[test]
    fn tint_is_a_low_alpha_color() {
        let t = workspace_tint("#3b82f6", 5.0).unwrap();
        assert!((t.a - 0.05).abs() < 1e-3);
        assert!(workspace_tint("blue", 5.0).is_none());
    }

    #[test]
    fn preference_resolution_and_toggle() {
        assert_eq!(
            resolve(ThemePref::Dark, WindowAppearance::Light),
            ThemeMode::Dark
        );
        assert_eq!(
            resolve(ThemePref::Light, WindowAppearance::Dark),
            ThemeMode::Light
        );
        assert_eq!(
            resolve(ThemePref::System, WindowAppearance::Dark),
            ThemeMode::Dark
        );
        assert_eq!(
            resolve(ThemePref::System, WindowAppearance::Light),
            ThemeMode::Light
        );
        assert_eq!(toggled(ThemePref::Dark, false), ThemePref::Light);
        assert_eq!(toggled(ThemePref::Light, true), ThemePref::Dark);
        assert_eq!(toggled(ThemePref::System, true), ThemePref::Light);
        assert_eq!(toggled(ThemePref::System, false), ThemePref::Dark);
    }
}
