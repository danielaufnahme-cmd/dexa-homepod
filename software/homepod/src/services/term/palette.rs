//! xterm 256-colour palette helpers: nearest index of an RGB value and the RGB of an index.

/// Nearest xterm-256 colour of an RGB value (colour cube only).
pub fn rgb_to_256(r: u8, g: u8, b: u8) -> u16 {
    let q = |v: u8| ((v as f32 / 255.0) * 5.0).round() as u16;
    16 + 36 * q(r) + 6 * q(g) + q(b)
}

#[allow(dead_code)] // for the screen renderer
/// RGB of an xterm palette index (UI helper). `DEFAULT_COLOR` and above give None.
pub fn palette_rgb(idx: u16) -> Option<(u8, u8, u8)> {
    const BASE: [(u8, u8, u8); 16] = [
        (0, 0, 0),
        (205, 49, 49),
        (13, 188, 121),
        (229, 229, 16),
        (36, 114, 200),
        (188, 63, 188),
        (17, 168, 205),
        (229, 229, 229),
        (102, 102, 102),
        (241, 76, 76),
        (35, 209, 139),
        (245, 245, 67),
        (59, 142, 234),
        (214, 112, 214),
        (41, 184, 219),
        (255, 255, 255),
    ];
    match idx {
        0..=15 => Some(BASE[idx as usize]),
        16..=231 => {
            const L: [u8; 6] = [0, 95, 135, 175, 215, 255];
            let i = idx - 16;
            Some((
                L[(i / 36) as usize],
                L[((i / 6) % 6) as usize],
                L[(i % 6) as usize],
            ))
        }
        232..=255 => {
            let v = 8 + 10 * (idx - 232) as u8;
            Some((v, v, v))
        }
        _ => None,
    }
}
