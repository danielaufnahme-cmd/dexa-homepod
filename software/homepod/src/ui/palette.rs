//! Cover palette extraction and Geonix theme color utilities.
//! Adapted from music-player-lite's palette module for Dexa HomePod (480x320).

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const fn hex(v: u32) -> Rgba {
        Rgba {
            r: ((v >> 16) & 0xff) as f32 / 255.0,
            g: ((v >> 8) & 0xff) as f32 / 255.0,
            b: (v & 0xff) as f32 / 255.0,
            a: 1.0,
        }
    }

    pub fn rgb8(r: u8, g: u8, b: u8) -> Rgba {
        Rgba {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: 1.0,
        }
    }

    pub fn lerp(self, other: Rgba, t: f32) -> Rgba {
        let t = t.clamp(0.0, 1.0);
        Rgba {
            r: self.r + (other.r - self.r) * t,
            g: self.g + (other.g - self.g) * t,
            b: self.b + (other.b - self.b) * t,
            a: self.a + (other.a - self.a) * t,
        }
    }

    pub fn to_slint(self) -> slint::Color {
        let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        slint::Color::from_argb_u8(q(self.a), q(self.r), q(self.g), q(self.b))
    }

    /// Relative luminance check (true when dark).
    #[cfg(test)]
    pub fn is_dark(self) -> bool {
        let lin = |c: f32| {
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        let l = 0.2126 * lin(self.r) + 0.7152 * lin(self.g) + 0.0722 * lin(self.b);
        (l + 0.05) * (l + 0.05) <= 0.15
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Hsl {
    pub h: f32,
    pub s: f32,
    pub l: f32,
    pub a: f32,
}

impl Hsl {
    pub fn from(c: Rgba) -> Hsl {
        let max = c.r.max(c.g).max(c.b);
        let min = c.r.min(c.g).min(c.b);
        let d = max - min;
        let l = (max + min) / 2.0;
        let h = if d == 0.0 {
            0.0
        } else if max == c.r {
            60.0 * (((c.g - c.b) / d) % 6.0)
        } else if max == c.g {
            60.0 * ((c.b - c.r) / d + 2.0)
        } else {
            60.0 * ((c.r - c.g) / d + 4.0)
        };
        let h = if h.is_nan() { 0.0 } else { (h + 360.0) % 360.0 };
        let s = if l == 1.0 || l == 0.0 {
            0.0
        } else {
            (d / (1.0 - (2.0 * l - 1.0).abs())).clamp(0.0, 1.0)
        };
        Hsl { h, s, l, a: c.a }
    }

    pub fn to_rgba(self) -> Rgba {
        let c = (1.0 - (2.0 * self.l - 1.0).abs()) * self.s;
        let hp = self.h / 60.0;
        let x = c * (1.0 - ((hp % 2.0) - 1.0).abs());
        let (r, g, b) = match hp as i32 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        let m = self.l - c / 2.0;
        Rgba {
            r: r + m,
            g: g + m,
            b: b + m,
            a: self.a,
        }
    }
}

pub const DEFAULT_ACCENT: Rgba = Rgba::hex(0xD99B5E);
pub const FALLBACK_DEEP: Rgba = Rgba::hex(0x192017);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoverPalette {
    pub accent: Rgba,
    pub deep: Rgba,
}

impl CoverPalette {
    pub const FALLBACK: CoverPalette = CoverPalette {
        accent: DEFAULT_ACCENT,
        deep: FALLBACK_DEEP,
    };
}

/// 18 hue buckets weighted by saturation and mid-brightness; heaviest wins.
pub fn palette_from_pixels(rgba: &[u8]) -> CoverPalette {
    const B: usize = 18;
    let mut weight = [0f64; B];
    let mut sr = [0f64; B];
    let mut sg = [0f64; B];
    let mut sb = [0f64; B];
    let (mut ar, mut ag, mut ab, mut count) = (0f64, 0f64, 0f64, 0usize);

    for p in rgba.as_chunks::<4>().0 {
        if p[3] < 128 {
            continue;
        }
        let (r, g, b) = (p[0], p[1], p[2]);
        ar += r as f64;
        ag += g as f64;
        ab += b as f64;
        count += 1;
        let hsl = Hsl::from(Rgba::rgb8(r, g, b));
        if hsl.s < 0.22 || hsl.l < 0.12 || hsl.l > 0.90 {
            continue;
        }
        let w = (hsl.s * (1.0 - (hsl.l - 0.5).abs() * 1.4)) as f64;
        if w <= 0.0 {
            continue;
        }
        let k = ((hsl.h / 360.0 * B as f32).floor() as usize) % B;
        weight[k] += w;
        sr[k] += r as f64 * w;
        sg[k] += g as f64 * w;
        sb[k] += b as f64 * w;
    }

    if count == 0 {
        return CoverPalette::FALLBACK;
    }

    let n = count as f64;
    let avg = Rgba::rgb8((ar / n) as u8, (ag / n) as u8, (ab / n) as u8);
    let mut ah = Hsl::from(avg);
    ah.l = 0.13;
    ah.s = (ah.s * 0.8).clamp(0.0, 0.6);
    let deep = ah.to_rgba();

    let best = (0..B)
        .max_by(|&a, &b| weight[a].partial_cmp(&weight[b]).unwrap())
        .unwrap();
    if weight[best] < n * 0.02 {
        return CoverPalette {
            accent: DEFAULT_ACCENT,
            deep,
        };
    }

    let w = weight[best];
    let accent = Rgba::rgb8(
        (sr[best] / w).round() as u8,
        (sg[best] / w).round() as u8,
        (sb[best] / w).round() as u8,
    );
    let mut dh = Hsl::from(accent);
    dh.l = 0.14;
    dh.s = 0.45;
    CoverPalette {
        accent,
        deep: deep.lerp(dh.to_rgba(), 0.6),
    }
}

/// Keep cover accents readable: bright enough on dark backgrounds.
pub fn tune_accent(c: Rgba, dark: bool) -> Rgba {
    let mut h = Hsl::from(c);
    h.s = h.s.clamp(0.45, 0.90);
    h.l = if dark {
        h.l.clamp(0.58, 0.72)
    } else {
        h.l.clamp(0.38, 0.50)
    };
    h.to_rgba()
}

/// Full-screen music player palette derived from cover art + night mode.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayerPalette {
    pub bg: Rgba,
    pub surface: Rgba,
    pub accent: Rgba,
    pub text: Rgba,
    pub muted_text: Rgba,
}

pub fn build_player_palette(cover: Option<CoverPalette>, night_mode: bool) -> PlayerPalette {
    let mut pal = match cover {
        Some(cp) if cp != CoverPalette::FALLBACK => {
            let accent = tune_accent(cp.accent, true);
            let bg = cp.deep.lerp(Rgba::hex(0x060A14), 0.30);
            let surface = bg.lerp(accent, 0.15).lerp(Rgba::hex(0xFFFFFF), 0.04);
            let text = Rgba::hex(0xF2F4EE);
            let muted_text = text.lerp(bg, 0.34);
            PlayerPalette {
                bg,
                surface,
                accent,
                text,
                muted_text,
            }
        }
        _ => PlayerPalette {
            bg: Rgba::hex(0x141A12),
            surface: Rgba::hex(0x1F281C),
            accent: Rgba::hex(0xD99B5E),
            text: Rgba::hex(0xF2F4EE),
            muted_text: Rgba::hex(0xC4CCC0),
        },
    };

    if night_mode {
        pal.bg = pal.bg.lerp(Rgba::hex(0x180707), 0.80);
        pal.surface = pal.surface.lerp(Rgba::hex(0x260C0C), 0.80);
        pal.accent = pal.accent.lerp(Rgba::hex(0xFF7B54), 0.75);
        pal.text = Rgba::hex(0xFF9E80);
        pal.muted_text = Rgba::hex(0xC86552);
    }

    pal
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsl_roundtrip() {
        let c = Rgba::hex(0x8B7CFF);
        let back = Hsl::from(c).to_rgba();
        assert!((c.r - back.r).abs() < 0.01);
        assert!((c.g - back.g).abs() < 0.01);
        assert!((c.b - back.b).abs() < 0.01);
    }

    #[test]
    fn grey_cover_keeps_default_accent() {
        let px: Vec<u8> = std::iter::repeat_n([128u8, 128, 128, 255], 100)
            .flatten()
            .collect();
        assert_eq!(palette_from_pixels(&px).accent, DEFAULT_ACCENT);
    }

    #[test]
    fn red_cover_gives_red_accent() {
        let px: Vec<u8> = std::iter::repeat_n([210u8, 40, 35, 255], 100)
            .flatten()
            .collect();
        let p = palette_from_pixels(&px);
        assert!(p.accent.r > 0.75 && p.accent.g < 0.25);
        assert!(p.deep.is_dark());
    }

    #[test]
    fn player_palette_adapts_to_night_mode() {
        let cp = CoverPalette {
            accent: Rgba::hex(0x20B2AA),
            deep: Rgba::hex(0x0B2B2B),
        };
        let day = build_player_palette(Some(cp), false);
        let night = build_player_palette(Some(cp), true);
        assert!(day.bg.is_dark());
        assert!(night.bg.is_dark());
        assert!(night.accent.r > night.accent.b);
        assert!(night.text.r > night.text.b);
    }
}
