use std::collections::HashMap;

use x11rb::connection::Connection;
use x11rb::protocol::xproto::EventMask;
use x11rb::protocol::xproto::{
    AtomEnum, ClientMessageData, ClientMessageEvent, ConnectionExt, ImageFormat, Window,
};
use x11rb::protocol::xtest;
use x11rb::rust_connection::RustConnection;

use crate::desktop::{Capture, InputBackend, MouseButton, ScreenBackend, WindowInfo};
use crate::error::{Result, YTrayError};

const XTEST_MOTION_NOTIFY: u8 = 6;
const XTEST_BUTTON_PRESS: u8 = 4;
const XTEST_BUTTON_RELEASE: u8 = 5;
const XTEST_KEY_PRESS: u8 = 2;
const XTEST_KEY_RELEASE: u8 = 3;

const KEYSYM_SHIFT_L: u32 = 0xffe1;
const KEYSYM_CONTROL_L: u32 = 0xffe3;
const KEYSYM_ALT_L: u32 = 0xffe9;
const KEYSYM_SUPER_L: u32 = 0xffeb;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyTarget {
    Keycode(u8),
    Keysym(u32),
}

pub struct X11Backend {
    conn: RustConnection,
    root: Window,
    screen_number: usize,
    atoms: HashMap<&'static str, u32>,
    keymap: HashMap<u32, (u8, bool)>,
    shift_keycode: u8,
    scale: f64,
}

impl X11Backend {
    pub fn connect() -> Result<Self> {
        let (conn, screen_number) = x11rb::connect(None).map_err(|error| {
            YTrayError::DesktopUnavailable(format!(
                "无法连接 X server：{error}（检查 DISPLAY 与 XAUTHORITY）"
            ))
        })?;
        let root = conn.setup().roots[screen_number].root;
        let mut atoms = HashMap::new();
        for name in [
            "_NET_CLIENT_LIST",
            "_NET_ACTIVE_WINDOW",
            "_NET_WM_NAME",
            "_NET_WM_PID",
            "_NET_WM_WINDOW_TYPE",
            "_NET_WM_WINDOW_TYPE_NORMAL",
            "_NET_WM_WINDOW_TYPE_DIALOG",
            "UTF8_STRING",
            "WM_PROTOCOLS",
        ] {
            let atom = conn
                .intern_atom(false, name.as_bytes())
                .map_err(|error| YTrayError::Desktop(format!("X11 atom 请求失败：{error}")))?
                .reply()
                .map_err(|error| YTrayError::Desktop(format!("X11 atom 失败：{error}")))?
                .atom;
            atoms.insert(name, atom);
        }
        let mut backend = Self {
            conn,
            root,
            screen_number,
            atoms,
            keymap: HashMap::new(),
            shift_keycode: 50,
            scale: 1.0,
        };
        backend.reload_keymap()?;
        Ok(backend)
    }

    fn atom(&self, name: &str) -> u32 {
        self.atoms.get(name).copied().unwrap_or(0)
    }

    fn xtest(&self, type_: u8, detail: u8, root: Window, x: i16, y: i16) -> Result<()> {
        xtest::fake_input(&self.conn, type_, detail, 0, root, x, y, 0)
            .map_err(|error| YTrayError::Desktop(format!("XTest 请求失败：{error}")))?;
        self.conn
            .flush()
            .map_err(|error| YTrayError::Desktop(format!("X11 flush 失败：{error}")))
    }

    fn reload_keymap(&mut self) -> Result<()> {
        let setup = self.conn.setup();
        let min = setup.min_keycode;
        let max = setup.max_keycode;
        let count = max - min + 1;
        let reply = self
            .conn
            .get_keyboard_mapping(min, count)
            .map_err(|error| YTrayError::Desktop(format!("键盘映射请求失败：{error}")))?
            .reply()
            .map_err(|error| YTrayError::Desktop(format!("键盘映射读取失败：{error}")))?;
        let per = reply.keysyms_per_keycode.max(1) as usize;
        let mut map: HashMap<u32, (u8, bool)> = HashMap::new();
        for (index, chunk) in reply.keysyms.chunks(per).enumerate() {
            let keycode = min + index as u8;
            if let Some(&unshifted) = chunk.first() {
                if unshifted != 0 {
                    map.entry(unshifted).or_insert((keycode, false));
                }
            }
            if let Some(&shifted) = chunk.get(1) {
                if shifted != 0 {
                    map.entry(shifted).or_insert((keycode, true));
                }
            }
            if chunk.first() == Some(&KEYSYM_SHIFT_L) {
                self.shift_keycode = keycode;
            }
        }
        // Normalize letters: X keyboard mappings often only carry the
        // lowercase keysym in the first level, or both levels.
        for letter in 'a'..='z' {
            let lower = letter as u32;
            let upper = lower - 32;
            if let Some((code, _)) = map.get(&lower).copied() {
                map.entry(upper).or_insert((code, true));
            }
        }
        self.keymap = map;
        Ok(())
    }

    fn keycode_for(&self, target: KeyTarget) -> Option<u8> {
        match target {
            KeyTarget::Keycode(code) => Some(code),
            KeyTarget::Keysym(sym) => self.keymap.get(&sym).map(|(code, _)| *code),
        }
    }

    fn key(&self, target: KeyTarget, pressed: bool) -> Result<()> {
        let code = self
            .keycode_for(target)
            .ok_or_else(|| YTrayError::Desktop("按键在当前键盘布局中无效".into()))?;
        self.xtest(
            if pressed {
                XTEST_KEY_PRESS
            } else {
                XTEST_KEY_RELEASE
            },
            code,
            self.root,
            0,
            0,
        )
    }

    fn tap_with_shift(&self, target: KeyTarget, shift: bool) -> Result<()> {
        if shift {
            self.xtest(XTEST_KEY_PRESS, self.shift_keycode, self.root, 0, 0)?;
        }
        let pressed = self.key(target, true);
        let released = self.key(target, false);
        if shift {
            self.xtest(XTEST_KEY_RELEASE, self.shift_keycode, self.root, 0, 0)?;
        }
        pressed?;
        released
    }

    pub fn screen_size(&self) -> Result<(u16, u16)> {
        let geometry = self
            .conn
            .get_geometry(self.root)
            .map_err(|error| YTrayError::Desktop(format!("X11 几何请求失败：{error}")))?
            .reply()
            .map_err(|error| YTrayError::Desktop(format!("X11 几何读取失败：{error}")))?;
        Ok((geometry.width, geometry.height))
    }

    fn window_title(&self, window: Window) -> String {
        if let Ok(cookie) = self.conn.get_property(
            false,
            window,
            self.atom("_NET_WM_NAME"),
            self.atom("UTF8_STRING"),
            0,
            u32::MAX,
        ) {
            if let Ok(reply) = cookie.reply() {
                if !reply.value.is_empty() {
                    return String::from_utf8_lossy(&reply.value).trim().to_string();
                }
            }
        }
        if let Ok(cookie) =
            self.conn
                .get_property(false, window, AtomEnum::WM_NAME, AtomEnum::STRING, 0, 4096)
        {
            if let Ok(reply) = cookie.reply() {
                return String::from_utf8_lossy(&reply.value).trim().to_string();
            }
        }
        String::new()
    }

    fn window_class(&self, window: Window) -> String {
        if let Ok(cookie) =
            self.conn
                .get_property(false, window, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 4096)
        {
            if let Ok(reply) = cookie.reply() {
                let parts: Vec<String> = reply
                    .value
                    .split(|byte| *byte == 0)
                    .filter(|part| !part.is_empty())
                    .map(|part| String::from_utf8_lossy(part).to_string())
                    .collect();
                return parts.last().cloned().unwrap_or_default();
            }
        }
        String::new()
    }

    fn window_pid(&self, window: Window) -> Option<u32> {
        let reply = self
            .conn
            .get_property(
                false,
                window,
                self.atom("_NET_WM_PID"),
                AtomEnum::CARDINAL,
                0,
                1,
            )
            .ok()?
            .reply()
            .ok()?;
        reply.value32().and_then(|mut values| values.next())
    }

    fn window_geometry(&self, window: Window) -> Option<(i32, i32, i32, i32)> {
        let geometry = self.conn.get_geometry(window).ok()?.reply().ok()?;
        let translated = self
            .conn
            .translate_coordinates(window, self.root, 0, 0)
            .ok()?
            .reply()
            .ok()?;
        Some((
            translated.dst_x as i32,
            translated.dst_y as i32,
            geometry.width as i32,
            geometry.height as i32,
        ))
    }

    fn active_window(&self) -> Option<Window> {
        let reply = self
            .conn
            .get_property(
                false,
                self.root,
                self.atom("_NET_ACTIVE_WINDOW"),
                AtomEnum::WINDOW,
                0,
                1,
            )
            .ok()?
            .reply()
            .ok()?;
        reply.value32().and_then(|mut values| values.next())
    }

    fn client_list(&self) -> Vec<Window> {
        let reply = self
            .conn
            .get_property(
                false,
                self.root,
                self.atom("_NET_CLIENT_LIST"),
                AtomEnum::WINDOW,
                0,
                4096,
            )
            .ok()
            .and_then(|cookie| cookie.reply().ok());
        reply
            .and_then(|reply| reply.value32().map(|values| values.collect()))
            .unwrap_or_default()
    }

    fn window_type_is_normal(&self, window: Window) -> bool {
        let reply = self
            .conn
            .get_property(
                false,
                window,
                self.atom("_NET_WM_WINDOW_TYPE"),
                AtomEnum::ATOM,
                0,
                8,
            )
            .ok()
            .and_then(|cookie| cookie.reply().ok());
        let Some(reply) = reply else { return true };
        let types: Vec<u32> = reply
            .value32()
            .map(|values| values.collect())
            .unwrap_or_default();
        if types.is_empty() {
            return true;
        }
        types.iter().any(|value| {
            *value == self.atom("_NET_WM_WINDOW_TYPE_NORMAL")
                || *value == self.atom("_NET_WM_WINDOW_TYPE_DIALOG")
        })
    }
}

impl InputBackend for X11Backend {
    fn name(&self) -> &'static str {
        "x11-xtest"
    }

    fn move_to(&mut self, x: f64, y: f64) -> Result<()> {
        self.xtest(
            XTEST_MOTION_NOTIFY,
            0,
            self.root,
            x.round().clamp(i16::MIN as f64, i16::MAX as f64) as i16,
            y.round().clamp(i16::MIN as f64, i16::MAX as f64) as i16,
        )
    }

    fn click(&mut self, button: MouseButton, count: u32) -> Result<()> {
        let detail = match button {
            MouseButton::Left => 1,
            MouseButton::Middle => 2,
            MouseButton::Right => 3,
        };
        for _ in 0..count.max(1) {
            self.xtest(XTEST_BUTTON_PRESS, detail, self.root, 0, 0)?;
            self.xtest(XTEST_BUTTON_RELEASE, detail, self.root, 0, 0)?;
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        Ok(())
    }

    fn scroll(&mut self, dy: i32) -> Result<()> {
        // X11: button 4 scrolls up, button 5 scrolls down. `dy` follows the
        // MCP contract: positive is up.
        let detail = if dy >= 0 { 4 } else { 5 };
        for _ in 0..dy.unsigned_abs().max(1) {
            self.xtest(XTEST_BUTTON_PRESS, detail, self.root, 0, 0)?;
            self.xtest(XTEST_BUTTON_RELEASE, detail, self.root, 0, 0)?;
        }
        Ok(())
    }

    fn type_text(&mut self, text: &str) -> Result<()> {
        for c in text.chars() {
            if c == '\r' {
                continue;
            }
            let Some(keysym) = char_keysym(c) else {
                return Err(YTrayError::Desktop(format!(
                    "字符无法映射到 X11 keysym：{c:?}"
                )));
            };
            let Some((code, shift)) = self.keymap.get(&keysym).copied() else {
                return Err(YTrayError::Desktop(format!(
                    "字符 {c:?} 不在当前 X11 键盘布局中"
                )));
            };
            self.tap_with_shift(KeyTarget::Keycode(code), shift)?;
        }
        Ok(())
    }

    fn press_key(&mut self, key: &str, modifiers: &[String]) -> Result<()> {
        let mut modifier_codes = Vec::new();
        for modifier in modifiers {
            let sym = match modifier.to_lowercase().as_str() {
                "shift" => KEYSYM_SHIFT_L,
                "ctrl" | "control" => KEYSYM_CONTROL_L,
                "alt" | "option" => KEYSYM_ALT_L,
                "super" | "meta" | "cmd" | "command" => KEYSYM_SUPER_L,
                other => {
                    return Err(YTrayError::Desktop(format!("不支持的修饰键：{other}")));
                }
            };
            modifier_codes.push(self.keycode_for(KeyTarget::Keysym(sym)).ok_or_else(|| {
                YTrayError::Desktop(format!("修饰键 {modifier} 在当前布局中无效"))
            })?);
        }
        let (keysym, shift) = if key.chars().count() == 1 {
            let c = key.chars().next().unwrap_or(' ');
            let sym = char_keysym(c)
                .ok_or_else(|| YTrayError::Desktop(format!("不支持的按键：{key}")))?;
            let shift = self
                .keymap
                .get(&sym)
                .map(|(_, shift)| *shift)
                .unwrap_or(false);
            (sym, shift)
        } else {
            let sym = name_to_keysym(key)
                .ok_or_else(|| YTrayError::Desktop(format!("不支持的按键：{key}")))?;
            (sym, false)
        };
        if self.keycode_for(KeyTarget::Keysym(keysym)).is_none() {
            return Err(YTrayError::Desktop(format!("不支持的按键：{key}")));
        }
        if shift {
            modifier_codes.push(self.shift_keycode);
        }
        for code in &modifier_codes {
            self.xtest(XTEST_KEY_PRESS, *code, self.root, 0, 0)?;
        }
        let pressed = self.key(KeyTarget::Keysym(keysym), true);
        let released = self.key(KeyTarget::Keysym(keysym), false);
        for code in modifier_codes.iter().rev() {
            self.xtest(XTEST_KEY_RELEASE, *code, self.root, 0, 0)?;
        }
        pressed?;
        released
    }
}

/// Keysym for a printable ASCII character. X11 keysyms for ASCII match the
/// code point; control keys use the X keysym block.
fn char_keysym(c: char) -> Option<u32> {
    match c {
        '\n' => Some(0xff0d),
        '\t' => Some(0xff09),
        '\u{8}' => Some(0xff08),
        c if c.is_ascii() && !c.is_ascii_control() => Some(c as u32),
        _ => None,
    }
}

fn name_to_keysym(name: &str) -> Option<u32> {
    let key = name.trim().to_lowercase();
    let sym = match key.as_str() {
        "return" | "enter" => 0xff0d,
        "tab" => 0xff09,
        "escape" | "esc" => 0xff1b,
        "backspace" | "back_space" => 0xff08,
        "delete" | "del" => 0xffff,
        "space" => 0x0020,
        "home" => 0xff50,
        "end" => 0xff57,
        "pageup" | "page_up" => 0xff55,
        "pagedown" | "page_down" => 0xff56,
        "up" | "arrowup" => 0xff52,
        "down" | "arrowdown" => 0xff54,
        "left" | "arrowleft" => 0xff51,
        "right" | "arrowright" => 0xff53,
        "insert" | "ins" => 0xff63,
        "super" | "meta" | "win" | "cmd" | "command" => 0xffeb,
        "ctrl" | "control" => 0xffe3,
        "alt" | "option" => 0xffe9,
        "shift" => 0xffe1,
        "f1" => 0xffbe,
        "f2" => 0xffbf,
        "f3" => 0xffc0,
        "f4" => 0xffc1,
        "f5" => 0xffc2,
        "f6" => 0xffc3,
        "f7" => 0xffc4,
        "f8" => 0xffc5,
        "f9" => 0xffc6,
        "f10" => 0xffc7,
        "f11" => 0xffc8,
        "f12" => 0xffc9,
        _ => return None,
    };
    Some(sym)
}

impl ScreenBackend for X11Backend {
    fn name(&self) -> &'static str {
        "x11-xgetimage"
    }

    fn capture(&mut self) -> Result<Capture> {
        let (width, height) = self.screen_size()?;
        // XGetImage replies are size-limited. Xwayland on a 2x 4K desktop
        // exposes a 6720x5120 root, which exceeds the reply limit and fails
        // with BadMatch in one request. Capture fixed-size tiles instead.
        const TILE: u16 = 1024;
        let mut rgba = vec![0u8; (width as usize) * (height as usize) * 4];
        let mut y = 0u16;
        while y < height {
            let tile_height = TILE.min(height - y);
            let mut x = 0u16;
            while x < width {
                let tile_width = TILE.min(width - x);
                let reply = self
                    .conn
                    .get_image(
                        ImageFormat::Z_PIXMAP,
                        self.root,
                        i16::try_from(x).unwrap_or(i16::MAX),
                        i16::try_from(y).unwrap_or(i16::MAX),
                        tile_width,
                        tile_height,
                        !0,
                    )
                    .map_err(|error| YTrayError::Desktop(format!("X11 截图请求失败：{error}")))?
                    .reply()
                    .map_err(|error| YTrayError::Desktop(format!("X11 截图读取失败：{error}")))?;
                for row in 0..tile_height as usize {
                    let source = &reply.data
                        [row * tile_width as usize * 4..(row + 1) * tile_width as usize * 4];
                    let target = ((y as usize + row) * width as usize + x as usize) * 4;
                    for (index, pixel) in source.chunks_exact(4).enumerate() {
                        let offset = target + index * 4;
                        // XGetImage returns BGRX in native byte order.
                        rgba[offset] = pixel[2];
                        rgba[offset + 1] = pixel[1];
                        rgba[offset + 2] = pixel[0];
                        rgba[offset + 3] = 255;
                    }
                }
                x += tile_width;
            }
            y += tile_height;
        }
        let image = image::RgbaImage::from_raw(width as u32, height as u32, rgba)
            .ok_or_else(|| YTrayError::Desktop("X11 截图数据尺寸不一致".into()))?;
        let mut png = Vec::new();
        image
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .map_err(|error| YTrayError::Desktop(format!("X11 截图编码失败：{error}")))?;
        Ok(Capture {
            png,
            pixel_width: width as u32,
            pixel_height: height as u32,
            logical_width: width as u32,
            logical_height: height as u32,
            scale: self.scale,
            scale_source: "x11-native".into(),
        })
    }

    fn list_windows(&mut self) -> Result<Vec<WindowInfo>> {
        let active = self.active_window();
        let mut windows = Vec::new();
        for window in self.client_list() {
            if !self.window_type_is_normal(window) {
                continue;
            }
            let Some((x, y, width, height)) = self.window_geometry(window) else {
                continue;
            };
            if width <= 0 || height <= 0 {
                continue;
            }
            let title = self.window_title(window);
            let class = self.window_class(window);
            if title.is_empty() && class.is_empty() {
                continue;
            }
            windows.push(WindowInfo {
                id: format!("x11:{window}"),
                title,
                app: class,
                pid: self.window_pid(window),
                x: x as f64,
                y: y as f64,
                width: width as f64,
                height: height as f64,
                active: active == Some(window),
            });
        }
        Ok(windows)
    }

    fn activate(&mut self, window: &WindowInfo) -> Result<()> {
        let Some(id) = window.id.strip_prefix("x11:") else {
            return Err(YTrayError::Desktop(format!("不是 X11 窗口：{}", window.id)));
        };
        let window_id: Window = id
            .parse()
            .map_err(|_| YTrayError::Desktop(format!("X11 窗口 ID 无效：{id}")))?;
        let _ = self.conn.map_window(window_id);
        let _ = self.conn.configure_window(
            window_id,
            &x11rb::protocol::xproto::ConfigureWindowAux::new()
                .stack_mode(x11rb::protocol::xproto::StackMode::ABOVE),
        );
        let data = ClientMessageData::from([1u32, 2, 0, 0, 0]);
        let event = ClientMessageEvent::new(32, window_id, self.atom("_NET_ACTIVE_WINDOW"), data);
        let _ = self.conn.send_event(
            false,
            self.root,
            EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
            event,
        );
        let _ = self.conn.set_input_focus(
            x11rb::protocol::xproto::InputFocus::POINTER_ROOT,
            window_id,
            x11rb::CURRENT_TIME,
        );
        self.conn
            .flush()
            .map_err(|error| YTrayError::Desktop(format!("X11 焦点请求失败：{error}")))
    }

    fn logical_size_hint(&mut self) -> Option<(u32, u32)> {
        self.screen_size().ok().map(|(w, h)| (w as u32, h as u32))
    }
}

impl X11Backend {
    pub fn display_label(&self) -> String {
        let screen = &self.conn.setup().roots[self.screen_number];
        format!(
            "{}x{} @ {}",
            screen.width_in_pixels,
            screen.height_in_pixels,
            std::env::var("DISPLAY").unwrap_or_default()
        )
    }
}
