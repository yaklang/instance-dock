//! GPUI management console for YTray.
//!
//! The engine stays authoritative: views copy a snapshot, every launch or stop
//! runs on a worker thread, and the UI only sends actions back through a
//! channel. No GTK types are involved.

mod theme;
mod tray;
mod views;

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{
    prelude::*, px, size, App, Application, Bounds, Context, FocusHandle, KeyDownEvent,
    SharedString, Timer, Window, WindowBounds, WindowDecorations, WindowOptions,
};
use uuid::Uuid;

use crate::autostart;
use crate::engine::Engine;
use crate::mcp::McpServer;
use crate::models::{
    BrowserInstance, BrowserRuntime, ComputerUseSettings, LaunchMode, LaunchSettings, McpSettings,
    ProxyPreset,
};
use crate::paths;
use theme::{Theme, ThemeMode};

pub(crate) use views::Field;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Overview,
    Instances,
    Environments,
    Runtimes,
    Network,
    Plugins,
    Mcp,
    System,
    Settings,
}

impl Page {
    pub fn title(self) -> &'static str {
        match self {
            Page::Overview => "运行中心",
            Page::Instances => "浏览器实例",
            Page::Environments => "浏览器环境模板",
            Page::Runtimes => "浏览器",
            Page::Network => "网络与代理",
            Page::Plugins => "本地插件",
            Page::Mcp => "MCP 网关服务",
            Page::System => "电脑控制工作台",
            Page::Settings => "设置",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Page::Overview => {
                "一键编排独立身份浏览器实例，全景掌控活跃会话、代理链路与本地调试端口"
            }
            Page::Instances => "管理正在运行的隔离实例与可一键恢复的身份历史",
            Page::Environments => {
                "预设语言时区、窗口视口与网站权限策略，在运行中心或向导中一键复用"
            }
            Page::Runtimes => "发现本机系统浏览器、管理本地自定义路径与隔离版 Chrome for Testing",
            Page::Network => "配置本地抓包与测试代理预设，或切换常用代理环境一键拉起浏览器",
            Page::Plugins => "启用的扩展将在新实例中自动加载；固定工具栏于下次启动实例时生效",
            Page::Mcp => "向 Claude Desktop、Cursor 等本机 AI 客户端暴露浏览器编排与桌面控制能力",
            Page::System => "授权本机 AI Agent 观察桌面画面并执行可视化自动化操作",
            Page::Settings => "统一管理桌面驻留、界面主题与隔离浏览器默认行为",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    OpenPage(Page),
    NewDialog,
    CloseOverlay,
    ToggleThemeMenu,
    SelectTheme(usize),
    Quit,
    QuickLaunch(bool),
    CycleQuickRuntime,
    SelectQuickProxy(bool),
    SelectInstanceFilter(usize),
    TogglePlugin(Uuid),
    RemovePlugin(Uuid),
    AddPlugin,
    WizardNext,
    WizardPrev,
    Stop(Uuid),
    Focus(Uuid),
    Capture(Uuid),
    OpenInstanceDir(Uuid),
    Restore(Uuid),
    DeleteInstance(Uuid),
    ClearHistory,
    SelectInstance(Uuid),
    ToggleAutostart,
    ToggleComputerUse,
    ToggleMcp,
    ToggleIsolated,
    ToggleDialogPlugin(Uuid),
    ToggleDialogOption(usize),
    SelectDialogRuntime(usize),
    SelectDialogProxy(usize),
    SelectInput(usize),
    SelectScreen(usize),
    SelectRuntime(Uuid),
    AddRuntime,
    ScanRuntimes,
    RemoveRuntime(Uuid),
    SaveProxy,
    ApplyPreset(Uuid),
    DeletePreset(Uuid),
    SaveSettings,
    ResetSettings,
    ToggleWebRtc,
    ToggleCertificate,
    ToggleNotifications,
    ToggleTestType,
    ToggleColorize,
    ToggleAutoYakit,
    SelectSearch,
    RestartMcp,
    OpenDataDir,
    CopyMcpConfig,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayAction {
    Show,
    NewQuick,
    NewProxy,
    StopAll,
    CheckUpdate,
    Quit,
}

#[derive(Debug)]
enum UiEvent {
    Refresh,
    Toast(String),
    Tray(TrayAction),
}

#[derive(Clone)]
pub(crate) struct Snapshot {
    pub instances: Vec<BrowserInstance>,
    pub runtimes: Vec<BrowserRuntime>,
    pub plugins: Vec<crate::models::BrowserPlugin>,
    pub presets: Vec<ProxyPreset>,
    pub settings: LaunchSettings,
    pub mcp: McpSettings,
    pub computer_use: ComputerUseSettings,
    pub autostart: bool,
    pub session: String,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            instances: Vec::new(),
            runtimes: Vec::new(),
            plugins: Vec::new(),
            presets: Vec::new(),
            settings: LaunchSettings::default(),
            mcp: McpSettings::default(),
            computer_use: ComputerUseSettings::default(),
            autostart: false,
            session: "unknown".into(),
        }
    }
}

#[derive(Clone)]
pub(crate) struct NewDialog {
    pub step: usize,
    pub url: String,
    pub port: String,
    pub flags: String,
    pub runtime: usize,
    pub proxy: usize,
    pub isolated: bool,
    pub plugin_ids: Vec<Uuid>,
    pub webrtc: bool,
    pub ignore_certificate_errors: bool,
    pub disable_notifications: bool,
    pub use_test_type: bool,
}

#[derive(Clone, Default)]
pub(crate) struct SettingsForm {
    pub runtime_path: String,
    pub proxy_server: String,
    pub proxy_remark: String,
    pub proxy_user: String,
    pub proxy_pass: String,
    pub mcp_port: String,
    pub home_url: String,
    pub debug_port: String,
    pub flags: String,
    pub webrtc: bool,
    pub ignore_certificate_errors: bool,
    pub disable_notifications: bool,
    pub use_test_type: bool,
    pub colorize: bool,
    pub auto_yakit: bool,
    pub plugin_path: String,
}

pub(crate) struct Console {
    engine: Arc<Mutex<Engine>>,
    mcp: Arc<Mutex<Option<McpServer>>>,
    data_dir: PathBuf,
    tx: Sender<UiEvent>,
    pub(crate) snapshot: Snapshot,
    pub(crate) page: Page,
    pub(crate) dialog: Option<NewDialog>,
    pub(crate) settings: SettingsForm,
    pub(crate) theme_mode: ThemeMode,
    pub(crate) focus: Option<Field>,
    pub(crate) focus_handle: FocusHandle,
    pub(crate) toast: Option<(String, std::time::Instant)>,
    pub(crate) theme: Theme,
    pub(crate) input_choice: usize,
    pub(crate) screen_choice: usize,
    pub(crate) selected_instance: Option<Uuid>,
    pub(crate) search: String,
    pub(crate) theme_menu: bool,
    pub(crate) quick_url: String,
    pub(crate) quick_use_proxy: bool,
    pub(crate) instance_filter: usize,
}

impl Console {
    fn new(
        engine: Arc<Mutex<Engine>>,
        data_dir: PathBuf,
        mcp: Arc<Mutex<Option<McpServer>>>,
        tx: Sender<UiEvent>,
        rx: Receiver<UiEvent>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut console = Self {
            engine,
            mcp,
            data_dir,
            tx: tx.clone(),
            snapshot: Snapshot::default(),
            page: Page::Overview,
            dialog: None,
            settings: SettingsForm::default(),
            theme_mode: ThemeMode::System,
            focus: None,
            focus_handle: cx.focus_handle(),
            toast: None,
            theme: Theme::new(ThemeMode::System, gpui::WindowAppearance::Light),
            input_choice: 0,
            screen_choice: 0,
            selected_instance: None,
            search: String::new(),
            theme_menu: false,
            quick_url: String::new(),
            quick_use_proxy: false,
            instance_filter: 0,
        };
        console.refresh();
        console.start_mcp_if_enabled();
        console.start_tick_thread();
        console.start_tray();
        console.start_event_loop(rx, cx);
        console
    }

    fn refresh(&mut self) {
        let Ok(engine) = self.engine.lock() else {
            return;
        };
        self.snapshot = Snapshot {
            instances: engine.instances().to_vec(),
            runtimes: engine.runtimes().to_vec(),
            plugins: engine.plugins().to_vec(),
            presets: engine.state.proxy_presets.clone(),
            settings: engine.state.settings.clone(),
            mcp: engine.state.mcp.clone(),
            computer_use: engine.state.computer_use.clone(),
            autostart: autostart::is_enabled(),
            session: crate::desktop::detect_session().name().to_string(),
        };
        self.input_choice = match engine
            .state
            .computer_use
            .input_backend
            .as_deref()
            .unwrap_or("auto")
        {
            "x11" => 1,
            "uinput" => 2,
            "ydotool" => 3,
            _ => 0,
        };
        self.screen_choice = match engine
            .state
            .computer_use
            .screen_backend
            .as_deref()
            .unwrap_or("auto")
        {
            "portal" => 1,
            "x11" => 2,
            _ => 0,
        };
        if self.quick_url.is_empty() {
            self.quick_url = self.snapshot.settings.home_url.clone();
        }
        if !self.selected_instance.is_some_and(|id| {
            self.snapshot
                .instances
                .iter()
                .any(|instance| instance.id == id)
        }) {
            self.selected_instance = self
                .snapshot
                .instances
                .iter()
                .find(|instance| instance.status == crate::models::InstanceStatus::Running)
                .or_else(|| self.snapshot.instances.first())
                .map(|instance| instance.id);
        }
    }

    fn start_tick_thread(&self) {
        let engine = self.engine.clone();
        let tx = self.tx.clone();
        std::thread::Builder::new()
            .name("ytray-gpui-tick".into())
            .spawn(move || {
                let mut tick = 0u32;
                loop {
                    if let Ok(mut engine) = engine.lock() {
                        engine.tick();
                        if tick % 12 == 0 {
                            engine.tick_thumbnails();
                        }
                    }
                    let _ = tx.send(UiEvent::Refresh);
                    tick = tick.wrapping_add(1);
                    std::thread::sleep(Duration::from_secs(1));
                }
            })
            .ok();
    }

    fn start_tray(&self) {
        tray::install(self.tx.clone());
    }

    fn start_event_loop(&self, rx: Receiver<UiEvent>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| loop {
            Timer::after(Duration::from_millis(200)).await;
            for event in rx.try_iter() {
                match event {
                    UiEvent::Refresh => {
                        let _ = this.update(cx, |console, cx| {
                            console.refresh();
                            if console
                                .toast
                                .as_ref()
                                .is_some_and(|(_, at)| at.elapsed() > Duration::from_secs(4))
                            {
                                console.toast = None;
                            }
                            cx.notify();
                        });
                    }
                    UiEvent::Toast(message) => {
                        let _ = this.update(cx, |console, cx| {
                            console.toast = Some((message, std::time::Instant::now()));
                            console.refresh();
                            cx.notify();
                        });
                    }
                    UiEvent::Tray(action) => {
                        let _ = cx.update(|cx| {
                            if let Some(handle) = cx.active_window() {
                                if let Some(handle) = handle.downcast::<Console>() {
                                    let _ = handle.update(cx, |console, window, cx| {
                                        console.handle_tray(action, window, cx);
                                    });
                                }
                            }
                        });
                    }
                }
            }
        })
        .detach();
    }

    fn handle_tray(&mut self, action: TrayAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            TrayAction::Show => window.activate_window(),
            TrayAction::NewQuick | TrayAction::NewProxy => {
                window.activate_window();
                self.page = Page::Overview;
                self.quick_launch(matches!(action, TrayAction::NewProxy), cx);
            }
            TrayAction::StopAll => self.stop_all(),
            TrayAction::CheckUpdate => {
                window.activate_window();
                self.check_update();
            }
            TrayAction::Quit => {
                self.shutdown();
                cx.quit();
            }
        }
    }

    fn shutdown(&self) {
        if let Ok(mut handle) = self.mcp.lock() {
            if let Some(server) = handle.as_mut() {
                server.stop();
            }
        }
        if let Ok(mut engine) = self.engine.lock() {
            let _ = engine.stop_all();
        }
    }

    fn start_mcp_if_enabled(&mut self) {
        let (enabled, port) = (self.snapshot.mcp.enabled, self.snapshot.mcp.port);
        if enabled {
            self.start_mcp(port);
        }
    }

    fn start_mcp(&mut self, port: u16) {
        let mut handle = match self.mcp.lock() {
            Ok(handle) => handle,
            Err(_) => return,
        };
        if let Some(server) = handle.as_mut() {
            server.stop();
        }
        *handle = None;
        match McpServer::start(self.engine.clone(), port) {
            Ok(server) => {
                *handle = Some(server);
                if let Ok(mut engine) = self.engine.lock() {
                    engine.set_mcp_status(true, port, "运行中".to_string());
                }
                self.toast = Some((
                    format!("MCP 已监听 127.0.0.1:{port}"),
                    std::time::Instant::now(),
                ));
            }
            Err(error) => {
                if let Ok(mut engine) = self.engine.lock() {
                    engine.set_mcp_status(false, port, error.to_string());
                }
                self.toast = Some((format!("MCP 启动失败：{error}"), std::time::Instant::now()));
            }
        }
    }

    fn stop_mcp(&mut self) {
        if let Ok(mut handle) = self.mcp.lock() {
            if let Some(server) = handle.as_mut() {
                server.stop();
            }
            *handle = None;
        }
        if let Ok(mut engine) = self.engine.lock() {
            let port = engine.state.mcp.port;
            engine.set_mcp_status(false, port, "已停止".to_string());
        }
    }

    fn open_new_dialog(&mut self, cx: &mut Context<Self>) {
        if self
            .snapshot
            .runtimes
            .iter()
            .all(|runtime| !runtime.is_executable())
        {
            self.toast = Some((
                "没有可用浏览器，请先安装 Chrome/Chromium 或在设置中添加路径".into(),
                std::time::Instant::now(),
            ));
            cx.notify();
            return;
        }
        let runtime = self
            .snapshot
            .runtimes
            .iter()
            .filter(|runtime| runtime.is_executable())
            .position(|runtime| Some(runtime.id) == self.snapshot.settings.default_runtime_id)
            .unwrap_or(0);
        self.dialog = Some(NewDialog {
            step: 0,
            url: if self.snapshot.settings.home_url.trim().is_empty() {
                "chrome://newtab".into()
            } else {
                self.snapshot.settings.home_url.clone()
            },
            port: self.snapshot.settings.debug_port.max(1024).to_string(),
            flags: self.snapshot.settings.additional_flags.clone(),
            runtime,
            proxy: if self.snapshot.settings.proxy_server.trim().is_empty() {
                0
            } else {
                1
            },
            isolated: false,
            plugin_ids: Vec::new(),
            webrtc: self.snapshot.settings.restrict_webrtc,
            ignore_certificate_errors: self.snapshot.settings.ignore_certificate_errors,
            disable_notifications: self.snapshot.settings.disable_notifications,
            use_test_type: self.snapshot.settings.use_test_type,
        });
        self.focus = None;
        cx.notify();
    }

    fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.page = Page::Settings;
        self.settings = SettingsForm {
            runtime_path: String::new(),
            proxy_server: self.snapshot.settings.proxy_server.clone(),
            proxy_remark: String::new(),
            proxy_user: self.snapshot.settings.proxy_username.clone(),
            proxy_pass: self.snapshot.settings.proxy_password.clone(),
            mcp_port: self.snapshot.mcp.port.to_string(),
            home_url: self.snapshot.settings.home_url.clone(),
            debug_port: self.snapshot.settings.debug_port.to_string(),
            flags: self.snapshot.settings.additional_flags.clone(),
            webrtc: self.snapshot.settings.restrict_webrtc,
            ignore_certificate_errors: self.snapshot.settings.ignore_certificate_errors,
            disable_notifications: self.snapshot.settings.disable_notifications,
            use_test_type: self.snapshot.settings.use_test_type,
            colorize: self.snapshot.settings.colorize_browser_instances,
            auto_yakit: false,
            plugin_path: String::new(),
        };
        self.focus = None;
        cx.notify();
    }

    fn spawn_task<F>(&self, task: F)
    where
        F: FnOnce(&mut Engine) -> Result<String, String> + Send + 'static,
    {
        let engine = self.engine.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = match engine.lock() {
                Ok(mut engine) => task(&mut engine),
                Err(_) => Err("状态锁失败".into()),
            };
            match result {
                Ok(message) => {
                    let _ = tx.send(UiEvent::Toast(message));
                }
                Err(error) => {
                    let _ = tx.send(UiEvent::Toast(error));
                }
            }
            let _ = tx.send(UiEvent::Refresh);
        });
    }

    fn on_action(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            Action::OpenPage(page) => {
                self.page = page;
                self.dialog = None;
                self.theme_menu = false;
                if page == Page::Settings {
                    self.open_settings(cx);
                }
                self.focus = None;
                cx.notify();
            }
            Action::NewDialog => self.open_new_dialog(cx),
            Action::CloseOverlay => {
                self.dialog = None;
                self.theme_menu = false;
                self.focus = None;
                cx.notify();
            }
            Action::ToggleThemeMenu => {
                self.theme_menu = !self.theme_menu;
                cx.notify();
            }
            Action::SelectTheme(index) => {
                self.theme_mode = ThemeMode::from_index(index);
                self.theme_menu = false;
                cx.notify();
            }
            Action::Quit => {
                self.shutdown();
                cx.quit();
            }
            Action::QuickLaunch(use_proxy) => self.quick_launch(use_proxy, cx),
            Action::CycleQuickRuntime => {
                let runtimes: Vec<BrowserRuntime> = self
                    .snapshot
                    .runtimes
                    .iter()
                    .filter(|runtime| runtime.is_executable())
                    .cloned()
                    .collect();
                if runtimes.len() > 1 {
                    let current = self
                        .snapshot
                        .settings
                        .default_runtime_id
                        .and_then(|id| runtimes.iter().position(|runtime| runtime.id == id))
                        .unwrap_or(0);
                    let next = runtimes[(current + 1) % runtimes.len()].id;
                    self.spawn_task(move |engine| {
                        engine
                            .select_default_runtime(next)
                            .map_err(|error| error.to_string())?;
                        Ok("已切换浏览器运行时".into())
                    });
                }
            }
            Action::WizardNext => self.wizard_next(cx),
            Action::WizardPrev => {
                if let Some(dialog) = self.dialog.as_mut() {
                    dialog.step = dialog.step.saturating_sub(1);
                }
                self.focus = if self.dialog.as_ref().is_some_and(|dialog| dialog.step == 1) {
                    Some(Field::DialogUrl)
                } else {
                    None
                };
                cx.notify();
            }
            Action::Stop(id) => self.spawn_task(move |engine| {
                engine.stop(id).map_err(|error| error.to_string())?;
                Ok("实例已停止".into())
            }),
            Action::Focus(id) => self.spawn_task(move |engine| {
                engine
                    .focus(id)
                    .map(|_| "已切换到浏览器窗口".into())
                    .map_err(|error| error.to_string())
            }),
            Action::Capture(id) => self.spawn_task(move |engine| {
                let path = engine.capture(id).map_err(|error| error.to_string())?;
                Ok(format!("截图已保存：{}", path.display()))
            }),
            Action::OpenInstanceDir(id) => {
                let path = self
                    .snapshot
                    .instances
                    .iter()
                    .find(|instance| instance.id == id)
                    .map(|instance| instance.profile_path.clone());
                if let Some(path) = path {
                    let _ = std::process::Command::new("xdg-open").arg(path).spawn();
                }
            }
            Action::Restore(id) => self.spawn_task(move |engine| {
                let settings = engine
                    .instance(id)
                    .map(|instance| instance.settings.clone())
                    .ok_or_else(|| "历史实例不存在".to_string())?;
                let record = engine
                    .launch(LaunchMode::Quick, &settings, Some(id))
                    .map_err(|error| error.to_string())?;
                engine
                    .finish_launch(record.id)
                    .map_err(|error| error.to_string())?;
                Ok("实例已恢复".into())
            }),
            Action::DeleteInstance(id) => self.spawn_task(move |engine| {
                engine
                    .remove_history(id)
                    .map_err(|error| error.to_string())?;
                Ok("历史记录已删除".into())
            }),
            Action::ClearHistory => self.spawn_task(move |engine| {
                engine
                    .remove_all_history()
                    .map_err(|error| error.to_string())?;
                Ok("历史记录已清空".into())
            }),
            Action::SelectInstance(id) => {
                self.selected_instance = Some(id);
                cx.notify();
            }
            Action::ToggleAutostart => {
                let enabled = !self.snapshot.autostart;
                match autostart::set_enabled(enabled) {
                    Ok(()) => {
                        self.toast = Some((
                            if enabled {
                                "已开启开机启动"
                            } else {
                                "已关闭开机启动"
                            }
                            .into(),
                            std::time::Instant::now(),
                        ));
                    }
                    Err(error) => {
                        self.toast = Some((
                            format!("开机启动设置失败：{error}"),
                            std::time::Instant::now(),
                        ));
                    }
                }
                self.refresh();
                cx.notify();
            }
            Action::ToggleComputerUse => {
                let enabled = !self.snapshot.computer_use.enabled;
                if let Ok(mut engine) = self.engine.lock() {
                    engine.state.computer_use.enabled = enabled;
                    if enabled && engine.state.computer_use.input_backend.is_none() {
                        engine.state.computer_use = ComputerUseSettings {
                            enabled: true,
                            input_backend: std::env::var("YTRAY_INPUT_BACKEND").ok(),
                            screen_backend: std::env::var("YTRAY_SCREEN_BACKEND").ok(),
                        };
                    }
                    engine.desktop = None;
                    let _ = engine.save();
                }
                self.toast = Some((
                    if enabled {
                        "已开启电脑操作（MCP 桌面工具）"
                    } else {
                        "已关闭电脑操作"
                    }
                    .into(),
                    std::time::Instant::now(),
                ));
                self.refresh();
                cx.notify();
            }
            Action::ToggleMcp => {
                let enabled = !self.snapshot.mcp.enabled;
                let port = self
                    .settings
                    .mcp_port
                    .parse::<u16>()
                    .unwrap_or(self.snapshot.mcp.port);
                if let Ok(mut engine) = self.engine.lock() {
                    engine.state.mcp.enabled = enabled;
                    if enabled {
                        engine.state.mcp.port = port;
                    }
                    let _ = engine.save();
                }
                if enabled {
                    self.start_mcp(port);
                } else {
                    self.stop_mcp();
                }
                self.refresh();
                cx.notify();
            }
            Action::SelectQuickProxy(use_proxy) => {
                self.quick_use_proxy = use_proxy;
                cx.notify();
            }
            Action::SelectInstanceFilter(filter) => {
                self.instance_filter = filter;
                cx.notify();
            }
            Action::TogglePlugin(id) => self.spawn_task(move |engine| {
                let enabled = engine
                    .plugins()
                    .iter()
                    .find(|plugin| plugin.id == id)
                    .map(|plugin| !plugin.enabled)
                    .ok_or_else(|| "插件不存在".to_string())?;
                engine
                    .set_plugin_enabled(id, enabled)
                    .map_err(|error| error.to_string())?;
                Ok(if enabled {
                    "插件已启用"
                } else {
                    "插件已停用"
                }
                .into())
            }),
            Action::RemovePlugin(id) => self.spawn_task(move |engine| {
                engine
                    .remove_plugin(id)
                    .map_err(|error| error.to_string())?;
                Ok("插件已移除".into())
            }),
            Action::AddPlugin => {
                let path = self.settings.plugin_path.trim().to_string();
                if path.is_empty() {
                    self.toast = Some((
                        "请输入已解压扩展目录的路径".into(),
                        std::time::Instant::now(),
                    ));
                    cx.notify();
                    return;
                }
                self.spawn_task(move |engine| {
                    let plugin = engine
                        .install_plugin(std::path::Path::new(&path))
                        .map_err(|error| error.to_string())?;
                    Ok(format!("已添加插件 {}", plugin.name))
                });
            }
            Action::ToggleIsolated => {
                if let Some(dialog) = self.dialog.as_mut() {
                    dialog.isolated = !dialog.isolated;
                    cx.notify();
                }
            }
            Action::ToggleDialogOption(index) => {
                if let Some(dialog) = self.dialog.as_mut() {
                    match index {
                        0 => dialog.webrtc = !dialog.webrtc,
                        1 => dialog.ignore_certificate_errors = !dialog.ignore_certificate_errors,
                        2 => dialog.disable_notifications = !dialog.disable_notifications,
                        _ => dialog.use_test_type = !dialog.use_test_type,
                    }
                    cx.notify();
                }
            }
            Action::ToggleDialogPlugin(id) => {
                if let Some(dialog) = self.dialog.as_mut() {
                    if let Some(index) = dialog
                        .plugin_ids
                        .iter()
                        .position(|candidate| *candidate == id)
                    {
                        dialog.plugin_ids.remove(index);
                    } else {
                        dialog.plugin_ids.push(id);
                    }
                    cx.notify();
                }
            }
            Action::SelectDialogRuntime(index) => {
                if let Some(dialog) = self.dialog.as_mut() {
                    dialog.runtime = index;
                    cx.notify();
                }
            }
            Action::SelectDialogProxy(index) => {
                if let Some(dialog) = self.dialog.as_mut() {
                    dialog.proxy = index;
                    cx.notify();
                }
            }
            Action::SelectInput(index) => {
                self.input_choice = index;
                self.save_computer_use();
                cx.notify();
            }
            Action::SelectScreen(index) => {
                self.screen_choice = index;
                self.save_computer_use();
                cx.notify();
            }
            Action::SelectRuntime(id) => self.spawn_task(move |engine| {
                engine
                    .select_default_runtime(id)
                    .map_err(|error| error.to_string())?;
                Ok("已设置默认浏览器".into())
            }),
            Action::AddRuntime => {
                let path = self.settings.runtime_path.trim().to_string();
                if path.is_empty() {
                    self.toast = Some((
                        "请输入浏览器可执行文件路径".into(),
                        std::time::Instant::now(),
                    ));
                    cx.notify();
                    return;
                }
                self.spawn_task(move |engine| {
                    match engine.add_local_runtime(std::path::Path::new(&path)) {
                        Some(runtime) => Ok(format!("已添加 {}", runtime.display_title())),
                        None => Err(format!("不是可执行的浏览器：{path}")),
                    }
                });
            }
            Action::ScanRuntimes => self.spawn_task(|engine| {
                engine.refresh_system_runtimes();
                engine.save().map_err(|error| error.to_string())?;
                Ok(format!(
                    "已重新扫描，发现 {} 个浏览器",
                    engine.runtimes().len()
                ))
            }),
            Action::RemoveRuntime(id) => self.spawn_task(move |engine| {
                engine
                    .remove_runtime(id)
                    .map_err(|error| error.to_string())?;
                Ok("已移除浏览器运行时".into())
            }),
            Action::SaveProxy => {
                let form = self.settings.clone();
                self.spawn_task(move |engine| {
                    let preset = ProxyPreset::new(
                        form.proxy_server.trim(),
                        form.proxy_remark.trim(),
                        form.proxy_user.trim(),
                        form.proxy_pass,
                    );
                    engine
                        .save_proxy_preset(preset)
                        .map_err(|error| error.to_string())?;
                    Ok("代理预设已保存".into())
                });
            }
            Action::ApplyPreset(id) => {
                let preset = self
                    .snapshot
                    .presets
                    .iter()
                    .find(|preset| preset.id == id)
                    .cloned();
                if let Some(preset) = preset {
                    self.settings.proxy_server = preset.server.clone();
                    self.settings.proxy_user = preset.username.clone();
                    self.settings.proxy_pass = preset.password.clone();
                    self.spawn_task(move |engine| {
                        engine
                            .apply_proxy_preset(&preset)
                            .map_err(|error| error.to_string())?;
                        Ok("已切换当前代理".into())
                    });
                }
            }
            Action::DeletePreset(id) => self.spawn_task(move |engine| {
                engine.state.proxy_presets.retain(|preset| preset.id != id);
                engine.save().map_err(|error| error.to_string())?;
                Ok("代理预设已删除".into())
            }),
            Action::SaveSettings => self.save_settings(cx),
            Action::ResetSettings => {
                if let Ok(mut engine) = self.engine.lock() {
                    let runtime = engine.state.settings.default_runtime_id;
                    engine.state.settings = LaunchSettings::default();
                    engine.state.settings.default_runtime_id = runtime;
                    let _ = engine.save();
                }
                self.open_settings(cx);
                self.toast = Some(("已重置为默认设置".into(), std::time::Instant::now()));
                cx.notify();
            }
            Action::ToggleWebRtc => {
                self.settings.webrtc = !self.settings.webrtc;
                cx.notify();
            }
            Action::ToggleCertificate => {
                self.settings.ignore_certificate_errors = !self.settings.ignore_certificate_errors;
                cx.notify();
            }
            Action::ToggleNotifications => {
                self.settings.disable_notifications = !self.settings.disable_notifications;
                cx.notify();
            }
            Action::ToggleTestType => {
                self.settings.use_test_type = !self.settings.use_test_type;
                cx.notify();
            }
            Action::ToggleColorize => {
                self.settings.colorize = !self.settings.colorize;
                cx.notify();
            }
            Action::ToggleAutoYakit => {
                self.settings.auto_yakit = !self.settings.auto_yakit;
                cx.notify();
            }
            Action::SelectSearch => {
                self.focus = Some(Field::Search);
                window.focus(&self.focus_handle);
                cx.notify();
            }
            Action::RestartMcp => {
                let port = self
                    .settings
                    .mcp_port
                    .parse::<u16>()
                    .unwrap_or(self.snapshot.mcp.port);
                if let Ok(mut engine) = self.engine.lock() {
                    engine.state.mcp.port = port;
                    engine.state.mcp.enabled = true;
                    let _ = engine.save();
                }
                self.start_mcp(port);
                self.refresh();
                cx.notify();
            }
            Action::OpenDataDir => {
                let _ = std::process::Command::new("xdg-open")
                    .arg(&self.data_dir)
                    .spawn();
            }
            Action::CopyMcpConfig => {
                let url = format!("http://127.0.0.1:{}/mcp", self.snapshot.mcp.port);
                let config = format!(
                    "{{\n  \"mcpServers\": {{\n    \"ytray\": {{\n      \"type\": \"http\",\n      \"url\": \"{url}\"\n    }}\n  }}\n}}"
                );
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(config));
                self.toast = Some(("MCP 配置已复制".into(), std::time::Instant::now()));
                cx.notify();
            }
        }
        if !matches!(
            action,
            Action::NewDialog
                | Action::OpenPage(_)
                | Action::SelectSearch
                | Action::ToggleThemeMenu
        ) {
            window.focus(&self.focus_handle);
        }
    }

    fn check_update(&self) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let message = match crate::update::check(crate::VERSION) {
                Ok(check) if check.available => {
                    format!("发现新版本 v{}（当前 v{}）", check.latest, check.current)
                }
                Ok(check) => format!("YTray v{} 已是最新版本", check.current),
                Err(error) => format!("检查更新失败：{error}"),
            };
            let _ = tx.send(UiEvent::Toast(message));
        });
    }

    fn quick_launch(&mut self, use_proxy: bool, cx: &mut Context<Self>) {
        if use_proxy && self.snapshot.settings.proxy_server.trim().is_empty() {
            self.toast = Some((
                "尚未配置 HTTP 代理，请先在「网络与代理」页保存".into(),
                std::time::Instant::now(),
            ));
            cx.notify();
            return;
        }
        let url = self.quick_url.trim().to_string();
        self.spawn_task(move |engine| {
            let mut settings = engine.quick_settings(use_proxy);
            if !url.is_empty() {
                settings.home_url = url;
            }
            settings.debug_port = engine.next_debug_port();
            let record = engine
                .launch(LaunchMode::Quick, &settings, None)
                .map_err(|error| error.to_string())?;
            engine
                .finish_launch(record.id)
                .map_err(|error| error.to_string())?;
            Ok(format!("实例 {} 已启动", record.dock_badge))
        });
        cx.notify();
    }

    fn wizard_next(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.dialog.as_ref() else {
            return;
        };
        if dialog.step >= 3 {
            self.create_instance(cx);
            return;
        }
        if dialog.step == 1 {
            let Ok(port) = dialog.port.trim().parse::<u16>() else {
                self.toast = Some((
                    "调试端口必须是 1024-65535 的数字".into(),
                    std::time::Instant::now(),
                ));
                cx.notify();
                return;
            };
            if port < 1024 {
                self.toast = Some((
                    "调试端口必须大于等于 1024".into(),
                    std::time::Instant::now(),
                ));
                cx.notify();
                return;
            }
            if !crate::mcp::is_allowed_start_url(dialog.url.trim()) {
                self.toast = Some((
                    "URL 必须以 http、https、chrome 或 about 开头".into(),
                    std::time::Instant::now(),
                ));
                cx.notify();
                return;
            }
        }
        if let Some(dialog) = self.dialog.as_mut() {
            dialog.step += 1;
        }
        self.focus = None;
        cx.notify();
    }

    fn save_settings(&mut self, cx: &mut Context<Self>) {
        let Ok(port) = self.settings.debug_port.trim().parse::<u16>() else {
            self.toast = Some((
                "基准调试端口必须是 1024-65535 的数字".into(),
                std::time::Instant::now(),
            ));
            cx.notify();
            return;
        };
        if port < 1024 {
            self.toast = Some((
                "基准调试端口必须大于等于 1024".into(),
                std::time::Instant::now(),
            ));
            cx.notify();
            return;
        }
        if !crate::mcp::is_allowed_start_url(self.settings.home_url.trim()) {
            self.toast = Some((
                "默认起始地址必须以 http、https、chrome 或 about 开头".into(),
                std::time::Instant::now(),
            ));
            cx.notify();
            return;
        }
        let form = self.settings.clone();
        self.spawn_task(move |engine| {
            engine.state.settings.home_url = form.home_url.trim().to_string();
            engine.state.settings.debug_port = port;
            engine.state.settings.additional_flags = form.flags;
            engine.state.settings.restrict_webrtc = form.webrtc;
            engine.state.settings.ignore_certificate_errors = form.ignore_certificate_errors;
            engine.state.settings.disable_notifications = form.disable_notifications;
            engine.state.settings.use_test_type = form.use_test_type;
            engine.state.settings.colorize_browser_instances = form.colorize;
            engine.state.settings.configuration_version = engine
                .state
                .settings
                .configuration_version
                .saturating_add(1);
            engine.save().map_err(|error| error.to_string())?;
            Ok("设置已保存".into())
        });
        cx.notify();
    }

    fn save_computer_use(&mut self) {
        let input = match self.input_choice {
            1 => Some("x11".to_string()),
            2 => Some("uinput".to_string()),
            3 => Some("ydotool".to_string()),
            _ => None,
        };
        let screen = match self.screen_choice {
            1 => Some("portal".to_string()),
            2 => Some("x11".to_string()),
            _ => None,
        };
        if let Ok(mut engine) = self.engine.lock() {
            engine.state.computer_use.input_backend = input;
            engine.state.computer_use.screen_backend = screen;
            engine.desktop = None;
            let _ = engine.save();
        }
        self.refresh();
    }

    fn stop_all(&mut self) {
        self.spawn_task(|engine| {
            let count = engine.stop_all().map_err(|error| error.to_string())?;
            Ok(format!("已停止 {count} 个实例"))
        });
    }

    fn create_instance(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.dialog.clone() else {
            return;
        };
        let Ok(port) = dialog.port.trim().parse::<u16>() else {
            self.toast = Some((
                "调试端口必须是 1024-65535 的数字".into(),
                std::time::Instant::now(),
            ));
            cx.notify();
            return;
        };
        if port < 1024 {
            self.toast = Some((
                "调试端口必须大于等于 1024".into(),
                std::time::Instant::now(),
            ));
            cx.notify();
            return;
        }
        if !crate::mcp::is_allowed_start_url(dialog.url.trim()) {
            self.toast = Some((
                "URL 必须以 http、https、chrome 或 about 开头".into(),
                std::time::Instant::now(),
            ));
            cx.notify();
            return;
        }
        let runtimes: Vec<BrowserRuntime> = self
            .snapshot
            .runtimes
            .iter()
            .filter(|runtime| runtime.is_executable())
            .cloned()
            .collect();
        let Some(runtime) = runtimes.get(dialog.runtime) else {
            self.toast = Some(("请选择浏览器运行时".into(), std::time::Instant::now()));
            cx.notify();
            return;
        };
        let mut settings = self.snapshot.settings.clone();
        settings.default_runtime_id = Some(runtime.id);
        settings.home_url = dialog.url.trim().to_string();
        settings.debug_port = port;
        settings.additional_flags = dialog.flags.clone();
        settings.plugin_ids = dialog.plugin_ids.clone();
        settings.restrict_webrtc = dialog.webrtc;
        settings.ignore_certificate_errors = dialog.ignore_certificate_errors;
        settings.disable_notifications = dialog.disable_notifications;
        settings.use_test_type = dialog.use_test_type;
        match dialog.proxy {
            0 => {
                settings.proxy_server.clear();
                settings.proxy_username.clear();
                settings.proxy_password.clear();
            }
            1 => {}
            index => {
                if let Some(preset) = self.snapshot.presets.get(index.saturating_sub(2)) {
                    settings.proxy_server = preset.server.clone();
                    settings.proxy_username = preset.username.clone();
                    settings.proxy_password = preset.password.clone();
                }
            }
        }
        let mode = if dialog.isolated {
            LaunchMode::Isolated
        } else {
            LaunchMode::Custom
        };
        self.dialog = None;
        self.focus = None;
        self.spawn_task(move |engine| {
            let record = engine
                .launch(mode, &settings, None)
                .map_err(|error| error.to_string())?;
            engine
                .finish_launch(record.id)
                .map_err(|error| error.to_string())?;
            Ok(format!("实例 {} 已启动", record.dock_badge))
        });
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if key == "escape" {
            if self.theme_menu {
                self.theme_menu = false;
                cx.notify();
                return;
            }
            if let Some(dialog) = self.dialog.as_mut() {
                if dialog.step > 0 {
                    dialog.step -= 1;
                } else {
                    self.dialog = None;
                }
                self.focus = None;
                cx.notify();
                return;
            }
            self.focus = None;
            cx.notify();
            return;
        }
        let Some(field) = self.focus else {
            return;
        };
        let control = event.keystroke.modifiers.control || event.keystroke.modifiers.platform;
        if control && key == "a" {
            if let Some(target) = self.field_mut(field) {
                target.clear();
            }
            cx.notify();
            return;
        }
        if control && key == "v" {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                if let Some(target) = self.field_mut(field) {
                    target.push_str(text.trim_end_matches(['\r', '\n']));
                }
                cx.notify();
            }
            return;
        }
        if control {
            return;
        }
        if key == "backspace" {
            if let Some(target) = self.field_mut(field) {
                target.pop();
            }
            cx.notify();
            return;
        }
        if key == "delete" {
            if let Some(target) = self.field_mut(field) {
                target.clear();
            }
            cx.notify();
            return;
        }
        if key == "tab" {
            let fields = self.visible_fields();
            if !fields.is_empty() {
                let index = fields
                    .iter()
                    .position(|candidate| *candidate == field)
                    .unwrap_or(0);
                self.focus = Some(fields[(index + 1) % fields.len()]);
            }
            cx.notify();
            window.focus(&self.focus_handle);
            return;
        }
        if key == "enter" {
            if self.dialog.is_some() {
                self.wizard_next(cx);
            }
            return;
        }
        if let Some(text) = event.keystroke.key_char.as_ref() {
            if !text.chars().any(char::is_control) {
                if let Some(target) = self.field_mut(field) {
                    target.push_str(text);
                }
                cx.notify();
            }
        }
    }

    fn visible_fields(&self) -> Vec<Field> {
        if let Some(dialog) = self.dialog.as_ref() {
            return if dialog.step == 1 {
                vec![Field::DialogUrl, Field::DialogPort, Field::DialogFlags]
            } else {
                Vec::new()
            };
        }
        if self.page == Page::Overview {
            return vec![Field::QuickUrl];
        }
        match self.page {
            Page::Settings => vec![
                Field::SettingsHomeUrl,
                Field::SettingsPort,
                Field::SettingsFlags,
            ],
            Page::Runtimes => vec![Field::RuntimePath],
            Page::Network => vec![
                Field::ProxyServer,
                Field::ProxyRemark,
                Field::ProxyUser,
                Field::ProxyPass,
            ],
            Page::Mcp => vec![Field::McpPort],
            _ => Vec::new(),
        }
    }

    fn field_mut(&mut self, field: Field) -> Option<&mut String> {
        match field {
            Field::QuickUrl => Some(&mut self.quick_url),
            Field::DialogUrl => self.dialog.as_mut().map(|dialog| &mut dialog.url),
            Field::DialogPort => self.dialog.as_mut().map(|dialog| &mut dialog.port),
            Field::DialogFlags => self.dialog.as_mut().map(|dialog| &mut dialog.flags),
            Field::SettingsHomeUrl => Some(&mut self.settings.home_url),
            Field::SettingsPort => Some(&mut self.settings.debug_port),
            Field::SettingsFlags => Some(&mut self.settings.flags),
            Field::RuntimePath => Some(&mut self.settings.runtime_path),
            Field::ProxyServer => Some(&mut self.settings.proxy_server),
            Field::ProxyRemark => Some(&mut self.settings.proxy_remark),
            Field::ProxyUser => Some(&mut self.settings.proxy_user),
            Field::ProxyPass => Some(&mut self.settings.proxy_pass),
            Field::McpPort => Some(&mut self.settings.mcp_port),
            Field::Search => Some(&mut self.search),
        }
    }
}

pub fn run(engine: Arc<Mutex<Engine>>, data_dir: PathBuf, hidden: bool) -> Result<(), String> {
    let mcp: Arc<Mutex<Option<McpServer>>> = Arc::new(Mutex::new(None));
    let (tx, rx) = mpsc::channel();
    Application::new().run(move |cx: &mut App| {
        if let Ok(mut engine) = engine.lock() {
            paths::ensure_data_dirs().ok();
            engine.normalize_defaults();
        }
        let quit_engine = engine.clone();
        let quit_mcp = mcp.clone();
        cx.on_app_quit(move |_| {
            if let Ok(mut handle) = quit_mcp.lock() {
                if let Some(server) = handle.as_mut() {
                    server.stop();
                }
            }
            if let Ok(mut engine) = quit_engine.lock() {
                let _ = engine.stop_all();
            }
            async {}
        })
        .detach();
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(1280.0), px(804.0)), cx);
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some(SharedString::from("YTray")),
                    appears_transparent: false,
                    traffic_light_position: None,
                }),
                app_id: Some(crate::APP_ID.to_string()),
                window_min_size: Some(size(px(1060.0), px(680.0))),
                window_decorations: Some(WindowDecorations::Client),
                show: true,
                focus: !hidden,
                ..Default::default()
            },
            move |window, cx| {
                window.on_window_should_close(cx, |_, cx| {
                    cx.quit();
                    true
                });
                let console = cx.new(|cx| {
                    Console::new(
                        engine.clone(),
                        data_dir.clone(),
                        mcp.clone(),
                        tx.clone(),
                        rx,
                        cx,
                    )
                });
                let handle = console.read(cx).focus_handle.clone();
                window.focus(&handle);
                console
            },
        );
        if opened.is_err() {
            eprintln!("无法创建窗口");
            cx.quit();
            return;
        }
        if !hidden {
            cx.activate(true);
        }
    });
    Ok(())
}
