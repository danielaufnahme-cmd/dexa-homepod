//! Active-window screenshot: geometry from `hyprctl -j activewindow`, pixels from `grim -g`.

use std::time::Duration;

use serde::Deserialize;

/// Window rectangle in global layout coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Geometry {
    /// Left edge.
    pub x: i32,
    /// Top edge.
    pub y: i32,
    /// Width.
    pub w: u32,
    /// Height.
    pub h: u32,
}

#[derive(Deserialize)]
struct Hypr {
    #[serde(default)]
    at: Option<[i32; 2]>,
    #[serde(default)]
    size: Option<[i32; 2]>,
}

/// Argv of the geometry query.
pub fn hyprctl_argv() -> Vec<String> {
    ["hyprctl", "-j", "activewindow"].map(String::from).to_vec()
}

/// Parse `hyprctl -j activewindow` (an empty object `{}` means no window).
pub fn parse_active_window(json: &str) -> Result<Geometry, String> {
    let h: Hypr = serde_json::from_str(json).map_err(|e| format!("bad hyprctl output: {e}"))?;
    match (h.at, h.size) {
        (Some([x, y]), Some([w, hh])) if w > 0 && hh > 0 => Ok(Geometry {
            x,
            y,
            w: w as u32,
            h: hh as u32,
        }),
        _ => Err("no active window".into()),
    }
}

/// grim's `-g` value: `x,y WxH`.
pub fn geometry_arg(g: &Geometry) -> String {
    format!("{},{} {}x{}", g.x, g.y, g.w, g.h)
}

/// `grim -g "x,y WxH" -` (PNG on stdout).
pub fn grim_argv(g: &Geometry) -> Vec<String> {
    vec!["grim".into(), "-g".into(), geometry_arg(g), "-".into()]
}

/// `notify-send` call shown each time a screenshot is taken.
pub fn notify_argv() -> Vec<String> {
    [
        "notify-send",
        "-a",
        "Dexa companion",
        "Screenshot",
        "Active window sent to the HomePod",
    ]
    .map(String::from)
    .to_vec()
}

/// Take the screenshot; shows a desktop notification first.
pub async fn capture() -> Result<Vec<u8>, String> {
    let t = Duration::from_secs(10);
    let _ = crate::proc::run(&notify_argv(), Duration::from_secs(3), &[]).await;
    let out = crate::proc::run(&hyprctl_argv(), t, &[]).await?;
    if out.code != 0 {
        return Err(format!(
            "hyprctl failed: {}",
            crate::proc::short(&out.stderr, 100)
        ));
    }
    let g = parse_active_window(&String::from_utf8_lossy(&out.stdout))?;
    let shot = crate::proc::run(&grim_argv(&g), t, &[]).await?;
    if shot.code != 0 || shot.stdout.is_empty() {
        return Err(format!(
            "grim failed: {}",
            crate::proc::short(&shot.stderr, 100)
        ));
    }
    Ok(shot.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hyprctl_json() {
        let j = r#"{"address":"0x1","at":[1920,40],"size":[1280,720],"title":"x"}"#;
        let g = parse_active_window(j).unwrap();
        assert_eq!(
            g,
            Geometry {
                x: 1920,
                y: 40,
                w: 1280,
                h: 720
            }
        );
        assert_eq!(geometry_arg(&g), "1920,40 1280x720");
        assert_eq!(grim_argv(&g), ["grim", "-g", "1920,40 1280x720", "-"]);
    }

    #[test]
    fn handles_negative_origin_and_no_window() {
        let g = parse_active_window(r#"{"at":[-1080,0],"size":[1080,1920]}"#).unwrap();
        assert_eq!(geometry_arg(&g), "-1080,0 1080x1920");
        assert_eq!(parse_active_window("{}").unwrap_err(), "no active window");
        assert!(parse_active_window("Invalid").is_err());
        assert!(parse_active_window(r#"{"at":[0,0],"size":[0,0]}"#).is_err());
    }

    #[test]
    fn argvs() {
        assert_eq!(hyprctl_argv(), ["hyprctl", "-j", "activewindow"]);
        assert_eq!(notify_argv()[0], "notify-send");
    }
}
