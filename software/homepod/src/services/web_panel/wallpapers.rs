//! Wallpaper presets, thumbnails, custom uploads and the panel routes for them (`/api/wallpapers*`, `/api/wallpaper`).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::json;
use tokio::net::TcpStream;

use super::http::{bad_request, ok, respond, respond_json, respond_with, Request};
use crate::bus::{Bus, Command, Event};
use crate::services::vision::is_safe_file_name;
use crate::services::ServiceState;

/// Where the wallpaper presets come from.
pub(super) struct WallpaperSource {
    pub(super) dir: PathBuf,
    /// Pre-built thumbnails (same file names). `None`: thumbnails are made on demand.
    pub(super) thumbs: Option<PathBuf>,
    pub(super) files: Vec<String>,
}

pub(super) fn is_image_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [".jpg", ".jpeg", ".png", ".webp"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

fn list_images(dir: &Path) -> Vec<String> {
    let mut files: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| is_safe_file_name(n) && is_image_name(n))
        .collect();
    files.sort_by_key(|n| n.to_ascii_lowercase());
    files
}

fn bundled_wallpaper_dir() -> Option<PathBuf> {
    let mut candidates = vec![
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/wallpapers"),
        PathBuf::from("homepod/assets/wallpapers"),
        PathBuf::from("software/homepod/assets/wallpapers"),
        PathBuf::from("assets/wallpapers"),
        PathBuf::from("/opt/homepod/assets/wallpapers"),
    ];
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
    {
        candidates.push(dir.join("assets/wallpapers"));
    }
    candidates.into_iter().find(|p| p.is_dir())
}

/// Drop files that repeat an earlier one: same name without extension, or same content.
pub(super) fn dedup_images(dir: &Path, files: Vec<String>) -> Vec<String> {
    use std::hash::{Hash, Hasher};
    let mut stems = HashSet::new();
    let mut hashes = HashSet::new();
    files
        .into_iter()
        .filter(|name| {
            let stem = Path::new(name)
                .file_stem()
                .map(|s| s.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            if !stems.insert(stem) {
                return false;
            }
            match std::fs::read(dir.join(name)) {
                Ok(bytes) => {
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    bytes.hash(&mut h);
                    hashes.insert(h.finish())
                }
                Err(_) => false,
            }
        })
        .collect()
}

/// The bundled presets, or (if they are not installed) the user's own wallpaper folder.
pub(super) fn wallpaper_source_from(
    bundled: Option<PathBuf>,
    pictures: Option<PathBuf>,
) -> WallpaperSource {
    if let Some(dir) = bundled {
        let files = list_images(&dir);
        if !files.is_empty() {
            let thumbs = Some(dir.join("thumbs")).filter(|t| t.is_dir());
            return WallpaperSource { dir, thumbs, files };
        }
    }
    let dir = pictures.unwrap_or_default();
    let files = dedup_images(&dir, list_images(&dir));
    WallpaperSource {
        dir,
        thumbs: None,
        files,
    }
}

pub(super) fn wallpaper_source() -> WallpaperSource {
    wallpaper_source_from(
        bundled_wallpaper_dir(),
        dirs::picture_dir().map(|p| p.join("wallpapers")),
    )
}

/// Path of a preset by file name. `None` for anything that is not in the list.
pub(super) fn wallpaper_file(src: &WallpaperSource, name: &str) -> Option<PathBuf> {
    (is_safe_file_name(name) && src.files.iter().any(|f| f == name)).then(|| src.dir.join(name))
}

fn make_thumbnail(bytes: &[u8]) -> Option<Vec<u8>> {
    let img = image::load_from_memory(bytes).ok()?;
    let small = img
        .resize_to_fill(320, 192, image::imageops::FilterType::Triangle)
        .to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80)
        .encode_image(&small)
        .ok()?;
    Some(out)
}

async fn wallpaper_thumb(st: &ServiceState, name: &str) -> Option<Vec<u8>> {
    let src = tokio::task::spawn_blocking(wallpaper_source).await.ok()?;
    let full = wallpaper_file(&src, name)?;
    if let Some(thumbs) = &src.thumbs {
        if let Ok(bytes) = tokio::fs::read(thumbs.join(name)).await {
            return Some(bytes);
        }
    }
    let cache = st
        .data_dir
        .join("cache")
        .join("wallpaper-thumbs")
        .join(format!("{name}.jpg"));
    if let Ok(bytes) = tokio::fs::read(&cache).await {
        return Some(bytes);
    }
    let bytes = tokio::fs::read(&full).await.ok()?;
    let thumb = tokio::task::spawn_blocking(move || make_thumbnail(&bytes))
        .await
        .ok()??;
    if let Some(dir) = cache.parent() {
        let _ = tokio::fs::create_dir_all(dir).await;
    }
    let _ = tokio::fs::write(&cache, &thumb).await;
    Some(thumb)
}

/// Save `bytes` as the live wallpaper and tell the screen to reload it.
/// `preset` is the preset's file name, or `None` for a custom upload.
async fn apply_wallpaper(
    st: &ServiceState,
    bus: &Bus,
    bytes: &[u8],
    preset: Option<&str>,
) -> std::io::Result<()> {
    tokio::fs::create_dir_all(&st.data_dir).await?;
    let path = st.data_dir.join("wallpaper.jpg");
    let tmp = st.data_dir.join("wallpaper.jpg.tmp");
    tokio::fs::write(&tmp, bytes).await?;
    tokio::fs::rename(&tmp, &path).await?;
    let _ = tokio::fs::write(st.data_dir.join("wallpaper.name"), preset.unwrap_or("")).await;
    let p = path.to_string_lossy().to_string();
    bus.send(Command::ReloadWallpaper(p.clone()));
    bus.emit(Event::WallpaperChanged(p));
    Ok(())
}

/// Answer the wallpaper routes; `false` when the request is not one of them.
pub(super) async fn route(
    req: &Request,
    stream: &mut TcpStream,
    bus: &Bus,
    st: &Arc<ServiceState>,
) -> anyhow::Result<bool> {
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/api/wallpapers") => {
            let src = tokio::task::spawn_blocking(wallpaper_source).await?;
            let current = tokio::fs::read_to_string(st.data_dir.join("wallpaper.name"))
                .await
                .unwrap_or_default();
            let custom = current.is_empty() && st.data_dir.join("wallpaper.jpg").is_file();
            respond_json(
                stream,
                "200 OK",
                &json!({"wallpapers": src.files, "current": current, "custom": custom}),
            )
            .await?;
        }
        ("GET", "/api/wallpapers/thumb") => {
            let name = req.param("file");
            if !is_safe_file_name(name) {
                return bad_request(stream, "invalid file name")
                    .await
                    .map(|()| true);
            }
            match wallpaper_thumb(st, name).await {
                Some(bytes) => {
                    respond_with(stream, "200 OK", "image/jpeg", "max-age=3600", &bytes).await?
                }
                None => {
                    respond(stream, "404 Not Found", "text/plain", b"No such wallpaper").await?
                }
            }
        }
        ("POST", "/api/wallpapers/select") => {
            let name = match serde_json::from_slice::<serde_json::Value>(&req.body) {
                Ok(v) => v
                    .get("file")
                    .and_then(|f| f.as_str())
                    .unwrap_or("")
                    .to_owned(),
                Err(_) => req.param("file").to_owned(),
            };
            if !is_safe_file_name(&name) {
                return bad_request(stream, "invalid file name")
                    .await
                    .map(|()| true);
            }
            let src = tokio::task::spawn_blocking(wallpaper_source).await?;
            let Some(path) = wallpaper_file(&src, &name) else {
                return respond_json(
                    stream,
                    "404 Not Found",
                    &json!({"error": "No such wallpaper"}),
                )
                .await
                .map(|()| true);
            };
            let applied = match tokio::fs::read(&path).await {
                Ok(bytes) => apply_wallpaper(st, bus, &bytes, Some(&name)).await,
                Err(e) => Err(e),
            };
            match applied {
                Ok(()) => ok(stream).await?,
                Err(e) => {
                    respond_json(
                        stream,
                        "500 Internal Server Error",
                        &json!({"error": e.to_string()}),
                    )
                    .await?
                }
            }
        }
        ("POST", "/api/wallpaper") => {
            if req.body.len() < 128 || image::guess_format(&req.body).is_err() {
                return bad_request(stream, "Not a JPG or PNG image")
                    .await
                    .map(|()| true);
            }
            match apply_wallpaper(st, bus, &req.body, None).await {
                Ok(()) => ok(stream).await?,
                Err(_) => {
                    respond_json(
                        stream,
                        "500 Internal Server Error",
                        &json!({"error": "write failed"}),
                    )
                    .await?
                }
            }
        }
        _ => return Ok(false),
    }
    Ok(true)
}
