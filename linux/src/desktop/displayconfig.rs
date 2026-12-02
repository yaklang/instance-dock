//! GNOME Mutter monitor layout.
//!
//! Needed to turn portal screenshots (rendered at the compositor's global
//! scale over the logical bounding box) back into logical pointer coordinates.
//! Verified on GNOME 51: two 3840x2160 outputs with scale 2.0 and 1.5 produce a
//! 6720x5120 screenshot because the logical bounding box is 3360x2560.

use std::collections::HashMap;

use serde::Deserialize;
use zbus::zvariant::{OwnedValue, Type};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LogicalLayout {
    pub width: f64,
    pub height: f64,
    /// Largest logical scale in use. The portal screenshot is rendered at this
    /// factor.
    pub max_scale: f64,
}

#[allow(dead_code)]
#[derive(Debug, Deserialize, Type)]
#[zvariant(signature = "(ua((ssss)a(siiddada{sv})a{sv})a(iiduba(ssss)a{sv})a{sv})")]
struct DisplayState(
    u32,
    Vec<MonitorEntry>,
    Vec<LogicalMonitor>,
    HashMap<String, OwnedValue>,
);

#[allow(dead_code)]
#[derive(Debug, Deserialize, Type)]
struct MonitorEntry(
    (String, String, String, String),
    Vec<ModeEntry>,
    HashMap<String, OwnedValue>,
);

#[allow(dead_code)]
#[derive(Debug, Deserialize, Type)]
struct ModeEntry(
    String,
    i32,
    i32,
    f64,
    f64,
    Vec<f64>,
    HashMap<String, OwnedValue>,
);

#[allow(dead_code)]
#[derive(Debug, Deserialize, Type)]
struct LogicalMonitor(
    i32,
    i32,
    f64,
    u32,
    bool,
    Vec<(String, String, String, String)>,
    HashMap<String, OwnedValue>,
);

fn debug(reason: &str) {
    if std::env::var_os("YTRAY_DEBUG").is_some() {
        eprintln!("displayconfig: {reason}");
    }
}

/// Query `org.gnome.Mutter.DisplayConfig`. Returns `None` for compositors
/// without the Mutter interface (KDE, wlroots, ...).
pub fn query() -> Option<LogicalLayout> {
    let result = query_impl();
    if result.is_none() {
        debug("layout unavailable");
    }
    result
}

fn query_impl() -> Option<LogicalLayout> {
    let Ok(connection) = zbus::blocking::Connection::session() else {
        debug("session bus unavailable");
        return None;
    };
    let reply = match connection.call_method(
        Some("org.gnome.Mutter.DisplayConfig"),
        "/org/gnome/Mutter/DisplayConfig",
        Some("org.gnome.Mutter.DisplayConfig"),
        "GetCurrentState",
        &(),
    ) {
        Ok(reply) => reply,
        Err(error) => {
            debug(&format!("GetCurrentState: {error}"));
            return None;
        }
    };
    let state: DisplayState = match reply.body().deserialize() {
        Ok(state) => state,
        Err(error) => {
            debug(&format!("deserialize: {error}"));
            return None;
        }
    };

    let mut physical: HashMap<&str, (f64, f64)> = HashMap::new();
    for monitor in &state.1 {
        let name = monitor.0 .0.as_str();
        let mut current = None;
        let mut first = None;
        for mode in &monitor.1 {
            let size = (f64::from(mode.1), f64::from(mode.2));
            first.get_or_insert(size);
            if mode
                .6
                .get("is-current")
                .and_then(|value| bool::try_from(value).ok())
                .unwrap_or(false)
            {
                current = Some(size);
            }
        }
        if let Some(size) = current.or(first) {
            physical.insert(name, size);
        }
    }

    let mut min_x = f64::MAX;
    let mut min_y = f64::MAX;
    let mut max_x = f64::MIN;
    let mut max_y = f64::MIN;
    let mut max_scale: f64 = 1.0;
    for logical in &state.2 {
        let scale = if logical.2 > 0.1 { logical.2 } else { 1.0 };
        let rotated = matches!(logical.3, 1 | 3 | 5 | 7);
        let mut width: f64 = 0.0;
        let mut height: f64 = 0.0;
        for (name, _, _, _) in &logical.5 {
            let Some((physical_width, physical_height)) = physical.get(name.as_str()) else {
                continue;
            };
            let logical_width = physical_width / scale;
            let logical_height = physical_height / scale;
            let (layout_width, layout_height) = if rotated {
                (logical_height, logical_width)
            } else {
                (logical_width, logical_height)
            };
            width = width.max(layout_width);
            height = height.max(layout_height);
        }
        if width <= 0.0 || height <= 0.0 {
            continue;
        }
        let x = f64::from(logical.0);
        let y = f64::from(logical.1);
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x + width);
        max_y = max_y.max(y + height);
        max_scale = max_scale.max(scale);
        debug(&format!(
            "logical monitor at ({x},{y}) {width}x{height} scale {scale}"
        ));
    }
    if min_x == f64::MAX || max_x <= min_x || max_y <= min_y {
        debug("no logical monitors");
        return None;
    }
    let layout = LogicalLayout {
        width: max_x - min_x,
        height: max_y - min_y,
        max_scale,
    };
    debug(&format!(
        "logical bbox {}x{} max scale {}",
        layout.width, layout.height, layout.max_scale
    ));
    Some(layout)
}

/// Derive the screenshot↔logical scale factor by comparing the portal image
/// size with the logical bounding box. GNOME renders at `max_scale`; the ratio
/// keeps this honest across fractional scales.
pub fn screenshot_scale(layout: LogicalLayout, pixel_width: u32) -> (f64, String) {
    if layout.width > 0.0 {
        let ratio = pixel_width as f64 / layout.width;
        if ratio > 0.1 {
            return (ratio, "mutter-displayconfig".into());
        }
    }
    (layout.max_scale, "mutter-scale".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_ratio_wins_over_declared_scale() {
        let layout = LogicalLayout {
            width: 3360.0,
            height: 2560.0,
            max_scale: 2.0,
        };
        let (scale, source) = screenshot_scale(layout, 6720);
        assert!((scale - 2.0).abs() < 1e-6);
        assert_eq!(source, "mutter-displayconfig");
    }

    #[test]
    fn declared_scale_is_the_fallback() {
        let layout = LogicalLayout {
            width: 0.0,
            height: 0.0,
            max_scale: 1.5,
        };
        let (scale, source) = screenshot_scale(layout, 1920);
        assert_eq!(scale, 1.5);
        assert_eq!(source, "mutter-scale");
    }
}
