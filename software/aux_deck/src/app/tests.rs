//! Unit tests for the deck tile models.

use super::icons::icon;
use super::views::deck_views;
use crate::config::Config;

#[test]
fn deck_tiles_are_neutral_with_icons_and_marked_confirm() {
    let cfg = Config::defaults("/home/u");
    let v = deck_views(&cfg.tiles, Some(2));
    // Built-in tiles have no colour of their own: the icon uses the theme accent.
    assert!(v.iter().all(|t| !t.has_tint));
    // Every built-in tile gets its own icon, none falls back to the generic one.
    assert!(v.iter().all(|t| t.icon.as_str() != icon::BOLT));
    assert_eq!(v[1].icon.as_str(), icon::PULL);
    assert_eq!(v[2].icon.as_str(), icon::PUSH);
    assert_eq!(v[6].icon.as_str(), icon::VOLUME_UP);
    assert_eq!(v[7].icon.as_str(), icon::VOLUME_DOWN);
    assert_eq!(v[8].icon.as_str(), icon::MUTE);
    // Git push asks to confirm: marked as a danger tile, and it is the one waiting for the second tap.
    assert!(v[2].danger && v[2].confirm);
    assert_eq!(v.iter().filter(|t| t.danger).count(), 1);
    // Custom tiles: a colour only tints the icon; unknown labels get an icon by kind.
    let c = Config::parse("[[tile]]\nlabel='Snip'\ncolor='#7fb3e0'\nkeys='SUPER+SHIFT+S'\n[[tile]]\nlabel='Foo'\nkeys='CTRL+C'\n[[tile]]\nlabel='Bar'\ncommand=['x']", "/h").unwrap();
    let v = deck_views(&c.tiles, None);
    assert!(v[0].has_tint && !v[1].has_tint);
    assert_eq!(v[0].icon.as_str(), icon::SCREENSHOT);
    assert_eq!(v[1].icon.as_str(), icon::KEYBOARD);
    assert_eq!(v[2].icon.as_str(), icon::BOLT);
}
