use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

use crate::engine::Engine;
use crate::error::YTrayError;
use crate::models::{BrowserInstance, BrowserRuntime, InstanceStatus};

pub const MODERN_VERSION: &str = "2026-07-28";
pub const LEGACY_VERSIONS: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];
const MAX_BODY_BYTES: usize = 1024 * 1024;
const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;

const BROWSER_TOOLS: [&str; 5] = [
    "list_browser_runtimes",
    "list_browser_instances",
    "open_browser_instance",
    "focus_browser_instance",
    "stop_browser_instance",
];

const DESKTOP_TOOLS: [&str; 8] = [
    "desktop_status",
    "desktop_list_windows",
    "desktop_get_state",
    "desktop_click",
    "desktop_type_text",
    "desktop_press_key",
    "desktop_scroll",
    "desktop_activate_window",
];

pub struct McpServer {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    pub port: u16,
}

impl McpServer {
    pub fn start(engine: Arc<Mutex<Engine>>, port: u16) -> Result<Self, YTrayError> {
        let server = Server::http(("127.0.0.1", port))
            .map_err(|error| YTrayError::Mcp(format!("MCP 端口 {port} 无法监听：{error}")))?;
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = stop.clone();
        let thread = std::thread::Builder::new()
            .name("ytray-mcp".into())
            .spawn(move || {
                while !stop_flag.load(Ordering::Relaxed) {
                    match server.recv_timeout(Duration::from_millis(250)) {
                        Ok(Some(request)) => handle_connection(request, &engine, port),
                        Ok(None) => {}
                        Err(_) => break,
                    }
                }
            })
            .map_err(|error| YTrayError::Mcp(format!("MCP 线程启动失败：{error}")))?;
        Ok(Self {
            stop,
            thread: Some(thread),
            port,
        })
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for McpServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn header_value<'a>(request: &'a Request, name: &str) -> Option<&'a str> {
    request
        .headers()
        .iter()
        .find(|header| header.field.as_str().as_str().eq_ignore_ascii_case(name))
        .map(|header| header.value.as_str())
}

fn allowed_host(value: Option<&str>, port: u16) -> bool {
    let Some(value) = value else { return false };
    let value = value.trim().to_ascii_lowercase();
    [
        format!("127.0.0.1:{port}"),
        format!("localhost:{port}"),
        "127.0.0.1".to_string(),
        "localhost".to_string(),
    ]
    .contains(&value)
}

fn allowed_origin(value: Option<&str>, port: u16) -> bool {
    let Some(value) = value else { return true };
    let value = value.trim().to_ascii_lowercase();
    if value.is_empty() {
        return true;
    }
    value == format!("http://127.0.0.1:{port}")
        || value == format!("http://localhost:{port}")
        || value == "http://127.0.0.1"
        || value == "http://localhost"
}

fn respond(request: Request, status: u16, body: Value) {
    let payload = body.to_string();
    let content_type = Header::from_bytes(
        &b"Content-Type"[..],
        &b"application/json; charset=utf-8"[..],
    )
    .expect("static header");
    let response = Response::from_string(payload)
        .with_status_code(StatusCode(status))
        .with_header(content_type);
    let _ = request.respond(response);
}

fn handle_connection(mut request: Request, engine: &Arc<Mutex<Engine>>, port: u16) {
    if request.method() != &Method::Post || request.url() != "/mcp" {
        respond(
            request,
            404,
            json_error(Value::Null, -32601, "MCP endpoint not found", None),
        );
        return;
    }
    if !allowed_host(header_value(&request, "Host"), port)
        || !allowed_origin(header_value(&request, "Origin"), port)
    {
        respond(
            request,
            403,
            json_error(Value::Null, -32600, "Forbidden host or origin", None),
        );
        return;
    }
    let content_type = header_value(&request, "Content-Type")
        .unwrap_or("")
        .to_ascii_lowercase();
    if !content_type.starts_with("application/json") {
        respond(
            request,
            415,
            json_error(
                Value::Null,
                -32600,
                "Content-Type must be application/json",
                None,
            ),
        );
        return;
    }
    let mut body = Vec::new();
    let mut reader = request.as_reader().take((MAX_BODY_BYTES + 1) as u64);
    if reader.read_to_end(&mut body).is_err() {
        respond(
            request,
            400,
            json_error(Value::Null, -32700, "Parse error", None),
        );
        return;
    }
    if body.len() > MAX_BODY_BYTES {
        respond(
            request,
            413,
            json_error(Value::Null, -32600, "Request body too large", None),
        );
        return;
    }
    let message: Value = match serde_json::from_slice(&body) {
        Ok(value) => value,
        Err(_) => {
            respond(
                request,
                400,
                json_error(Value::Null, -32700, "Parse error", None),
            );
            return;
        }
    };
    let protocol_header = header_value(&request, "mcp-protocol-version").map(str::to_string);
    let Some(response) = handle_message(&message, protocol_header.as_deref(), engine) else {
        let _ = request.respond(Response::empty(StatusCode(202)));
        return;
    };
    respond(request, response.status, response.body);
}

struct McpResponse {
    status: u16,
    body: Value,
}

fn handle_message(
    message: &Value,
    protocol_header: Option<&str>,
    engine: &Arc<Mutex<Engine>>,
) -> Option<McpResponse> {
    let id = message.get("id").cloned().unwrap_or(Value::Null);
    let Some(object) = message.as_object() else {
        return Some(McpResponse {
            status: 400,
            body: json_error(id, -32600, "Invalid Request", None),
        });
    };
    let Some(method) = object.get("method").and_then(Value::as_str) else {
        return Some(McpResponse {
            status: 400,
            body: json_error(id, -32600, "Invalid Request", None),
        });
    };
    if object.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Some(McpResponse {
            status: 400,
            body: json_error(id, -32600, "Invalid Request", None),
        });
    }
    let params = object.get("params");
    let body_version = params
        .and_then(|params| params.get("_meta"))
        .and_then(|meta| meta.get("io.modelcontextprotocol/protocolVersion"))
        .and_then(Value::as_str);
    let modern = body_version.is_some() || protocol_header == Some(MODERN_VERSION);
    if modern {
        if body_version != protocol_header {
            return Some(McpResponse {
                status: 400,
                body: json_error(
                    id,
                    -32020,
                    "MCP request headers do not match the body",
                    None,
                ),
            });
        }
        if body_version != Some(MODERN_VERSION) {
            return Some(McpResponse {
                status: 400,
                body: json_error(
                    id,
                    -32022,
                    "Unsupported protocol version",
                    Some(json!({
                        "supported": std::iter::once(MODERN_VERSION).chain(LEGACY_VERSIONS).collect::<Vec<_>>(),
                        "requested": body_version.unwrap_or("missing"),
                    })),
                ),
            });
        }
    }
    if id.is_null()
        && !message
            .as_object()
            .is_some_and(|object| object.contains_key("id"))
    {
        return None;
    }

    let server_info = json!({ "name": "ytray", "version": crate::VERSION });
    let meta = json!({ "io.modelcontextprotocol/serverInfo": server_info });
    match method {
        "initialize" => {
            let requested = params
                .and_then(|params| params.get("protocolVersion"))
                .and_then(Value::as_str);
            let selected = requested
                .filter(|version| LEGACY_VERSIONS.contains(version))
                .unwrap_or(LEGACY_VERSIONS[0]);
            Some(McpResponse {
                status: 200,
                body: json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": selected,
                        "capabilities": { "tools": { "listChanged": false } },
                        "serverInfo": server_info,
                        "instructions": "Use YTray tools to open and manage local isolated browser instances.",
                    }
                }),
            })
        }
        "server/discover" => Some(McpResponse {
            status: 200,
            body: json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "resultType": "complete",
                    "supportedVersions": std::iter::once(MODERN_VERSION).chain(LEGACY_VERSIONS).collect::<Vec<_>>(),
                    "capabilities": { "tools": { "listChanged": false } },
                    "_meta": meta,
                    "instructions": "Use YTray tools to open and manage local isolated browser instances.",
                    "ttlMs": 3_600_000,
                    "cacheScope": "public",
                }
            }),
        }),
        "ping" => Some(success(id, json!({}), modern, &meta)),
        "tools/list" => {
            let desktop_enabled = engine
                .lock()
                .map(|engine| engine.desktop_enabled())
                .unwrap_or(false);
            let mut tools = browser_tools();
            if desktop_enabled {
                tools.extend(desktop_tools());
            }
            let mut result = json!({ "tools": tools });
            if modern {
                result["resultType"] = json!("complete");
                result["ttlMs"] = json!(3_600_000);
                result["cacheScope"] = json!("public");
            }
            Some(success(id, result, modern, &meta))
        }
        "tools/call" => {
            let result = call_tool(params, engine);
            Some(success(id, result, modern, &meta))
        }
        _ => Some(McpResponse {
            status: if modern { 404 } else { 200 },
            body: json_error(id, -32601, "Method not found", None),
        }),
    }
}

fn success(id: Value, mut result: Value, modern: bool, meta: &Value) -> McpResponse {
    if modern {
        if result.get("resultType").is_none() {
            result["resultType"] = json!("complete");
        }
        if result.get("_meta").is_none() {
            result["_meta"] = meta.clone();
        }
    }
    McpResponse {
        status: 200,
        body: json!({ "jsonrpc": "2.0", "id": id, "result": result }),
    }
}

fn json_error(id: Value, code: i64, message: &str, data: Option<Value>) -> Value {
    let mut error = json!({ "code": code, "message": message });
    if let Some(data) = data {
        error["data"] = data;
    }
    json!({ "jsonrpc": "2.0", "id": id, "error": error })
}

fn integer() -> Value {
    json!({ "type": "integer" })
}

fn string() -> Value {
    json!({ "type": "string" })
}

fn browser_tools() -> Vec<Value> {
    vec![
        json!({
            "name": "list_browser_runtimes",
            "description": "List browser runtimes available to YTray. Use a runtime id with open_browser_instance.",
            "inputSchema": { "type": "object", "additionalProperties": false },
            "annotations": { "readOnlyHint": true, "idempotentHint": true },
        }),
        json!({
            "name": "list_browser_instances",
            "description": "List YTray browser instances. Running instances are returned by default.",
            "inputSchema": {
                "type": "object", "additionalProperties": false,
                "properties": {
                    "include_history": {
                        "type": "boolean", "default": false,
                        "description": "Include stopped historical instances.",
                    }
                }
            },
            "annotations": { "readOnlyHint": true, "idempotentHint": true },
        }),
        json!({
            "name": "open_browser_instance",
            "description": "Open a new browser instance, or restore a stopped history instance by id.",
            "inputSchema": {
                "type": "object", "additionalProperties": false,
                "properties": {
                    "instance_id": { "type": "string", "description": "Optional stopped history instance id to restore." },
                    "url": { "type": "string", "description": "Optional http, https, chrome, or about URL to open." },
                    "runtime_id": { "type": "string", "description": "Optional runtime id from list_browser_runtimes." },
                    "use_proxy": {
                        "type": "boolean", "default": false,
                        "description": "Use the proxy preset currently configured in YTray.",
                    }
                }
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": false },
        }),
        json!({
            "name": "focus_browser_instance",
            "description": "Bring a running YTray browser instance to the foreground.",
            "inputSchema": {
                "type": "object", "additionalProperties": false,
                "properties": { "instance_id": { "type": "string" } },
                "required": ["instance_id"]
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true },
        }),
        json!({
            "name": "stop_browser_instance",
            "description": "Stop a running YTray browser instance while preserving it in history.",
            "inputSchema": {
                "type": "object", "additionalProperties": false,
                "properties": { "instance_id": { "type": "string" } },
                "required": ["instance_id"]
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": true, "idempotentHint": true },
        }),
    ]
}

fn desktop_tools() -> Vec<Value> {
    vec![
        json!({
            "name": "desktop_status",
            "description": "Report the detected Linux session (X11/Wayland), input backend, screen backend, scale and dependency state.",
            "inputSchema": { "type": "object", "additionalProperties": false },
            "annotations": { "readOnlyHint": true, "idempotentHint": true },
        }),
        json!({
            "name": "desktop_list_windows",
            "description": "List top-level windows. X11 uses EWMH; Wayland uses AT-SPI because GNOME denies Introspect.GetWindows.",
            "inputSchema": { "type": "object", "additionalProperties": false },
            "annotations": { "readOnlyHint": true, "idempotentHint": true },
        }),
        json!({
            "name": "desktop_get_state",
            "description": "Capture the whole desktop as PNG. Coordinates returned by this tool are image pixels; use scale to convert to logical pixels.",
            "inputSchema": {
                "type": "object", "additionalProperties": false,
                "properties": {
                    "max_dimension": { "type": "integer", "minimum": 200, "maximum": 4096 }
                }
            },
            "annotations": { "readOnlyHint": true, "idempotentHint": true },
        }),
        json!({
            "name": "desktop_click",
            "description": "Move the pointer to image-pixel coordinates and click. Wayland positions the pointer by edge-clamp plus relative motion.",
            "inputSchema": {
                "type": "object", "additionalProperties": false,
                "properties": {
                    "x": integer(), "y": integer(),
                    "button": { "type": "string", "enum": ["left", "right", "middle"], "default": "left" },
                    "count": { "type": "integer", "minimum": 1, "maximum": 3, "default": 1 }
                },
                "required": ["x", "y"]
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": true, "idempotentHint": false },
        }),
        json!({
            "name": "desktop_type_text",
            "description": "Type text through the active input backend. Wayland uses uinput or ydotool.",
            "inputSchema": {
                "type": "object", "additionalProperties": false,
                "properties": { "text": string() }, "required": ["text"]
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": true, "idempotentHint": false },
        }),
        json!({
            "name": "desktop_press_key",
            "description": "Press a named key with optional modifiers (shift, ctrl, alt, super).",
            "inputSchema": {
                "type": "object", "additionalProperties": false,
                "properties": {
                    "key": string(),
                    "modifiers": { "type": "array", "items": string() }
                },
                "required": ["key"]
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": true, "idempotentHint": false },
        }),
        json!({
            "name": "desktop_scroll",
            "description": "Scroll the active window. Positive dy scrolls up, negative scrolls down.",
            "inputSchema": {
                "type": "object", "additionalProperties": false,
                "properties": { "dy": integer(), "amount": { "type": "integer", "minimum": 1, "maximum": 20 } }
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": true, "idempotentHint": false },
        }),
        json!({
            "name": "desktop_activate_window",
            "description": "Activate a window from desktop_list_windows. Wayland only supports Xwayland windows; GNOME blocks focus stealing for native windows.",
            "inputSchema": {
                "type": "object", "additionalProperties": false,
                "properties": { "window_id": string() }, "required": ["window_id"]
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": true },
        }),
    ]
}

fn tool_result(value: Value) -> Value {
    let text = value.to_string();
    json!({
        "resultType": "complete",
        "content": [{ "type": "text", "text": text }],
        "structuredContent": value,
        "isError": false,
    })
}

fn resize_png_preview(
    png: &[u8],
    max_dimension: u32,
) -> std::result::Result<(Vec<u8>, u32, u32), String> {
    let image = image::load_from_memory(png).map_err(|error| format!("截图解码失败：{error}"))?;
    let (width, height) = (image.width(), image.height());
    if width <= max_dimension && height <= max_dimension {
        return Ok((png.to_vec(), width, height));
    }
    let ratio = (f64::from(max_dimension) / f64::from(width.max(height))).clamp(0.01, 1.0);
    let width = (f64::from(width) * ratio).round().max(1.0) as u32;
    let height = (f64::from(height) * ratio).round().max(1.0) as u32;
    let preview = image.resize(width, height, image::imageops::FilterType::Lanczos3);
    let mut output = Vec::new();
    preview
        .write_to(
            &mut std::io::Cursor::new(&mut output),
            image::ImageFormat::Png,
        )
        .map_err(|error| format!("截图编码失败：{error}"))?;
    Ok((output, width, height))
}

fn tool_error(message: &str) -> Value {
    json!({
        "resultType": "complete",
        "content": [{ "type": "text", "text": message }],
        "isError": true,
    })
}

fn validate_arguments(arguments: &Value, allowed: &[&str]) -> Result<(), String> {
    let Some(object) = arguments.as_object() else {
        return Err("arguments must be an object".into());
    };
    if let Some(key) = object.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(format!("unexpected argument: {key}"));
    }
    Ok(())
}

fn call_tool(params: Option<&Value>, engine: &Arc<Mutex<Engine>>) -> Value {
    let Some(params) = params.and_then(Value::as_object) else {
        return tool_error("params and tool name are required");
    };
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return tool_error("params and tool name are required");
    };
    let arguments = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    if !arguments.is_object() {
        return tool_error("arguments must be an object");
    }
    let is_desktop = DESKTOP_TOOLS.contains(&name);
    if !BROWSER_TOOLS.contains(&name) && !is_desktop {
        return tool_error(&format!("Unknown tool: {name}"));
    }
    let Ok(mut guard) = engine.lock() else {
        return tool_error("YTray is stopping");
    };
    let shared = engine.clone();
    let engine = &mut *guard;
    if is_desktop && !engine.desktop_enabled() {
        return tool_error("电脑操作未启用：请在 YTray 设置中开启");
    }
    let result = match name {
        "list_browser_runtimes" => {
            if let Err(error) = validate_arguments(&arguments, &[]) {
                return tool_error(&error);
            }
            tool_result(
                json!({ "runtimes": engine.runtimes().iter().map(runtime_json).collect::<Vec<_>>() }),
            )
        }
        "list_browser_instances" => {
            if let Err(error) = validate_arguments(&arguments, &["include_history"]) {
                return tool_error(&error);
            }
            let include_history = match arguments.get("include_history") {
                None => false,
                Some(value) => match value.as_bool() {
                    Some(value) => value,
                    None => return tool_error("include_history must be a boolean"),
                },
            };
            tool_result(json!({
                "instances": engine
                    .instances()
                    .iter()
                    .filter(|instance| include_history || instance.status == InstanceStatus::Running)
                    .map(instance_json)
                    .collect::<Vec<_>>()
            }))
        }
        "open_browser_instance" => open_browser(engine, &arguments, &shared),
        "focus_browser_instance" => {
            with_running_instance(&arguments, engine, |engine, id| match engine.focus(id) {
                Ok(()) => {
                    tool_result(json!({ "instance_id": id.to_string(), "status": "focused" }))
                }
                Err(error) => tool_error(&error.to_string()),
            })
        }
        "stop_browser_instance" => {
            with_running_instance(&arguments, engine, |engine, id| match engine.stop(id) {
                Ok(()) => {
                    tool_result(json!({ "instance_id": id.to_string(), "status": "stopping" }))
                }
                Err(error) => tool_error(&error.to_string()),
            })
        }
        "desktop_status" => {
            if let Err(error) = validate_arguments(&arguments, &[]) {
                return tool_error(&error);
            }
            let notes = crate::desktop::Desktop::dependency_notes();
            match engine.desktop_mut() {
                Ok(desktop) => {
                    let status = desktop.status();
                    tool_result(json!({
                        "session": status.session,
                        "input_backend": status.input_backend,
                        "screen_backend": status.screen_backend,
                        "input_available": status.input_available,
                        "screen_available": status.screen_available,
                        "scale": status.scale,
                        "scale_source": status.scale_source,
                        "image_scale": status.image_scale,
                        "logical_width": status.logical_width,
                        "logical_height": status.logical_height,
                        "pointer": status.pointer.map(|(x, y)| json!({"x": x, "y": y})),
                        "target": status.target.map(|rect| json!({
                            "x": rect.x, "y": rect.y,
                            "width": rect.width, "height": rect.height,
                        })),
                        "overlay": "screenshot-annotation",
                        "notes": status.notes,
                        "warnings": status.warnings,
                        "dependencies": notes,
                    }))
                }
                Err(error) => tool_error(&error.to_string()),
            }
        }
        "desktop_list_windows" => {
            if let Err(error) = validate_arguments(&arguments, &[]) {
                return tool_error(&error);
            }
            match engine
                .desktop_mut()
                .and_then(|desktop| desktop.list_windows())
            {
                Ok(windows) => {
                    let mut entries: Vec<Value> = windows.iter().map(window_json).collect();
                    // Native Wayland Chrome does not appear in AT-SPI on
                    // GNOME. Managed instances are still addressable through
                    // Chrome's own DevTools endpoint.
                    for instance in engine
                        .instances()
                        .iter()
                        .filter(|instance| instance.status == InstanceStatus::Running)
                    {
                        if windows
                            .iter()
                            .any(|window| window.pid == Some(instance.process_id))
                        {
                            continue;
                        }
                        let bounds = crate::cdp::preferred_page(instance.debug_port)
                            .ok()
                            .and_then(|page| crate::cdp::window_bounds(&page).ok());
                        let (x, y, width, height) = bounds.unwrap_or((0.0, 0.0, 0.0, 0.0));
                        let mut entry = json!({
                            "id": format!("chrome:{}", instance.id),
                            "title": instance.last_page_title.clone().unwrap_or_else(|| instance.name.clone()),
                            "app": "Google Chrome (YTray)",
                            "pid": instance.process_id,
                            "x": x,
                            "y": y,
                            "width": width,
                            "height": height,
                            "active": false,
                            "managed": true,
                            "debug_port": instance.debug_port,
                        });
                        if let Some(url) = &instance.last_page_url {
                            entry["url"] = json!(url);
                        }
                        entries.push(entry);
                    }
                    tool_result(json!({ "windows": entries }))
                }
                Err(error) => tool_error(&error.to_string()),
            }
        }
        "desktop_get_state" => {
            if let Err(error) = validate_arguments(&arguments, &["max_dimension"]) {
                return tool_error(&error);
            }
            let max_dimension = arguments
                .get("max_dimension")
                .and_then(Value::as_u64)
                .unwrap_or(1600)
                .clamp(200, 4096) as u32;
            let capture = match engine.desktop_mut().and_then(|desktop| desktop.capture()) {
                Ok(capture) => capture,
                Err(error) => return tool_error(&error.to_string()),
            };
            let (png, width, height) = match resize_png_preview(&capture.png, max_dimension) {
                Ok(value) => value,
                Err(error) => return tool_error(&error),
            };
            if png.len() > MAX_IMAGE_BYTES {
                return tool_error(&format!(
                    "截图超过 8 MiB 上限（{} 字节，请降低 max_dimension）",
                    png.len()
                ));
            }
            let image_scale = if capture.logical_width > 0 {
                f64::from(width) / f64::from(capture.logical_width)
            } else {
                capture.scale
            };
            if let Ok(desktop) = engine.desktop_mut() {
                desktop.set_image_scale(image_scale);
            }
            use base64::Engine as _;
            let encoded = base64::engine::general_purpose::STANDARD.encode(&png);
            tool_result(json!({
                "image_base64": encoded,
                "mime_type": "image/png",
                "pixel_width": width,
                "pixel_height": height,
                "original_pixel_width": capture.pixel_width,
                "original_pixel_height": capture.pixel_height,
                "logical_width": capture.logical_width,
                "logical_height": capture.logical_height,
                "scale": capture.scale,
                "scale_source": capture.scale_source,
                "image_scale": image_scale,
                "coordinate_note": "desktop_click accepts coordinates from this image directly",
            }))
        }
        "desktop_click" => {
            if let Err(error) = validate_arguments(&arguments, &["x", "y", "button", "count"]) {
                return tool_error(&error);
            }
            let (Some(x), Some(y)) = (
                arguments.get("x").and_then(Value::as_f64),
                arguments.get("y").and_then(Value::as_f64),
            ) else {
                return tool_error("x and y are required numbers");
            };
            let button = match arguments
                .get("button")
                .and_then(Value::as_str)
                .unwrap_or("left")
            {
                "left" => crate::desktop::MouseButton::Left,
                "right" => crate::desktop::MouseButton::Right,
                "middle" => crate::desktop::MouseButton::Middle,
                other => return tool_error(&format!("unsupported button: {other}")),
            };
            let count = arguments
                .get("count")
                .and_then(Value::as_u64)
                .unwrap_or(1)
                .clamp(1, 3) as u32;
            let feedback = engine.begin_desktop_feedback(
                "desktop_click",
                "点击界面",
                format!("点击坐标 ({x:.0}, {y:.0})"),
                "电脑桌面",
                &["定位", "点击"],
            );
            engine.advance_desktop_feedback(feedback, 1);
            match engine
                .desktop_mut()
                .and_then(|desktop| desktop.click(x, y, button, count))
            {
                Ok(()) => {
                    engine.finish_desktop_feedback(feedback);
                    let scale = engine
                        .desktop
                        .as_ref()
                        .map(|desktop| desktop.scale())
                        .unwrap_or(1.0);
                    tool_result(
                        json!({ "status": "clicked", "x": x, "y": y, "count": count, "scale": scale }),
                    )
                }
                Err(error) => {
                    engine.fail_desktop_feedback(feedback, error.to_string());
                    tool_error(&error.to_string())
                }
            }
        }
        "desktop_type_text" => {
            if let Err(error) = validate_arguments(&arguments, &["text"]) {
                return tool_error(&error);
            }
            let Some(text) = arguments.get("text").and_then(Value::as_str) else {
                return tool_error("text is required");
            };
            if text.len() > 20_000 {
                return tool_error("text is too long");
            }
            let characters = text.chars().count();
            let feedback = engine.begin_desktop_feedback(
                "desktop_type_text",
                "输入文本",
                format!("输入 {characters} 个字符"),
                "电脑桌面",
                &["聚焦", "输入"],
            );
            engine.advance_desktop_feedback(feedback, 1);
            match engine
                .desktop_mut()
                .and_then(|desktop| desktop.type_text(text))
            {
                Ok(()) => {
                    engine.finish_desktop_feedback(feedback);
                    tool_result(json!({ "status": "typed", "characters": characters }))
                }
                Err(error) => {
                    engine.fail_desktop_feedback(feedback, error.to_string());
                    tool_error(&error.to_string())
                }
            }
        }
        "desktop_press_key" => {
            if let Err(error) = validate_arguments(&arguments, &["key", "modifiers"]) {
                return tool_error(&error);
            }
            let Some(key) = arguments.get("key").and_then(Value::as_str) else {
                return tool_error("key is required");
            };
            let modifiers: Vec<String> = match arguments.get("modifiers") {
                None => Vec::new(),
                Some(Value::Array(items)) => {
                    let mut result = Vec::new();
                    for item in items {
                        let Some(value) = item.as_str() else {
                            return tool_error("modifiers must be strings");
                        };
                        result.push(value.to_string());
                    }
                    result
                }
                Some(_) => return tool_error("modifiers must be an array"),
            };
            let description = if modifiers.is_empty() {
                format!("按下 {key}")
            } else {
                format!(
                    "按下 {}",
                    std::iter::once(key)
                        .chain(modifiers.iter().map(String::as_str))
                        .collect::<Vec<_>>()
                        .join(" + ")
                )
            };
            let feedback = engine.begin_desktop_feedback(
                "desktop_press_key",
                "按下按键",
                description,
                "电脑桌面",
                &["按键"],
            );
            match engine
                .desktop_mut()
                .and_then(|desktop| desktop.press_key(key, &modifiers))
            {
                Ok(()) => {
                    engine.finish_desktop_feedback(feedback);
                    tool_result(json!({ "status": "pressed", "key": key, "modifiers": modifiers }))
                }
                Err(error) => {
                    engine.fail_desktop_feedback(feedback, error.to_string());
                    tool_error(&error.to_string())
                }
            }
        }
        "desktop_scroll" => {
            if let Err(error) = validate_arguments(&arguments, &["dy", "amount"]) {
                return tool_error(&error);
            }
            let amount = arguments
                .get("amount")
                .and_then(Value::as_i64)
                .unwrap_or(3)
                .clamp(1, 20) as i32;
            let dy = match arguments.get("dy").and_then(Value::as_i64) {
                Some(value) if value != 0 => value.clamp(-20, 20) as i32 * amount,
                _ => amount,
            };
            let feedback = engine.begin_desktop_feedback(
                "desktop_scroll",
                "滚动页面",
                if dy > 0 {
                    format!("向上滚动 {} 格", dy)
                } else {
                    format!("向下滚动 {} 格", dy.unsigned_abs())
                },
                "电脑桌面",
                &["滚动"],
            );
            match engine.desktop_mut().and_then(|desktop| desktop.scroll(dy)) {
                Ok(()) => {
                    engine.finish_desktop_feedback(feedback);
                    tool_result(json!({ "status": "scrolled", "dy": dy }))
                }
                Err(error) => {
                    engine.fail_desktop_feedback(feedback, error.to_string());
                    tool_error(&error.to_string())
                }
            }
        }
        "desktop_activate_window" => {
            if let Err(error) = validate_arguments(&arguments, &["window_id"]) {
                return tool_error(&error);
            }
            let Some(window_id) = arguments.get("window_id").and_then(Value::as_str) else {
                return tool_error("window_id is required");
            };
            let feedback = engine.begin_desktop_feedback(
                "desktop_activate_window",
                "切换窗口",
                format!("切换到 {window_id}"),
                "电脑桌面",
                &["切换窗口"],
            );
            if let Some(raw) = window_id.strip_prefix("chrome:") {
                let Ok(id) = raw.parse::<uuid::Uuid>() else {
                    engine.fail_desktop_feedback(feedback, "managed window id is invalid");
                    return tool_error("managed window id is invalid");
                };
                return match engine.focus(id) {
                    Ok(()) => {
                        engine.finish_desktop_feedback(feedback);
                        tool_result(
                            json!({ "status": "activated", "window_id": window_id, "via": "cdp" }),
                        )
                    }
                    Err(error) => {
                        engine.fail_desktop_feedback(feedback, error.to_string());
                        tool_error(&error.to_string())
                    }
                };
            }
            match engine
                .desktop_mut()
                .and_then(|desktop| desktop.activate(window_id))
            {
                Ok(()) => {
                    engine.finish_desktop_feedback(feedback);
                    tool_result(json!({ "status": "activated", "window_id": window_id }))
                }
                Err(error) => {
                    engine.fail_desktop_feedback(feedback, error.to_string());
                    tool_error(&error.to_string())
                }
            }
        }
        other => tool_error(&format!("Unknown tool: {other}")),
    };
    result
}

fn with_running_instance<F>(arguments: &Value, engine: &mut Engine, action: F) -> Value
where
    F: FnOnce(&mut Engine, uuid::Uuid) -> Value,
{
    if let Err(error) = validate_arguments(arguments, &["instance_id"]) {
        return tool_error(&error);
    }
    let Some(raw) = arguments.get("instance_id").and_then(Value::as_str) else {
        return tool_error("instance_id is required");
    };
    let Ok(id) = uuid::Uuid::parse_str(raw) else {
        return tool_error("instance_id is not a valid id");
    };
    if !engine
        .instances()
        .iter()
        .any(|instance| instance.id == id && instance.status == InstanceStatus::Running)
    {
        return tool_error("running browser instance was not found");
    }
    action(engine, id)
}

fn open_browser(engine: &mut Engine, arguments: &Value, shared: &Arc<Mutex<Engine>>) -> Value {
    if let Err(error) = validate_arguments(
        arguments,
        &["instance_id", "url", "runtime_id", "use_proxy"],
    ) {
        return tool_error(&error);
    }
    let instance_id = match arguments.get("instance_id") {
        None => None,
        Some(Value::String(value)) if !value.trim().is_empty() => Some(value.clone()),
        Some(_) => return tool_error("instance_id must be a non-empty string"),
    };
    if let Some(raw) = instance_id {
        if arguments.as_object().is_some_and(|object| object.len() > 1) {
            return tool_error("instance_id cannot be combined with new-instance options");
        }
        let Ok(id) = uuid::Uuid::parse_str(&raw) else {
            return tool_error("instance_id is not a valid id");
        };
        if !engine
            .instances()
            .iter()
            .any(|instance| instance.id == id && instance.status != InstanceStatus::Running)
        {
            return tool_error("stopped browser instance was not found");
        }
        let settings = engine
            .instance(id)
            .map(|instance| instance.settings.clone())
            .unwrap_or_else(|| engine.state.settings.clone());
        return match engine.launch(crate::models::LaunchMode::Quick, &settings, Some(id)) {
            Ok(record) => {
                let mut value = instance_json(&record);
                value["launch_status"] = json!("starting");
                spawn_finish_launch(shared, record.id);
                tool_result(value)
            }
            Err(error) => tool_error(&error.to_string()),
        };
    }
    let url = match arguments.get("url") {
        None => None,
        Some(Value::String(value)) if !value.trim().is_empty() => Some(value.trim().to_string()),
        Some(_) => return tool_error("url must be a non-empty string"),
    };
    if let Some(url) = &url {
        if !is_allowed_start_url(url) {
            return tool_error("url must use http, https, chrome, or about");
        }
    }
    let use_proxy = match arguments.get("use_proxy") {
        None => false,
        Some(Value::Bool(value)) => *value,
        Some(_) => return tool_error("use_proxy must be a boolean"),
    };
    if use_proxy && engine.state.settings.proxy_server.trim().is_empty() {
        return tool_error("use_proxy requires a configured proxy preset");
    }
    let runtime_id = match arguments.get("runtime_id") {
        None => None,
        Some(Value::String(value)) => Some(value.clone()),
        Some(_) => return tool_error("runtime_id must be a string"),
    };
    let runtime_id = if let Some(raw) = runtime_id {
        match uuid::Uuid::parse_str(&raw) {
            Ok(id) => Some(id),
            Err(_) => return tool_error("runtime_id is not a valid id"),
        }
    } else {
        None
    };
    let mut settings = engine.quick_settings(use_proxy);
    if let Some(id) = runtime_id {
        if !engine.runtimes().iter().any(|runtime| runtime.id == id) {
            return tool_error("runtime_id was not found");
        }
        settings.default_runtime_id = Some(id);
    }
    if let Some(url) = url {
        settings.home_url = url;
    }
    match engine.launch(crate::models::LaunchMode::Quick, &settings, None) {
        Ok(record) => {
            let mut value = instance_json(&record);
            value["launch_status"] = json!("starting");
            spawn_finish_launch(shared, record.id);
            tool_result(value)
        }
        Err(error) => tool_error(&error.to_string()),
    }
}

/// Finishing a launch waits for DevTools and loads plugins; MCP must not block
/// the request thread for 15 seconds, so it runs on a worker.
fn spawn_finish_launch(shared: &Arc<Mutex<Engine>>, id: uuid::Uuid) {
    let engine = shared.clone();
    std::thread::spawn(move || {
        if let Ok(mut engine) = engine.lock() {
            let _ = engine.finish_launch(id);
        }
    });
}

fn runtime_json(runtime: &BrowserRuntime) -> Value {
    json!({
        "id": runtime.id.to_string(),
        "name": runtime.display_title(),
        "version": runtime.version_label(),
        "kind": runtime.kind().mcp_name(),
        "source": runtime.source.mcp_name(),
        "default": false,
    })
}

fn instance_json(instance: &BrowserInstance) -> Value {
    json!({
        "id": instance.id.to_string(),
        "name": instance.name,
        "runtime": instance.runtime_name,
        "runtime_id": instance.runtime_id.to_string(),
        "status": match instance.status {
            InstanceStatus::Running => "running",
            InstanceStatus::Stopped => "stopped",
        },
        "pid": instance.process_id,
        "debug_port": instance.debug_port,
        "start_url": instance.start_url,
        "started_at": instance.started_at.to_rfc3339(),
        "page_title": instance.last_page_title.clone(),
        "page_url": instance.last_page_url.clone(),
        "dock_badge": instance.dock_badge,
    })
}

fn window_json(window: &crate::desktop::WindowInfo) -> Value {
    json!({
        "id": window.id,
        "title": window.title,
        "app": window.app,
        "pid": window.pid,
        "x": window.x,
        "y": window.y,
        "width": window.width,
        "height": window.height,
        "active": window.active,
    })
}

pub fn is_allowed_start_url(value: &str) -> bool {
    if value.len() > 2048 {
        return false;
    }
    let Ok(parsed) = url::Url::parse(value) else {
        return false;
    };
    match parsed.scheme() {
        "http" | "https" => !parsed.host_str().unwrap_or("").is_empty(),
        "chrome" | "about" => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Engine;
    use crate::models::{BrowserRuntime, RuntimeSource};
    use std::sync::Mutex;

    fn test_engine(tag: &str) -> (Arc<Mutex<Engine>>, std::path::PathBuf) {
        let directory =
            std::env::temp_dir().join(format!("ytray-mcp-{tag}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let mut engine = Engine::load(directory.clone()).unwrap();
        engine.state.runtimes = vec![BrowserRuntime::new(
            "Google Chrome",
            "145.0.0",
            std::path::PathBuf::from("/bin/true"),
            RuntimeSource::Local,
            Some(crate::models::BrowserKind::Chrome),
        )];
        engine.state.settings.default_runtime_id = Some(engine.state.runtimes[0].id);
        (Arc::new(Mutex::new(engine)), directory)
    }

    fn message(method: &str, params: Option<Value>, id: Value) -> Value {
        let mut value = json!({ "jsonrpc": "2.0", "id": id, "method": method });
        if let Some(params) = params {
            value["params"] = params;
        }
        value
    }

    fn call(method: &str, params: Option<Value>, engine: &Arc<Mutex<Engine>>) -> Value {
        let response = handle_message(&message(method, params, json!(1)), None, engine).unwrap();
        response.body
    }

    #[test]
    fn initialize_negotiates_legacy_version() {
        let (engine, dir) = test_engine("init");
        let body = call(
            "initialize",
            Some(json!({ "protocolVersion": "2025-06-18" })),
            &engine,
        );
        assert_eq!(body["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(body["result"]["serverInfo"]["name"], "ytray");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn use_proxy_without_preset_is_rejected() {
        let (engine, dir) = test_engine("proxy");
        let body = call(
            "tools/call",
            Some(json!({
                "name": "open_browser_instance",
                "arguments": { "use_proxy": true }
            })),
            &engine,
        );
        assert_eq!(body["result"]["isError"], true);
        assert!(body["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("proxy preset"));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn modern_discover_requires_matching_header_and_body() {
        let (engine, dir) = test_engine("modern");
        let params =
            json!({ "_meta": { "io.modelcontextprotocol/protocolVersion": MODERN_VERSION } });
        let response = handle_message(
            &message("server/discover", Some(params.clone()), json!(1)),
            Some(MODERN_VERSION),
            &engine,
        )
        .unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.body["result"]["resultType"], "complete");
        assert!(response.body["result"]["supportedVersions"]
            .as_array()
            .unwrap()
            .contains(&json!(MODERN_VERSION)));

        let mismatched = handle_message(
            &message("server/discover", Some(params), json!(1)),
            None,
            &engine,
        )
        .unwrap();
        assert_eq!(mismatched.status, 400);
        assert_eq!(mismatched.body["error"]["code"], -32020);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn tools_list_matches_macos_names() {
        let (engine, dir) = test_engine("tools");
        let body = call("tools/list", None, &engine);
        let names: Vec<&str> = body["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .collect();
        for expected in BROWSER_TOOLS {
            assert!(names.contains(&expected), "missing {expected}");
        }
        for desktop in DESKTOP_TOOLS {
            assert!(
                !names.contains(&desktop),
                "desktop tool should be off by default"
            );
        }
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn unknown_tool_returns_tool_error() {
        let (engine, dir) = test_engine("unknown");
        let body = call(
            "tools/call",
            Some(json!({ "name": "nope", "arguments": {} })),
            &engine,
        );
        assert_eq!(body["result"]["isError"], true);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn unexpected_argument_is_rejected() {
        let (engine, dir) = test_engine("args");
        let body = call(
            "tools/call",
            Some(json!({ "name": "list_browser_runtimes", "arguments": { "extra": 1 } })),
            &engine,
        );
        assert_eq!(body["result"]["isError"], true);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn desktop_tools_are_gated_by_settings() {
        let (engine, dir) = test_engine("desktop");
        let body = call(
            "tools/call",
            Some(json!({ "name": "desktop_status", "arguments": {} })),
            &engine,
        );
        assert_eq!(body["result"]["isError"], true);
        assert!(body["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("电脑操作未启用"));
        engine.lock().unwrap().state.computer_use.enabled = true;
        let body = call("tools/list", None, &engine);
        let names: Vec<&str> = body["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .collect();
        assert!(names.contains(&"desktop_status"));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn host_and_origin_checks_are_strict() {
        assert!(allowed_host(Some("127.0.0.1:19222"), 19222));
        assert!(allowed_host(Some("localhost:19222"), 19222));
        assert!(!allowed_host(Some("evil.example:19222"), 19222));
        assert!(!allowed_host(None, 19222));
        assert!(allowed_origin(None, 19222));
        assert!(allowed_origin(Some("http://127.0.0.1:19222"), 19222));
        assert!(!allowed_origin(Some("http://evil.example"), 19222));
    }

    #[test]
    fn start_url_policy_matches_macos() {
        assert!(is_allowed_start_url("https://example.com"));
        assert!(is_allowed_start_url("about:blank"));
        assert!(is_allowed_start_url("chrome://version"));
        assert!(!is_allowed_start_url("file:///etc/passwd"));
        assert!(!is_allowed_start_url("https://"));
        assert!(!is_allowed_start_url("javascript:alert(1)"));
    }
}
