//! Face ID users: enrolling, removing and photos, who was seen last and when to greet; safe file names.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::bus::Event;

use super::*;

impl VisionService {
    /// Path of the stored photo of user `id`, if there is one.
    pub fn face_photo_path(&self, id: &str) -> Option<PathBuf> {
        let g = self.inner.lock().unwrap();
        g.users
            .iter()
            .find(|u| u.id == id)
            .map(|u| self.faces_dir.join(&u.image_file))
    }

    /// Add a user. Fails unless `name` is set and `image_bytes` decode as a real picture:
    /// there is no way to create a user without a face image.
    pub fn enroll(
        &self,
        name: &str,
        role: &str,
        image_bytes: &[u8],
    ) -> anyhow::Result<RegisteredFace> {
        let name = name.trim();
        anyhow::ensure!(!name.is_empty(), "a name is required");
        anyhow::ensure!(name.chars().count() <= MAX_NAME_CHARS, "name is too long");
        anyhow::ensure!(
            !name.chars().any(char::is_control),
            "name has invalid characters"
        );
        let role = match role.trim().to_ascii_lowercase().as_str() {
            "owner" => "owner",
            "member" | "" => "member",
            other => anyhow::bail!("unknown role: {other}"),
        };
        anyhow::ensure!(!image_bytes.is_empty(), "a face image is required");
        let img = image::load_from_memory(image_bytes)
            .map_err(|_| anyhow::anyhow!("the face image is not a valid JPG or PNG"))?;
        anyhow::ensure!(
            img.width() >= MIN_FACE_SIDE && img.height() >= MIN_FACE_SIDE,
            "the face image is too small"
        );
        anyhow::ensure!(
            self.snapshot().find_user(name).is_none(),
            "{name} is already enrolled"
        );

        let img = if img.width().max(img.height()) > MAX_FACE_SIDE {
            img.resize(
                MAX_FACE_SIDE,
                MAX_FACE_SIDE,
                image::imageops::FilterType::Triangle,
            )
        } else {
            img
        };
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 88)
            .encode_image(&img.to_rgb8())?;

        let now = chrono::Local::now();
        let id = format!("{:x}{:04x}", now.timestamp_millis(), next_id_suffix());
        let image_file = format!("{id}.jpg");
        std::fs::create_dir_all(&self.faces_dir)?;
        std::fs::write(self.faces_dir.join(&image_file), jpeg)?;

        let user = RegisteredFace {
            id,
            name: name.to_owned(),
            role: role.to_owned(),
            image_file,
            enrolled_at: now.to_rfc3339_opts(chrono::SecondsFormat::Secs, false),
        };
        let added = user.clone();
        if let Err(e) = self.change(|s| s.users.push(added)) {
            let _ = std::fs::remove_file(self.faces_dir.join(&user.image_file));
            self.inner.lock().unwrap().users.retain(|u| u.id != user.id);
            return Err(e);
        }
        self.bus
            .emit(Event::Toast(format!("Face ID: {} added", user.name)));
        Ok(user)
    }

    /// Remove a user and their face image. Returns false if the id is unknown.
    pub fn remove_user(&self, id: &str) -> anyhow::Result<bool> {
        let removed = self.change(|s| {
            let pos = s.users.iter().position(|u| u.id == id)?;
            Some(s.users.remove(pos))
        })?;
        let Some(user) = removed else {
            return Ok(false);
        };
        if is_safe_file_name(&user.image_file) {
            let _ = std::fs::remove_file(self.faces_dir.join(&user.image_file));
        }
        self.bus
            .emit(Event::Toast(format!("Face ID: {} removed", user.name)));
        Ok(true)
    }

    /// The name of the face seen in the last 15 seconds, if any.
    pub fn recent_face_name(&self) -> Option<String> {
        let g = self.last_face_name.lock().unwrap();
        g.as_ref().and_then(|(name, t)| {
            if t.elapsed() < Duration::from_secs(15) {
                Some(name.clone())
            } else {
                None
            }
        })
    }

    /// True when this face should be announced now: a different face, or two minutes later.
    pub(super) fn should_announce(&self, name: &str, known: bool) -> bool {
        let key = if known {
            name.to_owned()
        } else {
            String::new()
        };
        let mut g = self.last_announced.lock().unwrap();
        let repeat = g
            .as_ref()
            .is_some_and(|(last, t)| *last == key && t.elapsed() < Duration::from_secs(120));
        if !repeat {
            *g = Some((key, Instant::now()));
        }
        !repeat
    }

    pub(super) fn record_face(&self, name: &str) {
        *self.last_face_name.lock().unwrap() = Some((name.to_owned(), Instant::now()));
    }

    pub(super) fn should_greet_now(&self) -> bool {
        let mut g = self.last_greeting.lock().unwrap();
        let ok = g.is_none_or(|t| t.elapsed() >= Duration::from_secs(120));
        if ok {
            *g = Some(Instant::now());
        }
        ok
    }
}

pub(super) fn next_id_suffix() -> u16 {
    static NEXT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// A plain file name: no folders, no `..`, not hidden.
pub fn is_safe_file_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.contains("..")
        && !name.contains(['/', '\\', '\0'])
}
