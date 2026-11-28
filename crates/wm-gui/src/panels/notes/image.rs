//! Note images: the attachment view (`NoteImage` of `notes-panel.tsx`), the
//! file picker and the clipboard paste.

use std::sync::Arc;

use gpui::{
    AnyElement, AsyncApp, ClipboardEntry, ClipboardItem, Context, Image, ImageFormat,
    IntoElement as _, ObjectFit, ParentElement as _, Render, SharedString, Styled as _,
    StyledImage as _, Window, div, img, px,
};

use super::model::{MAX_IMAGE_BYTES, sniff_mime};
use crate::api::Api;
use crate::state::parse_data_url;
use crate::ui::prelude::*;

/// The attachment of one saved note, fetched through `notes.image`.
pub struct NoteImage {
    alt: SharedString,
    state: Fetch,
}

enum Fetch {
    Loading,
    Ready(Arc<Image>),
    Failed(String),
}

impl NoteImage {
    pub fn new(api: Api, app_id: i64, note_id: i64, title: &str, cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            let result = api.notes().image(app_id, note_id).await;
            let _ = this.update(cx, |this, cx| {
                this.state = match result {
                    Ok(data) => match parse_data_url(&data) {
                        Some((format, bytes)) => {
                            Fetch::Ready(Arc::new(Image::from_bytes(format, bytes)))
                        }
                        None => Fetch::Failed("the image could not be decoded".into()),
                    },
                    Err(e) => Fetch::Failed(e.message),
                };
                cx.notify();
            });
        })
        .detach();
        Self {
            alt: format!("Attachment for {title}").into(),
            state: Fetch::Loading,
        }
    }
}

impl Render for NoteImage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let theme = cx.theme().clone();
        match &self.state {
            Fetch::Failed(e) => div()
                .p_3()
                .text_sm()
                .text_color(theme.danger)
                .child(SharedString::from(format!("Image unavailable: {e}")))
                .into_any_element(),
            Fetch::Loading => div()
                .w_full()
                .h(px(120.))
                .bg(theme.muted)
                .into_any_element(),
            Fetch::Ready(image) => preview(image.clone(), &self.alt),
        }
    }
}

/// An image scaled to fit the width (`object-contain`).
pub fn preview(image: Arc<Image>, _alt: &str) -> AnyElement {
    img(image)
        .w_full()
        .max_h(px(240.))
        .object_fit(ObjectFit::Contain)
        .into_any_element()
}

/// The decoded bytes of an image the user picked or pasted.
pub struct Picked {
    pub bytes: Vec<u8>,
    pub image: Arc<Image>,
}

/// Wraps validated bytes as a preview image.
pub fn picked_from_bytes(bytes: Vec<u8>) -> Result<Picked, String> {
    let format = match sniff_mime(&bytes) {
        Some("image/png") => ImageFormat::Png,
        Some("image/jpeg") => ImageFormat::Jpeg,
        Some("image/gif") => ImageFormat::Gif,
        _ => return Err("Choose a PNG, JPEG or GIF image.".into()),
    };
    let image = Arc::new(Image::from_bytes(format, bytes.clone()));
    Ok(Picked { bytes, image })
}

/// An image on the clipboard: `None` when it holds no image.
pub fn from_clipboard(item: &ClipboardItem) -> Option<Result<Picked, String>> {
    item.entries().iter().find_map(|entry| match entry {
        ClipboardEntry::Image(image) => Some(match image.format {
            ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif => {
                if image.bytes.len() > MAX_IMAGE_BYTES {
                    Err("Choose an image up to 5 MB.".to_string())
                } else {
                    picked_from_bytes(image.bytes.clone())
                }
            }
            _ => Err("Paste a PNG, JPEG or GIF image.".to_string()),
        }),
        _ => None,
    })
}

/// The file picker. `Ok(None)`: cancelled. The size is checked before the
/// file is read.
pub async fn pick_file(cx: &mut AsyncApp) -> Result<Option<Picked>, String> {
    let rx = cx.update(|cx| {
        cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose an image".into()),
        })
    });
    let path = match rx.await {
        Ok(Ok(Some(mut v))) => v.pop(),
        Ok(Ok(None)) | Err(_) => None,
        Ok(Err(e)) => return Err(e.to_string()),
    };
    let Some(path) = path else { return Ok(None) };
    let meta = std::fs::metadata(&path).map_err(|_| "Could not read this image.".to_string())?;
    if meta.len() as usize > MAX_IMAGE_BYTES {
        return Err("Choose an image up to 5 MB.".into());
    }
    let bytes = std::fs::read(&path).map_err(|_| "Could not read this image.".to_string())?;
    picked_from_bytes(bytes).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_without_an_image_is_none() {
        assert!(from_clipboard(&ClipboardItem::new_string("hi".into())).is_none());
    }

    #[test]
    fn clipboard_png_is_accepted_and_webp_refused() {
        let png = Image::from_bytes(ImageFormat::Png, vec![0x89, b'P', b'N', b'G', 0]);
        let item = ClipboardItem {
            entries: vec![ClipboardEntry::Image(png)],
        };
        assert!(from_clipboard(&item).unwrap().is_ok());
        let webp = Image::from_bytes(ImageFormat::Webp, vec![1, 2, 3]);
        let item = ClipboardItem {
            entries: vec![ClipboardEntry::Image(webp)],
        };
        assert!(from_clipboard(&item).unwrap().is_err());
    }

    #[test]
    fn picked_bytes_must_be_a_known_format() {
        assert!(picked_from_bytes(b"GIF89a....".to_vec()).is_ok());
        assert!(picked_from_bytes(b"nope".to_vec()).is_err());
    }
}
