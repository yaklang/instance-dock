pub mod atspi;
pub mod displayconfig;
pub mod feedback;
pub mod keymap;
pub mod layout;
pub mod overlay;
pub mod portal;
pub mod uinput;
pub mod wayland;
pub mod x11;

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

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
    pub image_scale: f64,
    pub logical_width: u32,
    pub logical_height: u32,
    pub pointer: Option<(f64, f64)>,
    pub target: Option<overlay::Rect>,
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
    image_scale: f64,
    logical_width: u32,
    logical_height: u32,
    pointer: Option<(f64, f64)>,
    target: Option<overlay::Rect>,
    x11_portal_fallback: bool,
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

        // Mutter exposes the real global scale before the first screenshot;
        // without this, desktop_status lies (1.0 on a 2x desktop) until a
        // capture happens.
        let (scale, scale_source, logical_width, logical_height) = match displayconfig::query() {
            Some(layout) => (
                layout.max_scale.max(0.1),
                "mutter-displayconfig".to_string(),
                layout.width.round() as u32,
                layout.height.round() as u32,
            ),
            None => {
                // X11 has no Mutter DisplayConfig. Ask the screen backend for
                // the XRandR size so `--desktop-status` is useful before the
                // first screenshot.
                let size = screen
                    .as_mut()
                    .and_then(|screen| screen.logical_size_hint());
                match size {
                    Some((width, height)) => (1.0, "x11-xrandr".to_string(), width, height),
                    None => (1.0, "uninitialized".to_string(), 0, 0),
                }
            }
        };
        Self {
            session,
            input,
            screen,
            notes,
            warnings,
            scale,
            scale_source,
            image_scale: scale,
            logical_width,
            logical_height,
            pointer: None,
            target: None,
            x11_portal_fallback: false,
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
            image_scale: self.image_scale,
            logical_width: self.logical_width,
            logical_height: self.logical_height,
            pointer: self.pointer,
            target: self.target,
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
        let primary = if self.x11_portal_fallback {
            Err(YTrayError::Desktop("X11 XGetImage 已禁用".into()))
        } else {
            let screen = self
                .screen
                .as_mut()
                .ok_or_else(|| YTrayError::DesktopUnavailable("没有可用的截图后端".into()))?;
            screen.capture()
        };
        let mut capture = match primary {
            Ok(capture) => capture,
            Err(primary_error) if self.session == SessionKind::X11 => {
                // Xwayland returns BadMatch for XGetImage(root) on some
                // compositor versions (GNOME 51 here), even for small tiles.
                // The portal screenshot works in the same session, so use it
                // instead of degrading desktop_get_state to a black image.
                let png = portal::PortalScreen::new()?
                    .capture()
                    .map_err(|portal_error| {
                        YTrayError::Desktop(format!(
                            "X11 截图失败：{primary_error}；portal 回退失败：{portal_error}"
                        ))
                    })?;
                let (pixel_width, pixel_height) = crate::cdp::png_dimensions(&png)
                    .ok_or_else(|| YTrayError::Desktop("portal 截图 PNG 无效".into()))?;
                let (logical_width, logical_height, scale, scale_source) =
                    if let Some(layout) = displayconfig::query() {
                        let (scale, source) = displayconfig::screenshot_scale(layout, pixel_width);
                        (
                            layout.width.round() as u32,
                            layout.height.round() as u32,
                            scale,
                            format!("x11-portal-{source}"),
                        )
                    } else {
                        let scale = self.scale.max(0.1);
                        (
                            (f64::from(pixel_width) / scale).round() as u32,
                            (f64::from(pixel_height) / scale).round() as u32,
                            scale,
                            "x11-portal-fallback".to_string(),
                        )
                    };
                self.x11_portal_fallback = true;
                let note = "X11 XGetImage 不可用，截图已回退 xdg-desktop-portal".to_string();
                if !self.notes.contains(&note) {
                    self.notes.push(note);
                }
                Capture {
                    png,
                    pixel_width,
                    pixel_height,
                    logical_width,
                    logical_height,
                    scale,
                    scale_source,
                }
            }
            Err(error) => return Err(error),
        };
        self.scale = capture.scale.max(0.1);
        self.scale_source = capture.scale_source.clone();
        // `image_scale` belongs to the preview returned by desktop_get_state.
        // Do not reset it here: periodic captures would silently make the next
        // click use logical pixels instead of preview pixels.
        // X11 reports device pixels while Mutter reports the logical desktop.
        // Divide only when the backend did not already supply logical bounds
        // (portal does); otherwise a 2x display makes click coordinates 2x off.
        if capture.logical_width == capture.pixel_width
            && capture.logical_height == capture.pixel_height
            && self.scale > 1.0
        {
            capture.logical_width = (f64::from(capture.pixel_width) / self.scale).round() as u32;
            capture.logical_height = (f64::from(capture.pixel_height) / self.scale).round() as u32;
            capture.scale = self.scale;
            capture.scale_source = "mutter-displayconfig".into();
        }
        self.logical_width = capture.logical_width;
        self.logical_height = capture.logical_height;

        if std::env::var_os("YTRAY_DISABLE_OVERLAY").is_none() {
            if let Ok(image) = image::load_from_memory(&capture.png) {
                let mut rgba = image.to_rgba8();
                if let Some(rect) = self.target {
                    overlay::draw_target(&mut rgba, rect, self.scale);
                }
                if let Some((x, y)) = self.pointer {
                    overlay::draw_cursor(&mut rgba, x, y, self.scale);
                }
                let mut annotated = Vec::new();
                if rgba
                    .write_to(
                        &mut std::io::Cursor::new(&mut annotated),
                        image::ImageFormat::Png,
                    )
                    .is_ok()
                {
                    capture.png = annotated;
                }
            }
        }
        Ok(capture)
    }

    pub fn pointer(&self) -> Option<(f64, f64)> {
        self.pointer
    }

    pub fn target(&self) -> Option<overlay::Rect> {
        self.target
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
        self.target = Some(overlay::Rect {
            x: window.x,
            y: window.y,
            width: window.width,
            height: window.height,
        });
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
        self.target = Some(overlay::Rect {
            x: candidate.x,
            y: candidate.y,
            width: candidate.width,
            height: candidate.height,
        });
        let id = candidate.id.clone();
        self.activate(&id)
    }

    /// Record a target rectangle discovered through CDP. Native Wayland
    /// Chrome is invisible to AT-SPI, so its own window bounds are the only
    /// reliable source for the screenshot highlight.
    pub fn set_target_rect(&mut self, x: f64, y: f64, width: f64, height: f64) {
        if width > 0.0 && height > 0.0 {
            self.target = Some(overlay::Rect {
                x,
                y,
                width,
                height,
            });
        }
    }

    pub fn click(
        &mut self,
        image_x: f64,
        image_y: f64,
        button: MouseButton,
        count: u32,
    ) -> Result<()> {
        self.ensure_scale()?;
        let image_scale = if self.image_scale > 0.0 {
            self.image_scale
        } else {
            self.scale
        };
        let (logical_x, logical_y) = (image_x / image_scale, image_y / image_scale);
        let input = self
            .input
            .as_mut()
            .ok_or_else(|| YTrayError::DesktopUnavailable("没有可用的输入后端".into()))?;
        input.set_bounds(self.logical_width as f64, self.logical_height as f64);
        input.move_to(logical_x, logical_y)?;
        self.pointer = Some((logical_x, logical_y));
        std::thread::sleep(std::time::Duration::from_millis(60));
        input.click(button, count)
    }

    pub fn move_to(&mut self, image_x: f64, image_y: f64) -> Result<()> {
        self.ensure_scale()?;
        let image_scale = if self.image_scale > 0.0 {
            self.image_scale
        } else {
            self.scale
        };
        let (logical_x, logical_y) = (image_x / image_scale, image_y / image_scale);
        let width = self.logical_width as f64;
        let height = self.logical_height as f64;
        self.input
            .as_mut()
            .ok_or_else(|| YTrayError::DesktopUnavailable("没有可用的输入后端".into()))?
            .set_bounds(width, height);
        self.pointer = Some((logical_x, logical_y));
        self.input
            .as_mut()
            .ok_or_else(|| YTrayError::DesktopUnavailable("没有可用的输入后端".into()))?
            .move_to(logical_x, logical_y)
    }

    pub fn type_text(&mut self, text: &str) -> Result<()> {
        let input = self
            .input
            .as_mut()
            .ok_or_else(|| YTrayError::DesktopUnavailable("没有可用的输入后端".into()))?;
        // Fcitx/Rime converts synthetic letters into composed text. ASCII can
        // be typed through the keymap once the input method is suspended;
        // non-ASCII needs the clipboard because no keymap can produce it.
        if text.is_ascii() {
            let _guard = ImeGuard::suspend();
            return input.type_text(text);
        }
        let backup = ClipboardBackup::set(text)?;
        let guard = ImeGuard::suspend();
        let result = input.press_key("v", &["ctrl".to_string()]);
        // Give the target a moment to consume the paste before restoring the
        // user's previous clipboard. The guard restores the IME afterwards.
        std::thread::sleep(Duration::from_millis(250));
        drop(guard);
        backup.restore();
        result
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

    /// The ratio between the most recently returned image and the logical
    /// desktop. A downscaled preview and a full screenshot need different
    /// coordinate conversions.
    pub fn image_scale(&self) -> f64 {
        self.image_scale
    }

    pub fn set_image_scale(&mut self, scale: f64) {
        if scale > 0.0 {
            self.image_scale = scale;
        }
    }

    pub fn logical_size(&self) -> (u32, u32) {
        (self.logical_width, self.logical_height)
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

struct ImeGuard {
    restore: bool,
}

impl ImeGuard {
    fn suspend() -> Self {
        let active = Command::new("fcitx5-remote")
            .output()
            .ok()
            .is_some_and(|output| String::from_utf8_lossy(&output.stdout).trim() == "2");
        if active {
            let closed = Command::new("fcitx5-remote")
                .arg("-c")
                .status()
                .map(|status| status.success())
                .unwrap_or(false);
            return Self { restore: closed };
        }
        Self { restore: false }
    }
}

impl Drop for ImeGuard {
    fn drop(&mut self) {
        if self.restore {
            let _ = Command::new("fcitx5-remote").arg("-o").status();
        }
    }
}

#[derive(Clone, Copy)]
enum ClipboardKind {
    Wayland,
    X11,
}

struct ClipboardBackup {
    kind: ClipboardKind,
    previous: Option<String>,
    restore: bool,
}

impl ClipboardBackup {
    fn set(text: &str) -> Result<Self> {
        let kind = ClipboardKind::detect().ok_or_else(|| {
            YTrayError::Desktop(
                "非 ASCII 文本需要 wl-copy（Wayland）或 xclip（X11）才能输入".into(),
            )
        })?;
        let previous = kind.read().ok();
        kind.write(text)?;
        Ok(Self {
            kind,
            previous,
            restore: true,
        })
    }

    fn restore(mut self) {
        if let Some(previous) = self.previous.take() {
            let _ = self.kind.write(&previous);
        } else {
            let _ = self.kind.clear();
        }
        self.restore = false;
    }
}

impl Drop for ClipboardBackup {
    fn drop(&mut self) {
        if self.restore {
            if let Some(previous) = self.previous.take() {
                let _ = self.kind.write(&previous);
            } else {
                let _ = self.kind.clear();
            }
        }
    }
}

impl ClipboardKind {
    fn detect() -> Option<Self> {
        if std::env::var_os("WAYLAND_DISPLAY").is_some() && which("wl-copy") && which("wl-paste") {
            return Some(Self::Wayland);
        }
        if std::env::var_os("DISPLAY").is_some() && which("xclip") {
            return Some(Self::X11);
        }
        None
    }

    fn read(self) -> Result<String> {
        let output = match self {
            Self::Wayland => Command::new("wl-paste").args(["--no-newline"]).output(),
            Self::X11 => Command::new("xclip")
                .args(["-selection", "clipboard", "-o"])
                .output(),
        }
        .map_err(|error| YTrayError::Desktop(format!("读取剪贴板失败：{error}")))?;
        if !output.status.success() {
            return Err(YTrayError::Desktop("剪贴板为空或不可读".into()));
        }
        if output.stdout.len() > 1024 * 1024 {
            return Err(YTrayError::Desktop("剪贴板内容超过 1 MiB，未覆盖".into()));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    fn write(self, text: &str) -> Result<()> {
        let mut command = match self {
            Self::Wayland => Command::new("wl-copy"),
            Self::X11 => {
                let mut command = Command::new("xclip");
                command.args(["-selection", "clipboard", "-i"]);
                command
            }
        };
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| YTrayError::Desktop(format!("写入剪贴板失败：{error}")))?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(text.as_bytes())
                .map_err(|error| YTrayError::Desktop(format!("写入剪贴板失败：{error}")))?;
        }
        let status = child
            .wait()
            .map_err(|error| YTrayError::Desktop(format!("写入剪贴板失败：{error}")))?;
        if !status.success() {
            return Err(YTrayError::Desktop("剪贴板工具返回失败".into()));
        }
        Ok(())
    }

    fn clear(self) -> Result<()> {
        match self {
            Self::Wayland => {
                let status = Command::new("wl-copy")
                    .arg("--clear")
                    .status()
                    .map_err(|error| YTrayError::Desktop(format!("清空剪贴板失败：{error}")))?;
                if status.success() {
                    Ok(())
                } else {
                    Err(YTrayError::Desktop("清空剪贴板失败".into()))
                }
            }
            Self::X11 => self.write(""),
        }
    }
}

fn which(binary: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|directory| directory.join(binary).is_file())
    })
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
