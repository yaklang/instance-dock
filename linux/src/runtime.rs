use std::path::{Path, PathBuf};

use crate::models::{probe_browser, BrowserKind, BrowserRuntime, RuntimeSource};

/// Well-known Linux browser entry points. Order matters: stable builds first.
const CANDIDATES: &[(&str, BrowserKind)] = &[
    ("google-chrome-stable", BrowserKind::Chrome),
    ("google-chrome", BrowserKind::Chrome),
    ("google-chrome-beta", BrowserKind::ChromeBeta),
    ("google-chrome-unstable", BrowserKind::ChromeCanary),
    ("chrome", BrowserKind::Chrome),
    ("chromium", BrowserKind::Chromium),
    ("chromium-browser", BrowserKind::Chromium),
    ("microsoft-edge-stable", BrowserKind::Edge),
    ("microsoft-edge", BrowserKind::Edge),
    ("brave-browser", BrowserKind::Brave),
    ("chrome-for-testing", BrowserKind::ChromeForTesting),
];

const ABSOLUTE_CANDIDATES: &[&str] = &[
    "/opt/google/chrome/chrome",
    "/opt/google/chrome-beta/chrome",
    "/opt/google/chrome-unstable/chrome",
    "/opt/chromium/chrome",
    "/opt/microsoft/msedge/msedge",
    "/opt/brave.com/brave/brave",
    "/snap/bin/chromium",
    "/var/lib/flatpak/exports/bin/com.google.Chrome",
    "/var/lib/flatpak/exports/bin/org.chromium.Chromium",
    "/var/lib/flatpak/exports/bin/com.microsoft.Edge",
    "/var/lib/flatpak/exports/bin/com.brave.Browser",
];

fn search_paths() -> Vec<PathBuf> {
    let mut directories: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|value| std::env::split_paths(&value).collect())
        .unwrap_or_default();
    if let Some(home) = dirs::home_dir() {
        directories.push(home.join(".local/bin"));
        directories.push(home.join("Applications"));
    }
    directories
}

fn is_flatpak_wrapper(path: &Path) -> bool {
    path.to_string_lossy().contains("/flatpak/exports/bin/")
}

/// Discover Chromium-family browsers from PATH and known absolute locations.
/// Duplicate real paths are collapsed, preferring PATH order.
pub fn discover() -> Vec<BrowserRuntime> {
    let mut found: Vec<BrowserRuntime> = Vec::new();
    let mut seen: Vec<PathBuf> = Vec::new();

    let mut consider = |path: PathBuf, expected: Option<BrowserKind>| {
        if !crate::models::is_executable_file(&path) {
            return;
        }
        let canonical = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if seen.contains(&canonical) {
            return;
        }
        let Some((product, version)) = probe_browser(&path) else {
            return;
        };
        let kind = expected
            .filter(|kind| !matches!(kind, BrowserKind::Chrome | BrowserKind::Chromium))
            .unwrap_or_else(|| {
                BrowserKind::infer(
                    &path.to_string_lossy(),
                    &path.to_string_lossy(),
                    Some(&product),
                )
            });
        // A stable Chrome binary reported as "Chromium" is still Chromium, so
        // the inferred kind stands regardless of the product string.
        seen.push(canonical);
        found.push(BrowserRuntime::new(
            kind.title(),
            version,
            path,
            RuntimeSource::System,
            Some(kind),
        ));
    };

    for directory in search_paths() {
        for (name, kind) in CANDIDATES {
            consider(directory.join(name), Some(*kind));
        }
    }
    for path in ABSOLUTE_CANDIDATES {
        let path = PathBuf::from(path);
        let kind = if is_flatpak_wrapper(&path) {
            None
        } else {
            Some(BrowserKind::infer(
                &path.to_string_lossy(),
                &path.to_string_lossy(),
                None,
            ))
        };
        consider(path, kind);
    }

    found.sort_by_key(|runtime| (runtime.kind() as u8, runtime.executable_path.clone()));
    found
}

/// Inspect a user-selected path: either an executable or a directory that
/// contains one (for extracted Chrome for Testing layouts).
pub fn inspect_selected(path: &Path) -> Option<BrowserRuntime> {
    let mut executable = if path.is_dir() {
        None
    } else {
        Some(path.to_path_buf())
    };
    if path.is_dir() {
        for nested in [
            "chrome",
            "chromium",
            "google-chrome",
            "msedge",
            "brave",
            "chrome-linux64/chrome",
            "chrome-linux/chrome",
        ] {
            let candidate = path.join(nested);
            if crate::models::is_executable_file(&candidate) {
                executable = Some(candidate);
                break;
            }
        }
    }
    let executable = executable?;
    let (product, version) = probe_browser(&executable)?;
    let kind = BrowserKind::infer(
        &path.to_string_lossy(),
        &executable.to_string_lossy(),
        Some(&product),
    );
    Some(BrowserRuntime::new(
        kind.title(),
        version,
        executable,
        RuntimeSource::Local,
        Some(kind),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_does_not_panic_without_browsers() {
        let runtimes = discover();
        for runtime in &runtimes {
            assert!(runtime.is_executable());
        }
    }

    #[test]
    fn selected_path_rejects_non_executables() {
        let temp = std::env::temp_dir().join(format!("ytray-runtime-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp).unwrap();
        assert!(inspect_selected(&temp).is_none());
        std::fs::remove_dir_all(temp).ok();
    }
}
