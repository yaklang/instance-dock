//! SVG icons copied from the Windows WPF geometry resources. They are written
//! next to state.json on first launch so GPUI can load them by path, including
//! inside an AppImage where the source tree is unavailable.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use gpui::{AssetSource, SharedString};

const NAV: &[(&str, &str)] = &[
    (
        "overview",
        include_str!("../../assets/icons/nav/overview.svg"),
    ),
    (
        "instances",
        include_str!("../../assets/icons/nav/instances.svg"),
    ),
    (
        "environments",
        include_str!("../../assets/icons/nav/environments.svg"),
    ),
    (
        "runtimes",
        include_str!("../../assets/icons/nav/runtimes.svg"),
    ),
    (
        "network",
        include_str!("../../assets/icons/nav/network.svg"),
    ),
    (
        "plugins",
        include_str!("../../assets/icons/nav/plugins.svg"),
    ),
    ("mcp", include_str!("../../assets/icons/nav/mcp.svg")),
    ("system", include_str!("../../assets/icons/nav/system.svg")),
    (
        "settings",
        include_str!("../../assets/icons/nav/settings.svg"),
    ),
    ("logs", include_str!("../../assets/icons/nav/logs.svg")),
];

const THEME: &[(&str, &str)] = &[
    (
        "system",
        include_str!("../../assets/icons/theme/system.svg"),
    ),
    ("light", include_str!("../../assets/icons/theme/light.svg")),
    ("dark", include_str!("../../assets/icons/theme/dark.svg")),
];

const WINDOW: &[(&str, &str)] = &[
    ("min", include_str!("../../assets/icons/window/min.svg")),
    ("max", include_str!("../../assets/icons/window/max.svg")),
    ("close", include_str!("../../assets/icons/window/close.svg")),
];

/// GPUI resolves `svg().path(...)` through an AssetSource, not the filesystem.
/// Read icons from the user's data directory so one binary works in a
/// worktree, an AppImage, or a package install.
pub struct YtrayAssets {
    root: PathBuf,
}

impl YtrayAssets {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            root: data_dir.to_path_buf(),
        }
    }
}

impl AssetSource for YtrayAssets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if path.contains("..") {
            return Ok(None);
        }
        let path = Path::new(path);
        let path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.root.join(path)
        };
        match std::fs::read(&path) {
            Ok(bytes) => Ok(Some(Cow::Owned(bytes))),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(anyhow::anyhow!("读取图标 {} 失败：{error}", path.display())),
        }
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        let directory = self.root.join(path);
        let mut names = Vec::new();
        if let Ok(entries) = std::fs::read_dir(directory) {
            for entry in entries.flatten() {
                names.push(SharedString::from(
                    entry.path().to_string_lossy().to_string(),
                ));
            }
        }
        Ok(names)
    }
}

pub fn root(data_dir: &Path) -> PathBuf {
    data_dir.join("icons")
}

pub fn install(data_dir: &Path) {
    for (group, entries) in [("nav", NAV), ("theme", THEME), ("window", WINDOW)] {
        let directory = root(data_dir).join(group);
        if std::fs::create_dir_all(&directory).is_err() {
            continue;
        }
        for (name, contents) in entries {
            let path = directory.join(format!("{name}.svg"));
            let current = std::fs::read_to_string(&path).ok();
            if current.as_deref() != Some(*contents) {
                let _ = std::fs::write(&path, contents);
            }
        }
    }
}

pub fn path(data_dir: &Path, group: &str, name: &str) -> PathBuf {
    root(data_dir).join(group).join(format!("{name}.svg"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_nav_theme_and_window_icons() {
        let dir = std::env::temp_dir().join(format!("ytray-icons-{}", uuid::Uuid::new_v4()));
        install(&dir);
        assert!(path(&dir, "nav", "overview").is_file());
        assert!(path(&dir, "theme", "dark").is_file());
        assert!(path(&dir, "window", "close").is_file());
        let _ = std::fs::remove_dir_all(dir);
    }
}
