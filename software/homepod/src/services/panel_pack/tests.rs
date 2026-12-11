//! Tests that the assembled panel page is byte-identical to the former single-file page.

use super::*;

/// SHA-256 of the page the panel served before the assets were split into files.
const SERVED_PAGE_SHA256: &str = "6c8a0a9cf596d7339626c3f894f522fbbfa9f77efc15b0d570f7fc7a5f475fe4";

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
