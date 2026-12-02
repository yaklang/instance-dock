use std::path::PathBuf;
use std::time::Duration;

use crate::error::{Result, YTrayError};

/// Screenshot through `org.freedesktop.portal.Screenshot`.
///
/// GNOME 51 returns a `file://` URI without prompting for non-interactive
/// captures. Desktops that require consent show one system dialog; the call
/// blocks until the user answers or the timeout expires.
pub struct PortalScreen {
    runtime: tokio::runtime::Runtime,
}

impl PortalScreen {
    pub fn new() -> Result<Self> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| {
                YTrayError::DesktopUnavailable(format!("无法创建 portal 运行时：{error}"))
            })?;
        Ok(Self { runtime })
    }

    pub fn capture(&self) -> Result<Vec<u8>> {
        let uri = self.runtime.block_on(async {
            let request = tokio::time::timeout(
                Duration::from_secs(20),
                ashpd::desktop::screenshot::Screenshot::request()
                    .interactive(false)
                    .send(),
            )
            .await
            .map_err(|_| YTrayError::Desktop("portal 截图超时：可能正在等待授权".into()))?
            .map_err(|error| YTrayError::Desktop(format!("portal 截图请求失败：{error}")))?;
            let screenshot = request
                .response()
                .map_err(|error| YTrayError::Desktop(format!("portal 截图被拒绝：{error}")))?;
            Ok::<_, YTrayError>(screenshot.uri().clone())
        })?;
        let path: PathBuf = uri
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
        Ok(data)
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
