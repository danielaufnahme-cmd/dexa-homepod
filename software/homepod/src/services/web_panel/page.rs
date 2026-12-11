//! The panel page template: three slices (head and CSS, body, script) of the former single `web_panel.html`,
//! joined at compile time so the template bytes are unchanged. The feature-pack parts are put in by `dashboard()`.

/// The page template, still holding the `<!--PACK_SECTIONS-->` and `/*PACK_JS*/` placeholders.
const DASHBOARD_HTML: &str = concat!(
    include_str!("page/01_head_style.html"),
    include_str!("page/02_body.html"),
    include_str!("page/03_script.html"),
);

/// The panel page: the base page with the feature-pack sections and script put in.
pub(crate) fn dashboard() -> &'static str {
    static PAGE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    PAGE.get_or_init(|| {
        DASHBOARD_HTML
            .replacen("<!--PACK_SECTIONS-->", crate::services::panel_pack::HTML, 1)
            .replacen("/*PACK_JS*/", crate::services::panel_pack::JS, 1)
    })
}
