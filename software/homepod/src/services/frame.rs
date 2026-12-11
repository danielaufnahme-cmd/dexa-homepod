//! Digital photo frame storage (#8): pictures in `<data_dir>/photos_frame/`, uploaded and removed
//! from the Web Control Panel. The slideshow itself runs in the UI, which gets the list as
//! `Event::FramePhotos`.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use image::imageops::FilterType;

use crate::bus::{Bus, Event};
use crate::services::vision::is_safe_file_name;

/// Longest side kept on the card: plenty for an 800x480 screen, quick to decode on the Pi.
const MAX_SIDE: u32 = 1600;
const MAX_PHOTOS: usize = 300;

pub struct FrameService {
    bus: Bus,
    dir: PathBuf,
}

impl FrameService {
    pub fn new_in(bus: Bus, data_dir: &Path) -> Self {
        Self {
            bus,
            dir: data_dir.join("photos_frame"),
        }
    }

    /// File names, oldest first.
    pub fn list(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().is_file())
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.ends_with(".jpg") && is_safe_file_name(n))
            .collect();
        names.sort();
        names
    }

    pub fn paths(&self) -> Vec<String> {
        self.list()
            .into_iter()
            .map(|n| self.dir.join(n).to_string_lossy().into_owned())
            .collect()
    }

    pub fn emit(&self) {
        self.bus.emit(Event::FramePhotos(self.paths()));
    }

    pub fn path_of(&self, name: &str) -> Option<PathBuf> {
        if !is_safe_file_name(name) {
            return None;
        }
        let path = self.dir.join(name);
        path.is_file().then_some(path)
    }

    /// Store an uploaded picture (any format the panel can send) as a JPEG. Returns its file name.
    pub fn add(&self, bytes: &[u8]) -> Result<String> {
        anyhow::ensure!(
            self.list().len() < MAX_PHOTOS,
            "The photo frame is full ({MAX_PHOTOS} pictures)"
        );
        let img = image::load_from_memory(bytes)
            .context("Not a picture this frame can show (use JPG, PNG or WebP)")?;
        let img = if img.width().max(img.height()) > MAX_SIDE {
            img.resize(MAX_SIDE, MAX_SIDE, FilterType::Triangle)
        } else {
            img
        };
        std::fs::create_dir_all(&self.dir)?;
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let mut name = format!("photo-{stamp}.jpg");
        let mut n = 1;
        while self.dir.join(&name).exists() {
            n += 1;
            name = format!("photo-{stamp}-{n}.jpg");
        }
        let tmp = self.dir.join(format!(".{name}.tmp"));
        img.to_rgb8()
            .save_with_format(&tmp, image::ImageFormat::Jpeg)?;
        std::fs::rename(tmp, self.dir.join(&name))?;
        self.emit();
        Ok(name)
    }

    pub fn remove(&self, name: &str) -> Result<bool> {
        let Some(path) = self.path_of(name) else {
            return Ok(false);
        };
        std::fs::remove_file(path)?;
        self.emit();
        Ok(true)
    }

    /// A small JPEG preview for the panel grid.
    pub fn thumbnail(&self, name: &str) -> Option<Vec<u8>> {
        let img = image::open(self.path_of(name)?)
            .ok()?
            .thumbnail(360, 240)
            .to_rgb8();
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Jpeg).ok()?;
        Some(out.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbImage::from_fn(w, h, |x, y| {
            image::Rgb([(x % 255) as u8, (y % 255) as u8, 90])
        });
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn photos_are_stored_shrunk_listed_and_removed() {
        let dir = std::env::temp_dir().join(format!("homepod-frame-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bus = Bus::new();
        let mut rx = bus.subscribe();
        let svc = FrameService::new_in(bus, &dir);
        assert!(svc.list().is_empty());
        assert!(svc.add(b"definitely not a picture").is_err());

        let a = svc.add(&png(3200, 1200)).unwrap();
        let b = svc.add(&png(40, 30)).unwrap();
        assert_ne!(a, b);
        assert_eq!(svc.list().len(), 2);
        let stored = image::open(svc.path_of(&a).unwrap()).unwrap();
        assert_eq!((stored.width(), stored.height()), (1600, 600));
        assert!(matches!(rx.try_recv(), Ok(Event::FramePhotos(p)) if p.len() == 1));
        assert!(svc.thumbnail(&a).is_some());

        assert!(svc.path_of("../secrets.toml").is_none());
        assert!(!svc.remove("../secrets.toml").unwrap());
        assert!(svc.remove(&a).unwrap());
        assert_eq!(svc.list(), vec![b]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
