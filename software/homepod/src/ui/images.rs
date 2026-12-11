//! Cover, recipe photo and wallpaper decoding into Slint pixel buffers (rounded, premultiplied).

use super::*;

pub(super) const COVER_SIZE_PX: u32 = 142;
pub(super) const COVER_RADIUS_PX: u32 = 12;
pub(super) const MINI_COVER_SIZE_PX: u32 = 36;
pub(super) const MINI_COVER_RADIUS_PX: u32 = 8;
pub(super) const RECIPE_PHOTO_MAX_W: u32 = 440;
pub(super) const RECIPE_PHOTO_MAX_H: u32 = 260;
pub(super) const RECIPE_PHOTO_RADIUS_PX: u32 = 8;
pub(super) const MAX_COVER_BYTES: usize = 8 * 1024 * 1024;

/// Decode cover bytes, downscale to `px`x`px` (saving Pi RAM), extract the palette and bake
/// premultiplied rounded corners for Slint's software renderer.
#[cfg(test)]
pub fn decode_cover_image(
    bytes: &[u8],
    px: u32,
    radius: u32,
) -> Option<(SharedPixelBuffer<Rgba8Pixel>, palette::CoverPalette)> {
    let img = image::load_from_memory(bytes).ok()?;
    let resized = img.resize_to_fill(px, px, FilterType::Triangle).to_rgba8();
    let cover_pal = palette::palette_from_pixels(resized.as_raw());
    let buf = round_and_premultiply(&resized, radius);
    Some((buf, cover_pal))
}

/// Decode cover once into `(full_cover 142x142 r=12, mini_cover 36x36 r=8, palette)`.
pub fn decode_cover_pair(
    bytes: &[u8],
) -> Option<(
    SharedPixelBuffer<Rgba8Pixel>,
    SharedPixelBuffer<Rgba8Pixel>,
    palette::CoverPalette,
)> {
    // Sizes are logical px: decode at the screen scale so covers stay sharp at 1.5x.
    let img = image::load_from_memory(bytes).ok()?;
    let full_px = pack::px(COVER_SIZE_PX);
    let mini_px = pack::px(MINI_COVER_SIZE_PX);
    let full_rgba = img
        .resize_to_fill(full_px, full_px, FilterType::Triangle)
        .to_rgba8();
    let cover_pal = palette::palette_from_pixels(full_rgba.as_raw());
    let full_buf = round_and_premultiply(&full_rgba, pack::px(COVER_RADIUS_PX));
    let mini_rgba = image::imageops::resize(&full_rgba, mini_px, mini_px, FilterType::Triangle);
    let mini_buf = round_and_premultiply(&mini_rgba, pack::px(MINI_COVER_RADIUS_PX));
    Some((full_buf, mini_buf, cover_pal))
}

/// Decode recipe dish photo, preserving aspect ratio within 440x260 to save Pi RAM.
pub fn decode_recipe_photo(bytes: &[u8]) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    let img = image::load_from_memory(bytes).ok()?;
    let resized = img
        .resize(
            pack::px(RECIPE_PHOTO_MAX_W),
            pack::px(RECIPE_PHOTO_MAX_H),
            FilterType::Triangle,
        )
        .to_rgba8();
    Some(round_and_premultiply(
        &resized,
        pack::px(RECIPE_PHOTO_RADIUS_PX),
    ))
}

pub(super) async fn fetch_image_bytes(http: &reqwest::Client, source: &str) -> Option<Vec<u8>> {
    if source.starts_with("http://") || source.starts_with("https://") {
        match http.get(source).send().await {
            Ok(resp) if resp.status().is_success() => match resp.bytes().await {
                Ok(b) if b.len() <= MAX_COVER_BYTES => Some(b.to_vec()),
                _ => None,
            },
            _ => None,
        }
    } else {
        tokio::fs::read(source)
            .await
            .ok()
            .filter(|b| b.len() <= MAX_COVER_BYTES)
    }
}

pub(super) fn round_and_premultiply(
    img: &image::RgbaImage,
    radius: u32,
) -> SharedPixelBuffer<Rgba8Pixel> {
    let (w, h) = img.dimensions();
    let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(w, h);
    let out = buf.make_mut_bytes();
    let raw = img.as_raw();
    let r = radius as f32;

    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let mut cov = 1.0f32;
            if radius > 0 {
                let fx = x as f32 + 0.5;
                let fy = y as f32 + 0.5;
                let cx = if fx < r {
                    r
                } else if fx > w as f32 - r {
                    w as f32 - r
                } else {
                    fx
                };
                let cy = if fy < r {
                    r
                } else if fy > h as f32 - r {
                    h as f32 - r
                } else {
                    fy
                };
                let d = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
                cov = (r - d + 0.5).clamp(0.0, 1.0);
            }
            let a = raw[i + 3] as f32 / 255.0 * cov;
            out[i] = (raw[i] as f32 * a).round() as u8;
            out[i + 1] = (raw[i + 1] as f32 * a).round() as u8;
            out[i + 2] = (raw[i + 2] as f32 * a).round() as u8;
            out[i + 3] = (a * 255.0).round() as u8;
        }
    }
    buf
}

/// Decode a wallpaper picture and scale + crop it so it covers `w`×`h` exactly.
pub fn decode_wallpaper(bytes: &[u8], w: u32, h: u32) -> Option<SharedPixelBuffer<Rgb8Pixel>> {
    let img = image::load_from_memory(bytes).ok()?;
    let fitted = img.resize_to_fill(w, h, FilterType::Triangle).to_rgb8();
    Some(SharedPixelBuffer::clone_from_slice(fitted.as_raw(), w, h))
}
