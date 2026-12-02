use std::fs;
use std::path::Path;

use crate::error::{IoContext, Result};
use crate::paths;

const DESKTOP_TEMPLATE: &str = "[Desktop Entry]
Type=Application
Name=YTray
Comment=多身份浏览器实例工作台
Exec={exec}
Icon=io.yaklang.ytray
Terminal=false
Categories=Network;WebBrowser;
X-GNOME-Autostart-enabled=true
StartupNotify=false
";

/// Resolve the command used for autostart. Inside an AppImage the binary path
/// points into the mounted image, so `$APPIMAGE` is the stable entry point.
pub fn autostart_executable() -> String {
    if let Some(appimage) = std::env::var_os("APPIMAGE") {
        let path = std::path::PathBuf::from(appimage);
        if path.is_file() {
            return format!("{} --hidden", quote_exec(&path.display().to_string()));
        }
    }
    format!(
        "{} --hidden",
        quote_exec(&paths::current_exe().display().to_string())
    )
}

fn quote_exec(value: &str) -> String {
    if value
        .chars()
        .any(|c| c.is_whitespace() || c == '"' || c == '\'')
    {
        format!("\"{}\"", value.replace('"', "\\\""))
    } else {
        value.to_string()
    }
}

pub fn is_enabled() -> bool {
    paths::autostart_file().is_file()
}

pub fn enable() -> Result<()> {
    let path = paths::autostart_file();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).ctx(parent.to_path_buf())?;
    }
    let contents = DESKTOP_TEMPLATE.replace("{exec}", &autostart_executable());
    fs::write(&path, contents).ctx(path.clone())?;
    Ok(())
}

pub fn disable() -> Result<()> {
    let path = paths::autostart_file();
    if path.exists() {
        fs::remove_file(&path).ctx(path)?;
    }
    Ok(())
}

pub fn set_enabled(enabled: bool) -> Result<()> {
    if enabled {
        enable()
    } else {
        disable()
    }
}

/// The `.desktop` file YTray ships for application menus. Kept next to the
/// autostart file so packaging scripts and the app agree on one source.
pub const APPLICATION_DESKTOP: &str = "[Desktop Entry]
Type=Application
Name=YTray
GenericName=Browser Instance Workbench
Comment=多身份浏览器实例工作台
Exec=ytray %U
Icon=io.yaklang.ytray
Terminal=false
Categories=Network;WebBrowser;
StartupWMClass=io.yaklang.ytray
";

pub fn verify_autostart_file(path: &Path) -> Result<()> {
    let contents = fs::read_to_string(path).ctx(path.to_path_buf())?;
    if !contents.contains("[Desktop Entry]") || !contents.contains("Exec=") {
        return Err(crate::YTrayError::Other(format!(
            "{} 不是有效的 desktop entry",
            path.display()
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_template_is_valid_ini_shape() {
        let rendered = DESKTOP_TEMPLATE.replace("{exec}", "/usr/bin/ytray --hidden");
        assert!(rendered.starts_with("[Desktop Entry]"));
        assert!(rendered.contains("Exec=/usr/bin/ytray --hidden"));
        assert!(rendered.contains("X-GNOME-Autostart-enabled=true"));
    }

    #[test]
    fn quoting_handles_spaces() {
        assert_eq!(quote_exec("/opt/My App/ytray"), "\"/opt/My App/ytray\"");
        assert_eq!(quote_exec("/usr/bin/ytray"), "/usr/bin/ytray");
    }
}
