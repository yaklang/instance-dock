use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::error::{IoContext, Result};

/// Development builds use an isolated data directory so real state is never
/// touched by tests or local UI work.
pub fn is_development() -> bool {
    std::env::var_os("YTRAY_DEV").is_some_and(|value| !value.is_empty())
}

fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"))
}

fn xdg_dir(env_key: &str, fallback: &str) -> PathBuf {
    std::env::var_os(env_key)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home().join(fallback))
}

pub fn data_dir() -> PathBuf {
    if let Some(value) = std::env::var_os("YTRAY_DATA_DIR") {
        if !value.is_empty() {
            return PathBuf::from(value);
        }
    }
    let name = if is_development() {
        "ytray-dev"
    } else {
        "ytray"
    };
    xdg_dir("XDG_DATA_HOME", ".local/share").join(name)
}

pub fn config_dir() -> PathBuf {
    let name = if is_development() {
        "ytray-dev"
    } else {
        "ytray"
    };
    xdg_dir("XDG_CONFIG_HOME", ".config").join(name)
}

pub fn state_file() -> PathBuf {
    data_dir().join("state.json")
}

pub fn profiles_dir() -> PathBuf {
    data_dir().join("Profiles")
}

pub fn plugins_dir() -> PathBuf {
    data_dir().join("Plugins")
}

pub fn proxy_auth_dir() -> PathBuf {
    data_dir().join("ProxyAuth")
}

pub fn screenshots_dir() -> PathBuf {
    data_dir().join("Screenshots")
}

pub fn thumbnails_dir() -> PathBuf {
    data_dir().join("Thumbnails")
}

pub fn logs_dir() -> PathBuf {
    data_dir().join("Logs")
}

pub fn autostart_file() -> PathBuf {
    xdg_dir("XDG_CONFIG_HOME", ".config")
        .join("autostart")
        .join(format!("{}.desktop", crate::APP_ID))
}

pub fn ensure_data_dirs() -> Result<()> {
    for directory in [
        data_dir(),
        profiles_dir(),
        plugins_dir(),
        proxy_auth_dir(),
        screenshots_dir(),
        thumbnails_dir(),
        logs_dir(),
    ] {
        fs::create_dir_all(&directory).ctx(directory)?;
    }
    Ok(())
}

/// Restrict a file to the current user. Matches the 0600 state file contract
/// used by the macOS implementation.
pub fn restrict_file(path: &Path) -> Result<()> {
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).ctx(path.to_path_buf())
}

pub fn restrict_directory(path: &Path) -> Result<()> {
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).ctx(path.to_path_buf())
}

pub fn thumbnail_file(instance_id: &uuid::Uuid) -> PathBuf {
    thumbnails_dir().join(format!("{instance_id}.png"))
}

pub fn current_exe() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("ytray"))
}

/// Stable launcher path for native messaging. Inside an AppImage the running
/// executable lives in a temporary mount; `$APPIMAGE` survives after YTray
/// exits, which matters because browsers outlive the launcher.
pub fn launcher_executable() -> PathBuf {
    std::env::var_os("APPIMAGE")
        .map(PathBuf::from)
        .filter(|path| path.is_file())
        .unwrap_or_else(current_exe)
}
