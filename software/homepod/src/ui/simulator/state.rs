//! The simulator's demo state: three fake tracks and the one `SimState` every callback shares.

use super::*;

pub(super) type SharedSim = Rc<RefCell<SimState>>;

pub(super) struct SimTrack {
    pub(super) title: &'static str,
    pub(super) artist: &'static str,
    pub(super) album: &'static str,
    pub(super) dur_s: f64,
    pub(super) cover_buf: SharedPixelBuffer<Rgba8Pixel>,
    pub(super) mini_buf: SharedPixelBuffer<Rgba8Pixel>,
    pub(super) pal: palette::CoverPalette,
}

pub(super) struct SimState {
    pub(super) use_24h: bool,
    pub(super) night_mode: bool,
    pub(super) playing: bool,
    pub(super) track_idx: usize,
    pub(super) pos_s: f64,
    pub(super) tracks: Vec<SimTrack>,
    pub(super) recipe_step: usize,
    pub(super) recipe_scale: f32,
    pub(super) timer_secs: Option<u64>,
    pub(super) timer_total: u64,
    pub(super) second_timer_secs: Option<u64>,
    pub(super) toast_gen: u64,
    pub(super) sunrise: Option<f32>,
    /// Seconds of the fake meeting recording (None = not recording).
    pub(super) meeting_secs: Option<u64>,
}

impl SimState {
    /// The state the simulator starts in: 24 h clock, first track playing at 1:34, recipe on step 2.
    pub(super) fn new(tracks: Vec<SimTrack>) -> Self {
        Self {
            use_24h: true,
            night_mode: false,
            playing: true,
            track_idx: 0,
            pos_s: 94.0,
            tracks,
            recipe_step: 1,
            recipe_scale: 1.0,
            timer_secs: None,
            timer_total: 272,
            second_timer_secs: None,
            toast_gen: 0,
            sunrise: None,
            meeting_secs: None,
        }
    }
}

fn make_track(
    title: &'static str,
    artist: &'static str,
    album: &'static str,
    dur_s: f64,
    cover_bytes: Vec<u8>,
) -> Result<SimTrack> {
    let (cover_buf, mini_buf, pal) = decode_cover_pair(&cover_bytes).context("decode sim cover")?;
    Ok(SimTrack {
        title,
        artist,
        album,
        dur_s,
        cover_buf,
        mini_buf,
        pal,
    })
}

/// A 160 px green gradient cover, PNG-encoded.
fn forest_cover_png() -> Result<Vec<u8>> {
    let mut img = image::RgbaImage::new(160, 160);
    for y in 0..160u32 {
        for x in 0..160u32 {
            let t = y as f32 / 160.0;
            let r = (22.0 + 48.0 * (1.0 - t) + 18.0 * (x as f32 / 160.0)) as u8;
            let g = (74.0 + 95.0 * (1.0 - t * 0.7)) as u8;
            let b = (58.0 + 52.0 * t) as u8;
            img.put_pixel(x, y, image::Rgba([r, g, b, 255]));
        }
    }
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)?;
    Ok(png)
}

/// A 160 px amber radial cover, PNG-encoded.
fn amber_cover_png() -> Result<Vec<u8>> {
    let mut img = image::RgbaImage::new(160, 160);
    for y in 0..160u32 {
        for x in 0..160u32 {
            let fx = (x as f32 - 80.0) / 80.0;
            let fy = (y as f32 - 80.0) / 80.0;
            let d = (fx * fx + fy * fy).sqrt().min(1.0);
            let r = (232.0 - 120.0 * d) as u8;
            let g = (142.0 - 88.0 * d) as u8;
            let b = (54.0 - 25.0 * d) as u8;
            img.put_pixel(x, y, image::Rgba([r, g, b, 255]));
        }
    }
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)?;
    Ok(png)
}

/// The three demo tracks the player cycles through.
pub(super) fn demo_tracks() -> Result<Vec<SimTrack>> {
    Ok(vec![
        make_track(
            "Midnight City",
            "M83",
            "Hurry Up, We're Dreaming",
            243.0,
            synthetic_cover_bytes(),
        )?,
        make_track(
            "Pine Cabin Dawn",
            "Nils Frahm",
            "Forest Sessions",
            198.0,
            forest_cover_png()?,
        )?,
        make_track(
            "Amber Echoes",
            "Bonobo",
            "Fragments",
            215.0,
            amber_cover_png()?,
        )?,
    ])
}
