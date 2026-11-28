//! Decisions of the notes panel that need no window: list ordering, the
//! checklist toggle, the footer text, form validation and image checks.
//! (Pure, so tests drive them directly.)

use base64::Engine as _;
use wm_api::types::{Note, NoteItem, NoteSaveInput};

pub const MAX_TITLE: usize = 300;
pub const MAX_CONTENT: usize = 100_000;
pub const MAX_ITEM: usize = 2000;
pub const MAX_ITEMS: usize = 500;
pub const MAX_IMAGE_BYTES: usize = 5 * 1024 * 1024;

/// A saved note goes to the top; the list stays newest first (`saved` in
/// `notes-panel.tsx`).
pub fn upsert(list: &mut Vec<Note>, note: Note) {
    list.retain(|n| n.id != note.id);
    list.insert(0, note);
    list.sort_by_key(|n| std::cmp::Reverse(n.id));
}

/// The checklist with item `index` set to `done`.
pub fn toggled(items: &[NoteItem], index: usize, done: bool) -> Vec<NoteItem> {
    items
        .iter()
        .enumerate()
        .map(|(i, item)| NoteItem {
            done: if i == index { done } else { item.done },
            ..item.clone()
        })
        .collect()
}

/// "2/5 done", or "Note" without a checklist.
pub fn footer(note: &Note) -> String {
    if note.items.is_empty() {
        "Note".to_string()
    } else {
        let done = note.items.iter().filter(|i| i.done).count();
        format!("{done}/{} done", note.items.len())
    }
}

/// The form's fields as the user left them.
pub struct Form<'a> {
    pub title: &'a str,
    pub content: &'a str,
    pub items: &'a [(String, bool)],
    /// `None` keeps the image, `Some("")` removes it, base64 replaces it.
    pub image_data: Option<String>,
}

/// Checks the form (the HTML attributes of the React form: `required`,
/// `maxLength`) and builds the request.
pub fn build_input(form: Form) -> Result<NoteSaveInput, String> {
    if form.title.trim().is_empty() {
        return Err("Give this note a title.".into());
    }
    if form.title.chars().count() > MAX_TITLE {
        return Err(format!("The title can have up to {MAX_TITLE} characters."));
    }
    if form.content.chars().count() > MAX_CONTENT {
        return Err(format!(
            "The content can have up to {MAX_CONTENT} characters."
        ));
    }
    if form.items.len() > MAX_ITEMS {
        return Err(format!("A checklist can have up to {MAX_ITEMS} items."));
    }
    let mut items = Vec::with_capacity(form.items.len());
    for (i, (text, done)) in form.items.iter().enumerate() {
        if text.trim().is_empty() {
            return Err(format!("Checklist item {} is empty.", i + 1));
        }
        if text.chars().count() > MAX_ITEM {
            return Err(format!(
                "Checklist item {} can have up to {MAX_ITEM} characters.",
                i + 1
            ));
        }
        items.push(NoteItem {
            text: text.clone(),
            done: *done,
        });
    }
    Ok(NoteSaveInput {
        title: form.title.to_string(),
        content: form.content.to_string(),
        items,
        image_data: form.image_data,
    })
}

/// "image/png" etc. from the first bytes; the daemon takes these three.
pub fn sniff_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF8") {
        Some("image/gif")
    } else {
        None
    }
}

/// Validates an image's size and type; returns the base64 the daemon takes in
/// `image_data`. (`chooseImage` checks the size first, then reads.)
pub fn image_to_base64(bytes: &[u8]) -> Result<String, String> {
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err("Choose an image up to 5 MB.".into());
    }
    if sniff_mime(bytes).is_none() {
        return Err("Choose a PNG, JPEG or GIF image.".into());
    }
    Ok(base64::engine::general_purpose::STANDARD.encode(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: i64) -> Note {
        Note {
            id,
            title: format!("n{id}"),
            ..Default::default()
        }
    }

    fn item(text: &str, done: bool) -> NoteItem {
        NoteItem {
            text: text.into(),
            done,
        }
    }

    #[test]
    fn saved_notes_stay_newest_first_without_duplicates() {
        let mut list = vec![note(3), note(1)];
        upsert(&mut list, note(2));
        assert_eq!(list.iter().map(|n| n.id).collect::<Vec<_>>(), [3, 2, 1]);
        let mut edited = note(1);
        edited.title = "edited".into();
        upsert(&mut list, edited);
        assert_eq!(list.len(), 3);
        assert_eq!(list[2].title, "edited");
    }

    #[test]
    fn toggling_changes_one_item() {
        let items = vec![item("a", false), item("b", false)];
        let next = toggled(&items, 1, true);
        assert!(!next[0].done && next[1].done);
        assert_eq!(next[1].text, "b");
    }

    #[test]
    fn footer_counts_done_items() {
        let mut n = note(1);
        assert_eq!(footer(&n), "Note");
        n.items = vec![item("a", true), item("b", false), item("c", true)];
        assert_eq!(footer(&n), "2/3 done");
    }

    #[test]
    fn form_needs_a_title_and_filled_items() {
        let ok = build_input(Form {
            title: "T",
            content: "c",
            items: &[("x".into(), true)],
            image_data: None,
        })
        .unwrap();
        assert_eq!(ok.items, vec![item("x", true)]);
        assert!(ok.image_data.is_none());
        assert!(
            build_input(Form {
                title: "  ",
                content: "",
                items: &[],
                image_data: None
            })
            .is_err()
        );
        let err = build_input(Form {
            title: "T",
            content: "",
            items: &[("a".into(), false), (" ".into(), false)],
            image_data: None,
        })
        .unwrap_err();
        assert_eq!(err, "Checklist item 2 is empty.");
    }

    #[test]
    fn form_limits_follow_the_react_form() {
        let long = "x".repeat(MAX_TITLE + 1);
        assert!(
            build_input(Form {
                title: &long,
                content: "",
                items: &[],
                image_data: None
            })
            .is_err()
        );
        let items: Vec<(String, bool)> =
            (0..=MAX_ITEMS).map(|_| ("a".to_string(), false)).collect();
        assert!(
            build_input(Form {
                title: "T",
                content: "",
                items: &items,
                image_data: None
            })
            .is_err()
        );
    }

    #[test]
    fn image_data_is_kept_removed_or_replaced() {
        let removed = build_input(Form {
            title: "T",
            content: "",
            items: &[],
            image_data: Some(String::new()),
        })
        .unwrap();
        assert_eq!(removed.image_data.as_deref(), Some(""));
        let json = serde_json::to_value(
            build_input(Form {
                title: "T",
                content: "",
                items: &[],
                image_data: None,
            })
            .unwrap(),
        )
        .unwrap();
        assert!(json.get("image_data").is_none());
    }

    #[test]
    fn images_are_checked_by_type_and_size() {
        let png = [0x89, b'P', b'N', b'G', 1, 2];
        assert!(image_to_base64(&png).is_ok());
        assert_eq!(sniff_mime(b"GIF89a"), Some("image/gif"));
        assert_eq!(sniff_mime(&[0xff, 0xd8, 0xff, 0xe0]), Some("image/jpeg"));
        assert_eq!(
            image_to_base64(b"<svg/>").unwrap_err(),
            "Choose a PNG, JPEG or GIF image."
        );
        let big = vec![0u8; MAX_IMAGE_BYTES + 1];
        assert_eq!(
            image_to_base64(&big).unwrap_err(),
            "Choose an image up to 5 MB."
        );
    }
}
