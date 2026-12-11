//! Synthetic pictures for the simulator and screenshots: covers, a dish photo and a QR-like code.

use super::*;

/// Generate a rich synthetic sunset/indigo vinyl cover image in memory (112x112).
pub(in crate::ui) fn synthetic_cover_bytes() -> Vec<u8> {
    let mut img = image::RgbaImage::new(224, 224);
    let (cx, cy) = (112.0f32, 112.0f32);
    for y in 0..224u32 {
        for x in 0..224u32 {
            let fx = x as f32;
            let fy = y as f32;
            let t = fy / 224.0;
            // Rich deep indigo-violet to warm coral sunset gradient
            let mut r =
                (28.0 + 185.0 * (1.0 - t).powf(1.4) + 30.0 * (fx / 224.0)).clamp(0.0, 255.0);
            let mut g = (18.0 + 75.0 * (1.0 - (t - 0.35).abs() * 2.0).max(0.0)).clamp(0.0, 255.0);
            let mut b = (78.0 + 140.0 * t.powf(0.8) + 20.0 * (1.0 - fx / 224.0)).clamp(0.0, 255.0);

            // Stylized glowing sunset disc / vinyl silhouette
            let dist = ((fx - cx).powi(2) + (fy - (cy - 18.0)).powi(2)).sqrt();
            if dist < 56.0 {
                let disc_t = (fy - (cy - 74.0)) / 112.0;
                // Horizontal retro sun stripes on lower half
                let stripe = fy > cy - 12.0 && ((y / 6) % 2 == 0);
                if !stripe {
                    r = (255.0 - 20.0 * disc_t).clamp(0.0, 255.0);
                    g = (175.0 - 105.0 * disc_t).clamp(0.0, 255.0);
                    b = (92.0 - 40.0 * disc_t).clamp(0.0, 255.0);
                }
            }
            // Subtle vinyl groove ring
            if (dist - 82.0).abs() < 1.5 {
                r = (r + 35.0).min(255.0);
                g = (g + 25.0).min(255.0);
                b = (b + 45.0).min(255.0);
            }
            img.put_pixel(x, y, image::Rgba([r as u8, g as u8, b as u8, 255]));
        }
    }
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("encode synthetic cover");
    png
}

/// Generate a warm culinary dish photo in memory for screenshot rendering & tests.
pub(in crate::ui) fn synthetic_dish_photo_bytes() -> Vec<u8> {
    let mut img = image::RgbaImage::new(440, 260);
    for y in 0..260u32 {
        for x in 0..440u32 {
            let fx = x as f32 - 220.0;
            let fy = y as f32 - 130.0;
            let dist = (fx * fx + fy * fy).sqrt();
            let mut r = 42.0f32;
            let mut g = 36.0f32;
            let mut b = 30.0f32;
            if dist < 104.0 {
                // Warm ceramic plate
                r = 228.0 - dist * 0.25;
                g = 222.0 - dist * 0.25;
                b = 212.0 - dist * 0.28;
            }
            if fx.abs() < 64.0 && fy.abs() < 34.0 {
                // Seared salmon fillet + golden butter sheen
                let t = (fx + 64.0) / 128.0;
                r = (232.0 - 25.0 * t).clamp(0.0, 255.0);
                g = (122.0 + 35.0 * (1.0 - (fy / 34.0).abs())).clamp(0.0, 255.0);
                b = (72.0 + 18.0 * t).clamp(0.0, 255.0);
                if ((x + y * 2) % 23) < 3 {
                    // Fresh thyme herb flecks
                    r = 62.0;
                    g = 112.0;
                    b = 58.0;
                }
            }
            img.put_pixel(x, y, image::Rgba([r as u8, g as u8, b as u8, 255]));
        }
    }
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("encode synthetic dish photo");
    png
}

/// A QR-looking picture (random modules + the three finder squares). It is only a stand-in for
/// the real Wi-Fi QR file and does not scan.
pub(in crate::ui) fn synthetic_qr_image() -> Image {
    const N: u32 = 29;
    let mut img = image::RgbaImage::from_pixel(N, N, image::Rgba([255, 255, 255, 255]));
    let mut seed = 0x2545_f491u32;
    for y in 0..N {
        for x in 0..N {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            if seed % 100 < 47 {
                img.put_pixel(x, y, image::Rgba([16, 20, 14, 255]));
            }
        }
    }
    for (ox, oy) in [(0u32, 0u32), (N - 7, 0), (0, N - 7)] {
        for y in 0..8u32 {
            for x in 0..8u32 {
                let (px, py) = (ox + x, oy + y);
                if px >= N || py >= N {
                    continue;
                }
                let (dx, dy) = (x as i32 - 3, y as i32 - 3);
                let ring = dx.abs().max(dy.abs());
                let dark = x < 7 && y < 7 && (ring == 3 || ring <= 1);
                img.put_pixel(
                    px,
                    py,
                    if dark {
                        image::Rgba([16, 20, 14, 255])
                    } else {
                        image::Rgba([255, 255, 255, 255])
                    },
                );
            }
        }
        // Quiet separator on the inner sides of each finder square.
        let (sx, sy) = (
            if ox == 0 { 7 } else { ox - 1 },
            if oy == 0 { 7 } else { oy - 1 },
        );
        for i in 0..8u32 {
            let (ax, ay) = (sx, if oy == 0 { i } else { oy - 1 + i });
            let (bx, by) = (if ox == 0 { i } else { ox - 1 + i }, sy);
            for (qx, qy) in [(ax, ay), (bx, by)] {
                if qx < N && qy < N {
                    img.put_pixel(qx, qy, image::Rgba([255, 255, 255, 255]));
                }
            }
        }
    }
    Image::from_rgba8(SharedPixelBuffer::clone_from_slice(img.as_raw(), N, N))
}
