use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;
use ytray_core::engine::Engine;
use ytray_core::mcp::McpServer;
use ytray_core::models::{BrowserInstance, InstanceStatus, LaunchMode, LaunchSettings};

mod tray;

#[derive(Clone)]
struct Signals {
    refresh: Sender<()>,
    toast: Sender<String>,
}

pub(crate) struct Ui {
    engine: Arc<Mutex<Engine>>,
    window: adw::ApplicationWindow,
    overlay: adw::ToastOverlay,
    list: gtk::ListBox,
    data_dir: PathBuf,
    signals: Signals,
    mcp: Arc<Mutex<Option<McpServer>>>,
}

pub fn run(engine: Arc<Mutex<Engine>>, data_dir: PathBuf, hidden: bool) -> Result<(), String> {
    let application = adw::Application::builder()
        .application_id(ytray_core::APP_ID)
        .build();
    let app = application.clone();
    let engine_for_activate = engine.clone();
    let mcp: Arc<Mutex<Option<McpServer>>> = Arc::new(Mutex::new(None));
    let mcp_for_activate = mcp.clone();
    let data_dir_for_activate = data_dir.clone();

    application.connect_activate(move |application| {
        if let Some(window) = application.active_window() {
            window.present();
            return;
        }
        build_ui(
            application,
            engine_for_activate.clone(),
            data_dir_for_activate.clone(),
            mcp_for_activate.clone(),
            hidden,
        );
    });

    application.run_with_args::<&str>(&[]);
    let _ = app;
    if let Ok(mut handle) = mcp.lock() {
        if let Some(server) = handle.as_mut() {
            server.stop();
        }
    }
    Ok(())
}

fn build_ui(
    application: &adw::Application,
    engine: Arc<Mutex<Engine>>,
    data_dir: PathBuf,
    mcp: Arc<Mutex<Option<McpServer>>>,
    hidden: bool,
) {
    // Resolve the window icon from the installed hicolor theme entry. In a
    // source checkout the theme lookup simply fails and GTK uses its default.
    gtk::Window::set_default_icon_name(ytray_core::APP_ID);

    let (refresh_tx, refresh_rx) = mpsc::channel();
    let (toast_tx, toast_rx) = mpsc::channel();
    let signals = Signals {
        refresh: refresh_tx,
        toast: toast_tx,
    };

    let window = adw::ApplicationWindow::builder()
        .application(application)
        .title("YTray")
        .default_width(980)
        .default_height(680)
        .build();
    let header = adw::HeaderBar::new();
    let title = gtk::Label::new(Some("YTray"));
    title.add_css_class("title");
    header.set_title_widget(Some(&title));

    let new_button = gtk::Button::with_label("新建实例");
    new_button.add_css_class("suggested-action");
    header.pack_start(&new_button);

    let settings_button = gtk::Button::from_icon_name("emblem-system-symbolic");
    settings_button.set_tooltip_text(Some("设置"));
    header.pack_end(&settings_button);

    let quit_button = gtk::Button::from_icon_name("application-exit-symbolic");
    quit_button.set_tooltip_text(Some("退出 YTray"));
    header.pack_end(&quit_button);

    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::None);
    list.add_css_class("boxed-list");
    list.set_margin_top(12);
    list.set_margin_bottom(12);
    list.set_margin_start(12);
    list.set_margin_end(12);

    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&list)
        .build();

    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.append(&scroller);

    let overlay = adw::ToastOverlay::new();
    overlay.set_child(Some(&content));

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&overlay));
    window.set_content(Some(&toolbar));

    let ui = Rc::new(Ui {
        engine: engine.clone(),
        window: window.clone(),
        overlay: overlay.clone(),
        list: list.clone(),
        data_dir,
        signals: signals.clone(),
        mcp: mcp.clone(),
    });

    {
        let ui = ui.clone();
        new_button.connect_clicked(move |_| {
            show_new_instance_dialog(&ui);
        });
    }
    {
        let ui = ui.clone();
        settings_button.connect_clicked(move |_| {
            show_settings_dialog(&ui);
        });
    }
    {
        let ui = ui.clone();
        let keep_alive = tray_available();
        window.connect_close_request(move |_| {
            if keep_alive {
                // Keep browsers and the MCP service alive while a tray host can
                // reopen the window. The tray menu and the quit button exit.
                ui.window.set_visible(false);
                gtk::glib::Propagation::Stop
            } else {
                gtk::glib::Propagation::Proceed
            }
        });
    }
    {
        let ui = ui.clone();
        quit_button.connect_clicked(move |_| {
            handle_tray_action(&ui, TrayAction::Quit);
        });
    }

    start_mcp_if_enabled(&ui);
    refresh(&ui);
    start_background_refresh(engine.clone(), signals.clone());

    let rx = Rc::new(RefCell::new((refresh_rx, toast_rx)));
    {
        let ui = ui.clone();
        gtk::glib::timeout_add_local(Duration::from_millis(400), move || {
            let (refresh_rx, toast_rx) = &*rx.borrow();
            let mut changed = false;
            while refresh_rx.try_recv().is_ok() {
                changed = true;
            }
            while let Ok(message) = toast_rx.try_recv() {
                ui.overlay.add_toast(adw::Toast::new(&message));
            }
            if changed {
                refresh(&ui);
            }
            gtk::glib::ControlFlow::Continue
        });
    }

    {
        let ui = ui.clone();
        tray::install(ui);
    }

    application.add_window(&window);
    if !hidden || !tray_available() {
        window.present();
    }
}

fn tray_available() -> bool {
    zbus_has_owner("org.kde.StatusNotifierWatcher")
}

fn zbus_has_owner(name: &str) -> bool {
    // The application links zbus through ytray-core; use a tiny helper there to
    // avoid duplicating D-Bus plumbing in the UI.
    ytray_core::desktop::session_bus_has_owner(name)
}

fn start_background_refresh(engine: Arc<Mutex<Engine>>, signals: Signals) {
    let tick_engine = engine.clone();
    std::thread::Builder::new()
        .name("ytray-tick".into())
        .spawn(move || loop {
            {
                if let Ok(mut engine) = tick_engine.lock() {
                    engine.tick();
                }
            }
            std::thread::sleep(Duration::from_secs(1));
        })
        .ok();
    std::thread::Builder::new()
        .name("ytray-thumbnails".into())
        .spawn(move || loop {
            std::thread::sleep(Duration::from_secs(12));
            {
                if let Ok(mut engine) = engine.lock() {
                    engine.tick_thumbnails();
                }
            }
            let _ = signals.refresh.send(());
        })
        .ok();
}

fn start_mcp_if_enabled(ui: &Rc<Ui>) {
    let (enabled, port) = {
        let engine = ui.engine.lock().unwrap();
        (engine.state.mcp.enabled, engine.state.mcp.port)
    };
    if !enabled {
        return;
    }
    start_mcp(ui, port);
}

fn start_mcp(ui: &Rc<Ui>, port: u16) {
    let mut handle = ui.mcp.lock().unwrap();
    if let Some(server) = handle.as_mut() {
        server.stop();
    }
    *handle = None;
    match McpServer::start(ui.engine.clone(), port) {
        Ok(server) => {
            *handle = Some(server);
            if let Ok(mut engine) = ui.engine.lock() {
                engine.set_mcp_status(true, port, format!("正在监听 127.0.0.1:{port}"));
            }
        }
        Err(error) => {
            if let Ok(mut engine) = ui.engine.lock() {
                engine.set_mcp_status(false, port, error.to_string());
            }
            ui.overlay
                .add_toast(adw::Toast::new(&format!("MCP 启动失败：{error}")));
        }
    }
}

fn stop_mcp(ui: &Rc<Ui>) {
    let mut handle = ui.mcp.lock().unwrap();
    if let Some(server) = handle.as_mut() {
        server.stop();
    }
    *handle = None;
    if let Ok(mut engine) = ui.engine.lock() {
        let port = engine.mcp.port;
        engine.set_mcp_status(false, port, "已关闭");
    }
}

#[derive(Clone)]
struct InstanceView {
    instance: BrowserInstance,
    proxy: String,
    thumbnail: Option<PathBuf>,
}

fn refresh(ui: &Rc<Ui>) {
    while let Some(child) = ui.list.first_child() {
        ui.list.remove(&child);
    }
    let (instances, mcp_status, desktop_enabled) = {
        let engine = match ui.engine.lock() {
            Ok(engine) => engine,
            Err(_) => return,
        };
        let instances: Vec<InstanceView> = engine
            .instances()
            .iter()
            .map(|instance| InstanceView {
                instance: instance.clone(),
                proxy: instance.settings.proxy_server.clone(),
                thumbnail: instance
                    .thumbnail_path
                    .clone()
                    .filter(|path| path.is_file()),
            })
            .collect();
        (
            instances,
            engine.mcp.clone(),
            engine.state.computer_use.enabled,
        )
    };

    if instances.is_empty() {
        let row = gtk::ListBoxRow::new();
        row.set_activatable(false);
        let status = adw::StatusPage::builder()
            .icon_name("web-browser-symbolic")
            .title("还没有浏览器实例")
            .description("点击“新建实例”启动一个隔离的 Chrome/Chromium；每个实例有独立 profile、代理与调试端口。")
            .build();
        row.set_child(Some(&status));
        ui.list.append(&row);
    } else {
        for view in instances {
            ui.list.append(&instance_row(ui, view));
        }
    }

    let status_row = gtk::ListBoxRow::new();
    status_row.set_activatable(false);
    let status_box = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    status_box.set_margin_top(8);
    status_box.set_margin_bottom(8);
    status_box.set_margin_start(12);
    status_box.set_margin_end(12);
    let mcp_label = gtk::Label::new(Some(&format!(
        "MCP：{} · {}",
        if mcp_status.running {
            "运行中"
        } else {
            "未运行"
        },
        mcp_status.message
    )));
    mcp_label.set_xalign(0.0);
    mcp_label.add_css_class("dim-label");
    let desktop_label = gtk::Label::new(Some(&format!(
        "电脑操作：{}",
        if desktop_enabled {
            "已启用"
        } else {
            "未启用"
        }
    )));
    desktop_label.add_css_class("dim-label");
    status_box.append(&mcp_label);
    status_box.append(&desktop_label);
    status_row.set_child(Some(&status_box));
    ui.list.append(&status_row);
}

fn instance_row(ui: &Rc<Ui>, view: InstanceView) -> gtk::ListBoxRow {
    let instance = view.instance;
    let row = gtk::ListBoxRow::new();
    row.set_activatable(false);
    let root = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    root.set_margin_top(10);
    root.set_margin_bottom(10);
    root.set_margin_start(12);
    root.set_margin_end(12);

    let thumbnail_slot = gtk::Box::new(gtk::Orientation::Vertical, 0);
    thumbnail_slot.set_size_request(112, 70);
    thumbnail_slot.set_valign(gtk::Align::Center);
    if let Some(texture) = view.thumbnail.as_ref().and_then(load_texture) {
        let picture = gtk::Picture::for_paintable(&texture);
        picture.set_size_request(112, 70);
        picture.set_content_fit(gtk::ContentFit::Contain);
        thumbnail_slot.append(&picture);
    } else {
        let icon = gtk::Image::from_icon_name("web-browser-symbolic");
        icon.set_pixel_size(42);
        thumbnail_slot.append(&icon);
    }
    root.append(&thumbnail_slot);

    let info = gtk::Box::new(gtk::Orientation::Vertical, 3);
    info.set_hexpand(true);
    let title = gtk::Label::new(None);
    title.set_markup(&format!(
        "<b>{}</b>  <span foreground=\"#7b7b7b\">{}</span>",
        gtk::glib::markup_escape_text(&instance.name),
        gtk::glib::markup_escape_text(&instance.dock_badge)
    ));
    title.set_xalign(0.0);
    info.append(&title);

    let page = instance
        .last_page_title
        .clone()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| instance.last_page_url.clone())
        .unwrap_or_else(|| instance.start_url.clone());
    let page_label = gtk::Label::new(Some(&page));
    page_label.set_xalign(0.0);
    page_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    page_label.add_css_class("dim-label");
    info.append(&page_label);

    let proxy = if view.proxy.trim().is_empty() {
        "直连".to_string()
    } else {
        view.proxy.clone()
    };
    let details = gtk::Label::new(Some(&format!(
        "{} · {} · PID {} · 调试端口 {} · {} · {}",
        instance.runtime_name,
        instance.runtime_version,
        instance.process_id,
        instance.debug_port,
        proxy,
        match instance.status {
            InstanceStatus::Running => "运行中",
            InstanceStatus::Stopped => "已停止",
        }
    )));
    details.set_xalign(0.0);
    details.add_css_class("dim-label");
    details.add_css_class("caption");
    info.append(&details);
    root.append(&info);

    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    actions.set_valign(gtk::Align::Center);
    let running = instance.status == InstanceStatus::Running;

    let capture_button = gtk::Button::with_label("截图");
    capture_button.set_sensitive(running);
    {
        let ui = ui.clone();
        let id = instance.id;
        capture_button.connect_clicked(move |_| {
            let signals = ui.signals.clone();
            let engine = ui.engine.clone();
            std::thread::spawn(move || {
                let result = engine
                    .lock()
                    .map_err(|_| "状态锁失败".to_string())
                    .and_then(|mut engine| {
                        engine
                            .capture(id)
                            .map(|path| path.display().to_string())
                            .map_err(|error| error.to_string())
                    });
                match result {
                    Ok(path) => {
                        let _ = signals.toast.send(format!("截图已保存：{path}"));
                    }
                    Err(error) => {
                        let _ = signals.toast.send(format!("截图失败：{error}"));
                    }
                }
                let _ = signals.refresh.send(());
            });
        });
    }
    actions.append(&capture_button);

    if running {
        let stop_button = gtk::Button::with_label("停止");
        stop_button.add_css_class("destructive-action");
        {
            let ui = ui.clone();
            let id = instance.id;
            stop_button.connect_clicked(move |_| {
                let signals = ui.signals.clone();
                let engine = ui.engine.clone();
                std::thread::spawn(move || {
                    let result = engine
                        .lock()
                        .map_err(|_| "状态锁失败".to_string())
                        .and_then(|mut engine| engine.stop(id).map_err(|error| error.to_string()));
                    if let Err(error) = result {
                        let _ = signals.toast.send(format!("停止失败：{error}"));
                    }
                    let _ = signals.refresh.send(());
                });
            });
        }
        actions.append(&stop_button);
    } else {
        let restore_button = gtk::Button::with_label("恢复");
        restore_button.add_css_class("suggested-action");
        {
            let ui = ui.clone();
            let instance = instance.clone();
            restore_button.connect_clicked(move |_| {
                let signals = ui.signals.clone();
                let engine = ui.engine.clone();
                let instance = instance.clone();
                std::thread::spawn(move || {
                    let result = (|| -> Result<(), String> {
                        let mut engine = engine.lock().map_err(|_| "状态锁失败".to_string())?;
                        let settings = instance.settings.clone();
                        let record = engine
                            .launch(LaunchMode::Quick, &settings, Some(instance.id))
                            .map_err(|error| error.to_string())?;
                        engine
                            .finish_launch(record.id)
                            .map_err(|error| error.to_string())
                    })();
                    if let Err(error) = result {
                        let _ = signals.toast.send(format!("恢复失败：{error}"));
                    }
                    let _ = signals.refresh.send(());
                });
            });
        }
        actions.append(&restore_button);

        let remove_button = gtk::Button::with_label("删除");
        {
            let ui = ui.clone();
            let id = instance.id;
            remove_button.connect_clicked(move |_| {
                let signals = ui.signals.clone();
                let engine = ui.engine.clone();
                std::thread::spawn(move || {
                    let result = engine
                        .lock()
                        .map_err(|_| "状态锁失败".to_string())
                        .and_then(|mut engine| {
                            engine.remove_history(id).map_err(|error| error.to_string())
                        });
                    if let Err(error) = result {
                        let _ = signals.toast.send(format!("删除失败：{error}"));
                    }
                    let _ = signals.refresh.send(());
                });
            });
        }
        actions.append(&remove_button);
    }

    let folder_button = gtk::Button::from_icon_name("folder-open-symbolic");
    folder_button.set_tooltip_text(Some("打开 profile 目录"));
    {
        let path = instance.profile_path.clone();
        folder_button.connect_clicked(move |_| {
            let _ = std::process::Command::new("xdg-open").arg(&path).spawn();
        });
    }
    actions.append(&folder_button);

    root.append(&actions);
    row.set_child(Some(&root));
    row
}

fn show_new_instance_dialog(ui: &Rc<Ui>) {
    let (runtimes, settings, presets) = {
        let engine = match ui.engine.lock() {
            Ok(engine) => engine,
            Err(_) => return,
        };
        (
            engine
                .runtimes()
                .iter()
                .filter(|runtime| runtime.is_executable())
                .map(|runtime| {
                    (
                        runtime.id,
                        format!("{} {}", runtime.display_title(), runtime.version_label()),
                    )
                })
                .collect::<Vec<_>>(),
            engine.state.settings.clone(),
            engine.state.proxy_presets.clone(),
        )
    };
    if runtimes.is_empty() {
        ui.overlay.add_toast(adw::Toast::new(
            "没有可用浏览器，请先安装 Chrome/Chromium 或在设置中添加路径",
        ));
        return;
    }

    let dialog = adw::Window::builder()
        .title("新建浏览器实例")
        .transient_for(&ui.window)
        .modal(true)
        .default_width(560)
        .default_height(620)
        .build();
    let header = adw::HeaderBar::new();
    let create_button = gtk::Button::with_label("创建");
    create_button.add_css_class("suggested-action");
    header.pack_end(&create_button);
    let cancel_button = gtk::Button::with_label("取消");
    header.pack_start(&cancel_button);

    let form = gtk::Box::new(gtk::Orientation::Vertical, 12);
    form.set_margin_top(18);
    form.set_margin_bottom(18);
    form.set_margin_start(18);
    form.set_margin_end(18);

    let url_entry = gtk::Entry::new();
    url_entry.set_text(if settings.home_url.trim().is_empty() {
        "about:blank"
    } else {
        &settings.home_url
    });
    form.append(&labeled("启动地址", &url_entry));

    let runtime_labels: Vec<&str> = runtimes.iter().map(|(_, label)| label.as_str()).collect();
    let runtime_dropdown = gtk::DropDown::from_strings(&runtime_labels);
    if let Some(index) = runtimes
        .iter()
        .position(|(id, _)| Some(*id) == settings.default_runtime_id)
    {
        runtime_dropdown.set_selected(index as u32);
    }
    form.append(&labeled("浏览器运行时", &runtime_dropdown));

    let mut proxy_labels: Vec<String> = vec!["不使用代理".into(), "当前代理设置".into()];
    for preset in &presets {
        let remark = if preset.remark.trim().is_empty() {
            preset.server.clone()
        } else {
            format!("{} · {}", preset.remark, preset.server)
        };
        proxy_labels.push(remark);
    }
    let proxy_refs: Vec<&str> = proxy_labels.iter().map(String::as_str).collect();
    let proxy_dropdown = gtk::DropDown::from_strings(&proxy_refs);
    form.append(&labeled("代理", &proxy_dropdown));

    let isolated = gtk::Switch::new();
    isolated.set_active(false);
    form.append(&labeled_switch(
        "隔离模式（不加载插件、不使用代理、不显示角标主题）",
        &isolated,
    ));

    let port_spin = gtk::SpinButton::with_range(1024.0, 65535.0, 1.0);
    port_spin.set_value(settings.debug_port as f64);
    form.append(&labeled("调试端口起始值", &port_spin));

    let flags_entry = gtk::Entry::new();
    flags_entry.set_placeholder_text(Some("每行一个 --flag，不能覆盖隔离与代理参数"));
    form.append(&labeled("附加参数", &flags_entry));

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    let scroller = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .child(&form)
        .build();
    toolbar.set_content(Some(&scroller));
    dialog.set_content(Some(&toolbar));

    {
        let dialog = dialog.clone();
        cancel_button.connect_clicked(move |_| dialog.close());
    }
    {
        let dialog = dialog.clone();
        let ui = ui.clone();
        let runtimes = runtimes.clone();
        let presets = presets.clone();
        create_button.connect_clicked(move |_| {
            let selected_runtime = runtime_dropdown.selected() as usize;
            let Some((runtime_id, _)) = runtimes.get(selected_runtime) else {
                ui.overlay.add_toast(adw::Toast::new("请选择浏览器运行时"));
                return;
            };
            let mut launch_settings: LaunchSettings = settings.clone();
            launch_settings.default_runtime_id = Some(*runtime_id);
            launch_settings.home_url = url_entry.text().to_string();
            launch_settings.debug_port = port_spin.value() as u16;
            launch_settings.additional_flags = flags_entry.text().to_string();
            match proxy_dropdown.selected() {
                0 => {
                    launch_settings.proxy_server.clear();
                    launch_settings.proxy_username.clear();
                    launch_settings.proxy_password.clear();
                }
                1 => {}
                index => {
                    if let Some(preset) = presets.get(index as usize - 2) {
                        launch_settings.proxy_server = preset.server.clone();
                        launch_settings.proxy_username = preset.username.clone();
                        launch_settings.proxy_password = preset.password.clone();
                    }
                }
            }
            let mode = if isolated.is_active() {
                LaunchMode::Isolated
            } else {
                LaunchMode::Quick
            };
            let signals = ui.signals.clone();
            let engine = ui.engine.clone();
            dialog.close();
            std::thread::spawn(move || {
                let result = (|| -> Result<(), String> {
                    let mut engine = engine.lock().map_err(|_| "状态锁失败".to_string())?;
                    let record = engine
                        .launch(mode, &launch_settings, None)
                        .map_err(|error| error.to_string())?;
                    engine
                        .finish_launch(record.id)
                        .map_err(|error| error.to_string())
                })();
                match result {
                    Ok(()) => {
                        let _ = signals.toast.send("实例已启动".into());
                    }
                    Err(error) => {
                        let _ = signals.toast.send(format!("启动失败：{error}"));
                    }
                }
                let _ = signals.refresh.send(());
            });
        });
    }

    dialog.present();
}

/// Decode the thumbnail with the `image` crate and hand GTK a memory texture.
/// This avoids depending on gdk-pixbuf file loaders, which are not guaranteed
/// on minimal Linux installs.
fn load_texture(path: &PathBuf) -> Option<gtk::gdk::Texture> {
    let bytes = std::fs::read(path).ok()?;
    let image = image::load_from_memory(&bytes).ok()?.to_rgba8();
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return None;
    }
    let data = gtk::glib::Bytes::from_owned(image.into_raw());
    let texture = gtk::gdk::MemoryTexture::new(
        width as i32,
        height as i32,
        gtk::gdk::MemoryFormat::R8g8b8a8,
        &data,
        (width * 4) as usize,
    );
    Some(texture.upcast())
}

fn labeled(label_text: &str, widget: &impl IsA<gtk::Widget>) -> gtk::Box {
    let container = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let label = gtk::Label::new(Some(label_text));
    label.set_xalign(0.0);
    label.add_css_class("dim-label");
    container.append(&label);
    container.append(widget);
    container
}

fn labeled_switch(label_text: &str, widget: &gtk::Switch) -> gtk::Box {
    let container = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let label = gtk::Label::new(Some(label_text));
    label.set_xalign(0.0);
    label.set_hexpand(true);
    label.set_wrap(true);
    container.append(&label);
    container.append(widget);
    container
}

fn show_settings_dialog(ui: &Rc<Ui>) {
    let (
        mcp_enabled,
        mcp_port,
        mcp_message,
        desktop_enabled,
        input_backend,
        screen_backend,
        autostart,
    ) = {
        let engine = match ui.engine.lock() {
            Ok(engine) => engine,
            Err(_) => return,
        };
        (
            engine.state.mcp.enabled,
            engine.state.mcp.port,
            engine.mcp.message.clone(),
            engine.state.computer_use.enabled,
            engine
                .state
                .computer_use
                .input_backend
                .clone()
                .unwrap_or_else(|| "auto".into()),
            engine
                .state
                .computer_use
                .screen_backend
                .clone()
                .unwrap_or_else(|| "auto".into()),
            ytray_core::autostart::is_enabled(),
        )
    };

    let dialog = adw::Window::builder()
        .title("设置")
        .transient_for(&ui.window)
        .modal(true)
        .default_width(620)
        .default_height(640)
        .build();
    let header = adw::HeaderBar::new();
    let form = gtk::Box::new(gtk::Orientation::Vertical, 12);
    form.set_margin_top(18);
    form.set_margin_bottom(18);
    form.set_margin_start(18);
    form.set_margin_end(18);

    let autostart_switch = gtk::Switch::new();
    autostart_switch.set_active(autostart);
    {
        let ui = ui.clone();
        autostart_switch.connect_active_notify(move |switch| {
            let enabled = switch.is_active();
            match ytray_core::autostart::set_enabled(enabled) {
                Ok(()) => {
                    let _ = ui.signals.toast.send(if enabled {
                        "已开启开机启动".into()
                    } else {
                        "已关闭开机启动".into()
                    });
                }
                Err(error) => {
                    let _ = ui.signals.toast.send(format!("开机启动设置失败：{error}"));
                }
            }
        });
    }
    form.append(&labeled_switch(
        "开机启动（XDG autostart）",
        &autostart_switch,
    ));

    let desktop_switch = gtk::Switch::new();
    desktop_switch.set_active(desktop_enabled);
    let backend_box = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let input_dropdown = gtk::DropDown::from_strings(&["auto", "x11", "uinput", "ydotool"]);
    let screen_dropdown = gtk::DropDown::from_strings(&["auto", "portal", "x11"]);
    input_dropdown.set_selected(match input_backend.as_str() {
        "x11" => 1,
        "uinput" => 2,
        "ydotool" => 3,
        _ => 0,
    });
    screen_dropdown.set_selected(match screen_backend.as_str() {
        "portal" => 1,
        "x11" => 2,
        _ => 0,
    });
    backend_box.append(&labeled("输入后端（Wayland 推荐 uinput）", &input_dropdown));
    backend_box.append(&labeled("截图后端", &screen_dropdown));
    backend_box.set_sensitive(desktop_enabled);
    {
        let backend_box = backend_box.clone();
        desktop_switch.connect_active_notify(move |switch| {
            backend_box.set_sensitive(switch.is_active());
        });
    }
    {
        let ui = ui.clone();
        let input_dropdown = input_dropdown.clone();
        let screen_dropdown = screen_dropdown.clone();
        desktop_switch.connect_active_notify(move |switch| {
            let enabled = switch.is_active();
            let input = match input_dropdown.selected() {
                1 => Some("x11".to_string()),
                2 => Some("uinput".to_string()),
                3 => Some("ydotool".to_string()),
                _ => None,
            };
            let screen = match screen_dropdown.selected() {
                1 => Some("portal".to_string()),
                2 => Some("x11".to_string()),
                _ => None,
            };
            if let Ok(mut engine) = ui.engine.lock() {
                engine.state.computer_use.enabled = enabled;
                engine.state.computer_use.input_backend = input;
                engine.state.computer_use.screen_backend = screen;
                engine.desktop = None;
                let _ = engine.save();
                if let Ok(desktop) = engine.desktop_mut() {
                    let status = desktop.status();
                    let _ = ui.signals.toast.send(format!(
                        "电脑操作：{}（输入 {}，截图 {}）",
                        if enabled { "已启用" } else { "已关闭" },
                        status.input_backend,
                        status.screen_backend
                    ));
                }
            }
            let _ = ui.signals.refresh.send(());
        });
    }
    form.append(&labeled_switch("电脑操作（MCP 桌面工具）", &desktop_switch));
    form.append(&backend_box);

    let mcp_switch = gtk::Switch::new();
    mcp_switch.set_active(mcp_enabled);
    let mcp_port_spin = gtk::SpinButton::with_range(1024.0, 65535.0, 1.0);
    mcp_port_spin.set_value(mcp_port as f64);
    let mcp_status = gtk::Label::new(Some(&format!(
        "http://127.0.0.1:{mcp_port}/mcp · {mcp_message}"
    )));
    mcp_status.set_xalign(0.0);
    mcp_status.add_css_class("dim-label");
    mcp_status.set_wrap(true);
    form.append(&labeled_switch("MCP 服务", &mcp_switch));
    form.append(&labeled("MCP 端口", &mcp_port_spin));
    form.append(&mcp_status);
    {
        let ui = ui.clone();
        let mcp_port_spin = mcp_port_spin.clone();
        let mcp_status = mcp_status.clone();
        mcp_switch.connect_active_notify(move |switch| {
            let enabled = switch.is_active();
            let port = mcp_port_spin.value() as u16;
            if let Ok(mut engine) = ui.engine.lock() {
                engine.state.mcp.enabled = enabled;
                engine.state.mcp.port = port;
                let _ = engine.save();
            }
            if enabled {
                start_mcp(&ui, port);
            } else {
                stop_mcp(&ui);
            }
            let message = ui
                .engine
                .lock()
                .map(|engine| engine.mcp.message.clone())
                .unwrap_or_default();
            mcp_status.set_text(&format!("http://127.0.0.1:{port}/mcp · {message}"));
            let _ = ui.signals.refresh.send(());
        });
    }

    let update_button = gtk::Button::with_label("检查更新");
    {
        let ui = ui.clone();
        update_button.connect_clicked(move |_| {
            let signals = ui.signals.clone();
            std::thread::spawn(
                move || match ytray_core::update::check(ytray_core::VERSION) {
                    Ok(check) => {
                        let message = if check.available {
                            format!("发现新版本 v{}（当前 v{}）", check.latest, check.current)
                        } else {
                            format!("YTray v{} 已是最新版本", check.current)
                        };
                        let _ = signals.toast.send(message);
                    }
                    Err(error) => {
                        let _ = signals.toast.send(format!("检查更新失败：{error}"));
                    }
                },
            );
        });
    }
    form.append(&labeled("应用更新", &update_button));

    let data_button = gtk::Button::with_label("打开数据目录");
    {
        let path = ui.data_dir.clone();
        data_button.connect_clicked(move |_| {
            let _ = std::process::Command::new("xdg-open").arg(&path).spawn();
        });
    }
    form.append(&labeled("数据目录", &data_button));

    let dependencies = gtk::Label::new(Some(
        &ytray_core::desktop::Desktop::dependency_notes().join("\n"),
    ));
    dependencies.set_xalign(0.0);
    dependencies.add_css_class("dim-label");
    dependencies.add_css_class("caption");
    dependencies.set_wrap(true);
    form.append(&dependencies);

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    let scroller = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .child(&form)
        .build();
    toolbar.set_content(Some(&scroller));
    dialog.set_content(Some(&toolbar));
    dialog.present();
}

/// Actions requested from the tray or the application menu.
#[derive(Debug, Clone, Copy)]
pub enum TrayAction {
    Show,
    NewInstance,
    StopAll,
    Quit,
}

pub fn handle_tray_action(ui: &Rc<Ui>, action: TrayAction) {
    match action {
        TrayAction::Show => {
            ui.window.set_visible(true);
            ui.window.present();
        }
        TrayAction::NewInstance => {
            ui.window.present();
            show_new_instance_dialog(ui);
        }
        TrayAction::StopAll => {
            let engine = ui.engine.clone();
            let signals = ui.signals.clone();
            std::thread::spawn(move || {
                if let Ok(mut engine) = engine.lock() {
                    let _ = engine.stop_all();
                }
                let _ = signals.refresh.send(());
            });
        }
        TrayAction::Quit => {
            stop_mcp(ui);
            if let Ok(mut engine) = ui.engine.lock() {
                let _ = engine.stop_all();
            }
            if let Some(application) = ui.window.application() {
                application.quit();
            }
        }
    }
}
