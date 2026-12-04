use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use chrono::Utc;
use uuid::Uuid;

use crate::desktop::feedback::DesktopFeedback;
use crate::error::Result;
use crate::launcher;
use crate::models::{
    default_badge, BrowserInstance, BrowserPlugin, BrowserRuntime, InstanceStatus, LaunchMode,
    LaunchSettings, PersistedState, ProxyPreset,
};
use crate::paths;
use crate::state::StateStore;

const TITLE_REFRESH: Duration = Duration::from_secs(5);
const THUMBNAIL_REFRESH: Duration = Duration::from_secs(12);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpStatus {
    pub running: bool,
    pub port: u16,
    pub message: String,
}

impl Default for McpStatus {
    fn default() -> Self {
        Self {
            running: false,
            port: crate::MCP_PORT,
            message: "未启动".into(),
        }
    }
}

pub struct Engine {
    pub application_directory: PathBuf,
    store: StateStore,
    pub state: PersistedState,
    pub last_error: Option<String>,
    pub mcp: McpStatus,
    pub desktop: Option<crate::desktop::Desktop>,
    pub desktop_feedback: Option<DesktopFeedback>,
    feedback_sequence: u64,
    launching: HashSet<Uuid>,
    last_title_check: HashMap<Uuid, Instant>,
    last_thumbnail_attempt: HashMap<Uuid, Instant>,
    thumbnail_in_flight: HashSet<Uuid>,
}

impl Engine {
    pub fn load(application_directory: PathBuf) -> Result<Self> {
        let store = StateStore::new(application_directory.join("state.json"));
        let mut state = store.load()?;
        if state.settings.debug_port < 1024 {
            state.settings.debug_port = 9222;
        }
        // System runtimes are rediscovered on every launch; local and managed
        // entries are user state and stay.
        let mut engine = Self {
            application_directory,
            store,
            state,
            last_error: None,
            mcp: McpStatus::default(),
            desktop: None,
            desktop_feedback: None,
            feedback_sequence: 0,
            launching: HashSet::new(),
            last_title_check: HashMap::new(),
            last_thumbnail_attempt: HashMap::new(),
            thumbnail_in_flight: HashSet::new(),
        };
        engine.refresh_system_runtimes();
        engine.reconcile_processes();
        engine.normalize_defaults();
        if let Some(bundle) = crate::bundled::locate() {
            match crate::bundled::install_into(&mut engine, &bundle, &paths::plugins_dir()) {
                Ok(Some(version)) => {
                    crate::logging::info(&format!("已准备内置 Yakit 插件 {version}"));
                }
                Ok(None) => {}
                Err(error) => crate::logging::warn(&format!("内置插件安装失败：{error}")),
            }
        }
        engine.save()?;
        Ok(engine)
    }

    pub fn from_state(application_directory: PathBuf, state: PersistedState) -> Result<Self> {
        std::fs::create_dir_all(&application_directory)
            .map_err(|error| crate::YTrayError::io(&application_directory, error))?;
        let store = StateStore::new(application_directory.join("state.json"));
        let mut engine = Self {
            application_directory,
            store,
            state,
            last_error: None,
            mcp: McpStatus::default(),
            desktop: None,
            desktop_feedback: None,
            feedback_sequence: 0,
            launching: HashSet::new(),
            last_title_check: HashMap::new(),
            last_thumbnail_attempt: HashMap::new(),
            thumbnail_in_flight: HashSet::new(),
        };
        engine.refresh_system_runtimes();
        engine.normalize_defaults();
        Ok(engine)
    }

    pub fn save(&mut self) -> Result<()> {
        self.store.save(&self.state)
    }

    pub fn set_error(&mut self, message: impl Into<String>) {
        self.last_error = Some(message.into());
    }

    pub fn runtimes(&self) -> &[BrowserRuntime] {
        &self.state.runtimes
    }

    pub fn plugins(&self) -> &[BrowserPlugin] {
        &self.state.plugins
    }

    pub fn templates(&self) -> &[crate::models::BrowserTemplate] {
        &self.state.templates
    }

    pub fn save_template(&mut self, template: crate::models::BrowserTemplate) -> Result<()> {
        if template.name.trim().is_empty() {
            return Err(crate::YTrayError::Other("模板名称不能为空".into()));
        }
        if let Some(existing) = self
            .state
            .templates
            .iter_mut()
            .find(|candidate| candidate.id == template.id)
        {
            *existing = template;
        } else {
            self.state.templates.push(template);
        }
        self.save()
    }

    pub fn delete_template(&mut self, id: Uuid) -> Result<()> {
        self.state.templates.retain(|template| template.id != id);
        self.save()
    }

    /// Copy a template into the default launch settings. Browsers launched
    /// afterwards inherit its locale, timezone, window size and permissions.
    pub fn apply_template(&mut self, id: Uuid) -> Result<()> {
        let template = self
            .state
            .templates
            .iter()
            .find(|template| template.id == id)
            .cloned()
            .ok_or_else(|| crate::YTrayError::Other("模板不存在".into()))?;
        self.state.settings.template_name = template.name;
        self.state.settings.language = template.language;
        self.state.settings.timezone = template.timezone;
        self.state.settings.viewport_width = template.viewport_width;
        self.state.settings.viewport_height = template.viewport_height;
        self.state.settings.permissions = template.permissions;
        self.save()
    }

    pub fn instances(&self) -> &[BrowserInstance] {
        &self.state.instances
    }

    pub fn desktop_enabled(&self) -> bool {
        self.state.computer_use.enabled
    }

    pub fn set_desktop_enabled(&mut self, enabled: bool) -> Result<()> {
        self.state.computer_use.enabled = enabled;
        if !enabled {
            self.desktop = None;
        }
        self.save()
    }

    pub fn desktop_mut(&mut self) -> Result<&mut crate::desktop::Desktop> {
        if !self.state.computer_use.enabled {
            return Err(crate::YTrayError::DesktopUnavailable(
                "电脑操作未启用：请在 YTray 设置中开启".into(),
            ));
        }
        if self.desktop.is_none() {
            self.desktop = Some(crate::desktop::Desktop::detect(&self.state.computer_use));
        }
        self.desktop
            .as_mut()
            .ok_or_else(|| crate::YTrayError::DesktopUnavailable("桌面后端初始化失败".into()))
    }

    /// Start a visible desktop-operation banner. Returns an id so a slow
    /// operation cannot overwrite a newer banner when it finishes late.
    pub fn begin_desktop_feedback(
        &mut self,
        tool: &str,
        title: impl Into<String>,
        description: impl Into<String>,
        context: impl Into<String>,
        steps: &[&str],
    ) -> u64 {
        self.feedback_sequence = self.feedback_sequence.wrapping_add(1).max(1);
        let id = self.feedback_sequence;
        self.desktop_feedback = Some(DesktopFeedback::begin(
            id,
            tool,
            title,
            description,
            context,
            steps.iter().copied(),
        ));
        id
    }

    pub fn advance_desktop_feedback(&mut self, id: u64, step: usize) {
        if let Some(feedback) = self.desktop_feedback.as_mut() {
            if feedback.id == id {
                feedback.advance(step);
            }
        }
    }

    pub fn finish_desktop_feedback(&mut self, id: u64) {
        if let Some(feedback) = self.desktop_feedback.as_mut() {
            if feedback.id == id {
                feedback.finish();
            }
        }
    }

    pub fn fail_desktop_feedback(&mut self, id: u64, error: impl Into<String>) {
        if let Some(feedback) = self.desktop_feedback.as_mut() {
            if feedback.id == id {
                feedback.fail(error);
            }
        }
    }

    /// Re-discover system browsers while keeping IDs of unchanged executables.
    pub fn refresh_system_runtimes(&mut self) {
        let discovered = crate::runtime::discover();
        let mut next: Vec<BrowserRuntime> = self
            .state
            .runtimes
            .iter()
            .filter(|runtime| runtime.source != crate::models::RuntimeSource::System)
            .cloned()
            .collect();
        for mut runtime in discovered {
            if let Some(existing) = self
                .state
                .runtimes
                .iter()
                .find(|candidate| candidate.executable_path == runtime.executable_path)
            {
                runtime.id = existing.id;
                runtime.created_at = existing.created_at;
            }
            next.push(runtime);
        }
        self.state.runtimes = next;
        self.normalize_defaults();
    }

    pub fn normalize_defaults(&mut self) {
        let default_valid = self
            .state
            .settings
            .default_runtime_id
            .is_some_and(|id| self.state.runtimes.iter().any(|runtime| runtime.id == id));
        if !default_valid {
            self.state.settings.default_runtime_id =
                self.state.runtimes.first().map(|runtime| runtime.id);
        }
        // Drop plugin references that no longer exist.
        let known: HashSet<Uuid> = self.state.plugins.iter().map(|plugin| plugin.id).collect();
        self.state
            .settings
            .plugin_ids
            .retain(|id| known.contains(id));
        if self.state.settings.plugin_ids.is_empty() {
            self.state.settings.plugin_ids = self
                .state
                .plugins
                .iter()
                .filter(|plugin| plugin.enabled)
                .map(|plugin| plugin.id)
                .collect();
        }
    }

    pub fn default_runtime(&self) -> Option<&BrowserRuntime> {
        self.state
            .settings
            .default_runtime_id
            .and_then(|id| self.state.runtimes.iter().find(|runtime| runtime.id == id))
            .or_else(|| {
                self.state
                    .runtimes
                    .iter()
                    .find(|runtime| runtime.is_executable())
            })
    }

    pub fn select_default_runtime(&mut self, id: Uuid) -> Result<()> {
        if !self.state.runtimes.iter().any(|runtime| runtime.id == id) {
            return Err(crate::YTrayError::Other("运行时不存在".into()));
        }
        self.state.settings.default_runtime_id = Some(id);
        self.save()
    }

    pub fn add_local_runtime(&mut self, path: &Path) -> Option<BrowserRuntime> {
        let runtime = crate::runtime::inspect_selected(path)?;
        if let Some(existing) = self
            .state
            .runtimes
            .iter()
            .find(|candidate| candidate.executable_path == runtime.executable_path)
            .cloned()
        {
            self.state.settings.default_runtime_id = Some(existing.id);
            let _ = self.save();
            return Some(existing);
        }
        self.state.runtimes.push(runtime.clone());
        self.state.settings.default_runtime_id = Some(runtime.id);
        let _ = self.save();
        Some(runtime)
    }

    pub fn remove_runtime(&mut self, id: Uuid) -> Result<()> {
        self.state.runtimes.retain(|runtime| runtime.id != id);
        if self.state.settings.default_runtime_id == Some(id) {
            self.state.settings.default_runtime_id =
                self.state.runtimes.first().map(|runtime| runtime.id);
        }
        self.save()
    }

    pub fn enabled_plugins(&self) -> Vec<BrowserPlugin> {
        self.state
            .plugins
            .iter()
            .filter(|plugin| plugin.enabled)
            .cloned()
            .collect()
    }

    pub fn install_plugin(&mut self, path: &Path) -> Result<BrowserPlugin> {
        let root = paths::plugins_dir();
        std::fs::create_dir_all(&root).map_err(|error| crate::YTrayError::io(&root, error))?;
        let (directory, manifest) = if path.is_dir() {
            crate::extensions::install_directory(path, &root)?
        } else {
            crate::extensions::install_zip(path, &root)?
        };
        let mut plugin = BrowserPlugin::new(
            manifest.name.clone(),
            manifest.version.clone(),
            directory.clone(),
            manifest.manifest_version,
        );
        if let Some(previous) = self
            .state
            .plugins
            .iter()
            .find(|existing| existing.path == directory)
        {
            plugin.id = previous.id;
            plugin.enabled = true;
            plugin.created_at = previous.created_at;
            plugin.pin_to_toolbar = previous.pin_to_toolbar.or(Some(true));
        }
        self.state
            .plugins
            .retain(|existing| existing.path != directory);
        if manifest.name == crate::extensions::MANAGED_EXTENSION_NAME {
            crate::bundled::clear_removed(&root);
        }
        self.state.plugins.push(plugin.clone());
        self.normalize_defaults();
        self.save()?;
        Ok(plugin)
    }

    pub fn set_plugin_enabled(&mut self, id: Uuid, enabled: bool) -> Result<()> {
        if let Some(plugin) = self.state.plugins.iter_mut().find(|plugin| plugin.id == id) {
            plugin.enabled = enabled;
            if enabled && !self.state.settings.plugin_ids.contains(&id) {
                self.state.settings.plugin_ids.push(id);
            }
            if !enabled {
                self.state
                    .settings
                    .plugin_ids
                    .retain(|candidate| *candidate != id);
            }
            self.save()?;
        }
        Ok(())
    }

    pub fn remove_plugin(&mut self, id: Uuid) -> Result<()> {
        let managed = self
            .state
            .plugins
            .iter()
            .find(|plugin| plugin.id == id)
            .is_some_and(|plugin| {
                plugin.name == crate::extensions::MANAGED_EXTENSION_NAME
                    && plugin.path.starts_with(paths::plugins_dir())
            });
        self.state.plugins.retain(|plugin| plugin.id != id);
        self.state
            .settings
            .plugin_ids
            .retain(|candidate| *candidate != id);
        if managed {
            crate::bundled::mark_removed(&paths::plugins_dir());
        }
        self.save()
    }

    pub fn plugins_for(&self, ids: &[Uuid], mode: LaunchMode) -> Vec<BrowserPlugin> {
        if mode == LaunchMode::Isolated {
            return Vec::new();
        }
        self.state
            .plugins
            .iter()
            .filter(|plugin| plugin.enabled && ids.contains(&plugin.id))
            .cloned()
            .collect()
    }

    /// First free debug port at or above the configured base. Mirrors the
    /// Windows quick-launch auto-avoid behaviour.
    pub fn next_debug_port(&self) -> u16 {
        use std::net::TcpListener;
        let used: HashSet<u16> = self
            .state
            .instances
            .iter()
            .filter(|instance| instance.status == InstanceStatus::Running)
            .map(|instance| instance.debug_port)
            .collect();
        let base = self.state.settings.debug_port.max(1024);
        for port in base..=u16::MAX {
            if used.contains(&port) {
                continue;
            }
            if TcpListener::bind(("127.0.0.1", port)).is_ok() {
                return port;
            }
        }
        base
    }

    pub fn next_badge(&self) -> String {
        let used: HashSet<String> = self
            .state
            .instances
            .iter()
            .filter(|instance| instance.status == InstanceStatus::Running)
            .map(|instance| instance.dock_badge.to_uppercase())
            .collect();
        for ordinal in 1..=676 {
            let badge = default_badge(ordinal);
            if !used.contains(&badge) {
                return badge;
            }
        }
        default_badge(self.state.instances.len() + 1)
    }

    pub fn quick_settings(&self, use_proxy: bool) -> LaunchSettings {
        let mut settings = self.state.settings.clone();
        if let Some(runtime_id) = settings.default_runtime_id {
            if !self
                .state
                .runtimes
                .iter()
                .any(|runtime| runtime.id == runtime_id)
            {
                settings.default_runtime_id = self.state.runtimes.first().map(|runtime| runtime.id);
            }
        }
        if !use_proxy {
            settings.proxy_server.clear();
            settings.proxy_username.clear();
            settings.proxy_password.clear();
        }
        settings
    }

    pub fn apply_proxy_preset(&mut self, preset: &ProxyPreset) -> Result<()> {
        self.state.settings.proxy_server = preset.server.clone();
        self.state.settings.proxy_username = preset.username.clone();
        self.state.settings.proxy_password = preset.password.clone();
        if let Some(existing) = self
            .state
            .proxy_presets
            .iter_mut()
            .find(|candidate| candidate.id == preset.id)
        {
            existing.last_used_at = Utc::now();
        }
        self.save()
    }

    pub fn save_proxy_preset(&mut self, preset: ProxyPreset) -> Result<()> {
        crate::models::split_proxy_server(&preset.server)?;
        self.state.proxy_presets.push(preset.clone());
        self.state.settings.proxy_server = preset.server;
        self.state.settings.proxy_username = preset.username;
        self.state.settings.proxy_password = preset.password;
        self.save()
    }

    fn pick_runtime(&self, settings: &LaunchSettings) -> Result<BrowserRuntime> {
        if let Some(id) = settings.default_runtime_id {
            if let Some(runtime) = self
                .state
                .runtimes
                .iter()
                .find(|runtime| runtime.id == id && runtime.is_executable())
            {
                return Ok(runtime.clone());
            }
        }
        self.state
            .runtimes
            .iter()
            .find(|runtime| runtime.is_executable())
            .cloned()
            .ok_or_else(|| {
                crate::YTrayError::LaunchFailed(
                    "没有可用的浏览器：请安装 Chrome/Chromium，或在设置中添加可执行文件".into(),
                )
            })
    }

    /// Start a browser instance. Returns the inserted record immediately; the
    /// caller runs `finish_launch` on a worker thread.
    pub fn launch(
        &mut self,
        mode: LaunchMode,
        settings: &LaunchSettings,
        restoring: Option<Uuid>,
    ) -> Result<BrowserInstance> {
        if !self.launching.is_empty() {
            return Err(crate::YTrayError::LaunchFailed(
                "YTray 正在启动另一个浏览器实例".into(),
            ));
        }
        let restore_source = restoring.and_then(|id| {
            self.state
                .instances
                .iter()
                .find(|instance| instance.id == id)
                .cloned()
        });
        if let Some(id) = restoring {
            if restore_source.is_none() {
                return Err(crate::YTrayError::Other("历史实例不存在".into()));
            }
            if self
                .state
                .instances
                .iter()
                .any(|instance| instance.id == id && instance.status == InstanceStatus::Running)
            {
                return Err(crate::YTrayError::Other("该实例仍在运行".into()));
            }
        }
        let runtime = self.pick_runtime(settings)?;
        let badge = restore_source
            .as_ref()
            .map(|instance| instance.dock_badge.clone())
            .unwrap_or_else(|| self.next_badge());
        let plugins = self.plugins_for(&settings.plugin_ids, mode);
        let plan = launcher::prepare_plan(
            settings,
            &runtime,
            &plugins,
            &self.application_directory,
            &badge,
            restore_source.as_ref(),
            mode,
        )?;
        let pid = launcher::spawn_browser(
            &plan.runtime.executable_path,
            &plan.arguments,
            &plan.log_path,
            Some(settings.timezone.as_str()),
        )?;
        let name = restore_source
            .as_ref()
            .map(|instance| instance.name.clone())
            .unwrap_or_else(|| format!("YTray · {badge} 身份工作区"));
        let record = launcher::new_instance_record(
            &plan,
            settings,
            name,
            &badge,
            pid,
            mode,
            restore_source.as_ref(),
        );
        self.state
            .instances
            .retain(|instance| instance.id != record.id);
        self.state.instances.insert(0, record.clone());
        self.launching.insert(record.id);
        self.last_thumbnail_attempt.remove(&record.id);
        self.save()?;
        Ok(record)
    }

    pub fn is_launching(&self, id: Uuid) -> bool {
        self.launching.contains(&id)
    }

    /// Wait for the debug endpoint, load plugins through CDP and capture the
    /// first thumbnail. Runs on a worker thread.
    pub fn finish_launch(&mut self, id: Uuid) -> Result<()> {
        let Some(instance) = self
            .state
            .instances
            .iter()
            .find(|instance| instance.id == id)
            .cloned()
        else {
            self.launching.remove(&id);
            return Ok(());
        };
        let result = self.finish_launch_inner(&instance);
        self.launching.remove(&id);
        match result {
            Ok(()) => Ok(()),
            Err(error) => {
                if self.state.instances.iter().any(|candidate| {
                    candidate.id == id && candidate.status == InstanceStatus::Running
                }) {
                    launcher::terminate(instance.process_id, Duration::from_secs(3));
                    if let Some(record) = self
                        .state
                        .instances
                        .iter_mut()
                        .find(|candidate| candidate.id == id)
                    {
                        record.status = InstanceStatus::Stopped;
                    }
                }
                self.set_error(error.to_string());
                let _ = self.save();
                Err(error)
            }
        }
    }

    fn finish_launch_inner(&mut self, instance: &BrowserInstance) -> Result<()> {
        if !crate::cdp::wait_until_ready(instance.debug_port, Duration::from_secs(15)) {
            return Err(crate::YTrayError::DebugPortNotReady(format!(
                "实例 {} 的调试端口 {} 在 15 秒内未就绪，详见 {}",
                instance.dock_badge,
                instance.debug_port,
                self.application_directory
                    .join("Logs")
                    .join(format!("{}.log", instance.id))
                    .display()
            )));
        }
        let plugins = self.plugins_for(&instance.plugin_ids, instance.mode);
        let managed_extension_id = plugins
            .iter()
            .find(|plugin| plugin.name == crate::extensions::MANAGED_EXTENSION_NAME)
            .and_then(crate::extensions::chromium_extension_id_for_plugin);
        // Try the proxy-auth helper through CDP as well; the TCP debug port
        // usually lacks the Extensions domain, so a failure stays a warning.
        let proxy_extension =
            crate::proxy_auth::extension_directory(instance.id, &self.application_directory);
        if instance.mode != crate::models::LaunchMode::Isolated && proxy_extension.is_dir() {
            match crate::cdp::ensure_extension_loaded(instance.debug_port, &proxy_extension) {
                Ok(_) => {}
                Err(error) => {
                    crate::logging::warn(&format!(
                        "代理认证插件 CDP 校验不可用，已保留命令行加载：{error}"
                    ));
                }
            }
        }
        for plugin in &plugins {
            match crate::cdp::ensure_extension_loaded(instance.debug_port, &plugin.path) {
                Ok(_) => {}
                Err(error) => {
                    // Extensions CDP requires a debugging pipe; the TCP port
                    // exposes no such domain. Command-line loading remains the
                    // effective path for Chromium and Chrome for Testing.
                    crate::logging::warn(&format!(
                        "插件 {} 的 CDP 校验不可用，已保留命令行加载：{error}",
                        plugin.name
                    ));
                }
            }
        }
        if let Some(url) = instance.deferred_startup_url.clone() {
            // Give the proxy-auth extension a moment to register its listener
            // before the first authenticated request leaves the browser.
            std::thread::sleep(Duration::from_millis(900));
            // Branded Chrome 137+ cannot load unpacked extensions from the
            // command line or the TCP debug port. Do not strand the instance
            // on the extension bootstrap page in that case.
            let target = if managed_extension_id
                .as_deref()
                .is_some_and(|id| !crate::cdp::extension_present(instance.debug_port, id))
            {
                instance.start_url.clone()
            } else {
                url
            };
            crate::cdp::navigate(instance.debug_port, &target)?;
            if let Some(record) = self
                .state
                .instances
                .iter_mut()
                .find(|record| record.id == instance.id)
            {
                record.deferred_startup_url = None;
            }
        }
        if let Some((title, url)) =
            crate::screenshot::wait_for_page_url(instance.debug_port, Duration::from_secs(8))
        {
            if let Some(record) = self
                .state
                .instances
                .iter_mut()
                .find(|record| record.id == instance.id)
            {
                record.last_page_title = Some(title);
                record.last_page_url = Some(url);
            }
            self.last_title_check.insert(instance.id, Instant::now());
        } else {
            self.refresh_instance_page_state(instance.id, true);
        }
        let extension_missing = managed_extension_id
            .as_deref()
            .is_some_and(|id| !crate::cdp::extension_present(instance.debug_port, id));
        let stranded = self
            .state
            .instances
            .iter()
            .find(|record| record.id == instance.id)
            .and_then(|record| record.last_page_url.as_deref())
            .is_some_and(|url| {
                url.starts_with("chrome-extension://") || url.starts_with("chrome-error://")
            });
        if extension_missing && stranded {
            crate::logging::warn(
                "内置插件未加载，已回退到启动地址；Chrome 137+ 需要 Chromium 或 Chrome for Testing 才能加载未打包插件",
            );
            crate::cdp::navigate(instance.debug_port, &instance.start_url)?;
            std::thread::sleep(Duration::from_millis(350));
            self.refresh_instance_page_state(instance.id, true);
        }
        let _ = self.refresh_thumbnail(instance.id, true);
        self.save()
    }

    pub fn stop(&mut self, id: Uuid) -> Result<()> {
        let Some(instance) = self
            .state
            .instances
            .iter()
            .find(|instance| instance.id == id)
            .cloned()
        else {
            return Err(crate::YTrayError::Other("实例不存在".into()));
        };
        launcher::terminate(instance.process_id, Duration::from_secs(3));
        crate::proxy_auth::remove(instance.id, &self.application_directory);
        let _ = crate::cdp::installed_extensions(0);
        if let Some(record) = self
            .state
            .instances
            .iter_mut()
            .find(|record| record.id == id)
        {
            record.status = InstanceStatus::Stopped;
        }
        self.last_title_check.remove(&id);
        self.save()
    }

    pub fn stop_all(&mut self) -> Result<usize> {
        let running: Vec<Uuid> = self
            .state
            .instances
            .iter()
            .filter(|instance| instance.status == InstanceStatus::Running)
            .map(|instance| instance.id)
            .collect();
        for id in &running {
            let _ = self.stop(*id);
        }
        Ok(running.len())
    }

    pub fn remove_history(&mut self, id: Uuid) -> Result<()> {
        if self
            .state
            .instances
            .iter()
            .any(|instance| instance.id == id && instance.status == InstanceStatus::Running)
        {
            return Err(crate::YTrayError::Other("实例仍在运行，请先停止".into()));
        }
        self.state.instances.retain(|instance| instance.id != id);
        let _ = std::fs::remove_file(
            self.application_directory
                .join("Thumbnails")
                .join(format!("{id}.jpg")),
        );
        self.save()
    }

    pub fn remove_all_history(&mut self) -> Result<()> {
        let stopped: Vec<Uuid> = self
            .state
            .instances
            .iter()
            .filter(|instance| instance.status == InstanceStatus::Stopped)
            .map(|instance| instance.id)
            .collect();
        for id in stopped {
            let _ = self.remove_history(id);
        }
        self.save()
    }

    pub fn rename(&mut self, id: Uuid, name: &str) -> Result<()> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(crate::YTrayError::Other("实例名称不能为空".into()));
        }
        if let Some(record) = self
            .state
            .instances
            .iter_mut()
            .find(|record| record.id == id)
        {
            record.name = trimmed.chars().take(80).collect();
            self.save()?;
        }
        Ok(())
    }

    pub fn capture(&mut self, id: Uuid) -> Result<PathBuf> {
        let instance = self
            .state
            .instances
            .iter()
            .find(|instance| instance.id == id)
            .cloned()
            .ok_or_else(|| crate::YTrayError::Other("实例不存在".into()))?;
        if instance.status != InstanceStatus::Running {
            return Err(crate::YTrayError::ScreenshotFailed("实例未运行".into()));
        }
        let directory = self
            .application_directory
            .join("Screenshots")
            .join(id.to_string());
        let path = crate::screenshot::capture(instance.debug_port, &directory)?;
        if let Some(record) = self
            .state
            .instances
            .iter_mut()
            .find(|record| record.id == id)
        {
            record.last_screenshot_path = Some(path.clone());
        }
        self.save()?;
        Ok(path)
    }

    pub fn focus(&mut self, id: Uuid) -> Result<()> {
        let instance = self
            .state
            .instances
            .iter()
            .find(|instance| instance.id == id)
            .cloned()
            .ok_or_else(|| crate::YTrayError::Other("实例不存在".into()))?;
        if instance.status != InstanceStatus::Running {
            return Err(crate::YTrayError::Other("实例未运行".into()));
        }
        // Managed Chrome is a native Wayland surface on GNOME. AT-SPI and
        // EWMH cannot see or raise it, so ask Chrome itself through CDP first.
        let page = crate::cdp::preferred_page(instance.debug_port).ok();
        let cdp_bounds = page.as_ref().and_then(|page| {
            let bounds = crate::cdp::window_bounds(page).ok();
            if crate::cdp::bring_to_front(page).is_ok() {
                bounds
            } else {
                None
            }
        });
        let cdp_focused = page.is_some() && cdp_bounds.is_some();
        // Focusing a browser window is part of browser control, not computer
        // use. It must keep working while the desktop tools stay disabled.
        if self.desktop.is_none() {
            self.desktop = Some(crate::desktop::Desktop::detect(&self.state.computer_use));
        }
        let desktop = self
            .desktop
            .as_mut()
            .ok_or_else(|| crate::YTrayError::DesktopUnavailable("桌面后端初始化失败".into()))?;
        if let Some((x, y, width, height)) = cdp_bounds {
            desktop.set_target_rect(x, y, width, height);
        }
        // CDP focuses the page but does not raise a native X11 window; the WM
        // can still keep another app on top. Raise and record the target too.
        if cdp_focused && desktop.session == crate::desktop::SessionKind::X11 {
            let _ = desktop.activate_browser_instance(instance.process_id, &instance.dock_badge);
            return Ok(());
        }
        if cdp_focused {
            return Ok(());
        }
        desktop.activate_browser_instance(instance.process_id, &instance.dock_badge)
    }

    /// Periodic refresh: process liveness, page titles, thumbnails.
    pub fn tick(&mut self) -> bool {
        let mut changed = self.reconcile_processes();
        changed |= self.refresh_titles();
        self.save_if(changed)
    }

    pub fn tick_thumbnails(&mut self) -> bool {
        let mut changed = false;
        for instance in self
            .state
            .instances
            .iter()
            .filter(|instance| instance.status == InstanceStatus::Running)
            .map(|instance| instance.id)
            .collect::<Vec<_>>()
        {
            if self.thumbnail_in_flight.contains(&instance) || self.launching.contains(&instance) {
                continue;
            }
            changed |= self.refresh_thumbnail(instance, false);
        }
        self.save_if(changed)
    }

    fn save_if(&mut self, changed: bool) -> bool {
        if changed {
            let _ = self.save();
        }
        changed
    }

    fn reconcile_processes(&mut self) -> bool {
        let mut changed = false;
        for instance in self.state.instances.iter_mut() {
            if instance.status == InstanceStatus::Running
                && !self.launching.contains(&instance.id)
                && !launcher::process_alive(instance.process_id)
            {
                instance.status = InstanceStatus::Stopped;
                changed = true;
            }
        }
        changed
    }

    fn refresh_titles(&mut self) -> bool {
        let now = Instant::now();
        let due: Vec<Uuid> = self
            .state
            .instances
            .iter()
            .filter(|instance| instance.status == InstanceStatus::Running)
            .filter(|instance| {
                self.last_title_check
                    .get(&instance.id)
                    .is_none_or(|instant| now.duration_since(*instant) >= TITLE_REFRESH)
            })
            .map(|instance| instance.id)
            .collect();
        let mut changed = false;
        for id in due {
            changed |= self.refresh_instance_page_state(id, false);
        }
        changed
    }

    fn refresh_instance_page_state(&mut self, id: Uuid, force: bool) -> bool {
        let Some(instance) = self
            .state
            .instances
            .iter()
            .find(|instance| instance.id == id)
            .cloned()
        else {
            return false;
        };
        if !force && instance.status != InstanceStatus::Running {
            return false;
        }
        self.last_title_check.insert(id, Instant::now());
        let Some((title, url)) = crate::screenshot::page_title(instance.debug_port) else {
            return false;
        };
        let mut changed = false;
        if let Some(record) = self
            .state
            .instances
            .iter_mut()
            .find(|record| record.id == id)
        {
            if record.last_page_title.as_deref() != Some(title.as_str()) {
                record.last_page_title = Some(title);
                changed = true;
            }
            if record.last_page_url.as_deref() != Some(url.as_str()) {
                record.last_page_url = Some(url);
                changed = true;
            }
        }
        changed
    }

    fn refresh_thumbnail(&mut self, id: Uuid, force: bool) -> bool {
        let now = Instant::now();
        if !force {
            let due = self
                .last_thumbnail_attempt
                .get(&id)
                .is_none_or(|instant| now.duration_since(*instant) >= THUMBNAIL_REFRESH);
            if !due {
                return false;
            }
        }
        let Some(instance) = self
            .state
            .instances
            .iter()
            .find(|instance| instance.id == id)
            .cloned()
        else {
            return false;
        };
        if instance.status != InstanceStatus::Running {
            return false;
        }
        self.last_thumbnail_attempt.insert(id, now);
        self.thumbnail_in_flight.insert(id);
        let destination = self
            .application_directory
            .join("Thumbnails")
            .join(format!("{id}.png"));
        let captured = crate::screenshot::capture_thumbnail(instance.debug_port, &destination);
        self.thumbnail_in_flight.remove(&id);
        let Ok(Some(path)) = captured else {
            return false;
        };
        if let Some(record) = self
            .state
            .instances
            .iter_mut()
            .find(|record| record.id == id)
        {
            record.thumbnail_path = Some(path);
            record.thumbnail_updated_at = Some(Utc::now());
            return true;
        }
        false
    }

    pub fn set_mcp_status(&mut self, running: bool, port: u16, message: impl Into<String>) {
        self.mcp = McpStatus {
            running,
            port,
            message: message.into(),
        };
    }

    pub fn instance(&self, id: Uuid) -> Option<&BrowserInstance> {
        self.state
            .instances
            .iter()
            .find(|instance| instance.id == id)
    }
}

pub fn require_runtime_binary(engine: &Engine) -> Result<PathBuf> {
    engine
        .default_runtime()
        .map(|runtime| runtime.executable_path.clone())
        .ok_or_else(|| crate::YTrayError::LaunchFailed("没有可用的浏览器".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{BrowserRuntime, RuntimeSource};

    fn engine(tag: &str) -> Engine {
        let directory = std::env::temp_dir().join(format!("ytray-engine-{tag}-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let mut engine = Engine::load(directory).unwrap();
        engine.state.runtimes = vec![BrowserRuntime::new(
            "Google Chrome",
            "145.0.0",
            PathBuf::from("/bin/true"),
            RuntimeSource::Local,
            Some(crate::models::BrowserKind::Chrome),
        )];
        engine.state.settings.default_runtime_id = Some(engine.state.runtimes[0].id);
        engine
    }

    #[test]
    fn badges_do_not_reuse_running_letters() {
        let mut engine = engine("badge");
        assert_eq!(engine.next_badge(), "A");
        let mut instance = sample_instance(&engine, "A");
        engine.state.instances.push(instance.clone());
        assert_eq!(engine.next_badge(), "B");
        instance.dock_badge = "C".into();
        engine.state.instances.push(instance);
        assert_eq!(engine.next_badge(), "B");
        let dir = engine.application_directory.clone();
        drop(engine);
        std::fs::remove_dir_all(dir).ok();
    }

    fn sample_instance(engine: &Engine, badge: &str) -> BrowserInstance {
        BrowserInstance {
            id: Uuid::new_v4(),
            name: "实例".into(),
            runtime_id: engine.state.runtimes[0].id,
            runtime_name: "Google Chrome".into(),
            runtime_version: "145".into(),
            runtime_kind: crate::models::BrowserKind::Chrome,
            mode: LaunchMode::Quick,
            process_id: 4_000_000_000,
            debug_port: 9222,
            profile_path: PathBuf::from("/tmp/p"),
            start_url: "about:blank".into(),
            started_at: Utc::now(),
            status: InstanceStatus::Running,
            last_screenshot_path: None,
            thumbnail_path: None,
            thumbnail_updated_at: None,
            last_page_title: None,
            last_page_url: None,
            dock_badge: badge.into(),
            settings: LaunchSettings::default(),
            plugin_ids: Vec::new(),
            deferred_startup_url: None,
        }
    }

    #[test]
    fn reconcile_marks_dead_processes_stopped() {
        let mut engine = engine("reconcile");
        let instance = sample_instance(&engine, "A");
        engine.state.instances.push(instance);
        assert!(engine.reconcile_processes());
        assert_eq!(engine.state.instances[0].status, InstanceStatus::Stopped);
        let dir = engine.application_directory.clone();
        drop(engine);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn disabled_plugins_are_not_selected() {
        let mut engine = engine("plugins");
        let mut plugin =
            BrowserPlugin::new("Yakit Browser Agent", "1.0.0", PathBuf::from("/tmp/ext"), 3);
        plugin.enabled = false;
        let id = plugin.id;
        engine.state.plugins.push(plugin);
        engine.state.settings.plugin_ids = vec![id];
        assert!(engine.plugins_for(&[id], LaunchMode::Quick).is_empty());
        assert!(engine.plugins_for(&[id], LaunchMode::Isolated).is_empty());
        let dir = engine.application_directory.clone();
        drop(engine);
        std::fs::remove_dir_all(dir).ok();
    }
}
