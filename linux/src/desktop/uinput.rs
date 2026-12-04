use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::Duration;

use crate::desktop::keymap;
use crate::error::{Result, YTrayError};

// ioctl requests from <linux/uinput.h> for 64-bit Linux.
const UI_SET_EVBIT: libc::c_ulong = 0x4004_5564;
const UI_SET_KEYBIT: libc::c_ulong = 0x4004_5565;
const UI_SET_RELBIT: libc::c_ulong = 0x4004_5566;
const UI_SET_ABSBIT: libc::c_ulong = 0x4004_5567;
const UI_ABS_SETUP: libc::c_ulong = 0x401c_5504;
const UI_DEV_CREATE: libc::c_ulong = 0x0000_5501;
const UI_DEV_DESTROY: libc::c_ulong = 0x0000_5502;
// _IOW('U', 100, struct uinput_setup): 8-byte input_id + 80-byte name + 4-byte ff.
const UI_DEV_SETUP: libc::c_ulong = 0x405c_5503;

#[repr(C)]
struct UinputId {
    bustype: u16,
    vendor: u16,
    product: u16,
    version: u16,
}

#[repr(C)]
struct UinputSetup {
    id: UinputId,
    name: [u8; 80],
    ff_effects_max: u32,
}

#[repr(C)]
struct InputAbsInfo {
    value: i32,
    minimum: i32,
    maximum: i32,
    fuzz: i32,
    flat: i32,
    resolution: i32,
}

#[repr(C)]
struct UinputAbsSetup {
    code: u16,
    absinfo: InputAbsInfo,
}

#[repr(C)]
struct InputEvent {
    time: libc::timeval,
    type_: u16,
    code: u16,
    value: i32,
}

pub struct UinputDevice {
    file: File,
    name: &'static str,
    pressed: Vec<u16>,
}

impl Drop for UinputDevice {
    fn drop(&mut self) {
        // The compositor can keep a button logically down if the device
        // disappears before the matching release. Flush releases first.
        for code in self.pressed.clone() {
            self.emit(keymap::EV_KEY, code, 0);
        }
        if !self.pressed.is_empty() {
            self.sync();
            std::thread::sleep(Duration::from_millis(20));
        }
        unsafe {
            libc::ioctl(self.file.as_raw_fd(), UI_DEV_DESTROY as _, 0);
        }
    }
}

fn ioctl_set(file: &File, request: libc::c_ulong, value: u32, name: &str) -> Result<()> {
    let result = unsafe { libc::ioctl(file.as_raw_fd(), request as _, value) };
    if result < 0 {
        return Err(YTrayError::Desktop(format!(
            "uinput {name} 设置失败：{}",
            std::io::Error::last_os_error()
        )));
    }
    Ok(())
}

pub fn uinput_available() -> std::result::Result<(), String> {
    let path = Path::new("/dev/uinput");
    if !path.exists() {
        return Err("/dev/uinput 不存在（加载 uinput 模块：sudo modprobe uinput）".into());
    }
    match OpenOptions::new().write(true).open(path) {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => Err(
            "没有 /dev/uinput 写权限（sudo usermod -aG input $USER 后重新登录，或安装 udev 规则）"
                .into(),
        ),
        Err(error) => Err(format!("/dev/uinput 无法打开：{error}")),
    }
}

fn ioctl_ptr<T>(file: &File, request: libc::c_ulong, value: &T, name: &str) -> Result<()> {
    let result = unsafe { libc::ioctl(file.as_raw_fd(), request as _, value as *const T) };
    if result < 0 {
        return Err(YTrayError::Desktop(format!(
            "uinput {name} 设置失败：{}",
            std::io::Error::last_os_error()
        )));
    }
    Ok(())
}

fn create_device(name: &'static str, keys: &[u16], rels: &[u16]) -> Result<UinputDevice> {
    let file = OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open("/dev/uinput")
        .map_err(|error| {
            YTrayError::Desktop(format!(
                "/dev/uinput 无法打开：{error}（需要 input 组或 udev 规则）"
            ))
        })?;
    ioctl_set(&file, UI_SET_EVBIT, keymap::EV_KEY as u32, "EV_KEY")?;
    if !rels.is_empty() {
        ioctl_set(&file, UI_SET_EVBIT, keymap::EV_REL as u32, "EV_REL")?;
    }
    for key in keys {
        ioctl_set(&file, UI_SET_KEYBIT, *key as u32, "KEYBIT")?;
    }
    for rel in rels {
        ioctl_set(&file, UI_SET_RELBIT, *rel as u32, "RELBIT")?;
    }
    finish_device(file, name)
}

fn finish_device(file: File, name: &'static str) -> Result<UinputDevice> {
    let mut setup = UinputSetup {
        id: UinputId {
            bustype: 0x03,   // BUS_USB
            vendor: 0x5948,  // "YH"
            product: 0x5452, // "TR"
            version: 1,
        },
        name: [0; 80],
        ff_effects_max: 0,
    };
    for (target, source) in setup.name.iter_mut().zip(name.as_bytes()) {
        *target = *source;
    }
    let result = unsafe { libc::ioctl(file.as_raw_fd(), UI_DEV_SETUP as _, &setup) };
    if result < 0 {
        return Err(YTrayError::Desktop(format!(
            "uinput 设备设置失败：{}",
            std::io::Error::last_os_error()
        )));
    }
    let result = unsafe { libc::ioctl(file.as_raw_fd(), UI_DEV_CREATE as _, 0) };
    if result < 0 {
        return Err(YTrayError::Desktop(format!(
            "uinput 设备创建失败：{}",
            std::io::Error::last_os_error()
        )));
    }
    // Give libinput/udev a moment to pick the device up.
    std::thread::sleep(Duration::from_millis(120));
    Ok(UinputDevice {
        file,
        name,
        pressed: Vec::new(),
    })
}

impl UinputDevice {
    pub fn keyboard() -> Result<Self> {
        create_device("ytray-keyboard", &keymap::used_key_codes(), &[])
    }

    pub fn pointer() -> Result<Self> {
        create_device(
            "ytray-pointer",
            &[keymap::BTN_LEFT, keymap::BTN_RIGHT, keymap::BTN_MIDDLE],
            &[
                keymap::REL_X,
                keymap::REL_Y,
                keymap::REL_WHEEL,
                keymap::REL_HWHEEL,
            ],
        )
    }

    /// Absolute pointer: Wayland compositors apply pointer acceleration to
    /// relative motion, so a corner-warp plus relative walk overshoots. An
    /// absolute axis device is mapped by libinput without acceleration.
    pub fn pointer_absolute() -> Result<Self> {
        let file = OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open("/dev/uinput")
            .map_err(|error| {
                YTrayError::Desktop(format!(
                    "/dev/uinput 无法打开：{error}（需要 input 组或 udev 规则）"
                ))
            })?;
        ioctl_set(&file, UI_SET_EVBIT, keymap::EV_KEY as u32, "EV_KEY")?;
        for key in [keymap::BTN_LEFT, keymap::BTN_RIGHT, keymap::BTN_MIDDLE] {
            ioctl_set(&file, UI_SET_KEYBIT, key as u32, "KEYBIT")?;
        }
        ioctl_set(&file, UI_SET_EVBIT, keymap::EV_ABS as u32, "EV_ABS")?;
        for code in [keymap::ABS_X, keymap::ABS_Y] {
            ioctl_set(&file, UI_SET_ABSBIT, code as u32, "ABSBIT")?;
            let setup = UinputAbsSetup {
                code,
                absinfo: InputAbsInfo {
                    value: 0,
                    minimum: 0,
                    maximum: 65_535,
                    fuzz: 0,
                    flat: 0,
                    resolution: 0,
                },
            };
            ioctl_ptr(&file, UI_ABS_SETUP, &setup, "ABS_SETUP")?;
        }
        ioctl_set(&file, UI_SET_EVBIT, keymap::EV_REL as u32, "EV_REL")?;
        for rel in [
            keymap::REL_X,
            keymap::REL_Y,
            keymap::REL_WHEEL,
            keymap::REL_HWHEEL,
        ] {
            ioctl_set(&file, UI_SET_RELBIT, rel as u32, "RELBIT")?;
        }
        finish_device(file, "ytray-pointer-abs")
    }

    fn emit(&mut self, type_: u16, code: u16, value: i32) {
        use std::io::Write;
        let event = InputEvent {
            time: libc::timeval {
                tv_sec: 0,
                tv_usec: 0,
            },
            type_,
            code,
            value,
        };
        let bytes = unsafe {
            std::slice::from_raw_parts(
                (&event as *const InputEvent) as *const u8,
                std::mem::size_of::<InputEvent>(),
            )
        };
        let _ = self.file.write_all(bytes);
    }

    fn sync(&mut self) {
        self.emit(keymap::EV_SYN, 0, 0);
    }

    pub fn key(&mut self, code: u16, pressed: bool) {
        if pressed {
            if !self.pressed.contains(&code) {
                self.pressed.push(code);
            }
        } else {
            self.pressed.retain(|candidate| *candidate != code);
        }
        self.emit(keymap::EV_KEY, code, i32::from(pressed));
        self.sync();
    }

    pub fn tap(&mut self, code: u16) {
        self.key(code, true);
        self.key(code, false);
    }

    /// Absolute move for devices created with `pointer_absolute`.
    pub fn move_absolute(&mut self, x: i32, y: i32) {
        self.emit(keymap::EV_ABS, keymap::ABS_X, x.clamp(0, 65_535));
        self.emit(keymap::EV_ABS, keymap::ABS_Y, y.clamp(0, 65_535));
        self.sync();
    }

    /// Relative move. Callers use `move_to` for absolute positioning.
    pub fn move_relative(&mut self, dx: i32, dy: i32) {
        if dx != 0 {
            self.emit(keymap::EV_REL, keymap::REL_X, dx);
        }
        if dy != 0 {
            self.emit(keymap::EV_REL, keymap::REL_Y, dy);
        }
        if dx != 0 || dy != 0 {
            self.sync();
        }
    }

    pub fn scroll(&mut self, dy: i32) {
        // Linux REL_WHEEL: positive scrolls up, negative scrolls down.
        self.emit(keymap::EV_REL, keymap::REL_WHEEL, dy);
        self.sync();
    }

    pub fn button(&mut self, button: u16, pressed: bool) {
        self.emit(keymap::EV_KEY, button, i32::from(pressed));
        self.sync();
    }

    pub fn name(&self) -> &'static str {
        self.name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn availability_reports_actionable_errors() {
        match uinput_available() {
            Ok(()) => {}
            Err(message) => assert!(!message.is_empty()),
        }
    }

    #[test]
    fn event_struct_is_24_bytes_on_x86_64() {
        if cfg!(target_pointer_width = "64") {
            assert_eq!(std::mem::size_of::<InputEvent>(), 24);
        }
    }

    #[test]
    fn absolute_setup_matches_uapi_layout() {
        assert_eq!(std::mem::size_of::<InputAbsInfo>(), 24);
        assert_eq!(std::mem::size_of::<UinputAbsSetup>(), 28);
    }
}
