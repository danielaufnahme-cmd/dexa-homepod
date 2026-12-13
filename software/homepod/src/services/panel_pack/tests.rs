//! Tests that the assembled panel page is byte-identical to the former single-file page.

use super::*;

/// SHA-256 of the served page. First set when the assets were split into files; updated on purpose after the
/// 2026-12-13 UI polish (press/shake motion, transform-only progress bars, slider fill, overflow fixes) and again
/// after the second pass the same day (44 px hit areas, heading roles, skeletons, tab keys, scoped network dots).
const SERVED_PAGE_SHA256: &str = "56abbb5975c917f1f6aaa7015a7e87927e02cc99628eeb6904dfea41d0fb3084";

#[test]
fn the_assembled_page_is_byte_identical_to_the_single_file_version() {
    use sha2::{Digest, Sha256};
    let page = crate::services::web_panel::served_page();
    let hex: String = Sha256::digest(page.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(hex, SERVED_PAGE_SHA256);
    assert!(!HTML.is_empty() && !JS.is_empty());
}
