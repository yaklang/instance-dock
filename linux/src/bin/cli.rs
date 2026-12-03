use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde_json::json;
use ytray_core::desktop::{Desktop, MouseButton};
use ytray_core::engine::Engine;

#[derive(Debug, Clone)]
pub enum Command {
    AddRuntime(PathBuf),
    EnableComputerUse,
    Instances,
    DesktopStatus,
    DesktopListWindows,
    DesktopCapture(PathBuf),
    DesktopMove { x: f64, y: f64 },
    DesktopClick { x: f64, y: f64, button: MouseButton },
    DesktopType(String),
    DesktopKey { key: String, modifiers: Vec<String> },
    DesktopScroll(i32),
    DesktopActivate(String),
    Check,
    McpServe,
}

#[derive(Debug, Default)]
pub struct Options {
    pub help: bool,
    pub version: bool,
    pub hidden: bool,
    pub data_dir: Option<PathBuf>,
    pub command: Option<Command>,
}

impl Options {
    pub fn parse<I: Iterator<Item = String>>(mut args: I) -> Self {
        let mut options = Options::default();
        let mut pending = Vec::new();
        while let Some(argument) = args.next() {
            match argument.as_str() {
                "-h" | "--help" => options.help = true,
                "-V" | "--version" => options.version = true,
                "--hidden" => options.hidden = true,
                "--data-dir" => {
                    if let Some(value) = args.next() {
                        options.data_dir = Some(PathBuf::from(value));
                    }
                }
                "--check" => options.command = Some(Command::Check),
                "--enable-computer-use" => options.command = Some(Command::EnableComputerUse),
                "--add-runtime" => {
                    if let Some(value) = args.next() {
                        options.command = Some(Command::AddRuntime(PathBuf::from(value)));
                    }
                }
                "--instances" => options.command = Some(Command::Instances),
                "--mcp-serve" => options.command = Some(Command::McpServe),
                "--desktop-status" => options.command = Some(Command::DesktopStatus),
                "--desktop-list-windows" => options.command = Some(Command::DesktopListWindows),
                "--desktop-capture" => {
                    if let Some(value) = args.next() {
                        options.command = Some(Command::DesktopCapture(PathBuf::from(value)));
                    }
                }
                "--desktop-move" => {
                    let x = args.next().and_then(|value| value.parse().ok());
                    let y = args.next().and_then(|value| value.parse().ok());
                    if let (Some(x), Some(y)) = (x, y) {
                        options.command = Some(Command::DesktopMove { x, y });
                    }
                }
                "--desktop-click" => {
                    let x = args.next().and_then(|value| value.parse().ok());
                    let y = args.next().and_then(|value| value.parse().ok());
                    if let (Some(x), Some(y)) = (x, y) {
                        options.command = Some(Command::DesktopClick {
                            x,
                            y,
                            button: MouseButton::Left,
                        });
                    }
                }
                "--button" => {
                    if let Some(value) = args.next() {
                        let button = match value.as_str() {
                            "right" => MouseButton::Right,
                            "middle" => MouseButton::Middle,
                            _ => MouseButton::Left,
                        };
                        match &mut options.command {
                            Some(Command::DesktopClick {
                                button: current, ..
                            }) => *current = button,
                            _ => pending.push(format!("--button={value}")),
                        }
                    }
                }
                "--desktop-type" => {
                    if let Some(value) = args.next() {
                        options.command = Some(Command::DesktopType(value));
                    }
                }
                "--desktop-key" => {
                    if let Some(value) = args.next() {
                        options.command = Some(Command::DesktopKey {
                            key: value,
                            modifiers: Vec::new(),
                        });
                    }
                }
                "--modifiers" => {
                    if let Some(value) = args.next() {
                        let modifiers: Vec<String> = value
                            .split(',')
                            .map(str::trim)
                            .filter(|part| !part.is_empty())
                            .map(str::to_string)
                            .collect();
                        if let Some(Command::DesktopKey {
                            modifiers: current, ..
                        }) = &mut options.command
                        {
                            *current = modifiers;
                        }
                    }
                }
                "--desktop-scroll" => {
                    if let Some(value) = args.next().and_then(|value| value.parse().ok()) {
                        options.command = Some(Command::DesktopScroll(value));
                    }
                }
                "--desktop-activate" => {
                    if let Some(value) = args.next() {
                        options.command = Some(Command::DesktopActivate(value));
                    }
                }
                _ => pending.push(argument),
            }
        }
        // `--button` before `--desktop-click` is unusual but supported.
        for value in pending {
            if let Some(raw) = value.strip_prefix("--button=") {
                if let Some(Command::DesktopClick { button, .. }) = &mut options.command {
                    *button = match raw {
                        "right" => MouseButton::Right,
                        "middle" => MouseButton::Middle,
                        _ => MouseButton::Left,
                    };
                }
            }
        }
        options
    }
}

pub fn print_help() {
    println!(
        "YTray {version} (linux)

用法：
  ytray [选项]

界面选项：
  --hidden                 启动后不显示主窗口（托盘可用时）
  --data-dir <目录>         覆盖数据目录
  -h, --help               显示本帮助
  -V, --version            显示版本

诊断与电脑操作（不需要 GUI）：
  --check                  输出运行时、实例、MCP 与桌面后端状态
  --add-runtime <路径>      添加并选用一个本地浏览器可执行文件
  --instances              以 JSON 列出全部实例（含历史）
  --enable-computer-use    打开电脑操作（MCP 桌面工具）并保存
  --desktop-status         输出桌面后端探测结果（JSON）
  --desktop-list-windows   列出窗口（X11 EWMH / Wayland AT-SPI）
  --desktop-capture <文件>  截取整个桌面到 PNG
  --desktop-move <x> <y>   移动指针（坐标为图像像素）
  --desktop-click <x> <y>  移动指针并单击（坐标为图像像素）
  --button <left|right|middle>
  --desktop-type <文本>     输入文本
  --desktop-key <按键>     按一次按键，例如 Return
  --modifiers <shift,ctrl> 配合 --desktop-key
  --desktop-scroll <dy>    滚轮，正数向上
  --desktop-activate <id>  激活窗口（desktop-list-windows 的 id）
  --mcp-serve              仅运行 MCP 服务（前台）

环境变量覆盖：
  YTRAY_SESSION_KIND=x11|wayland
  YTRAY_INPUT_BACKEND=x11|uinput|ydotool
  YTRAY_SCREEN_BACKEND=x11|portal
  YTRAY_DATA_DIR=<目录>

示例：
  DISPLAY=:0 ytray --desktop-capture /tmp/screen.png
  WAYLAND_DISPLAY=wayland-0 ytray --desktop-type 'hello'
  curl -s http://127.0.0.1:19222/mcp -H 'Content-Type: application/json' \\
    -d '{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}}'
",
        version = ytray_core::VERSION
    );
}

pub fn run_command(engine: &Arc<Mutex<Engine>>, command: &Command) -> i32 {
    match command {
        Command::AddRuntime(path) => {
            let mut engine = engine.lock().unwrap();
            match engine.add_local_runtime(path) {
                Some(runtime) => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&json!({
                            "status": "added",
                            "id": runtime.id,
                            "name": runtime.display_title(),
                            "version": runtime.version,
                            "path": runtime.executable_path,
                        }))
                        .unwrap()
                    );
                    0
                }
                None => fail(&format!("不是可执行的浏览器：{}", path.display())),
            }
        }
        Command::EnableComputerUse => {
            let mut engine = engine.lock().unwrap();
            engine.state.computer_use.enabled = true;
            if let Err(error) = engine.save() {
                return fail(&error.to_string());
            }
            match engine.desktop_mut() {
                Ok(desktop) => {
                    let status = desktop.status();
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&json!({
                            "status": "enabled",
                            "session": status.session,
                            "input_backend": status.input_backend,
                            "screen_backend": status.screen_backend,
                        }))
                        .unwrap()
                    );
                    0
                }
                Err(error) => fail(&error.to_string()),
            }
        }
        Command::Instances => {
            let engine = engine.lock().unwrap();
            let instances: Vec<_> = engine
                .instances()
                .iter()
                .map(|instance| {
                    json!({
                        "id": instance.id,
                        "name": instance.name,
                        "status": match instance.status {
                            ytray_core::models::InstanceStatus::Running => "running",
                            ytray_core::models::InstanceStatus::Stopped => "stopped",
                        },
                        "pid": instance.process_id,
                        "debug_port": instance.debug_port,
                        "badge": instance.dock_badge,
                        "profile": instance.profile_path,
                        "page_title": instance.last_page_title,
                        "page_url": instance.last_page_url,
                        "thumbnail": instance.thumbnail_path,
                        "proxy": instance.settings.proxy_server,
                    })
                })
                .collect();
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({ "instances": instances })).unwrap()
            );
            0
        }
        Command::Check => {
            let engine = engine.lock().unwrap();
            let mut desktop_settings = engine.state.computer_use.clone();
            desktop_settings.enabled = true;
            let desktop = Desktop::detect(&desktop_settings);
            let status = desktop.status();
            let output = json!({
                "version": ytray_core::VERSION,
                "data_dir": engine.application_directory,
                "session": status.session,
                "input_backend": status.input_backend,
                "screen_backend": status.screen_backend,
                "runtimes": engine.runtimes().iter().map(|runtime| json!({
                    "name": runtime.display_title(),
                    "version": runtime.version,
                    "path": runtime.executable_path,
                    "source": runtime.source.mcp_name(),
                })).collect::<Vec<_>>(),
                "running_instances": engine.instances().iter()
                    .filter(|instance| instance.status == ytray_core::models::InstanceStatus::Running)
                    .count(),
                "mcp": { "endpoint": format!("http://127.0.0.1:{}/mcp", engine.mcp.port) },
                "dependencies": ytray_core::desktop::Desktop::dependency_notes(),
            });
            println!("{}", serde_json::to_string_pretty(&output).unwrap());
            0
        }
        Command::DesktopStatus => {
            let mut engine = engine.lock().unwrap();
            crate::enable_desktop_for_cli(&mut engine);
            match engine.desktop_mut() {
                Ok(desktop) => {
                    let status = desktop.status();
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&json!({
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
                            "dependencies": Desktop::dependency_notes(),
                        }))
                        .unwrap()
                    );
                    0
                }
                Err(error) => fail(&error.to_string()),
            }
        }
        Command::DesktopListWindows => {
            let mut engine = engine.lock().unwrap();
            crate::enable_desktop_for_cli(&mut engine);
            match engine
                .desktop_mut()
                .and_then(|desktop| desktop.list_windows())
            {
                Ok(windows) => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&json!({
                            "count": windows.len(),
                            "windows": windows.iter().map(|window| json!({
                                "id": window.id,
                                "title": window.title,
                                "app": window.app,
                                "pid": window.pid,
                                "x": window.x, "y": window.y,
                                "width": window.width, "height": window.height,
                                "active": window.active,
                            })).collect::<Vec<_>>(),
                        }))
                        .unwrap()
                    );
                    0
                }
                Err(error) => fail(&error.to_string()),
            }
        }
        Command::DesktopCapture(path) => {
            let mut engine = engine.lock().unwrap();
            crate::enable_desktop_for_cli(&mut engine);
            match engine.desktop_mut().and_then(|desktop| desktop.capture()) {
                Ok(capture) => {
                    if let Err(error) = std::fs::write(path, &capture.png) {
                        return fail(&format!("写入 {} 失败：{error}", path.display()));
                    }
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&json!({
                            "path": path,
                            "bytes": capture.png.len(),
                            "pixel_width": capture.pixel_width,
                            "pixel_height": capture.pixel_height,
                            "logical_width": capture.logical_width,
                            "logical_height": capture.logical_height,
                            "scale": capture.scale,
                            "scale_source": capture.scale_source,
                            "image_scale": capture.scale,
                        }))
                        .unwrap()
                    );
                    0
                }
                Err(error) => fail(&error.to_string()),
            }
        }
        Command::DesktopMove { x, y } => {
            let mut engine = engine.lock().unwrap();
            crate::enable_desktop_for_cli(&mut engine);
            match engine
                .desktop_mut()
                .and_then(|desktop| desktop.move_to(*x, *y))
            {
                Ok(()) => {
                    println!("{}", json!({ "status": "moved", "x": x, "y": y }));
                    0
                }
                Err(error) => fail(&error.to_string()),
            }
        }
        Command::DesktopClick { x, y, button } => {
            let mut engine = engine.lock().unwrap();
            crate::enable_desktop_for_cli(&mut engine);
            match engine
                .desktop_mut()
                .and_then(|desktop| desktop.click(*x, *y, *button, 1))
            {
                Ok(()) => {
                    println!(
                        "{}",
                        json!({ "status": "clicked", "x": x, "y": y, "button": format!("{button:?}") })
                    );
                    0
                }
                Err(error) => fail(&error.to_string()),
            }
        }
        Command::DesktopType(text) => {
            let mut engine = engine.lock().unwrap();
            crate::enable_desktop_for_cli(&mut engine);
            match engine
                .desktop_mut()
                .and_then(|desktop| desktop.type_text(text))
            {
                Ok(()) => {
                    println!(
                        "{}",
                        json!({ "status": "typed", "characters": text.chars().count() })
                    );
                    0
                }
                Err(error) => fail(&error.to_string()),
            }
        }
        Command::DesktopKey { key, modifiers } => {
            let mut engine = engine.lock().unwrap();
            crate::enable_desktop_for_cli(&mut engine);
            match engine
                .desktop_mut()
                .and_then(|desktop| desktop.press_key(key, modifiers))
            {
                Ok(()) => {
                    println!(
                        "{}",
                        json!({ "status": "pressed", "key": key, "modifiers": modifiers })
                    );
                    0
                }
                Err(error) => fail(&error.to_string()),
            }
        }
        Command::DesktopScroll(dy) => {
            let mut engine = engine.lock().unwrap();
            crate::enable_desktop_for_cli(&mut engine);
            match engine.desktop_mut().and_then(|desktop| desktop.scroll(*dy)) {
                Ok(()) => {
                    println!("{}", json!({ "status": "scrolled", "dy": dy }));
                    0
                }
                Err(error) => fail(&error.to_string()),
            }
        }
        Command::DesktopActivate(window_id) => {
            let mut engine = engine.lock().unwrap();
            crate::enable_desktop_for_cli(&mut engine);
            match engine
                .desktop_mut()
                .and_then(|desktop| desktop.activate(window_id))
            {
                Ok(()) => {
                    println!(
                        "{}",
                        json!({ "status": "activated", "window_id": window_id })
                    );
                    0
                }
                Err(error) => fail(&error.to_string()),
            }
        }
        Command::McpServe => {
            let port = {
                let engine = engine.lock().unwrap();
                engine.mcp.port
            };
            match ytray_core::mcp::McpServer::start(engine.clone(), port) {
                Ok(server) => {
                    println!(
                        "YTray MCP listening on http://127.0.0.1:{}/mcp",
                        server.port
                    );
                    let tick_engine = engine.clone();
                    std::thread::spawn(move || loop {
                        if let Ok(mut engine) = tick_engine.lock() {
                            engine.tick();
                        }
                        std::thread::sleep(std::time::Duration::from_secs(1));
                    });
                    let thumb_engine = engine.clone();
                    std::thread::spawn(move || loop {
                        std::thread::sleep(std::time::Duration::from_secs(12));
                        if let Ok(mut engine) = thumb_engine.lock() {
                            engine.tick_thumbnails();
                        }
                    });
                    loop {
                        std::thread::sleep(std::time::Duration::from_secs(3600));
                    }
                }
                Err(error) => fail(&error.to_string()),
            }
        }
    }
}

fn fail(message: &str) -> i32 {
    eprintln!("{message}");
    1
}
