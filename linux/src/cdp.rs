use std::io::Cursor;
use std::net::TcpStream;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::Message;

use crate::error::{Result, YTrayError};

const HTTP_TIMEOUT: Duration = Duration::from_millis(1500);
const SOCKET_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Target {
    pub id: String,
    #[serde(rename = "type")]
    pub target_type: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub url: String,
    #[serde(default, rename = "webSocketDebuggerUrl")]
    pub web_socket_debugger_url: Option<String>,
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(HTTP_TIMEOUT).build()
}

fn get_json(port: u16, path: &str) -> Result<Value> {
    let url = format!("http://127.0.0.1:{port}{path}");
    let response = agent()
        .get(&url)
        .call()
        .map_err(|error| YTrayError::DebugPortNotReady(format!("{url} 请求失败：{error}")))?;
    response
        .into_json::<Value>()
        .map_err(|error| YTrayError::DebugPortNotReady(format!("{url} 返回无效 JSON：{error}")))
}

pub fn version_info(port: u16) -> Result<Value> {
    get_json(port, "/json/version")
}

pub fn targets(port: u16) -> Result<Vec<Target>> {
    let value = get_json(port, "/json/list")?;
    serde_json::from_value(value)
        .map_err(|error| YTrayError::DebugPortNotReady(format!("目标列表无效：{error}")))
}

/// Poll `/json/version` until the debug endpoint answers or the deadline hits.
pub fn wait_until_ready(port: u16, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if version_info(port).is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(120));
    }
    false
}

/// Prefer a real page; `about:blank` is only used when nothing else exists.
pub fn preferred_page(port: u16) -> Result<Target> {
    let targets = targets(port)?;
    let pages: Vec<Target> = targets
        .into_iter()
        .filter(|target| target.target_type == "page" && target.web_socket_debugger_url.is_some())
        .collect();
    pages
        .iter()
        .find(|target| {
            let url = target.url.trim();
            !url.is_empty() && url != "about:blank" && !url.starts_with("chrome-extension://")
        })
        .or_else(|| pages.first())
        .cloned()
        .ok_or_else(|| YTrayError::ScreenshotFailed("没有可截图的页面".into()))
}

pub struct CdpSocket {
    socket: tungstenite::WebSocket<MaybeTlsStream<TcpStream>>,
    next_id: i64,
}

impl CdpSocket {
    pub fn connect(ws_url: &str) -> Result<Self> {
        let url = url::Url::parse(ws_url)
            .map_err(|_| YTrayError::DebugPortNotReady(format!("调试地址无效：{ws_url}")))?;
        if url.scheme() != "ws" || url.host_str() != Some("127.0.0.1") {
            return Err(YTrayError::DebugPortNotReady(
                "浏览器返回了非本地调试地址".into(),
            ));
        }
        let (socket, _) = tungstenite::connect(url.as_str())
            .map_err(|error| YTrayError::DebugPortNotReady(format!("连接调试端口失败：{error}")))?;
        if let MaybeTlsStream::Plain(stream) = socket.get_ref() {
            let _ = stream.set_read_timeout(Some(SOCKET_TIMEOUT));
            let _ = stream.set_write_timeout(Some(SOCKET_TIMEOUT));
        }
        Ok(Self { socket, next_id: 1 })
    }

    pub fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;
        let payload = json!({ "id": id, "method": method, "params": params });
        self.socket
            .send(Message::Text(payload.to_string().into()))
            .map_err(|error| YTrayError::Desktop(format!("CDP 发送失败：{error}")))?;
        loop {
            let message = self
                .socket
                .read()
                .map_err(|error| YTrayError::Desktop(format!("CDP 读取失败：{error}")))?;
            let Message::Text(text) = message else {
                continue;
            };
            let value: Value = match serde_json::from_str(&text) {
                Ok(value) => value,
                Err(_) => continue,
            };
            if value.get("id").and_then(Value::as_i64) != Some(id) {
                // Skip unrelated event notifications.
                continue;
            }
            if let Some(error) = value.get("error") {
                let code = error.get("code").and_then(Value::as_i64).unwrap_or(0);
                let message = error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("调试接口返回错误");
                return Err(YTrayError::Other(format!("CDP {code}: {message}")));
            }
            return Ok(value.get("result").cloned().unwrap_or(Value::Null));
        }
    }
}

pub fn browser_socket(port: u16) -> Result<String> {
    let info = version_info(port)?;
    let address = info
        .get("webSocketDebuggerUrl")
        .and_then(Value::as_str)
        .ok_or_else(|| YTrayError::DebugPortNotReady("缺少浏览器调试地址".into()))?;
    let parsed = url::Url::parse(address)
        .map_err(|_| YTrayError::DebugPortNotReady("浏览器调试地址无效".into()))?;
    if parsed.scheme() != "ws"
        || parsed.host_str() != Some("127.0.0.1")
        || parsed.port_or_known_default() != Some(port)
        || !parsed.path().starts_with("/devtools/browser/")
    {
        return Err(YTrayError::DebugPortNotReady(
            "浏览器调试地址不是本地回环地址".into(),
        ));
    }
    Ok(address.to_string())
}

/// Raise a managed Chrome window. Page.bringToFront works on native Wayland
/// where GNOME blocks external focus-stealing requests.
pub fn bring_to_front(page: &Target) -> Result<()> {
    let address = page
        .web_socket_debugger_url
        .as_deref()
        .ok_or_else(|| YTrayError::DebugPortNotReady("页面缺少调试地址".into()))?;
    let mut socket = CdpSocket::connect(address)?;
    socket.call("Page.bringToFront", json!({}))?;
    Ok(())
}

/// Window bounds in logical screen coordinates. Chrome reports these itself on
/// native Wayland, where AT-SPI and EWMH cannot see the surface.
pub fn window_bounds(page: &Target) -> Result<(f64, f64, f64, f64)> {
    let address = page
        .web_socket_debugger_url
        .as_deref()
        .ok_or_else(|| YTrayError::DebugPortNotReady("页面缺少调试地址".into()))?;
    let mut socket = CdpSocket::connect(address)?;
    let value = socket.call("Browser.getWindowForTarget", json!({ "targetId": page.id }))?;
    let bounds = value
        .get("bounds")
        .ok_or_else(|| YTrayError::DebugPortNotReady("窗口缺少边界".into()))?;
    let number = |key: &str| bounds.get(key).and_then(Value::as_f64);
    match (
        number("left"),
        number("top"),
        number("width"),
        number("height"),
    ) {
        (Some(left), Some(top), Some(width), Some(height)) if width > 0.0 && height > 0.0 => {
            Ok((left, top, width, height))
        }
        _ => Err(YTrayError::DebugPortNotReady("窗口边界无效".into())),
    }
}

pub fn evaluate(page: &Target, expression: &str) -> Result<Value> {
    let address = page
        .web_socket_debugger_url
        .as_deref()
        .ok_or_else(|| YTrayError::DebugPortNotReady("页面缺少调试地址".into()))?;
    let mut socket = CdpSocket::connect(address)?;
    let result = socket.call(
        "Runtime.evaluate",
        json!({
            "expression": expression,
            "returnByValue": true,
            "awaitPromise": false,
        }),
    )?;
    Ok(result
        .get("result")
        .and_then(|value| value.get("value"))
        .cloned()
        .unwrap_or(Value::Null))
}

/// Navigate the preferred page. Deferred proxy-auth launches use this after
/// the authentication extension is loaded.
pub fn navigate(port: u16, url: &str) -> Result<()> {
    let page = preferred_page(port)?;
    let address = page
        .web_socket_debugger_url
        .as_deref()
        .ok_or_else(|| YTrayError::DebugPortNotReady("页面缺少调试地址".into()))?;
    let mut socket = CdpSocket::connect(address)?;
    socket.call("Page.navigate", json!({ "url": url }))?;
    Ok(())
}

#[derive(Debug, Clone)]
pub struct PageState {
    pub title: String,
    pub url: String,
}

pub fn page_state(page: &Target) -> Result<PageState> {
    let value = evaluate(page, "({ title: document.title, url: location.href })")?;
    Ok(PageState {
        title: value
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        url: value
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    })
}

pub fn capture_png(page: &Target) -> Result<Vec<u8>> {
    capture(page, "png", None, None)
}

pub fn capture_jpeg(page: &Target, quality: u8) -> Result<Vec<u8>> {
    capture(page, "jpeg", Some(quality), None)
}

fn capture(
    page: &Target,
    format: &str,
    quality: Option<u8>,
    scale: Option<f64>,
) -> Result<Vec<u8>> {
    let address = page
        .web_socket_debugger_url
        .as_deref()
        .ok_or_else(|| YTrayError::ScreenshotFailed("页面缺少调试地址".into()))?;
    let mut socket = CdpSocket::connect(address)?;
    let mut params = json!({
        "format": format,
        "captureBeyondViewport": false,
        "fromSurface": true,
    });
    if let Some(quality) = quality {
        params["quality"] = json!(quality);
    }
    if let Some(scale) = scale {
        let metrics = socket.call("Page.getLayoutMetrics", json!({}))?;
        let viewport = metrics
            .get("cssVisualViewport")
            .or_else(|| metrics.get("visualViewport"));
        let width = viewport
            .and_then(|value| value.get("clientWidth"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let height = viewport
            .and_then(|value| value.get("clientHeight"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        if width > 0.0 && height > 0.0 {
            params["clip"] = json!({
                "x": 0.0, "y": 0.0, "width": width, "height": height, "scale": scale,
            });
        }
    }
    let result = socket.call("Page.captureScreenshot", params)?;
    let data = result
        .get("data")
        .and_then(Value::as_str)
        .ok_or_else(|| YTrayError::ScreenshotFailed("截图返回为空".into()))?;
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|error| YTrayError::ScreenshotFailed(format!("截图解码失败：{error}")))
}

/// Capture a thumbnail by downscaling a PNG capture to `width` pixels.
pub fn capture_thumbnail(page: &Target, width: u32) -> Result<Vec<u8>> {
    let png = capture_png(page)?;
    let image = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
        .map_err(|error| YTrayError::ScreenshotFailed(format!("缩略图解码失败：{error}")))?;
    let (current_width, current_height) = (image.width().max(1), image.height().max(1));
    let target_width = width.min(current_width);
    let target_height = ((current_height as f64) * (target_width as f64 / current_width as f64))
        .round()
        .max(1.0) as u32;
    let resized = image::imageops::resize(
        &image.to_rgba8(),
        target_width,
        target_height,
        image::imageops::FilterType::Triangle,
    );
    // PNG keeps the thumbnail loadable by every GTK/gdk-pixbuf build. A JPEG
    // loader is not guaranteed on minimal Linux installations.
    let mut output = Vec::new();
    resized
        .write_to(
            &mut std::io::Cursor::new(&mut output),
            image::ImageFormat::Png,
        )
        .map_err(|error| YTrayError::ScreenshotFailed(format!("缩略图编码失败：{error}")))?;
    Ok(output)
}

pub fn save_png(bytes: &[u8], destination: &std::path::Path) -> Result<()> {
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent).map_err(|error| crate::YTrayError::io(parent, error))?;
    }
    std::fs::write(destination, bytes).map_err(|error| crate::YTrayError::io(destination, error))
}

/// `Extensions.loadUnpacked` runs on the browser target, not a page target.
pub fn load_unpacked(port: u16, path: &std::path::Path) -> Result<String> {
    let address = browser_socket(port)?;
    let mut socket = CdpSocket::connect(&address)?;
    let result = socket.call(
        "Extensions.loadUnpacked",
        json!({ "path": path.display().to_string() }),
    )?;
    result
        .get("id")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| YTrayError::ExtensionInstallFailed("加载接口没有返回插件 ID".into()))
}

/// Whether any target belongs to the extension. A loaded extension with a
/// background service worker exposes a `chrome-extension://<id>/` target even
/// when the TCP debug port lacks the Extensions CDP domain.
pub fn extension_present(port: u16, extension_id: &str) -> bool {
    let prefix = format!("chrome-extension://{extension_id}/");
    targets(port)
        .map(|targets| {
            targets.iter().any(|target| {
                target.url.starts_with(&prefix)
                    && matches!(
                        target.target_type.as_str(),
                        "service_worker" | "background_page" | "worker" | "shared_worker"
                    )
            })
        })
        .unwrap_or(false)
}

pub fn installed_extensions(port: u16) -> Result<Vec<Value>> {
    let address = browser_socket(port)?;
    let mut socket = CdpSocket::connect(&address)?;
    let result = socket.call("Extensions.getExtensions", json!({}))?;
    Ok(result
        .get("extensions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default())
}

/// Ensure an unpacked plugin is enabled, using `Extensions.loadUnpacked` when
/// the browser exposes it. Returns the extension id when loaded.
pub fn ensure_extension_loaded(port: u16, path: &std::path::Path) -> Result<String> {
    let canonical = crate::extensions::canonical_path(path);
    let installed = installed_extensions(port).unwrap_or_default();
    if let Some(existing) = installed.iter().find(|extension| {
        extension
            .get("path")
            .and_then(Value::as_str)
            .map(|value| crate::extensions::canonical_path(std::path::Path::new(value)))
            .is_some_and(|candidate| candidate == canonical)
            && extension.get("enabled").and_then(Value::as_bool) == Some(true)
    }) {
        if let Some(id) = existing.get("id").and_then(Value::as_str) {
            return Ok(id.to_string());
        }
    }
    load_unpacked(port, &canonical)
}

/// Minimal PNG size probe used for window-crop math and screenshot metadata.
pub fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let image = image::load_from_memory_with_format(bytes, image::ImageFormat::Png).ok()?;
    Some((image.width(), image.height()))
}

#[allow(dead_code)]
fn _cursor_probe(bytes: &[u8]) -> Option<()> {
    let _ = Cursor::new(bytes);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_deserialization_reads_devtools_url() {
        let targets: Vec<Target> = serde_json::from_str(
            r#"[{"id":"x","type":"page","title":"t","url":"about:blank","webSocketDebuggerUrl":"ws://127.0.0.1:1/devtools/page/x"}]"#,
        )
        .unwrap();
        assert_eq!(
            targets[0].web_socket_debugger_url.as_deref(),
            Some("ws://127.0.0.1:1/devtools/page/x")
        );
    }

    #[test]
    fn preferred_page_errors_without_server() {
        // Port 1 is never a CDP endpoint in practice.
        assert!(preferred_page(1).is_err());
    }

    #[test]
    fn ready_probe_times_out_quickly() {
        let started = Instant::now();
        assert!(!wait_until_ready(1, Duration::from_millis(300)));
        assert!(started.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn socket_url_validation_rejects_remote_hosts() {
        assert!(CdpSocket::connect("ws://example.com:9222/devtools/browser/x").is_err());
        assert!(CdpSocket::connect("http://127.0.0.1:9222/").is_err());
    }
}
