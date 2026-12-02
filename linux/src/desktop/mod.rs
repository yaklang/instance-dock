pub mod atspi;
pub mod displayconfig;
pub mod keymap;
pub mod portal;
pub mod uinput;
pub mod wayland;
pub mod x11;

use std::path::Path;

use crate::error::{Result, YTrayError};
use crate::models::ComputerUseSettings;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionKind {
    X11,
    Wayland,
    Unknown,
}

impl SessionKind {
    pub fn name(self) -> &'static str {
        match self {
            SessionKind::X11 => "x11",
            SessionKind::Wayland => "wayland",
            SessionKind::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone)]
pub struct WindowInfo {
    pub id: String,
    pub title: String,
    pub app: String,
    pub pid: Option<u32>,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub active: bool,
}

#[derive(Debug, Clone)]
pub struct Capture {
    pub png: Vec<u8>,
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub logical_width: u32,
    pub logical_height: u32,
    pub scale: f64,
    pub scale_source: String,
}

pub trait InputBackend: Send {
    fn name(&self) -> &'static str;
    /// Logical desktop bounds, used by absolute uinput pointers. Backends
    /// without absolute positioning ignore this.
    fn set_bounds(&mut self, _width: f64, _height: f64) {}
    fn move_to(&mut self, x: f64, y: f64) -> Result<()>;
    fn click(&mut self, button: MouseButton, count: u32) -> Result<()>;
    fn scroll(&mut self, dy: i32) -> Result<()>;
    fn type_text(&mut self, text: &str) -> Result<()>;
    fn press_key(&mut self, key: &str, modifiers: &[String]) -> Result<()>;
}

pub trait ScreenBackend: Send {
    fn name(&self) -> &'static str;
    fn capture(&mut self) -> Result<Capture>;
    fn list_windows(&mut self) -> Result<Vec<WindowInfo>>;
    fn activate(&mut self, window: &WindowInfo) -> Result<()>;
    fn logical_size_hint(&mut self) -> Option<(u32, u32)> {
        None
    }
}

#[derive(Debug, Clone)]
pub struct DesktopStatus {
    pub session: &'static str,
    pub input_backend: String,
    pub screen_backend: String,
    pub input_available: bool,
    pub screen_available: bool,
    pub scale: f64,
    pub scale_source: String,
    pub notes: Vec<String>,
    pub warnings: Vec<String>,
}

pub struct Desktop {
    pub session: SessionKind,
    input: Option<Box<dyn InputBackend>>,
    screen: Option<Box<dyn ScreenBackend>>,
    pub notes: Vec<String>,
    pub warnings: Vec<String>,
    scale: f64,
    scale_source: String,
    logical_width: u32,
    logical_height: u32,
}

/// Resolve the display session. SSH sessions report `tty`, so fall back to
/// socket probes instead of trusting `XDG_SESSION_TYPE` alone.
pub fn detect_session() -> SessionKind {
    if let Ok(value) = std::env::var("YTRAY_SESSION_KIND") {
        match value.to_ascii_lowercase().as_str() {
            "x11" => return SessionKind::X11,
            "wayland" => return SessionKind::Wayland,
            _ => {}
        }
    }
    let wayland_socket = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|display| {
        let display = std::path::PathBuf::from(display);
        if display.is_absolute() {
            return display.exists();
        }
        std::env::var_os("XDG_RUNTIME_DIR")
            .map(std::path::PathBuf::from)
            .map(|dir| dir.join(display).exists())
            .unwrap_or(false)
    });
    let session_type = std::env::var("XDG_SESSION_TYPE")
        .unwrap_or_default()
        .to_ascii_lowercase();
    if wayland_socket || session_type == "wayland" {
        return SessionKind::Wayland;
    }
    if session_type == "x11" {
        return SessionKind::X11;
    }
    if std::env::var_os("DISPLAY").is_some_and(|display| !display.is_empty()) {
        return SessionKind::X11;
    }
    // Last resort: look for a compositor socket owned by this user.
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") {
        let runtime = std::path::PathBuf::from(runtime);
        if runtime.join("wayland-0").exists() {
            return SessionKind::Wayland;
        }
    }
    if std::path::Path::new("/tmp/.X11-unix/X0").exists() {
        return SessionKind::X11;
    }
    SessionKind::Unknown
}

fn env_override(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .filter(|value| !value.trim().is_empty())
}

impl Desktop {
    pub fn detect(settings: &ComputerUseSettings) -> Self {
        let session = detect_session();
        let mut notes = Vec::new();
        let mut warnings = Vec::new();
        notes.push(format!("会话类型：{}", session.name()));

        let screen_choice = settings
            .screen_backend
            .clone()
            .or_else(|| env_override("YTRAY_SCREEN_BACKEND"))
            .unwrap_or_else(|| "auto".into())
            .to_ascii_lowercase();
        let input_choice = settings
            .input_backend
            .clone()
            .or_else(|| env_override("YTRAY_INPUT_BACKEND"))
            .unwrap_or_else(|| "auto".into())
            .to_ascii_lowercase();

        let mut screen: Option<Box<dyn ScreenBackend>> = None;
        let wants_portal = matches!(screen_choice.as_str(), "portal" | "wayland" | "auto");
        let wants_x11 = matches!(screen_choice.as_str(), "x11" | "auto");
        match session {
            SessionKind::Wayland => {
                if wants_portal {
                    let wayland_screen = wayland::WaylandScreen::detect(true);
                    warnings.extend(wayland_screen.warnings.clone());
                    screen = Some(Box::new(wayland_screen));
                } else if screen_choice == "x11" {
                    match x11::X11Backend::connect() {
                        Ok(backend) => screen = Some(Box::new(backend)),
                        Err(error) => warnings.push(error.to_string()),
                    }
                }
            }
            SessionKind::X11 => {
                if wants_x11 {
                    match x11::X11Backend::connect() {
                        Ok(backend) => screen = Some(Box::new(backend)),
                        Err(error) => warnings.push(error.to_string()),
                    }
                }
            }
            SessionKind::Unknown => match x11::X11Backend::connect() {
                Ok(backend) => screen = Some(Box::new(backend)),
                Err(_) => {
                    let wayland_screen = wayland::WaylandScreen::detect(true);
                    warnings.extend(wayland_screen.warnings.clone());
                    screen = Some(Box::new(wayland_screen));
                }
            },
        }

        let mut input: Option<Box<dyn InputBackend>> = None;
        match input_choice.as_str() {
            "x11" => match x11::X11Backend::connect() {
                Ok(backend) => input = Some(Box::new(backend)),
                Err(error) => warnings.push(error.to_string()),
            },
            "uinput" | "ydotool" => match wayland::WaylandInput::new(input_choice == "ydotool") {
                Ok(backend) => input = Some(Box::new(backend)),
                Err(error) => warnings.push(error.to_string()),
            },
            _ => match session {
                SessionKind::X11 => match x11::X11Backend::connect() {
                    Ok(backend) => input = Some(Box::new(backend)),
                    Err(error) => warnings.push(error.to_string()),
                },
                SessionKind::Wayland => match wayland::WaylandInput::detect() {
                    Ok(backend) => input = Some(Box::new(backend)),
                    Err(error) => warnings.push(error.to_string()),
                },
                SessionKind::Unknown => match x11::X11Backend::connect() {
                    Ok(backend) => input = Some(Box::new(backend)),
                    Err(_) => match wayland::WaylandInput::detect() {
                        Ok(backend) => input = Some(Box::new(backend)),
                        Err(error) => warnings.push(error.to_string()),
                    },
                },
            },
        }

        let scale = 1.0;
        Self {
            session,
            input,
            screen,
            notes,
            warnings,
            scale,
            scale_source: "uninitialized".into(),
            logical_width: 0,
            logical_height: 0,
        }
    }

    pub fn status(&self) -> DesktopStatus {
        DesktopStatus {
            session: self.session.name(),
            input_backend: self
                .input
                .as_ref()
                .map(|backend| backend.name().to_string())
                .unwrap_or_else(|| "unavailable".into()),
            screen_backend: self
                .screen
                .as_ref()
                .map(|backend| backend.name().to_string())
                .unwrap_or_else(|| "unavailable".into()),
            input_available: self.input.is_some(),
            screen_available: self.screen.is_some(),
            scale: self.scale,
            scale_source: self.scale_source.clone(),
            notes: self.notes.clone(),
            warnings: self.warnings.clone(),
        }
    }

    fn ensure_scale(&mut self) -> Result<()> {
        if self.scale_source != "uninitialized" {
            return Ok(());
        }
        let capture = self.capture()?;
        self.scale = capture.scale;
        self.scale_source = capture.scale_source;
        Ok(())
    }

    pub fn capture(&mut self) -> Result<Capture> {
        let screen = self
            .screen
            .as_mut()
            .ok_or_else(|| YTrayError::DesktopUnavailable("没有可用的截图后端".into()))?;
        let capture = screen.capture()?;
        self.scale = capture.scale.max(0.1);
        self.scale_source = capture.scale_source.clone();
        self.logical_width = capture.logical_width;
        self.logical_height = capture.logical_height;
        Ok(capture)
    }

    pub fn list_windows(&mut self) -> Result<Vec<WindowInfo>> {
        let screen = self
            .screen
            .as_mut()
            .ok_or_else(|| YTrayError::DesktopUnavailable("没有可用的窗口枚举后端".into()))?;
        screen.list_windows()
    }

    pub fn activate(&mut self, window_id: &str) -> Result<()> {
        let windows = self.list_windows()?;
        let window = windows
            .into_iter()
            .find(|window| window.id == window_id)
            .ok_or_else(|| YTrayError::Desktop(format!("窗口不存在：{window_id}")))?;
        self.screen
            .as_mut()
            .ok_or_else(|| YTrayError::DesktopUnavailable("没有可用的窗口后端".into()))?
            .activate(&window)
    }

    /// Best-effort focus for a browser instance: match by PID first, then by
    /// the visible dock badge in the window title.
    pub fn activate_browser_instance(&mut self, pid: u32, badge: &str) -> Result<()> {
        let windows = self.list_windows()?;
        let candidate = windows
            .iter()
            .find(|window| window.pid == Some(pid))
            .or_else(|| {
                windows.iter().find(|window| {
                    let title = window.title.to_uppercase();
                    title.contains(&format!("[{}]", badge.to_uppercase()))
                        || title.contains(&format!("· {}", badge.to_uppercase()))
                })
            })
            .or_else(|| {
                windows.iter().find(|window| {
                    let app = window.app.to_lowercase();
                    app.contains("chrome") || app.contains("chromium") || app.contains("edge")
                })
            });
        let Some(candidate) = candidate else {
            return Err(YTrayError::Desktop("没有找到浏览器窗口".into()));
        };
        let id = candidate.id.clone();
        self.activate(&id)
    }

    pub fn click(
        &mut self,
        image_x: f64,
        image_y: f64,
        button: MouseButton,
        count: u32,
    ) -> Result<()> {
        self.ensure_scale()?;
        let (logical_x, logical_y) = (image_x / self.scale, image_y / self.scale);
        let input = self
            .input
            .as_mut()
            .ok_or_else(|| YTrayError::DesktopUnavailable("没有可用的输入后端".into()))?;
        input.set_bounds(self.logical_width as f64, self.logical_height as f64);
        input.move_to(logical_x, logical_y)?;
        std::thread::sleep(std::time::Duration::from_millis(60));
        input.click(button, count)
    }

    pub fn move_to(&mut self, image_x: f64, image_y: f64) -> Result<()> {
        self.ensure_scale()?;
        let (logical_x, logical_y) = (image_x / self.scale, image_y / self.scale);
        let width = self.logical_width as f64;
        let height = self.logical_height as f64;
        self.input
            .as_mut()
            .ok_or_else(|| YTrayError::DesktopUnavailable("没有可用的输入后端".into()))?
            .set_bounds(width, height);
        self.input
            .as_mut()
            .ok_or_else(|| YTrayError::DesktopUnavailable("没有可用的输入后端".into()))?
            .move_to(logical_x, logical_y)
    }

    pub fn type_text(&mut self, text: &str) -> Result<()> {
        self.input
            .as_mut()
            .ok_or_else(|| YTrayError::DesktopUnavailable("没有可用的输入后端".into()))?
            .type_text(text)
    }

    pub fn press_key(&mut self, key: &str, modifiers: &[String]) -> Result<()> {
        self.input
            .as_mut()
            .ok_or_else(|| YTrayError::DesktopUnavailable("没有可用的输入后端".into()))?
            .press_key(key, modifiers)
    }

    pub fn scroll(&mut self, dy: i32) -> Result<()> {
        self.input
            .as_mut()
            .ok_or_else(|| YTrayError::DesktopUnavailable("没有可用的输入后端".into()))?
            .scroll(dy)
    }

    pub fn scale(&self) -> f64 {
        self.scale
    }

    pub fn scale_source(&self) -> &str {
        &self.scale_source
    }

    pub fn screen_available(&self) -> bool {
        self.screen.is_some()
    }

    pub fn input_available(&self) -> bool {
        self.input.is_some()
    }

    pub fn dependency_notes() -> Vec<String> {
        let mut notes = Vec::new();
        notes.push(format!("会话：{}", detect_session().name()));
        if let Some(display) = std::env::var_os("DISPLAY") {
            notes.push(format!("DISPLAY={}", display.to_string_lossy()));
        }
        if let Some(wayland) = std::env::var_os("WAYLAND_DISPLAY") {
            notes.push(format!("WAYLAND_DISPLAY={}", wayland.to_string_lossy()));
        }
        match uinput::uinput_available() {
            Ok(()) => notes.push("/dev/uinput 可写".into()),
            Err(message) => notes.push(format!("/dev/uinput 不可用：{message}")),
        }
        if wayland::ydotool_available() {
            notes.push("ydotool 可用".into());
        }
        if portal::portal_available() {
            notes.push("xdg-desktop-portal 可用".into());
        } else {
            notes.push("xdg-desktop-portal 不可用".into());
        }
        if atspi::AtSpiScreen::available() {
            notes.push("AT-SPI 可用".into());
        }
        notes
    }
}

/// Whether a well-known name is owned on the session bus. Used for tray and
/// portal availability checks without pulling D-Bus into the UI crate.
pub fn session_bus_has_owner(name: &str) -> bool {
    let Ok(connection) = zbus::blocking::Connection::session() else {
        return false;
    };
    connection
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "NameHasOwner",
            &(name,),
        )
        .ok()
        .and_then(|reply| reply.body().deserialize::<bool>().ok())
        .unwrap_or(false)
}

/// True when the path looks like an AppImage mount, which affects update and
/// autostart handling.
pub fn is_appimage_mount(path: &Path) -> bool {
    path.to_string_lossy().contains("/.mount_") || path.to_string_lossy().contains("/tmp/.mount_")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_detection_returns_a_valid_kind() {
        let session = detect_session();
        assert!(matches!(
            session,
            SessionKind::X11 | SessionKind::Wayland | SessionKind::Unknown
        ));
    }

    #[test]
    fn explicit_session_override_wins() {
        // The override is process-wide, so restore it afterwards.
        let previous = std::env::var("YTRAY_SESSION_KIND").ok();
        unsafe { std::env::set_var("YTRAY_SESSION_KIND", "wayland") };
        assert_eq!(detect_session(), SessionKind::Wayland);
        unsafe { std::env::set_var("YTRAY_SESSION_KIND", "x11") };
        assert_eq!(detect_session(), SessionKind::X11);
        unsafe {
            match previous {
                Some(value) => std::env::set_var("YTRAY_SESSION_KIND", value),
                None => std::env::remove_var("YTRAY_SESSION_KIND"),
            }
        }
    }

    #[test]
    fn dependency_notes_are_actionable() {
        let notes = Desktop::dependency_notes();
        assert!(!notes.is_empty());
        assert!(notes.iter().any(|note| note.starts_with("会话：")));
    }
}
