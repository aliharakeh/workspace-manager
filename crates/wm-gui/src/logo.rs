//! Workspace logo scaling (`readLogoFile` in `frontend/lib/workspace-logo.ts`):
//! an uploaded image is scaled to fit 128x128, centred on a transparent
//! square, and saved as a PNG.

use std::io::Cursor;

use image::imageops::{self, FilterType};
use image::{ImageFormat, Rgba, RgbaImage};

/// The side, in pixels, an uploaded logo is scaled to before it is saved.
pub const LOGO_SIZE: u32 = 128;

const UNREADABLE: &str = "That image could not be read";

/// Reads a PNG, JPEG or GIF and returns a `LOGO_SIZE` square PNG.
pub fn scale_logo(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let img = image::load_from_memory(bytes).map_err(|_| UNREADABLE.to_string())?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 {
        return Err(UNREADABLE.into());
    }
    let (dw, dh) = fit(w, h);
    let resized = imageops::resize(&rgba, dw, dh, FilterType::Lanczos3);
    let mut canvas = RgbaImage::from_pixel(LOGO_SIZE, LOGO_SIZE, Rgba([0, 0, 0, 0]));
    imageops::replace(
        &mut canvas,
        &resized,
        i64::from((LOGO_SIZE - dw) / 2),
        i64::from((LOGO_SIZE - dh) / 2),
    );
    let mut out = Vec::new();
    canvas
        .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

/// The scaled logo as the PNG data URL the daemon's `logo_data` takes.
pub fn logo_data_url(bytes: &[u8]) -> Result<String, String> {
    use base64::Engine as _;
    let png = scale_logo(bytes)?;
    Ok(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png)
    ))
}

/// The size the image is drawn at: it fits the square, keeps its aspect
/// ratio and is at least 1px on each side.
pub fn fit(w: u32, h: u32) -> (u32, u32) {
    let side = f64::from(LOGO_SIZE);
    let scale = (side / f64::from(w)).min(side / f64::from(h));
    let clamp = |v: u32| ((f64::from(v) * scale).round() as u32).clamp(1, LOGO_SIZE);
    (clamp(w), clamp(h))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32, color: [u8; 4]) -> Vec<u8> {
        let img = RgbaImage::from_pixel(w, h, Rgba(color));
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .unwrap();
        out
    }

    #[test]
    fn fit_keeps_the_aspect_ratio() {
        assert_eq!(fit(256, 128), (128, 64));
        assert_eq!(fit(100, 400), (32, 128));
        // Small images are scaled up, like the canvas did.
        assert_eq!(fit(64, 64), (128, 128));
        assert_eq!(fit(1, 1000), (1, 128));
    }

    #[test]
    fn output_is_a_square_png_with_transparent_bars() {
        let out = scale_logo(&png(200, 100, [255, 0, 0, 255])).unwrap();
        let img = image::load_from_memory(&out).unwrap().to_rgba8();
        assert_eq!(img.dimensions(), (LOGO_SIZE, LOGO_SIZE));
        assert_eq!(img.get_pixel(64, 64).0, [255, 0, 0, 255]);
        assert_eq!(img.get_pixel(64, 2).0[3], 0, "letterbox is transparent");
        assert_eq!(img.get_pixel(64, 125).0[3], 0);
    }

    #[test]
    fn garbage_is_refused() {
        assert_eq!(scale_logo(b"not an image").unwrap_err(), UNREADABLE);
    }
}
