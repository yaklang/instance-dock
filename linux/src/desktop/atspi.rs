//! Window enumeration over AT-SPI.
//!
//! GNOME 51 denies `org.gnome.Shell.Introspect.GetWindows` to normal callers
//! (verified: `AccessDenied`), and Wayland has no public window-list protocol.
//! AT-SPI exposes the accessibility tree of every application and works for
//! both Wayland-native and Xwayland windows.

use std::collections::HashSet;
use std::time::Duration;

use zbus::blocking::Connection;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

use crate::desktop::WindowInfo;
use crate::error::{Result, YTrayError};

const REGISTRY: &str = "org.a11y.atspi.Registry";
const ROOT_PATH: &str = "/org/a11y/atspi/accessible/root";
const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const COMPONENT: &str = "org.a11y.atspi.Component";

#[derive(Debug, Clone)]
struct Accessible {
    service: String,
    path: OwnedObjectPath,
}

pub struct AtSpiScreen {
    connection: Connection,
}

impl AtSpiScreen {
    pub fn connect() -> Result<Self> {
        let session = Connection::session().map_err(|error| {
            YTrayError::DesktopUnavailable(format!("无法连接会话总线：{error}"))
        })?;
        let reply = session
            .call_method(
                Some("org.a11y.Bus"),
                "/org/a11y/bus",
                Some("org.a11y.Bus"),
                "GetAddress",
                &(),
            )
            .map_err(|error| {
                YTrayError::DesktopUnavailable(format!("AT-SPI 未运行（at-spi2-core）：{error}"))
            })?;
        let address: String = reply
            .body()
            .deserialize()
            .map_err(|error| YTrayError::Desktop(format!("AT-SPI 地址无效：{error}")))?;
        let connection = zbus::blocking::connection::Builder::address(address.as_str())
            .and_then(|builder| builder.build())
            .map_err(|error| {
                YTrayError::DesktopUnavailable(format!("无法连接无障碍总线：{error}"))
            })?;
        Ok(Self { connection })
    }

    fn children(&self, service: &str, path: &OwnedObjectPath) -> Vec<Accessible> {
        let Ok(reply) = self.connection.call_method(
            Some(service),
            path.as_str(),
            Some(ACCESSIBLE),
            "GetChildren",
            &(),
        ) else {
            return Vec::new();
        };
        reply
            .body()
            .deserialize::<Vec<(String, OwnedObjectPath)>>()
            .unwrap_or_default()
            .into_iter()
            .map(|(service, path)| Accessible { service, path })
            .collect()
    }

    fn property_string(&self, accessible: &Accessible, name: &str) -> Option<String> {
        let reply = self
            .connection
            .call_method(
                Some(accessible.service.as_str()),
                accessible.path.as_str(),
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &(ACCESSIBLE, name),
            )
            .ok()?;
        let value: OwnedValue = reply.body().deserialize().ok()?;
        String::try_from(value).ok()
    }

    fn property_i32(&self, accessible: &Accessible, name: &str) -> Option<i32> {
        let reply = self
            .connection
            .call_method(
                Some(accessible.service.as_str()),
                accessible.path.as_str(),
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &(ACCESSIBLE, name),
            )
            .ok()?;
        let value: OwnedValue = reply.body().deserialize().ok()?;
        i32::try_from(value).ok()
    }

    fn extents(&self, accessible: &Accessible) -> Option<(i32, i32, i32, i32)> {
        let reply = self
            .connection
            .call_method(
                Some(accessible.service.as_str()),
                accessible.path.as_str(),
                Some(COMPONENT),
                "GetExtents",
                &(0u32,),
            )
            .ok()?;
        reply.body().deserialize::<(i32, i32, i32, i32)>().ok()
    }

    pub fn windows(&self) -> Result<Vec<WindowInfo>> {
        let root = Accessible {
            service: REGISTRY.to_string(),
            path: OwnedObjectPath::try_from(ROOT_PATH.to_string())
                .map_err(|error| YTrayError::Desktop(format!("AT-SPI 根路径无效：{error}")))?,
        };
        let applications = self.children(REGISTRY, &root.path);
        let mut windows = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for application in applications {
            let app_name = self
                .property_string(&application, "Name")
                .unwrap_or_else(|| application.service.clone());
            let pid = self
                .property_i32(&application, "ProcessId")
                .filter(|value| *value > 0)
                .map(|value| value as u32);
            for frame in self.children(&application.service, &application.path) {
                let Some((x, y, width, height)) = self.extents(&frame) else {
                    continue;
                };
                if width < 80 || height < 60 {
                    continue;
                }
                let title = self
                    .property_string(&frame, "Name")
                    .unwrap_or_else(|| app_name.clone());
                let key = format!("{x}:{y}:{width}:{height}:{title}");
                if !seen.insert(key) {
                    continue;
                }
                windows.push(WindowInfo {
                    id: format!("atspi:{}:{}", frame.service, frame.path.as_str()),
                    title,
                    app: app_name.clone(),
                    pid,
                    x: x as f64,
                    y: y as f64,
                    width: width as f64,
                    height: height as f64,
                    active: false,
                });
            }
        }
        Ok(windows)
    }

    pub fn available() -> bool {
        let Ok(session) = Connection::session() else {
            return false;
        };
        session
            .call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "NameHasOwner",
                &("org.a11y.Bus",),
            )
            .ok()
            .and_then(|reply| reply.body().deserialize::<bool>().ok())
            .unwrap_or(false)
    }
}

/// AT-SPI calls can block if an application stops responding. The default
/// blocking timeout keeps a single hung app from freezing the whole call.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(4);
