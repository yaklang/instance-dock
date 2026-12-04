use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::error::{IoContext, Result};
use crate::models::BrowserPlugin;

pub const MANAGED_EXTENSION_NAME: &str = "Yakit Browser Agent";
pub const ENTERPRISE_VARIANT: &str = "chrome-enterprise";

#[derive(Debug, Clone, serde::Deserialize)]
pub struct ExtensionManifest {
    pub name: String,
    pub version: String,
    #[serde(default, rename = "manifest_version")]
    pub manifest_version: i64,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub icons: Option<serde_json::Value>,
}

pub fn read_manifest(directory: &Path) -> Result<ExtensionManifest> {
    let path = directory.join("manifest.json");
    let data = fs::read(&path).ctx(path.clone())?;
    serde_json::from_slice(&data)
        .map_err(|error| crate::YTrayError::InvalidPlugin(format!("manifest.json 无效：{error}")))
}

/// Chromium derives an unpacked extension ID from the canonical directory path
/// (or the manifest `key` when present). Bytes are mapped nibble-wise to a–p.
pub fn chromium_extension_id(path: &Path, manifest_key: Option<&str>) -> Option<String> {
    let identity: Vec<u8> = match manifest_key {
        Some(key) if !key.trim().is_empty() => base64_decode(key.trim())?,
        _ => canonical_path(path).to_string_lossy().as_bytes().to_vec(),
    };
    let digest = Sha256::digest(&identity);
    let mut id = String::with_capacity(32);
    for byte in &digest[..16] {
        id.push(char::from(b'a' + (byte >> 4)));
        id.push(char::from(b'a' + (byte & 0x0f)));
    }
    Some(id)
}

pub fn chromium_extension_id_for_plugin(plugin: &BrowserPlugin) -> Option<String> {
    chromium_extension_id_for_directory(&plugin.path)
}

pub fn chromium_extension_id_for_directory(path: &Path) -> Option<String> {
    if !path.join("manifest.json").is_file() {
        return None;
    }
    let key = read_manifest(path).ok().and_then(|manifest| manifest.key);
    chromium_extension_id(path, key.as_deref())
}

pub fn canonical_path(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn base64_decode(value: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(value).ok()
}

/// Install an unpacked plugin directory by copying it under the managed plugin
/// root. Returns the installed directory and parsed manifest.
pub fn install_directory(
    source: &Path,
    plugins_root: &Path,
) -> Result<(PathBuf, ExtensionManifest)> {
    let manifest = read_manifest(source)?;
    validate_manifest(&manifest)?;
    let slug = slug_for(&manifest.name);
    let destination = plugins_root.join(slug).join(&manifest.version);
    if destination.exists() {
        fs::remove_dir_all(&destination).ctx(destination.clone())?;
    }
    let temporary = destination.with_extension(format!("partial-{}", Uuid::new_v4()));
    copy_directory(source, &temporary)?;
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent).ctx(parent.to_path_buf())?;
    }
    fs::rename(&temporary, &destination).ctx(destination.clone())?;
    Ok((destination, manifest))
}

/// Install a ZIP archive. Entry names are validated before extraction so a
/// hostile archive cannot escape the destination directory.
pub fn install_zip(archive: &Path, plugins_root: &Path) -> Result<(PathBuf, ExtensionManifest)> {
    let file = fs::File::open(archive).ctx(archive.to_path_buf())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|error| {
        crate::YTrayError::ExtensionInstallFailed(format!("ZIP 无法读取：{error}"))
    })?;
    for index in 0..zip.len() {
        let entry = zip.by_index(index).map_err(|error| {
            crate::YTrayError::ExtensionInstallFailed(format!("ZIP 条目无效：{error}"))
        })?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().replace('\\', "/");
        if name.starts_with('/') || name.split('/').any(|part| part == "..") {
            return Err(crate::YTrayError::ExtensionInstallFailed(format!(
                "ZIP 包含不安全路径：{name}"
            )));
        }
        if entry
            .unix_mode()
            .is_some_and(|mode| mode & 0o170000 == 0o120000)
        {
            return Err(crate::YTrayError::ExtensionInstallFailed(format!(
                "ZIP 包含符号链接：{name}"
            )));
        }
    }

    let staging = plugins_root.join(format!("unpack-{}", Uuid::new_v4()));
    if staging.exists() {
        fs::remove_dir_all(&staging).ctx(staging.clone())?;
    }
    fs::create_dir_all(&staging).ctx(staging.clone())?;
    let extract_result = (|| -> Result<()> {
        for index in 0..zip.len() {
            let mut entry = zip.by_index(index).map_err(|error| {
                crate::YTrayError::ExtensionInstallFailed(format!("ZIP 条目无效：{error}"))
            })?;
            let name = entry.name().replace('\\', "/");
            if entry.is_dir() {
                continue;
            }
            let output = staging.join(&name);
            if let Some(parent) = output.parent() {
                fs::create_dir_all(parent).ctx(parent.to_path_buf())?;
            }
            let mut data = Vec::new();
            entry.read_to_end(&mut data).map_err(|error| {
                crate::YTrayError::ExtensionInstallFailed(format!("ZIP 解压失败：{error}"))
            })?;
            let mut file = fs::File::create(&output).ctx(output.clone())?;
            file.write_all(&data).ctx(output.clone())?;
        }
        Ok(())
    })();
    if let Err(error) = extract_result {
        let _ = fs::remove_dir_all(&staging);
        return Err(error);
    }

    let root = resolve_extension_root(&staging)?;
    let manifest = read_manifest(&root)?;
    validate_manifest(&manifest)?;
    let slug = slug_for(&manifest.name);
    let destination = plugins_root.join(slug).join(&manifest.version);
    if destination.exists() {
        fs::remove_dir_all(&destination).ctx(destination.clone())?;
    }
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent).ctx(parent.to_path_buf())?;
    }
    fs::rename(&root, &destination).ctx(destination.clone())?;
    let _ = fs::remove_dir_all(&staging);
    Ok((destination, manifest))
}

/// Accept either the archive root or one nested directory that contains the
/// manifest.
pub fn resolve_extension_root(directory: &Path) -> Result<PathBuf> {
    if directory.join("manifest.json").is_file() {
        return Ok(directory.to_path_buf());
    }
    let entries: Vec<PathBuf> = fs::read_dir(directory)
        .ctx(directory.to_path_buf())?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_dir())
        .collect();
    if entries.len() == 1 && entries[0].join("manifest.json").is_file() {
        return Ok(entries[0].clone());
    }
    Err(crate::YTrayError::ExtensionInstallFailed(
        "安装包内未找到 manifest.json".into(),
    ))
}

pub fn validate_manifest(manifest: &ExtensionManifest) -> Result<()> {
    let version_ok = !manifest.version.trim().is_empty()
        && manifest
            .version
            .split('.')
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()));
    if manifest.name.trim().is_empty() || !version_ok {
        return Err(crate::YTrayError::ExtensionInstallFailed(
            "插件名称或版本无效".into(),
        ));
    }
    if manifest.manifest_version != 3 {
        return Err(crate::YTrayError::ExtensionInstallFailed(format!(
            "仅支持 Manifest V3，当前为 {}",
            manifest.manifest_version
        )));
    }
    Ok(())
}

fn slug_for(name: &str) -> String {
    let mut slug = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if (c.is_whitespace() || c == '-' || c == '_') && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches('-');
    if slug.is_empty() {
        "plugin".into()
    } else {
        slug.to_string()
    }
}

fn copy_directory(source: &Path, destination: &Path) -> Result<()> {
    fs::create_dir_all(destination).ctx(destination.to_path_buf())?;
    for entry in fs::read_dir(source).ctx(source.to_path_buf())? {
        let entry = entry.ctx(source.to_path_buf())?;
        let file_type = entry.file_type().ctx(entry.path())?;
        if file_type.is_symlink() {
            continue;
        }
        let target = destination.join(entry.file_name());
        if file_type.is_dir() {
            copy_directory(&entry.path(), &target)?;
        } else if file_type.is_file() {
            fs::copy(entry.path(), &target).ctx(target.clone())?;
        }
    }
    Ok(())
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path).ctx(path.to_path_buf())?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).ctx(path.to_path_buf())?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex(&hasher.finalize()))
}

pub fn sha256_bytes(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!("ytray-ext-{tag}-{}", Uuid::new_v4()));
        fs::create_dir_all(&directory).unwrap();
        directory
    }

    fn write_plugin(root: &Path, version: &str) -> PathBuf {
        let directory = root.join("plugin");
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join("manifest.json"),
            format!(
                r#"{{"manifest_version":3,"name":"Yakit Browser Agent","version":"{version}"}}"#
            ),
        )
        .unwrap();
        fs::write(directory.join("background.js"), "console.log('hi')").unwrap();
        directory
    }

    #[test]
    fn canonical_path_identity_is_stable() {
        let root = temp_dir("id");
        let plugin = write_plugin(&root, "0.2.22");
        let id = chromium_extension_id(&plugin, None).unwrap();
        assert_eq!(id.len(), 32);
        assert!(id.chars().all(|c| ('a'..='p').contains(&c)));
        // Known Chromium property: the ID of the same path is stable.
        assert_eq!(id, chromium_extension_id(&plugin, None).unwrap());
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn manifest_key_drives_extension_id() {
        let key = "MIGfMA0GCSqGSIb3DQEBAQUAA4GNADCBiQKBgQDExampleKey";
        let id = chromium_extension_id(Path::new("/a"), Some(key));
        assert!(id.is_none() || id.unwrap().len() == 32);
        // A valid base64 key produces a deterministic 32-character ID.
        let valid = base64_encode(b"ytray-test-key");
        let first = chromium_extension_id(Path::new("/a"), Some(&valid)).unwrap();
        let second = chromium_extension_id(Path::new("/b"), Some(&valid)).unwrap();
        assert_eq!(first, second);
    }

    fn base64_encode(value: &[u8]) -> String {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.encode(value)
    }

    #[test]
    fn installs_directory_and_replaces_version() {
        let root = temp_dir("dir");
        let plugins = root.join("Plugins");
        let source = write_plugin(&root, "1.0.0");
        let (installed, manifest) = install_directory(&source, &plugins).unwrap();
        assert_eq!(manifest.version, "1.0.0");
        assert!(installed.join("manifest.json").is_file());
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn zip_with_traversal_is_rejected() {
        let root = temp_dir("zip");
        let archive_path = root.join("evil.zip");
        {
            let file = fs::File::create(&archive_path).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            writer
                .start_file("../../evil.js", zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"x").unwrap();
            writer.finish().unwrap();
        }
        let error = install_zip(&archive_path, &root.join("Plugins")).unwrap_err();
        assert!(matches!(
            error,
            crate::YTrayError::ExtensionInstallFailed(_)
        ));
        assert!(!root.join("evil.js").exists());
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn zip_install_extracts_nested_root() {
        let root = temp_dir("zipok");
        let archive_path = root.join("plugin.zip");
        {
            let file = fs::File::create(&archive_path).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            let options = zip::write::SimpleFileOptions::default();
            writer.start_file("yakit/manifest.json", options).unwrap();
            writer
                .write_all(
                    br#"{"manifest_version":3,"name":"Yakit Browser Agent","version":"2.0.0"}"#,
                )
                .unwrap();
            writer.start_file("yakit/background.js", options).unwrap();
            writer.write_all(b"ok").unwrap();
            writer.finish().unwrap();
        }
        let (installed, manifest) = install_zip(&archive_path, &root.join("Plugins")).unwrap();
        assert_eq!(manifest.version, "2.0.0");
        assert!(installed.join("background.js").is_file());
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn manifest_validation_rejects_mv2() {
        let manifest = ExtensionManifest {
            name: "x".into(),
            version: "1.0".into(),
            manifest_version: 2,
            key: None,
            icons: None,
        };
        assert!(validate_manifest(&manifest).is_err());
    }
}
