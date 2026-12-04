//! Bundled Yakit Browser Agent installation.
//!
//! Packages ship `usr/share/ytray/BundledExtension` next to the binary. The
//! first launch copies that archive into the managed plugin directory so a
//! fresh install already has the managed extension, mirroring macOS and
//! Windows. A marker records the archive SHA-256 so a newer package refreshes
//! the plugin while an unchanged package does not rewrite it on every launch.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::engine::Engine;
use crate::error::{IoContext, Result};
use crate::extensions::{self, ENTERPRISE_VARIANT, MANAGED_EXTENSION_NAME};
use crate::models::BrowserPlugin;
use crate::paths;

pub const BUNDLE_MARKER: &str = ".yakit-browser-agent.sha256";
pub const REMOVED_MARKER: &str = ".yakit-browser-agent.removed";
const DESCRIPTOR: &str = "bundled-extension.json";
const ARCHIVE: &str = "yakit-browser-agent.zip";
const UNPACKED: &str = "yakit-browser-agent";

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BundleDescriptor {
    pub version: String,
    pub variant: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub size: u64,
}

/// Locate the shipped extension bundle. `YTRAY_BUNDLED_EXTENSION_DIR` is the
/// development and test override; packaged builds resolve relative to the
/// executable (`usr/bin/ytray` → `usr/share/ytray/BundledExtension`).
pub fn locate() -> Option<PathBuf> {
    if let Some(value) = env::var_os("YTRAY_BUNDLED_EXTENSION_DIR") {
        let directory = PathBuf::from(value);
        if has_bundle(&directory) {
            return Some(directory);
        }
    }
    let executable = paths::current_exe();
    let bin = executable.parent()?;
    let candidates = [
        bin.join("BundledExtension"),
        bin.parent()
            .map(|prefix| prefix.join("share").join("ytray").join("BundledExtension"))?,
    ];
    candidates
        .into_iter()
        .find(|directory| has_bundle(directory))
}

fn has_bundle(directory: &Path) -> bool {
    directory.join(DESCRIPTOR).is_file()
        && (directory.join(ARCHIVE).is_file() || directory.join(UNPACKED).is_dir())
}

pub fn read_descriptor(directory: &Path) -> Result<BundleDescriptor> {
    let path = directory.join(DESCRIPTOR);
    let data = fs::read(&path).ctx(path.clone())?;
    serde_json::from_slice(&data).map_err(|error| {
        crate::YTrayError::ExtensionInstallFailed(format!("{} 无效：{error}", path.display()))
    })
}

pub fn is_removed(plugins_root: &Path) -> bool {
    plugins_root.join(REMOVED_MARKER).is_file()
}

pub fn mark_removed(plugins_root: &Path) {
    let _ = fs::create_dir_all(plugins_root);
    let _ = fs::write(plugins_root.join(REMOVED_MARKER), b"removed\n");
}

pub fn clear_removed(plugins_root: &Path) {
    let _ = fs::remove_file(plugins_root.join(REMOVED_MARKER));
}

/// Install or refresh the bundled extension. Returns the installed version
/// when this call changed anything, and `None` when the bundle is already
/// current or the user removed the managed plugin.
pub fn install_into(
    engine: &mut Engine,
    bundle: &Path,
    plugins_root: &Path,
) -> Result<Option<String>> {
    let descriptor = read_descriptor(bundle)?;
    if descriptor.variant != ENTERPRISE_VARIANT {
        return Err(crate::YTrayError::ExtensionInstallFailed(format!(
            "内置插件版本类型不受支持：{}",
            descriptor.variant
        )));
    }
    if is_removed(plugins_root) {
        return Ok(None);
    }
    fs::create_dir_all(plugins_root).ctx(plugins_root.to_path_buf())?;

    let archive = bundle.join(ARCHIVE);
    let unpacked = bundle.join(UNPACKED);
    let identity = if archive.is_file() {
        let digest = extensions::sha256_file(&archive)?;
        if !descriptor.sha256.is_empty() && digest != descriptor.sha256 {
            return Err(crate::YTrayError::ExtensionInstallFailed(format!(
                "内置插件校验失败：{}",
                archive.display()
            )));
        }
        digest
    } else if unpacked.is_dir() {
        format!("dir:{}:{}", descriptor.version, descriptor.sha256)
    } else {
        return Ok(None);
    };

    let marker = plugins_root.join(BUNDLE_MARKER);
    let installed = engine
        .state
        .plugins
        .iter()
        .find(|plugin| {
            plugin.name == MANAGED_EXTENSION_NAME && plugin.path.starts_with(plugins_root)
        })
        .cloned();
    let marker_matches = fs::read_to_string(&marker)
        .ok()
        .is_some_and(|value| value.trim() == identity);
    if marker_matches
        && installed
            .as_ref()
            .is_some_and(|plugin| plugin.path.is_dir())
    {
        return Ok(None);
    }

    let (directory, manifest) = if archive.is_file() {
        extensions::install_zip(&archive, plugins_root)?
    } else {
        extensions::install_directory(&unpacked, plugins_root)?
    };
    let mut plugin = BrowserPlugin::new(
        manifest.name.clone(),
        manifest.version.clone(),
        directory.clone(),
        manifest.manifest_version,
    );
    if let Some(previous) = installed {
        plugin.id = previous.id;
        plugin.enabled = previous.enabled;
        plugin.created_at = previous.created_at;
        plugin.pin_to_toolbar = previous.pin_to_toolbar.or(Some(true));
        plugin.icon_path = previous.icon_path;
    }
    let stale: Vec<PathBuf> = engine
        .state
        .plugins
        .iter()
        .filter(|candidate| {
            candidate.name == MANAGED_EXTENSION_NAME
                && candidate.path != directory
                && candidate.path.starts_with(plugins_root)
        })
        .map(|candidate| candidate.path.clone())
        .collect();
    engine
        .state
        .plugins
        .retain(|candidate| candidate.id != plugin.id && candidate.path != directory);
    engine.state.plugins.push(plugin.clone());
    if plugin.enabled && !engine.state.settings.plugin_ids.contains(&plugin.id) {
        engine.state.settings.plugin_ids.push(plugin.id);
    }
    for path in stale {
        if path != directory {
            let _ = fs::remove_dir_all(path);
        }
    }
    fs::write(&marker, format!("{identity}\n")).ctx(marker.clone())?;
    let _ = paths::restrict_file(&marker);
    engine.save()?;
    Ok(Some(manifest.version))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::PersistedState;
    use serde_json::json;
    use uuid::Uuid;

    fn temp_dir(tag: &str) -> PathBuf {
        let directory = env::temp_dir().join(format!("ytray-bundle-{tag}-{}", Uuid::new_v4()));
        fs::create_dir_all(&directory).unwrap();
        directory
    }

    fn write_unpacked(root: &Path, version: &str) {
        let plugin = root.join(UNPACKED);
        fs::create_dir_all(&plugin).unwrap();
        fs::write(
            plugin.join("manifest.json"),
            serde_json::to_vec(&json!({
                "manifest_version": 3,
                "name": MANAGED_EXTENSION_NAME,
                "version": version,
            }))
            .unwrap(),
        )
        .unwrap();
        fs::write(plugin.join("background.js"), "console.log('bundled')").unwrap();
        fs::write(
            root.join(DESCRIPTOR),
            serde_json::to_vec(&json!({
                "version": version,
                "variant": ENTERPRISE_VARIANT,
                "sha256": "unused-for-directory",
            }))
            .unwrap(),
        )
        .unwrap();
    }

    fn engine(root: &Path) -> Engine {
        Engine::from_state(root.join("data"), PersistedState::default()).unwrap()
    }

    #[test]
    fn installs_once_and_skips_when_current() {
        let root = temp_dir("once");
        let bundle = root.join("bundle");
        write_unpacked(&bundle, "0.2.22");
        let plugins = root.join("Plugins");
        let mut engine = engine(&root);
        assert_eq!(
            install_into(&mut engine, &bundle, &plugins).unwrap(),
            Some("0.2.22".into())
        );
        let plugin = engine
            .state
            .plugins
            .iter()
            .find(|plugin| plugin.name == MANAGED_EXTENSION_NAME)
            .unwrap();
        assert!(plugin.enabled);
        assert_eq!(plugin.pin_to_toolbar, Some(true));
        assert!(engine.state.settings.plugin_ids.contains(&plugin.id));
        assert_eq!(install_into(&mut engine, &bundle, &plugins).unwrap(), None);
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn upgrade_replaces_the_previous_version() {
        let root = temp_dir("upgrade");
        let bundle = root.join("bundle");
        write_unpacked(&bundle, "0.2.22");
        let plugins = root.join("Plugins");
        let mut engine = engine(&root);
        install_into(&mut engine, &bundle, &plugins).unwrap();
        let first_id = engine.state.plugins[0].id;
        let first_path = engine.state.plugins[0].path.clone();

        write_unpacked(&bundle, "0.2.23");
        assert_eq!(
            install_into(&mut engine, &bundle, &plugins).unwrap(),
            Some("0.2.23".into())
        );
        assert_eq!(engine.state.plugins.len(), 1);
        assert_eq!(engine.state.plugins[0].id, first_id);
        assert_ne!(engine.state.plugins[0].path, first_path);
        assert!(!first_path.exists());
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn removed_marker_blocks_reinstall_until_cleared() {
        let root = temp_dir("removed");
        let bundle = root.join("bundle");
        write_unpacked(&bundle, "0.2.22");
        let plugins = root.join("Plugins");
        let mut engine = engine(&root);
        mark_removed(&plugins);
        assert_eq!(install_into(&mut engine, &bundle, &plugins).unwrap(), None);
        assert!(engine.state.plugins.is_empty());
        clear_removed(&plugins);
        assert_eq!(
            install_into(&mut engine, &bundle, &plugins).unwrap(),
            Some("0.2.22".into())
        );
        fs::remove_dir_all(root).ok();
    }
}
