use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use zbus::blocking::{Connection, MessageIterator};
use zbus::message::Type;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
use zbus::MatchRule;

use crate::error::{Result, YTrayError};

/// Screenshot through `org.freedesktop.portal.Screenshot`.
///
/// GNOME 51 returns a `file://` URI without prompting for non-interactive
/// captures. Desktops that require consent show one system dialog; the call
/// blocks until the user answers or the timeout expires.
pub struct PortalScreen;

impl PortalScreen {
    pub fn new() -> Result<Self> {
        Ok(Self)
    }

    pub fn capture(&self) -> Result<Vec<u8>> {
        // zbus's blocking iterator has no timeout. Run the portal call on a
        // worker so a silent portal cannot freeze the MCP request thread.
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = sender.send(capture_blocking());
        });
        match receiver.recv_timeout(Duration::from_secs(20)) {
            Ok(result) => result,
            Err(_) => Err(YTrayError::Desktop(
                "portal 截图超时：可能正在等待授权".into(),
            )),
        }
    }
}

fn capture_blocking() -> Result<Vec<u8>> {
    let connection = Connection::session()
        .map_err(|error| YTrayError::Desktop(format!("无法连接会话总线：{error}")))?;
    let token = format!("ytray{}", uuid::Uuid::new_v4().simple());
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface("org.freedesktop.portal.Request")
        .map_err(|error| YTrayError::Desktop(format!("portal 规则无效：{error}")))?
        .member("Response")
        .map_err(|error| YTrayError::Desktop(format!("portal 规则无效：{error}")))?
        .path_namespace("/org/freedesktop/portal/desktop/request")
        .map_err(|error| YTrayError::Desktop(format!("portal 规则无效：{error}")))?
        .build();
    let mut signals = MessageIterator::for_match_rule(rule, &connection, Some(16))
        .map_err(|error| YTrayError::Desktop(format!("无法监听 portal 响应：{error}")))?;

    let mut options: HashMap<&str, Value<'_>> = HashMap::new();
    options.insert("handle_token", Value::from(token.as_str()));
    options.insert("interactive", Value::from(false));
    let reply = connection
        .call_method(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.portal.Screenshot"),
            "Screenshot",
            &("", options),
        )
        .map_err(|error| YTrayError::Desktop(format!("portal 截图请求失败：{error}")))?;
    let handle: OwnedObjectPath = reply
        .body()
        .deserialize()
        .map_err(|error| YTrayError::Desktop(format!("portal 返回句柄无效：{error}")))?;

    loop {
        let message = signals
            .next()
            .ok_or_else(|| YTrayError::Desktop("portal 响应流结束".into()))?
            .map_err(|error| YTrayError::Desktop(format!("portal 响应读取失败：{error}")))?;
        if message.header().path().map(|path| path.as_str()) != Some(handle.as_str()) {
            continue;
        }
        let (code, results): (u32, HashMap<String, OwnedValue>) = message
            .body()
            .deserialize()
            .map_err(|error| YTrayError::Desktop(format!("portal 响应无效：{error}")))?;
        if code != 0 {
            return Err(YTrayError::Desktop(format!(
                "portal 截图被拒绝（响应码 {code}：屏幕锁定或用户取消授权）"
            )));
        }
        let uri = results
            .get("uri")
            .and_then(|value| String::try_from(value.try_clone().ok()?).ok())
            .ok_or_else(|| YTrayError::Desktop("portal 响应缺少 uri".into()))?;
        let path: PathBuf = url::Url::parse(&uri)
            .map_err(|error| YTrayError::Desktop(format!("portal URI 无效：{error}")))?
            .to_file_path()
            .map_err(|_| YTrayError::Desktop(format!("portal 返回了非本地 URI：{uri}")))?;
        let data = std::fs::read(&path).map_err(|error| YTrayError::io(&path, error))?;
        if data.is_empty() {
            return Err(YTrayError::Desktop("portal 截图文件为空".into()));
        }
        // Portal implementations leave the file behind; YTray copies the bytes
        // and removes the temporary capture to avoid littering ~/Pictures.
        if path
            .parent()
            .and_then(|parent| parent.file_name())
            .and_then(|name| name.to_str())
            .is_some_and(|name| {
                name.eq_ignore_ascii_case("Pictures") || name.eq_ignore_ascii_case("Screenshots")
            })
        {
            let _ = std::fs::remove_file(&path);
        }
        return Ok(data);
    }
}

/// Whether a session-bus portal service is reachable. Used only for status
/// reporting; the actual capture call reports its own errors.
pub fn portal_available() -> bool {
    let Ok(connection) = zbus::blocking::Connection::session() else {
        return false;
    };
    connection
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "NameHasOwner",
            &("org.freedesktop.portal.Desktop",),
        )
        .ok()
        .and_then(|reply| reply.body().deserialize::<bool>().ok())
        .unwrap_or(false)
}

pub fn grim_available() -> bool {
    which("grim")
}

pub fn spectacle_available() -> bool {
    which("spectacle")
}

pub fn which(binary: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|directory| {
            let candidate = directory.join(binary);
            candidate.is_file()
        })
    })
}

/// Fallback capture for wlroots (grim) and KDE (spectacle).
pub fn capture_via_cli() -> Result<Vec<u8>> {
    if grim_available() {
        let output = std::process::Command::new("grim")
            .args(["-t", "png"])
            .arg("-")
            .output()
            .map_err(|error| YTrayError::Desktop(format!("grim 执行失败：{error}")))?;
        if output.status.success() && !output.stdout.is_empty() {
            return Ok(output.stdout);
        }
        return Err(YTrayError::Desktop(format!(
            "grim 截图失败：{}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    if spectacle_available() {
        let path = std::env::temp_dir().join(format!("ytray-shot-{}.png", uuid::Uuid::new_v4()));
        let status = std::process::Command::new("spectacle")
            .args(["-b", "-n", "-o"])
            .arg(&path)
            .status()
            .map_err(|error| YTrayError::Desktop(format!("spectacle 执行失败：{error}")))?;
        if status.success() {
            let data = std::fs::read(&path).map_err(|error| YTrayError::io(&path, error))?;
            let _ = std::fs::remove_file(&path);
            if !data.is_empty() {
                return Ok(data);
            }
        }
        return Err(YTrayError::Desktop("spectacle 截图失败".into()));
    }
    Err(YTrayError::Desktop(
        "没有可用的 Wayland 截图后端：请启用 xdg-desktop-portal，或安装 grim/spectacle".into(),
    ))
}
