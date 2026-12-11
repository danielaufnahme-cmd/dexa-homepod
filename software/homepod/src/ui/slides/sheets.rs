//! Cheat sheets and notifications: lists, markdown rows and sheet pictures.

use slint::ComponentHandle;
use std::path::Path;

use chrono::{DateTime, Local};
use image::imageops::FilterType;
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

use crate::services::slides::{CheatsheetInfo, CheatsheetView, FeedItem, MdBlock, MdKind};
use crate::ui::{MainWindow, MdRow, NoteRow, Pack, SheetRow};

use super::format::{format_when, model};

/// Longest side of a cheat-sheet picture in memory.
const SHEET_IMAGE_MAX: u32 = 1800;

pub fn apply_notes(w: &MainWindow, items: &[FeedItem], now: DateTime<Local>) {
    let rows: Vec<NoteRow> = items
        .iter()
        .map(|n| NoteRow {
            id: n.id.min(i32::MAX as u64) as i32,
            kind: n.kind.clone().into(),
            title: n.title.clone().into(),
            body: n.text.clone().into(),
            time: format_when(n.at, now).into(),
        })
        .collect();
    w.global::<Pack>().set_notes(model(rows));
}

pub fn apply_sheets(w: &MainWindow, list: &[CheatsheetInfo]) {
    let rows: Vec<SheetRow> = list
        .iter()
        .map(|c| SheetRow {
            name: c.name.clone().into(),
            title: c.title.clone().into(),
            kind: c.kind.clone().into(),
        })
        .collect();
    w.global::<Pack>().set_sheets(model(rows));
}

pub fn md_rows(blocks: &[MdBlock]) -> Vec<MdRow> {
    blocks
        .iter()
        .map(|b| MdRow {
            kind: match b.kind {
                MdKind::Paragraph => 0,
                MdKind::Heading => 1,
                MdKind::Bullet => 2,
                MdKind::Numbered => 3,
                MdKind::Code => 4,
                MdKind::Table => 5,
                MdKind::Rule => 6,
                MdKind::Quote => 7,
            },
            text: b.text.clone().into(),
            level: b.level as i32,
            marker: b.marker.clone().into(),
            cols: b.text.lines().map(|l| l.chars().count()).max().unwrap_or(0) as i32,
        })
        .collect()
}

/// Show an opened sheet (text blocks now; a picture comes separately via `apply_sheet_image`).
pub fn apply_sheet_view(w: &MainWindow, view: &CheatsheetView) {
    let pack = w.global::<Pack>();
    pack.set_sheet_name(view.name.clone().into());
    pack.set_sheet_title(view.title.clone().into());
    pack.set_sheet_kind(view.kind.clone().into());
    pack.set_sheet_error(view.error.clone().into());
    pack.set_sheet_blocks(model(md_rows(&view.blocks)));
    pack.set_sheet_has_image(false);
    pack.set_sheet_image(Image::default());
    pack.set_sheet_rev(pack.get_sheet_rev().wrapping_add(1));
}

pub fn apply_sheet_image(w: &MainWindow, buf: Option<SharedPixelBuffer<Rgba8Pixel>>) {
    let pack = w.global::<Pack>();
    match buf {
        Some(b) => {
            pack.set_sheet_image(Image::from_rgba8(b));
            pack.set_sheet_has_image(true);
        }
        None => pack.set_sheet_error("This picture cannot be opened".into()),
    }
}

/// Decode a cheat-sheet picture, shrunk to at most `SHEET_IMAGE_MAX` px on its longest side.
pub fn decode_sheet_image(path: &Path) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    let img = image::open(path).ok()?;
    let img = if img.width().max(img.height()) > SHEET_IMAGE_MAX {
        img.resize(SHEET_IMAGE_MAX, SHEET_IMAGE_MAX, FilterType::Triangle)
    } else {
        img
    };
    let rgba = img.to_rgba8();
    Some(SharedPixelBuffer::clone_from_slice(
        rgba.as_raw(),
        rgba.width(),
        rgba.height(),
    ))
}

pub fn clear_sheet(w: &MainWindow) {
    apply_sheet_view(w, &CheatsheetView::default());
}
