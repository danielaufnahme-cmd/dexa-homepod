//! Loading and cropping images for the photo frame, mirror and covers.

use image::imageops::FilterType;
use slint::{Image, Rgb8Pixel, SharedPixelBuffer};

/// Load a small picture file (the Wi-Fi QR code) as it is. None if missing or not a picture.
pub fn load_image_file(path: &str) -> Option<Image> {
    if path.is_empty() {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    Some(Image::from_rgba8(SharedPixelBuffer::clone_from_slice(
        img.as_raw(),
        w,
        h,
    )))
}

/// Decode a picture, cover-crop it to `w`x`h` and (for the mirror) flip it left-right.
pub fn decode_cover_crop(
    bytes: &[u8],
    w: u32,
    h: u32,
    mirror: bool,
) -> Option<SharedPixelBuffer<Rgb8Pixel>> {
    let img = image::load_from_memory(bytes).ok()?;
    let mut fitted = img.resize_to_fill(w, h, FilterType::Triangle).to_rgb8();
    if mirror {
        image::imageops::flip_horizontal_in_place(&mut fitted);
    }
    Some(SharedPixelBuffer::clone_from_slice(fitted.as_raw(), w, h))
}
