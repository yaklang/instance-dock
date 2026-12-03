//! XKB layout aware character → keycode mapping.
//!
//! uinput sends Linux keycodes; the compositor then applies the active XKB
//! layout. Mapping a character with a fixed US table therefore types the wrong
//! text on Colemak, Dvorak, or any non-US layout. Resolve the active layout and
//! ask libxkbcommon which physical key produces the requested character.

use std::process::Command;

use xkbcommon::xkb;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutNames {
    pub layout: String,
    pub variant: String,
}

impl Default for LayoutNames {
    fn default() -> Self {
        Self {
            layout: "us".into(),
            variant: String::new(),
        }
    }
}

fn parse_xkb_source(text: &str) -> Option<LayoutNames> {
    // `[('xkb', 'us+colemak')]` — the first quoted field is the source type
    // (`xkb`), the second is `<layout>+<variant>`.
    let start = text.find("('xkb'")?;
    let rest = &text[start + 1..];
    let value = rest.split('\'').nth(3)?;
    let (layout, variant) = value.split_once('+').unwrap_or((value, ""));
    if layout.is_empty() {
        return None;
    }
    Some(LayoutNames {
        layout: layout.to_string(),
        variant: variant.to_string(),
    })
}

fn gsettings_layout() -> Option<LayoutNames> {
    // The most-recently-used list starts with the active source. Fall back to
    // the configured list when MRU is empty.
    for key in ["mru-sources", "sources"] {
        let output = Command::new("gsettings")
            .args(["get", "org.gnome.desktop.input-sources", key])
            .output()
            .ok()?;
        if !output.status.success() {
            continue;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        if let Some(layout) = parse_xkb_source(&text) {
            return Some(layout);
        }
    }
    None
}

fn setxkbmap_layout() -> Option<LayoutNames> {
    let output = Command::new("setxkbmap").arg("-query").output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let layout = text
        .lines()
        .find_map(|line| line.strip_prefix("layout:"))
        .map(str::trim)
        .unwrap_or("");
    let variant = text
        .lines()
        .find_map(|line| line.strip_prefix("variant:"))
        .map(str::trim)
        .unwrap_or("");
    // XWayland can list several groups ("us,us") while GNOME has one active
    // source. Prefer the last non-empty entry; it is the configured variant.
    let layout = layout.split(',').next_back().unwrap_or(layout).trim();
    let variant = variant.split(',').next_back().unwrap_or(variant).trim();
    if layout.is_empty() {
        None
    } else {
        Some(LayoutNames {
            layout: layout.to_string(),
            variant: variant.to_string(),
        })
    }
}

pub fn active_layout() -> LayoutNames {
    if let Ok(layout) = std::env::var("YTRAY_XKB_LAYOUT") {
        return LayoutNames {
            layout,
            variant: std::env::var("YTRAY_XKB_VARIANT").unwrap_or_default(),
        };
    }
    gsettings_layout()
        .or_else(setxkbmap_layout)
        .unwrap_or_default()
}

pub struct LayoutMap {
    keymap: xkb::Keymap,
}

impl LayoutMap {
    pub fn new(names: &LayoutNames) -> Option<Self> {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let keymap = xkb::Keymap::new_from_names(
            &context,
            "",
            "",
            names.layout.as_str(),
            names.variant.as_str(),
            None,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )?;
        Some(Self { keymap })
    }

    /// Linux evdev keycode plus whether Shift is required.
    pub fn key_for_char(&self, character: char) -> Option<(u16, bool)> {
        let wanted = character as u32;
        let min = self.keymap.min_keycode().raw();
        let max = self.keymap.max_keycode().raw();
        for code in min..=max {
            let keycode = xkb::Keycode::new(code);
            let levels = self.keymap.num_levels_for_key(keycode, 0);
            for level in 0..levels.min(4) {
                for keysym in self.keymap.key_get_syms_by_level(keycode, 0, level) {
                    if xkb::keysym_to_utf32(*keysym) == wanted {
                        // xkbcommon keycodes are evdev keycodes + 8.
                        let evdev = code.checked_sub(8)?;
                        if evdev == 0 || evdev > u8::MAX as u32 {
                            continue;
                        }
                        let shift = match level {
                            0 => false,
                            1 => true,
                            _ => continue,
                        };
                        return Some((evdev as u16, shift));
                    }
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_gnome_source_tuple() {
        let parsed = parse_xkb_source("[('xkb', 'us+colemak')]").expect("source");
        assert_eq!(parsed.layout, "us");
        assert_eq!(parsed.variant, "colemak");
        assert!(parse_xkb_source("[]").is_none());
    }

    #[test]
    fn us_and_colemak_resolve_different_keys() {
        let us = LayoutMap::new(&LayoutNames {
            layout: "us".into(),
            variant: String::new(),
        })
        .expect("US keymap");
        let colemak = LayoutMap::new(&LayoutNames {
            layout: "us".into(),
            variant: "colemak".into(),
        })
        .expect("Colemak keymap");
        assert_eq!(us.key_for_char('e'), Some((18, false)));
        assert_eq!(colemak.key_for_char('e'), Some((37, false)));
        assert_eq!(us.key_for_char('E'), Some((18, true)));
    }
}
