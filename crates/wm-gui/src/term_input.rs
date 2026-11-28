//! Keystrokes to the bytes a terminal program expects (what xterm.js's
//! `onData` produced for the blueprint run). Pure, so it is tested without a
//! window. Used by an interactive [`crate::terminal_view::TerminalView`].

/// The modifier keys of a keystroke.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mods {
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
    pub platform: bool,
}

/// What a key sends. `key` is GPUI's key name ("enter", "a", "f5"),
/// `key_char` the text it types. `None`: nothing to send (a bare modifier, a
/// shortcut of the app).
pub fn encode(key: &str, key_char: Option<&str>, m: Mods) -> Option<String> {
    if m.platform {
        return None;
    }
    let named = match key {
        "enter" => Some("\r"),
        "tab" if m.shift => Some("\x1b[Z"),
        "tab" => Some("\t"),
        "escape" => Some("\x1b"),
        "backspace" => Some("\x7f"),
        "delete" => Some("\x1b[3~"),
        "insert" => Some("\x1b[2~"),
        "up" => Some("\x1b[A"),
        "down" => Some("\x1b[B"),
        "right" => Some("\x1b[C"),
        "left" => Some("\x1b[D"),
        "home" => Some("\x1b[H"),
        "end" => Some("\x1b[F"),
        "pageup" => Some("\x1b[5~"),
        "pagedown" => Some("\x1b[6~"),
        "space" if !m.control => Some(" "),
        _ => None,
    };
    if let Some(seq) = named {
        return Some(if m.alt && !seq.starts_with('\x1b') {
            format!("\x1b{seq}")
        } else {
            seq.to_string()
        });
    }
    if key == "space" && m.control {
        return Some("\0".to_string());
    }
    if m.control {
        let mut chars = key.chars();
        let c = chars.next()?;
        if chars.next().is_none() && c.is_ascii_alphabetic() {
            let code = (c.to_ascii_lowercase() as u8) - b'a' + 1;
            return Some(char::from(code).to_string());
        }
        return match c {
            '[' if key.len() == 1 => Some("\x1b".into()),
            '\\' if key.len() == 1 => Some("\x1c".into()),
            ']' if key.len() == 1 => Some("\x1d".into()),
            _ => None,
        };
    }
    let text = key_char.filter(|t| !t.is_empty() && !t.chars().any(char::is_control))?;
    Some(if m.alt {
        format!("\x1b{text}")
    } else {
        text.to_string()
    })
}

/// Text pasted into the terminal, in bracketed paste form when the program
/// asked for it. Control characters other than line breaks are dropped so a
/// paste cannot smuggle an escape sequence in.
pub fn paste(text: &str, bracketed: bool) -> String {
    let clean: String = text
        .replace("\r\n", "\r")
        .replace('\n', "\r")
        .chars()
        .filter(|c| *c == '\r' || *c == '\t' || !c.is_control())
        .collect();
    if bracketed {
        format!("\x1b[200~{clean}\x1b[201~")
    } else {
        clean
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Mods = Mods {
        control: false,
        alt: false,
        shift: false,
        platform: false,
    };

    #[test]
    fn printable_keys_send_their_text() {
        assert_eq!(encode("a", Some("a"), NONE).as_deref(), Some("a"));
        assert_eq!(
            encode(
                "a",
                Some("A"),
                Mods {
                    shift: true,
                    ..NONE
                }
            )
            .as_deref(),
            Some("A")
        );
        assert_eq!(encode("space", Some(" "), NONE).as_deref(), Some(" "));
        assert_eq!(encode("é", Some("é"), NONE).as_deref(), Some("é"));
    }

    #[test]
    fn named_keys_send_escape_sequences() {
        assert_eq!(encode("enter", Some("\n"), NONE).as_deref(), Some("\r"));
        assert_eq!(encode("up", None, NONE).as_deref(), Some("\x1b[A"));
        assert_eq!(encode("backspace", None, NONE).as_deref(), Some("\x7f"));
        assert_eq!(
            encode(
                "tab",
                None,
                Mods {
                    shift: true,
                    ..NONE
                }
            )
            .as_deref(),
            Some("\x1b[Z")
        );
    }

    #[test]
    fn control_letters_send_control_codes() {
        let ctrl = Mods {
            control: true,
            ..NONE
        };
        assert_eq!(encode("c", Some("c"), ctrl).as_deref(), Some("\x03"));
        assert_eq!(encode("d", None, ctrl).as_deref(), Some("\x04"));
        assert_eq!(encode("z", None, ctrl).as_deref(), Some("\x1a"));
        assert_eq!(encode("space", None, ctrl).as_deref(), Some("\0"));
    }

    #[test]
    fn alt_prefixes_escape_and_platform_keys_are_the_apps() {
        assert_eq!(
            encode("b", Some("b"), Mods { alt: true, ..NONE }).as_deref(),
            Some("\x1bb")
        );
        assert_eq!(
            encode(
                "c",
                Some("c"),
                Mods {
                    platform: true,
                    ..NONE
                }
            ),
            None
        );
        assert_eq!(encode("shift", None, NONE), None);
        assert_eq!(encode("f5", None, NONE), None);
    }

    #[test]
    fn paste_normalizes_lines_and_strips_controls() {
        assert_eq!(paste("a\r\nb\nc", false), "a\rb\rc");
        assert_eq!(paste("x\x1b[31my", false), "x[31my");
        assert_eq!(paste("hi", true), "\x1b[200~hi\x1b[201~");
    }
}
