use std::time::Duration;

use crate::desktop::atspi::AtSpiScreen;
use crate::desktop::keymap;
use crate::desktop::portal::{self, PortalScreen};
use crate::desktop::uinput::{uinput_available, UinputDevice};
use crate::desktop::x11::X11Backend;
use crate::desktop::{Capture, InputBackend, MouseButton, ScreenBackend, WindowInfo};
use crate::error::{Result, YTrayError};

/// Wayland has no absolute pointer protocol available to unprivileged clients.
/// YTray clamps the pointer to the top-left corner with a large negative
/// relative move, then walks to the target in small steps so libinput's
/// acceleration stays close to 1:1.
const WARP_STEP: i32 = 24;

pub struct WaylandInput {
    keyboard: Option<UinputDevice>,
    /// Absolute pointer used for motion; relative pointer if creation failed.
    pointer: Option<UinputDevice>,
    /// Separate relative pointer for buttons and wheel. GNOME ignores button
    /// events from an absolute uinput device, so motion and buttons use
    /// different devices. Falls back to `pointer` when absent.
    buttons: Option<UinputDevice>,
    use_ydotool: bool,
    absolute_pointer: bool,
    bounds: Option<(f64, f64)>,
}

impl WaylandInput {
    pub fn new(force_ydotool: bool) -> Result<Self> {
        if force_ydotool {
            if !ydotool_available() {
                return Err(YTrayError::DesktopUnavailable(
                    "ydotool 不可用：请安装 ydotool 并启动 ydotoold".into(),
                ));
            }
            return Ok(Self {
                keyboard: None,
                pointer: None,
                buttons: None,
                use_ydotool: true,
                absolute_pointer: false,
                bounds: None,
            });
        }
        Self::detect()
    }

    pub fn detect() -> Result<Self> {
        if uinput_available().is_ok() {
            let keyboard = UinputDevice::keyboard().ok();
            let absolute = UinputDevice::pointer_absolute();
            if let Err(error) = &absolute {
                crate::logging::warn(&format!("uinput 绝对指针创建失败，回退相对指针：{error}"));
            }
            let relative = UinputDevice::pointer().ok();
            let (pointer, buttons, absolute_pointer) = match absolute {
                Ok(absolute) => (Some(absolute), relative, true),
                Err(_) => (relative, None, false),
            };
            if keyboard.is_some() && pointer.is_some() {
                return Ok(Self {
                    keyboard,
                    pointer,
                    buttons,
                    use_ydotool: false,
                    absolute_pointer,
                    bounds: None,
                });
            }
            crate::logging::warn("uinput 设备创建失败，尝试 ydotool");
        }
        if ydotool_available() {
            return Ok(Self {
                keyboard: None,
                pointer: None,
                buttons: None,
                use_ydotool: true,
                absolute_pointer: false,
                bounds: None,
            });
        }
        Err(YTrayError::DesktopUnavailable(format!(
            "Wayland 输入后端不可用：{}；或安装并启动 ydotool/ydotoold",
            uinput_available().err().unwrap_or_default()
        )))
    }

    fn ydotool_key(&self, chord: &str) -> Result<()> {
        let status = std::process::Command::new("ydotool")
            .args(["key", chord])
            .status()
            .map_err(|error| YTrayError::Desktop(format!("ydotool 执行失败：{error}")))?;
        if status.success() {
            Ok(())
        } else {
            Err(YTrayError::Desktop(format!("ydotool key {chord} 失败")))
        }
    }
}

impl WaylandInput {
    fn with_keyboard<F: FnOnce(&mut UinputDevice) -> Result<()>>(
        &mut self,
        action: F,
    ) -> Result<()> {
        match self.keyboard.as_mut() {
            Some(keyboard) => action(keyboard),
            None => Err(YTrayError::Desktop("uinput 键盘不可用".into())),
        }
    }

    fn with_pointer<F: FnOnce(&mut UinputDevice) -> Result<()>>(
        &mut self,
        action: F,
    ) -> Result<()> {
        match self.pointer.as_mut() {
            Some(pointer) => action(pointer),
            None => Err(YTrayError::Desktop("uinput 指针不可用".into())),
        }
    }

    fn with_buttons<F: FnOnce(&mut UinputDevice) -> Result<()>>(
        &mut self,
        action: F,
    ) -> Result<()> {
        match self.buttons.as_mut().or(self.pointer.as_mut()) {
            Some(pointer) => action(pointer),
            None => Err(YTrayError::Desktop("uinput 指针不可用".into())),
        }
    }
}

fn absolute_axis(value: f64, extent: f64) -> i32 {
    if extent <= 0.0 {
        return 0;
    }
    (value / extent * 65_535.0).round().clamp(0.0, 65_535.0) as i32
}

fn focus_nudge(pointer: &mut UinputDevice) {
    pointer.move_relative(1, 0);
    std::thread::sleep(Duration::from_millis(8));
    pointer.move_relative(-1, 0);
    std::thread::sleep(Duration::from_millis(8));
}

impl InputBackend for WaylandInput {
    fn name(&self) -> &'static str {
        if self.use_ydotool {
            "wayland-ydotool"
        } else {
            "wayland-uinput"
        }
    }

    fn set_bounds(&mut self, width: f64, height: f64) {
        if width > 0.0 && height > 0.0 {
            self.bounds = Some((width, height));
        }
    }

    fn move_to(&mut self, x: f64, y: f64) -> Result<()> {
        if self.use_ydotool {
            let status = std::process::Command::new("ydotool")
                .args(["mousemove", "--absolute"])
                .arg(format!("{}", x.round() as i32))
                .arg(format!("{}", y.round() as i32))
                .status()
                .map_err(|error| YTrayError::Desktop(format!("ydotool 执行失败：{error}")))?;
            return if status.success() {
                Ok(())
            } else {
                Err(YTrayError::Desktop("ydotool mousemove 失败".into()))
            };
        }
        if self.absolute_pointer {
            let (width, height) = self
                .bounds
                .ok_or_else(|| YTrayError::Desktop("绝对指针缺少桌面逻辑尺寸，请先截图".into()))?;
            let abs_x = absolute_axis(x, width);
            let abs_y = absolute_axis(y, height);
            return self.with_pointer(|pointer| {
                pointer.move_absolute(abs_x, abs_y);
                Ok(())
            });
        }
        let target_x = x.round() as i32;
        let target_y = y.round() as i32;
        self.with_pointer(|pointer| {
            pointer.move_relative(-20_000, -20_000);
            std::thread::sleep(Duration::from_millis(12));
            let mut remaining_x = target_x;
            let mut remaining_y = target_y;
            while remaining_x != 0 || remaining_y != 0 {
                let step_x = remaining_x.clamp(-WARP_STEP, WARP_STEP);
                let step_y = remaining_y.clamp(-WARP_STEP, WARP_STEP);
                pointer.move_relative(step_x, step_y);
                remaining_x -= step_x;
                remaining_y -= step_y;
                std::thread::sleep(Duration::from_millis(2));
            }
            Ok(())
        })
    }

    fn click(&mut self, button: MouseButton, count: u32) -> Result<()> {
        if self.use_ydotool {
            let code = match button {
                MouseButton::Left => "0x40",
                MouseButton::Right => "0x41",
                MouseButton::Middle => "0x42",
            };
            for _ in 0..count.max(1) {
                let status = std::process::Command::new("ydotool")
                    .args(["click", code])
                    .status()
                    .map_err(|error| YTrayError::Desktop(format!("ydotool 执行失败：{error}")))?;
                if !status.success() {
                    return Err(YTrayError::Desktop("ydotool click 失败".into()));
                }
                std::thread::sleep(Duration::from_millis(40));
            }
            return Ok(());
        }
        let code = match button {
            MouseButton::Left => keymap::BTN_LEFT,
            MouseButton::Right => keymap::BTN_RIGHT,
            MouseButton::Middle => keymap::BTN_MIDDLE,
        };
        let hold = Duration::from_millis(40);
        for _ in 0..count.max(1) {
            self.with_buttons(|pointer| {
                focus_nudge(pointer);
                pointer.button(code, true);
                // Mutter drops a release that arrives in the same frame as
                // the press, leaving the button logically stuck down.
                std::thread::sleep(hold);
                pointer.button(code, false);
                Ok(())
            })?;
            std::thread::sleep(hold);
        }
        Ok(())
    }

    fn scroll(&mut self, dy: i32) -> Result<()> {
        if self.use_ydotool {
            return Err(YTrayError::Desktop(
                "ydotool 后端暂不支持滚轮，请使用 uinput 后端".into(),
            ));
        }
        let amount = if dy == 0 { 1 } else { dy };
        // The relative button device never moves, so GNOME does not route its
        // wheel events to the surface under the absolute pointer. Send the
        // wheel on the absolute device that performed the last move instead;
        // it already owns the pointer focus.
        self.with_buttons(|pointer| {
            // The relative device owns buttons and wheel. A net-zero nudge
            // gives Mutter a motion event on that device so its pointer focus
            // is current before the wheel is delivered.
            focus_nudge(pointer);
            pointer.scroll(-amount);
            Ok(())
        })
    }

    fn type_text(&mut self, text: &str) -> Result<()> {
        if self.use_ydotool {
            let status = std::process::Command::new("ydotool")
                .args(["type", "--"])
                .arg(text)
                .status()
                .map_err(|error| YTrayError::Desktop(format!("ydotool 执行失败：{error}")))?;
            return if status.success() {
                Ok(())
            } else {
                Err(YTrayError::Desktop("ydotool type 失败".into()))
            };
        }
        let layout =
            crate::desktop::layout::LayoutMap::new(&crate::desktop::layout::active_layout());
        for c in text.chars() {
            if c == '\r' {
                continue;
            }
            let mapped = layout
                .as_ref()
                .and_then(|layout| layout.key_for_char(c))
                .or_else(|| keymap::char_key(c));
            let Some((code, shift)) = mapped else {
                return Err(YTrayError::Desktop(format!("字符无法映射到键码：{c:?}")));
            };
            self.with_keyboard(|keyboard| {
                if shift {
                    keyboard.key(keymap::KEY_LEFTSHIFT, true);
                }
                keyboard.tap(code);
                if shift {
                    keyboard.key(keymap::KEY_LEFTSHIFT, false);
                }
                Ok(())
            })?;
            std::thread::sleep(Duration::from_millis(6));
        }
        Ok(())
    }

    fn press_key(&mut self, key: &str, modifiers: &[String]) -> Result<()> {
        if self.use_ydotool {
            let mut chord = String::new();
            for modifier in modifiers {
                chord.push_str(&modifier.to_lowercase());
                chord.push('+');
            }
            chord.push_str(key);
            return self.ydotool_key(&chord);
        }
        let mut modifier_codes = Vec::new();
        for modifier in modifiers {
            let code = keymap::modifier_key(modifier)
                .ok_or_else(|| YTrayError::Desktop(format!("不支持的修饰键：{modifier}")))?;
            modifier_codes.push(code);
        }
        let mut synthetic_shift = false;
        let code = if key.chars().count() == 1 {
            let c = key.chars().next().unwrap_or(' ');
            let c = if c.is_ascii_uppercase() {
                synthetic_shift = true;
                c.to_ascii_lowercase()
            } else {
                c
            };
            crate::desktop::layout::LayoutMap::new(&crate::desktop::layout::active_layout())
                .and_then(|layout| layout.key_for_char(c))
                .or_else(|| keymap::char_key(c))
                .map(|(code, _)| code)
                .ok_or_else(|| YTrayError::Desktop(format!("不支持的按键：{key}")))?
        } else {
            keymap::named_key(key)
                .ok_or_else(|| YTrayError::Desktop(format!("不支持的按键：{key}")))?
        };
        if synthetic_shift {
            modifier_codes.push(keymap::KEY_LEFTSHIFT);
        }
        self.with_keyboard(|keyboard| {
            for code in &modifier_codes {
                keyboard.key(*code, true);
            }
            keyboard.tap(code);
            for code in modifier_codes.iter().rev() {
                keyboard.key(*code, false);
            }
            Ok(())
        })
    }
}

pub fn ydotool_available() -> bool {
    if portal::which("ydotool") {
        // A running daemon owns the uinput device; without it the CLI fails.
        let output = std::process::Command::new("ydotool").arg("help").output();
        output
            .map(|output| output.status.success() || !output.stdout.is_empty())
            .unwrap_or(false)
    } else {
        false
    }
}

pub struct WaylandScreen {
    portal: Option<PortalScreen>,
    atspi: Option<AtSpiScreen>,
    xwayland: Option<X11Backend>,
    pub warnings: Vec<String>,
}

impl WaylandScreen {
    pub fn detect(use_portal: bool) -> Self {
        let mut warnings = Vec::new();
        let portal = if use_portal {
            match PortalScreen::new() {
                Ok(portal) => {
                    if portal::portal_available() {
                        Some(portal)
                    } else {
                        warnings.push("xdg-desktop-portal 未运行，尝试 grim/spectacle".into());
                        None
                    }
                }
                Err(error) => {
                    warnings.push(error.to_string());
                    None
                }
            }
        } else {
            None
        };
        let atspi = match AtSpiScreen::connect() {
            Ok(screen) => Some(screen),
            Err(error) => {
                warnings.push(format!("窗口枚举不可用：{error}"));
                None
            }
        };
        let xwayland = X11Backend::connect().ok();
        if portal.is_none() && !portal::grim_available() && !portal::spectacle_available() {
            warnings.push("没有可用的截图后端：启用 portal，或安装 grim/spectacle".into());
        }
        Self {
            portal,
            atspi,
            xwayland,
            warnings,
        }
    }

    fn logical_size(&mut self) -> Result<(u32, u32)> {
        if let Some(x11) = self.xwayland.as_mut() {
            let (width, height) = x11.screen_size()?;
            return Ok((width as u32, height as u32));
        }
        Err(YTrayError::Desktop("无法确定 Wayland 逻辑分辨率".into()))
    }
}

impl ScreenBackend for WaylandScreen {
    fn name(&self) -> &'static str {
        if self.portal.is_some() {
            "wayland-portal"
        } else if portal::grim_available() {
            "wayland-grim"
        } else if portal::spectacle_available() {
            "wayland-spectacle"
        } else {
            "wayland-unavailable"
        }
    }

    fn capture(&mut self) -> Result<Capture> {
        let png = if let Some(portal) = self.portal.as_ref() {
            portal.capture()?
        } else {
            portal::capture_via_cli()?
        };
        let (pixel_width, pixel_height) = crate::cdp::png_dimensions(&png)
            .ok_or_else(|| YTrayError::Desktop("截图 PNG 无效".into()))?;
        let (logical_width, logical_height, scale, scale_source) =
            if let Some(layout) = crate::desktop::displayconfig::query() {
                let (scale, source) =
                    crate::desktop::displayconfig::screenshot_scale(layout, pixel_width);
                (
                    layout.width.round() as u32,
                    layout.height.round() as u32,
                    scale,
                    source,
                )
            } else if let Ok((width, height)) = self.logical_size() {
                let scale = pixel_width as f64 / width as f64;
                (width, height, scale, "xwayland-screen".to_string())
            } else {
                (pixel_width, pixel_height, 1.0, "assumed".to_string())
            };
        Ok(Capture {
            png,
            pixel_width,
            pixel_height,
            logical_width,
            logical_height,
            scale,
            scale_source,
        })
    }

    fn list_windows(&mut self) -> Result<Vec<WindowInfo>> {
        if let Some(atspi) = self.atspi.as_ref() {
            if let Ok(windows) = atspi.windows() {
                if !windows.is_empty() {
                    return Ok(windows);
                }
            }
        }
        if let Some(x11) = self.xwayland.as_mut() {
            let mut windows = x11.list_windows()?;
            for window in windows.iter_mut() {
                window.app = format!("{} (Xwayland)", window.app);
            }
            return Ok(windows);
        }
        Ok(Vec::new())
    }

    fn activate(&mut self, window: &WindowInfo) -> Result<()> {
        if window.id.starts_with("x11:") {
            if let Some(x11) = self.xwayland.as_mut() {
                return x11.activate(window);
            }
        }
        // GNOME does not expose a public "focus this Wayland window" API.
        Err(YTrayError::Desktop(
            "Wayland 不允许外部应用抢焦点；请在合成器中手动切换".into(),
        ))
    }

    fn logical_size_hint(&mut self) -> Option<(u32, u32)> {
        self.logical_size().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::absolute_axis;

    #[test]
    fn absolute_axis_maps_to_uinput_range() {
        assert_eq!(absolute_axis(0.0, 3360.0), 0);
        assert_eq!(absolute_axis(1680.0, 3360.0), 32_768);
        assert_eq!(absolute_axis(3360.0, 3360.0), 65_535);
        assert_eq!(absolute_axis(-10.0, 3360.0), 0);
        assert_eq!(absolute_axis(4000.0, 3360.0), 65_535);
        assert_eq!(absolute_axis(10.0, 0.0), 0);
    }
}
