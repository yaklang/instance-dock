use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum RuntimeSource {
    Managed,
    Local,
    #[default]
    System,
}

impl RuntimeSource {
    pub fn title(self) -> &'static str {
        match self {
            RuntimeSource::Managed => "YTray 安装",
            RuntimeSource::Local => "自定义路径",
            RuntimeSource::System => "系统环境",
        }
    }

    pub fn mcp_name(self) -> &'static str {
        match self {
            RuntimeSource::Managed => "managed",
            RuntimeSource::Local => "local",
            RuntimeSource::System => "system",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BrowserKind {
    Chrome,
    ChromeBeta,
    ChromeCanary,
    ChromeForTesting,
    Chromium,
    Edge,
    Brave,
    #[default]
    #[serde(other)]
    Unknown,
}

impl BrowserKind {
    pub fn title(self) -> &'static str {
        match self {
            BrowserKind::Chrome => "Google Chrome",
            BrowserKind::ChromeBeta => "Chrome Beta",
            BrowserKind::ChromeCanary => "Chrome Canary",
            BrowserKind::ChromeForTesting => "Chrome for Testing",
            BrowserKind::Chromium => "Chromium",
            BrowserKind::Edge => "Microsoft Edge",
            BrowserKind::Brave => "Brave",
            BrowserKind::Unknown => "Chromium 内核浏览器",
        }
    }

    /// Same spelling as the macOS `BrowserKind` raw values, used by MCP.
    pub fn mcp_name(self) -> &'static str {
        match self {
            BrowserKind::Chrome => "chrome",
            BrowserKind::ChromeBeta => "chromeBeta",
            BrowserKind::ChromeCanary => "chromeCanary",
            BrowserKind::ChromeForTesting => "chromeForTesting",
            BrowserKind::Chromium => "chromium",
            BrowserKind::Edge => "edge",
            BrowserKind::Brave => "brave",
            BrowserKind::Unknown => "unknown",
        }
    }

    /// Mirror of the macOS/Windows inference order: product metadata first,
    /// then path heuristics. `product` is the `--version` output.
    pub fn infer(name: &str, path: &str, product: Option<&str>) -> BrowserKind {
        let metadata = format!("{} {}", name, product.unwrap_or("")).to_lowercase();
        if metadata.contains("chrome for testing") {
            return BrowserKind::ChromeForTesting;
        }
        if metadata.contains("microsoft edge") {
            return BrowserKind::Edge;
        }
        if metadata.contains("brave") {
            return BrowserKind::Brave;
        }
        if metadata.contains("canary") {
            return BrowserKind::ChromeCanary;
        }
        if metadata.contains("beta") {
            return BrowserKind::ChromeBeta;
        }
        if metadata.contains("chromium") {
            return BrowserKind::Chromium;
        }
        if metadata.contains("google chrome") {
            return BrowserKind::Chrome;
        }
        let value = format!("{} {}", name, path).to_lowercase();
        if value.contains("for testing") || value.contains("chrome-for-testing") {
            return BrowserKind::ChromeForTesting;
        }
        if value.contains("brave") {
            return BrowserKind::Brave;
        }
        if value.contains("microsoft-edge")
            || value.contains("microsoft edge")
            || value.ends_with("/edge")
        {
            return BrowserKind::Edge;
        }
        if value.contains("canary") {
            return BrowserKind::ChromeCanary;
        }
        if value.contains("beta") {
            return BrowserKind::ChromeBeta;
        }
        if value.contains("chromium") || value.contains("chromium-browser") {
            return BrowserKind::Chromium;
        }
        BrowserKind::Chrome
    }

    /// Chrome stable, beta and canary refuse command-line extension loading on
    /// recent builds. Chromium, Edge, Brave and Chrome for Testing keep it.
    pub fn supports_command_line_extensions(self) -> bool {
        !matches!(
            self,
            BrowserKind::Chrome | BrowserKind::ChromeBeta | BrowserKind::ChromeCanary
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BrowserRuntime {
    pub id: Uuid,
    pub name: String,
    pub version: String,
    pub architecture: String,
    pub executable_path: PathBuf,
    pub source: RuntimeSource,
    #[serde(default)]
    pub browser_kind: Option<BrowserKind>,
    pub created_at: DateTime<Utc>,
}

impl BrowserRuntime {
    pub fn new(
        name: impl Into<String>,
        version: impl Into<String>,
        executable_path: PathBuf,
        source: RuntimeSource,
        browser_kind: Option<BrowserKind>,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            version: version.into(),
            architecture: std::env::consts::ARCH.to_string(),
            executable_path,
            source,
            browser_kind,
            created_at: Utc::now(),
        }
    }

    pub fn kind(&self) -> BrowserKind {
        self.browser_kind.unwrap_or_else(|| {
            BrowserKind::infer(
                &self.name,
                &self.executable_path.to_string_lossy(),
                Some(&self.version),
            )
        })
    }

    pub fn display_title(&self) -> &'static str {
        self.kind().title()
    }

    pub fn version_label(&self) -> &str {
        if self.version.trim().is_empty() {
            "版本未知"
        } else {
            &self.version
        }
    }

    pub fn major_version(&self) -> Option<u32> {
        self.version
            .split(['.', ' '])
            .next()
            .and_then(|value| value.parse().ok())
    }

    pub fn is_executable(&self) -> bool {
        is_executable_file(&self.executable_path)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BrowserPlugin {
    pub id: Uuid,
    pub name: String,
    pub version: String,
    pub path: PathBuf,
    #[serde(default)]
    pub icon_path: Option<PathBuf>,
    #[serde(default)]
    pub manifest_version: i64,
    pub enabled: bool,
    #[serde(default)]
    pub pin_to_toolbar: Option<bool>,
    pub created_at: DateTime<Utc>,
}

impl BrowserPlugin {
    pub fn new(
        name: impl Into<String>,
        version: impl Into<String>,
        path: PathBuf,
        manifest_version: i64,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            version: version.into(),
            path,
            icon_path: None,
            manifest_version,
            enabled: true,
            pin_to_toolbar: Some(true),
            created_at: Utc::now(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProxyPreset {
    pub id: Uuid,
    pub server: String,
    pub remark: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
    pub last_used_at: DateTime<Utc>,
}

impl ProxyPreset {
    pub fn new(
        server: impl Into<String>,
        remark: impl Into<String>,
        username: impl Into<String>,
        password: impl Into<String>,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            server: server.into(),
            remark: remark.into(),
            username: username.into(),
            password: password.into(),
            last_used_at: Utc::now(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ProxyScheme {
    #[default]
    Http,
    Https,
}

impl ProxyScheme {
    pub fn raw(self) -> &'static str {
        match self {
            ProxyScheme::Http => "http",
            ProxyScheme::Https => "https",
        }
    }

    pub fn default_port(self) -> u16 {
        match self {
            ProxyScheme::Http => 80,
            ProxyScheme::Https => 443,
        }
    }
}

/// Parsed HTTP(S) proxy endpoint. Accepts values with or without a scheme and
/// with optional credentials, matching `HTTPProxyAddress` on macOS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyEndpoint {
    pub scheme: ProxyScheme,
    pub host: String,
    pub port: u16,
}

impl ProxyEndpoint {
    pub fn server(&self) -> String {
        format!("{}://{}:{}", self.scheme.raw(), self.host, self.port)
    }
}

pub fn split_proxy_server(value: &str) -> crate::Result<ProxyEndpoint> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(crate::YTrayError::InvalidProxy("代理地址为空".into()));
    }
    let (scheme, rest) = if let Some(rest) = trimmed.strip_prefix("https://") {
        (ProxyScheme::Https, rest)
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        (ProxyScheme::Http, rest)
    } else if trimmed.contains("://") {
        return Err(crate::YTrayError::InvalidProxy(format!(
            "不支持的代理协议：{trimmed}"
        )));
    } else {
        (ProxyScheme::Http, trimmed)
    };
    // Drop credentials and path fragments.
    let authority = rest.split('/').next().unwrap_or(rest);
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    let (host, port) = if let Some(stripped) = authority.strip_prefix('[') {
        match stripped.split_once(']') {
            Some((host, remainder)) => {
                let port = remainder.trim_start_matches(':');
                (host.to_string(), port)
            }
            None => {
                return Err(crate::YTrayError::InvalidProxy(format!(
                    "代理地址无效：{trimmed}"
                )))
            }
        }
    } else if let Some((host, port)) = authority.rsplit_once(':') {
        if port.chars().all(|c| c.is_ascii_digit()) && !port.is_empty() {
            (host.to_string(), port)
        } else {
            (authority.to_string(), "")
        }
    } else {
        (authority.to_string(), "")
    };
    if host.is_empty() {
        return Err(crate::YTrayError::InvalidProxy(format!(
            "代理主机为空：{trimmed}"
        )));
    }
    let port = if port.is_empty() {
        scheme.default_port()
    } else {
        port.parse::<u16>()
            .map_err(|_| crate::YTrayError::InvalidProxy(format!("代理端口无效：{trimmed}")))?
    };
    if port == 0 {
        return Err(crate::YTrayError::InvalidProxy(format!(
            "代理端口无效：{trimmed}"
        )));
    }
    Ok(ProxyEndpoint { scheme, host, port })
}

/// Normalized `scheme://host:port` form, with scoped IPv6 brackets preserved.
impl ProxyEndpoint {
    pub fn normalized(&self) -> String {
        if self.host.contains(':') {
            format!("{}://[{}]:{}", self.scheme.raw(), self.host, self.port)
        } else {
            self.server()
        }
    }
}

pub fn normalize_proxy_server(value: &str) -> crate::Result<String> {
    Ok(split_proxy_server(value)?.normalized())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LaunchMode {
    #[default]
    Quick,
    Custom,
    Isolated,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TemplatePermissions {
    #[serde(default = "default_true")]
    pub notifications: bool,
    #[serde(default = "default_true")]
    pub geolocation: bool,
    #[serde(default = "default_true")]
    pub camera: bool,
    #[serde(default = "default_true")]
    pub microphone: bool,
    #[serde(default = "default_true")]
    pub clipboard: bool,
}

impl Default for TemplatePermissions {
    fn default() -> Self {
        Self {
            notifications: true,
            geolocation: true,
            camera: true,
            microphone: true,
            clipboard: true,
        }
    }
}

/// A reusable browser environment: locale, timezone, window size and site
/// permissions. Applying one copies the values into `LaunchSettings`, so every
/// instance keeps an immutable record of the template it was launched with.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BrowserTemplate {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub region: String,
    #[serde(default)]
    pub language: String,
    #[serde(default)]
    pub timezone: String,
    #[serde(default)]
    pub viewport_width: u32,
    #[serde(default)]
    pub viewport_height: u32,
    #[serde(default)]
    pub permissions: TemplatePermissions,
    pub created_at: DateTime<Utc>,
}

impl BrowserTemplate {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            region: String::new(),
            language: "en-US".into(),
            timezone: String::new(),
            viewport_width: 1280,
            viewport_height: 800,
            permissions: TemplatePermissions::default(),
            created_at: Utc::now(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LaunchSettings {
    pub configuration_version: u32,
    #[serde(default)]
    pub default_runtime_id: Option<Uuid>,
    #[serde(default)]
    pub profile_root: Option<PathBuf>,
    pub home_url: String,
    pub debug_port: u16,
    #[serde(default)]
    pub proxy_server: String,
    #[serde(default)]
    pub proxy_username: String,
    #[serde(default)]
    pub proxy_password: String,
    #[serde(default)]
    pub proxy_scheme: ProxyScheme,
    #[serde(default)]
    pub additional_flags: String,
    #[serde(default = "default_true")]
    pub colorize_browser_instances: bool,
    #[serde(default = "default_true")]
    pub check_for_app_updates: bool,
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default = "default_true")]
    pub restrict_webrtc: bool,
    #[serde(default = "default_true")]
    pub ignore_certificate_errors: bool,
    #[serde(default = "default_true")]
    pub disable_notifications: bool,
    #[serde(default = "default_true")]
    pub use_test_type: bool,
    #[serde(default)]
    pub plugin_ids: Vec<Uuid>,
    #[serde(default)]
    pub template_name: String,
    #[serde(default)]
    pub language: String,
    #[serde(default)]
    pub timezone: String,
    #[serde(default)]
    pub viewport_width: u32,
    #[serde(default)]
    pub viewport_height: u32,
    #[serde(default)]
    pub permissions: TemplatePermissions,
}

fn default_true() -> bool {
    true
}

fn default_theme() -> String {
    "system".into()
}

impl Default for LaunchSettings {
    fn default() -> Self {
        Self {
            configuration_version: 1,
            default_runtime_id: None,
            profile_root: None,
            home_url: "chrome://newtab".into(),
            debug_port: 9222,
            proxy_server: String::new(),
            proxy_username: String::new(),
            proxy_password: String::new(),
            proxy_scheme: ProxyScheme::Http,
            additional_flags: String::new(),
            colorize_browser_instances: true,
            check_for_app_updates: true,
            theme: "system".into(),
            restrict_webrtc: true,
            ignore_certificate_errors: true,
            disable_notifications: true,
            use_test_type: true,
            plugin_ids: Vec::new(),
            template_name: String::new(),
            language: String::new(),
            timezone: String::new(),
            viewport_width: 0,
            viewport_height: 0,
            permissions: TemplatePermissions::default(),
        }
    }
}

impl LaunchSettings {
    /// Argument prefixes that would break instance isolation, proxy routing or
    /// the debug channel. Mirrors `LaunchSettings.blockedCustomPrefixes`.
    pub const BLOCKED_PREFIXES: [&'static str; 12] = [
        "--user-data-dir",
        "--remote-debugging-address",
        "--remote-debugging-port",
        "--load-extension",
        "--disable-extensions-except",
        "--install-autogenerated-theme",
        "--proxy-server",
        "--no-proxy-server",
        "--proxy-pac-url",
        "--proxy-auto-detect",
        "--proxy-bypass-list",
        "--restore-last-session",
    ];

    pub fn uses_proxy(&self) -> bool {
        !self.proxy_server.trim().is_empty()
    }

    pub fn proxy_endpoint(&self) -> crate::Result<Option<ProxyEndpoint>> {
        if !self.uses_proxy() {
            return Ok(None);
        }
        split_proxy_server(&self.proxy_server).map(Some)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum InstanceStatus {
    #[default]
    Running,
    Stopped,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserInstance {
    pub id: Uuid,
    pub name: String,
    pub runtime_id: Uuid,
    pub runtime_name: String,
    pub runtime_version: String,
    pub runtime_kind: BrowserKind,
    pub mode: LaunchMode,
    pub process_id: u32,
    pub debug_port: u16,
    pub profile_path: PathBuf,
    pub start_url: String,
    pub started_at: DateTime<Utc>,
    pub status: InstanceStatus,
    #[serde(default)]
    pub last_screenshot_path: Option<PathBuf>,
    #[serde(default)]
    pub thumbnail_path: Option<PathBuf>,
    #[serde(default)]
    pub thumbnail_updated_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub last_page_title: Option<String>,
    #[serde(default)]
    pub last_page_url: Option<String>,
    pub dock_badge: String,
    pub settings: LaunchSettings,
    #[serde(default)]
    pub plugin_ids: Vec<Uuid>,
    /// Startup address after a deferred (proxy-auth) launch. Cleared once the
    /// browser has navigated there.
    #[serde(default)]
    pub deferred_startup_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpSettings {
    pub enabled: bool,
    pub port: u16,
}

impl Default for McpSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            port: crate::MCP_PORT,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ComputerUseSettings {
    /// Desktop tools are opt-in: MCP callers can only use them when the user
    /// enabled computer use in YTray.
    pub enabled: bool,
    #[serde(default)]
    pub input_backend: Option<String>,
    #[serde(default)]
    pub screen_backend: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersistedState {
    pub version: u32,
    pub settings: LaunchSettings,
    #[serde(default)]
    pub runtimes: Vec<BrowserRuntime>,
    #[serde(default)]
    pub plugins: Vec<BrowserPlugin>,
    #[serde(default)]
    pub proxy_presets: Vec<ProxyPreset>,
    #[serde(default)]
    pub templates: Vec<BrowserTemplate>,
    #[serde(default)]
    pub instances: Vec<BrowserInstance>,
    #[serde(default)]
    pub mcp: McpSettings,
    #[serde(default)]
    pub computer_use: ComputerUseSettings,
}

impl Default for PersistedState {
    fn default() -> Self {
        Self {
            version: 1,
            settings: LaunchSettings::default(),
            runtimes: Vec::new(),
            plugins: Vec::new(),
            proxy_presets: Vec::new(),
            templates: Vec::new(),
            instances: Vec::new(),
            mcp: McpSettings::default(),
            computer_use: ComputerUseSettings::default(),
        }
    }
}

/// 1–2 ASCII letters, uppercased. Mirrors `DockBadgeLabel.normalize`.
pub fn normalize_badge(value: &str) -> crate::Result<String> {
    let normalized = value.trim().to_uppercase();
    let valid = (1..=2).contains(&normalized.chars().count())
        && normalized.chars().all(|c| c.is_ascii_uppercase());
    if !valid {
        return Err(crate::YTrayError::LaunchFailed(
            "角标只能是 1–2 个英文字母".into(),
        ));
    }
    Ok(normalized)
}

/// 1 → A, 26 → Z, 27 → AA. Mirrors `DockBadgeLabel.defaultLabel`.
pub fn default_badge(ordinal: usize) -> String {
    let mut value = ordinal.max(1);
    let mut result = String::new();
    loop {
        value -= 1;
        result.insert(0, char::from(b'A' + (value % 26) as u8));
        value /= 26;
        if value == 0 {
            break;
        }
    }
    result
}

/// Badge → identity color. Mirrors `BrowserIdentityColor.palette`.
pub fn identity_color(badge: &str) -> (u8, u8, u8) {
    const PALETTE: [(u8, u8, u8); 6] = [
        (242, 98, 21),
        (37, 99, 235),
        (22, 163, 74),
        (124, 58, 237),
        (190, 24, 93),
        (15, 118, 110),
    ];
    let ordinal: usize = badge.to_uppercase().chars().fold(0usize, |acc, c| {
        acc * 26 + (c as usize).saturating_sub(64).clamp(1, 26)
    });
    PALETTE[(ordinal.max(1) - 1) % PALETTE.len()]
}

pub fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    match std::fs::metadata(path) {
        Ok(metadata) => metadata.is_file() && metadata.permissions().mode() & 0o111 != 0,
        Err(_) => false,
    }
}

/// Reads `--version` from the candidate executable. Returns the plain version
/// token and the full product string.
pub fn probe_browser(path: &Path) -> Option<(String, String)> {
    let output = std::process::Command::new(path)
        .arg("--version")
        .output()
        .ok()?;
    let mut text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() {
        text = String::from_utf8_lossy(&output.stderr).trim().to_string();
    }
    if text.is_empty() {
        return None;
    }
    let product = text.clone();
    let version = text.split_whitespace().last().unwrap_or("").to_string();
    Some((product, version))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badge_labels_match_macos() {
        assert_eq!(default_badge(1), "A");
        assert_eq!(default_badge(26), "Z");
        assert_eq!(default_badge(27), "AA");
        assert_eq!(normalize_badge(" b ").unwrap(), "B");
        assert!(normalize_badge("ABC").is_err());
        assert!(normalize_badge("1").is_err());
    }

    #[test]
    fn identity_colors_are_stable() {
        assert_eq!(identity_color("A"), (242, 98, 21));
        assert_eq!(identity_color("B"), (37, 99, 235));
        assert_eq!(identity_color("G"), (242, 98, 21));
    }

    #[test]
    fn proxy_parsing_accepts_common_forms() {
        let endpoint = split_proxy_server("http://127.0.0.1:8080").unwrap();
        assert_eq!(endpoint.host, "127.0.0.1");
        assert_eq!(endpoint.port, 8080);
        assert_eq!(endpoint.scheme, ProxyScheme::Http);

        let endpoint = split_proxy_server("1.2.3.4:9000").unwrap();
        assert_eq!(endpoint.normalized(), "http://1.2.3.4:9000");

        let endpoint = split_proxy_server("https://user:pass@example.com").unwrap();
        assert_eq!(endpoint.host, "example.com");
        assert_eq!(endpoint.port, 443);

        assert!(split_proxy_server("").is_err());
        assert!(split_proxy_server("socks5://1.2.3.4:1080").is_err());
    }

    #[test]
    fn browser_kind_inference_prefers_product_metadata() {
        assert_eq!(
            BrowserKind::infer(
                "chrome",
                "/opt/chrome/chrome",
                Some("Google Chrome for Testing 145.0.1")
            ),
            BrowserKind::ChromeForTesting
        );
        assert_eq!(
            BrowserKind::infer("Chromium", "/usr/bin/chromium", None),
            BrowserKind::Chromium
        );
        assert_eq!(
            BrowserKind::infer("Brave", "/usr/bin/brave-browser", None),
            BrowserKind::Brave
        );
        assert_eq!(
            BrowserKind::infer("Google Chrome", "/usr/bin/google-chrome-stable", None),
            BrowserKind::Chrome
        );
    }
}
