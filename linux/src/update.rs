use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::error::{IoContext, Result, YTrayError};

pub const RELEASE_BASE_URL: &str = "https://aliyun-oss.yaklang.com/ytray";
pub const DEFAULT_MANIFEST_URL: &str = "https://aliyun-oss.yaklang.com/ytray/latest.json";
pub const MANIFEST_URL_ENV: &str = "YTRAY_UPDATE_MANIFEST_URL";
pub const APPIMAGE_ENV: &str = "APPIMAGE";
pub const MAXIMUM_MANIFEST_BYTES: usize = 524_288;
pub const MAXIMUM_ASSET_BYTES: u64 = 536_870_912;

#[derive(Debug, Clone, Deserialize)]
pub struct ReleaseAsset {
    pub platform: String,
    pub architecture: String,
    pub kind: String,
    pub filename: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LatestRelease {
    #[serde(default)]
    pub schema_version: u32,
    #[serde(default)]
    pub product: String,
    pub version: String,
    #[serde(default)]
    pub assets: Vec<ReleaseAsset>,
    #[serde(default)]
    pub release_notes: Option<String>,
    #[serde(default)]
    pub release_notes_text: Option<String>,
}

impl LatestRelease {
    /// The Linux AppImage asset. amd64 wins when a manifest carries both
    /// spellings of the architecture.
    pub fn appimage(&self) -> Option<&ReleaseAsset> {
        self.assets
            .iter()
            .find(|asset| {
                asset.platform == "linux"
                    && asset.kind == "appimage"
                    && asset.architecture == "amd64"
            })
            .or_else(|| {
                self.assets.iter().find(|asset| {
                    asset.platform == "linux"
                        && asset.kind == "appimage"
                        && asset.architecture == "x86_64"
                })
            })
    }
}

/// Compare versions with the same rules as the Windows updater: numeric core,
/// prerelease identifiers after `-`, build metadata ignored.
pub fn compare_versions(left: &str, right: &str) -> std::cmp::Ordering {
    fn parse(value: &str) -> (Vec<u64>, Vec<String>) {
        let normalized = value.trim().trim_start_matches(['v', 'V']);
        let normalized = normalized.split('+').next().unwrap_or("");
        let (core, prerelease) = match normalized.split_once('-') {
            Some((core, prerelease)) => (core, prerelease),
            None => (normalized, ""),
        };
        let core = core
            .split('.')
            .map(|part| part.parse::<u64>().unwrap_or(0))
            .collect();
        let prerelease = if prerelease.trim().is_empty() {
            Vec::new()
        } else {
            prerelease.split('.').map(str::to_string).collect()
        };
        (core, prerelease)
    }

    fn compare_identifier(left: &str, right: &str) -> std::cmp::Ordering {
        match (left.parse::<u64>(), right.parse::<u64>()) {
            (Ok(left), Ok(right)) => left.cmp(&right),
            (Ok(_), Err(_)) => std::cmp::Ordering::Less,
            (Err(_), Ok(_)) => std::cmp::Ordering::Greater,
            (Err(_), Err(_)) => left.to_ascii_lowercase().cmp(&right.to_ascii_lowercase()),
        }
    }

    let (left_core, left_pre) = parse(left);
    let (right_core, right_pre) = parse(right);
    for index in 0..left_core.len().max(right_core.len()) {
        let left = *left_core.get(index).unwrap_or(&0);
        let right = *right_core.get(index).unwrap_or(&0);
        if left != right {
            return left.cmp(&right);
        }
    }
    match (left_pre.is_empty(), right_pre.is_empty()) {
        (true, true) => std::cmp::Ordering::Equal,
        (true, false) => std::cmp::Ordering::Greater,
        (false, true) => std::cmp::Ordering::Less,
        (false, false) => {
            for index in 0..left_pre.len().max(right_pre.len()) {
                let Some(left) = left_pre.get(index) else {
                    return std::cmp::Ordering::Less;
                };
                let Some(right) = right_pre.get(index) else {
                    return std::cmp::Ordering::Greater;
                };
                let ordering = compare_identifier(left, right);
                if ordering != std::cmp::Ordering::Equal {
                    return ordering;
                }
            }
            std::cmp::Ordering::Equal
        }
    }
}

fn valid_version(value: &str) -> bool {
    let mut parts = value.split('.');
    let mut count = 0;
    for part in parts.by_ref() {
        count += 1;
        if part.is_empty()
            || !part.chars().all(|character| character.is_ascii_digit())
            || (part.len() > 1 && part.starts_with('0'))
        {
            return false;
        }
    }
    count == 3 && parts.next().is_none()
}

fn url_origin(url: &str) -> Option<&str> {
    let scheme = url.find("://")?;
    let rest = &url[scheme + 3..];
    let end = rest.find('/').unwrap_or(rest.len());
    if end == 0 {
        return None;
    }
    Some(&url[..scheme + 3 + end])
}

fn local_origin(origin: &str) -> bool {
    origin.starts_with("http://127.0.0.1:")
        || origin.starts_with("http://localhost:")
        || origin.starts_with("http://[::1]:")
}

pub fn manifest_url() -> String {
    std::env::var(MANIFEST_URL_ENV)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| DEFAULT_MANIFEST_URL.to_string())
}

/// Validate the catalog against the manifest origin. The origin is part of the
/// trust decision: production catalogs must be HTTPS, test catalogs may use a
/// loopback HTTP server.
pub fn validate_release(release: &LatestRelease, manifest_url: &str) -> Result<()> {
    if release.schema_version != 1 {
        return Err(YTrayError::Update("更新清单 schema_version 无效".into()));
    }
    if release.product != "ytray" {
        return Err(YTrayError::Update("更新清单产品不匹配".into()));
    }
    if !valid_version(&release.version) {
        return Err(YTrayError::Update("更新清单版本号无效".into()));
    }
    let origin =
        url_origin(manifest_url).ok_or_else(|| YTrayError::Update("更新清单地址无效".into()))?;
    if !origin.starts_with("https://") && !local_origin(origin) {
        return Err(YTrayError::Update("更新清单必须使用 HTTPS".into()));
    }
    if let Some(notes) = release.release_notes.as_deref() {
        let expected = format!(
            "https://github.com/yaklang/ytray/releases/tag/v{}",
            release.version
        );
        if notes != expected {
            return Err(YTrayError::Update("更新说明地址无效".into()));
        }
    }
    if release
        .release_notes_text
        .as_ref()
        .is_some_and(|text| text.len() > 32_000)
    {
        return Err(YTrayError::Update("更新说明超过允许的长度".into()));
    }
    let prefix = format!("{origin}/ytray/{}/", release.version);
    for asset in &release.assets {
        if asset.filename.is_empty()
            || asset.filename.len() > 200
            || asset.filename.contains('/')
            || asset.filename.contains('\\')
            || !asset
                .filename
                .starts_with(&format!("YTray-{}-", release.version))
            || !asset.filename.ends_with(".AppImage")
        {
            return Err(YTrayError::Update(format!(
                "{} 的文件名无效",
                asset.filename
            )));
        }
        if asset.platform.is_empty() || asset.architecture.is_empty() || asset.kind.is_empty() {
            return Err(YTrayError::Update(format!(
                "{} 的元数据无效",
                asset.filename
            )));
        }
        if asset.url != format!("{prefix}{}", asset.filename) {
            return Err(YTrayError::Update(format!(
                "{} 不在发布域内",
                asset.filename
            )));
        }
        if asset.size == 0 || asset.size > MAXIMUM_ASSET_BYTES {
            return Err(YTrayError::Update(format!("{} 的大小无效", asset.filename)));
        }
        if asset.sha256.len() != 64
            || !asset
                .sha256
                .chars()
                .all(|character| character.is_ascii_hexdigit())
        {
            return Err(YTrayError::Update(format!(
                "{} 的 SHA-256 无效",
                asset.filename
            )));
        }
    }
    let appimages = release
        .assets
        .iter()
        .filter(|asset| asset.platform == "linux" && asset.kind == "appimage")
        .count();
    if appimages > 2 {
        return Err(YTrayError::Update("更新清单包含多个 Linux 安装包".into()));
    }
    Ok(())
}

fn agent_with_timeout(timeout: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(timeout)
        .user_agent(concat!("YTray/", env!("CARGO_PKG_VERSION")))
        .build()
}

fn agent() -> ureq::Agent {
    agent_with_timeout(Duration::from_secs(10))
}

fn download_error(error: ureq::Error) -> YTrayError {
    let text = error.to_string();
    if text.contains("timed out") || text.contains("timeout") {
        YTrayError::Update("下载更新失败：网络超时，请重试或手动下载".into())
    } else {
        YTrayError::Update(format!("下载更新失败：{text}"))
    }
}

fn decompress(payload: Vec<u8>) -> Result<Vec<u8>> {
    if payload.len() >= 2 && payload[0] == 0x1f && payload[1] == 0x8b {
        let decoder = flate2::read::GzDecoder::new(payload.as_slice());
        let mut output = Vec::new();
        decoder
            .take(MAXIMUM_MANIFEST_BYTES as u64 + 1)
            .read_to_end(&mut output)
            .map_err(|error| YTrayError::Update(format!("更新清单解压失败：{error}")))?;
        if output.len() > MAXIMUM_MANIFEST_BYTES {
            return Err(YTrayError::Update("更新清单超过允许的大小".into()));
        }
        Ok(output)
    } else {
        Ok(payload)
    }
}

pub fn fetch_latest_from(url: &str) -> Result<LatestRelease> {
    let response = agent()
        .get(url)
        .set("Cache-Control", "no-cache, no-store")
        .call()
        .map_err(|error| YTrayError::Update(format!("获取更新清单失败：{error}")))?;
    let mut payload = Vec::new();
    response
        .into_reader()
        .take(MAXIMUM_MANIFEST_BYTES as u64 + 1)
        .read_to_end(&mut payload)
        .map_err(|error| YTrayError::Update(format!("读取更新清单失败：{error}")))?;
    if payload.is_empty() {
        return Err(YTrayError::Update("更新清单为空".into()));
    }
    if payload.len() > MAXIMUM_MANIFEST_BYTES {
        return Err(YTrayError::Update("更新清单超过允许的大小".into()));
    }
    let payload = decompress(payload)?;
    let json = String::from_utf8(payload)
        .map_err(|error| YTrayError::Update(format!("更新清单不是 UTF-8：{error}")))?;
    let json = json.trim_start_matches('\u{feff}').trim_start();
    if !json.starts_with('{') {
        return Err(YTrayError::Update("更新服务器返回的数据无法识别".into()));
    }
    let release: LatestRelease = serde_json::from_str(json)
        .map_err(|error| YTrayError::Update(format!("更新清单解析失败：{error}")))?;
    validate_release(&release, url)?;
    Ok(release)
}

pub fn fetch_latest() -> Result<LatestRelease> {
    fetch_latest_from(&manifest_url())
}

#[derive(Debug, Clone)]
pub struct UpdateCheck {
    pub current: String,
    pub latest: String,
    pub available: bool,
    pub asset: Option<ReleaseAsset>,
    pub appimage_url: Option<String>,
    pub notes: Option<String>,
    pub notes_url: Option<String>,
    pub notes_text: Option<String>,
}

pub fn check_from(manifest_url: &str, current: &str) -> Result<UpdateCheck> {
    let release = fetch_latest_from(manifest_url)?;
    let available = compare_versions(&release.version, current) == std::cmp::Ordering::Greater;
    let asset = release.appimage().cloned();
    Ok(UpdateCheck {
        current: current.to_string(),
        latest: release.version,
        available,
        appimage_url: asset.as_ref().map(|asset| asset.url.clone()),
        notes: release.release_notes.clone(),
        notes_url: release.release_notes,
        notes_text: release.release_notes_text,
        asset,
    })
}

pub fn check(current: &str) -> Result<UpdateCheck> {
    check_from(&manifest_url(), current)
}

#[derive(Debug, Clone, Copy)]
pub struct DownloadProgress {
    pub downloaded: u64,
    pub total: u64,
}

pub fn appimage_path() -> Option<PathBuf> {
    std::env::var_os(APPIMAGE_ENV)
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty() && path.is_absolute())
}

pub fn is_appimage() -> bool {
    appimage_path().is_some()
}

fn backup_path(target: &Path) -> PathBuf {
    let mut name = target.as_os_str().to_os_string();
    name.push(".old");
    PathBuf::from(name)
}

#[cfg(unix)]
fn executable(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
        .map_err(|error| YTrayError::io(path.to_path_buf(), error))
}

#[cfg(not(unix))]
fn executable(_path: &Path) -> Result<()> {
    Ok(())
}

/// Download, verify, and atomically replace an AppImage. The previous file is
/// kept as `<name>.old` until a later launch succeeds, so a failed restart can
/// be rolled back without downloading again.
pub fn install_appimage<F>(asset: &ReleaseAsset, target: &Path, mut progress: F) -> Result<PathBuf>
where
    F: FnMut(DownloadProgress),
{
    if asset.size == 0 || asset.size > MAXIMUM_ASSET_BYTES {
        return Err(YTrayError::Update("更新包大小无效".into()));
    }
    if !target.is_absolute() {
        return Err(YTrayError::Update("AppImage 路径不是绝对路径".into()));
    }
    let parent = target
        .parent()
        .ok_or_else(|| YTrayError::Update("AppImage 没有父目录".into()))?;
    if !parent.is_dir() {
        return Err(YTrayError::Update(format!(
            "安装目录不存在：{}",
            parent.display()
        )));
    }
    let probe = parent.join(format!(".ytray-update-probe-{}", std::process::id()));
    std::fs::File::create(&probe)
        .map_err(|_| YTrayError::Update("当前安装目录不可写，请手动下载新版本".into()))?;
    let _ = std::fs::remove_file(&probe);

    let temporary = parent.join(format!(
        ".ytray-update-{}-{}.part",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_millis())
            .unwrap_or(0)
    ));
    let result = (|| {
        let response = agent_with_timeout(Duration::from_secs(600))
            .get(&asset.url)
            .call()
            .map_err(download_error)?;
        let mut reader = response.into_reader();
        let mut file = std::fs::File::create(&temporary).ctx(temporary.clone())?;
        let mut hasher = Sha256::new();
        let mut downloaded = 0u64;
        let mut buffer = vec![0u8; 64 * 1024];
        progress(DownloadProgress {
            downloaded: 0,
            total: asset.size,
        });
        loop {
            let read = reader
                .read(&mut buffer)
                .map_err(|error| YTrayError::Update(format!("下载更新失败：{error}")))?;
            if read == 0 {
                break;
            }
            downloaded += read as u64;
            if downloaded > asset.size || downloaded > MAXIMUM_ASSET_BYTES {
                return Err(YTrayError::Update("更新包超过清单声明的大小".into()));
            }
            file.write_all(&buffer[..read]).ctx(temporary.clone())?;
            hasher.update(&buffer[..read]);
            progress(DownloadProgress {
                downloaded,
                total: asset.size,
            });
        }
        file.sync_all().ctx(temporary.clone())?;
        drop(file);
        if downloaded != asset.size {
            return Err(YTrayError::Update(format!(
                "更新包大小不一致：期望 {} 字节，实际 {} 字节",
                asset.size, downloaded
            )));
        }
        let actual: String = hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        if actual != asset.sha256.to_ascii_lowercase() {
            return Err(YTrayError::Update("下载文件 SHA-256 校验失败".into()));
        }
        executable(&temporary)?;

        let backup = backup_path(target);
        if target.is_file() {
            if backup.exists() {
                std::fs::remove_file(&backup).ctx(backup.clone())?;
            }
            std::fs::copy(target, &backup).ctx(backup.clone())?;
        }
        std::fs::rename(&temporary, target).ctx(target.to_path_buf())?;
        Ok(target.to_path_buf())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

/// Restore the previous AppImage after a failed restart.
pub fn rollback_appimage(target: &Path) -> Result<()> {
    let backup = backup_path(target);
    if backup.is_file() {
        std::fs::rename(&backup, target).ctx(target.to_path_buf())?;
        executable(target)?;
        Ok(())
    } else {
        Err(YTrayError::Update("没有可回退的旧版本".into()))
    }
}

pub fn launch_updated_appimage(path: &Path) -> Result<std::process::Child> {
    let mut command = std::process::Command::new(path);
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    command.args(args);
    command.env("YTRAY_UPDATED_FROM", crate::VERSION);
    command
        .spawn()
        .map_err(|error| YTrayError::Update(format!("无法重新启动 YTray：{error}")))
}

pub fn open_url(url: &str) -> Result<()> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err(YTrayError::Update("只允许打开 HTTP(S) 链接".into()));
    }
    std::process::Command::new("xdg-open")
        .arg(url)
        .spawn()
        .map_err(|error| YTrayError::Update(format!("无法打开浏览器：{error}")))?;
    Ok(())
}

pub fn release_notes_text(check: &UpdateCheck) -> String {
    check
        .notes_text
        .clone()
        .filter(|text| !text.trim().is_empty())
        .unwrap_or_else(|| {
            if check.available {
                "正在获取版本说明…".into()
            } else {
                "检查更新后可查看当前版本说明。".into()
            }
        })
}

pub fn default_asset_url(check: &UpdateCheck) -> Option<String> {
    check.asset.as_ref().map(|asset| asset.url.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(version: &str, assets: Vec<ReleaseAsset>) -> LatestRelease {
        LatestRelease {
            schema_version: 1,
            product: "ytray".into(),
            version: version.into(),
            assets,
            release_notes: None,
            release_notes_text: None,
        }
    }

    fn asset(kind: &str, platform: &str, url: &str) -> ReleaseAsset {
        let version = "0.3.6";
        ReleaseAsset {
            platform: platform.into(),
            architecture: "amd64".into(),
            kind: kind.into(),
            filename: format!("YTray-{version}-linux-amd64.AppImage"),
            url: url.into(),
            sha256: "a".repeat(64),
            size: 10,
        }
    }

    fn manifest_url() -> &'static str {
        "https://aliyun-oss.yaklang.com/ytray/latest.json"
    }

    fn valid_asset() -> ReleaseAsset {
        asset(
            "appimage",
            "linux",
            "https://aliyun-oss.yaklang.com/ytray/0.3.6/YTray-0.3.6-linux-amd64.AppImage",
        )
    }

    #[test]
    fn version_comparison_follows_semver() {
        use std::cmp::Ordering;
        assert_eq!(compare_versions("0.3.6", "0.3.5"), Ordering::Greater);
        assert_eq!(compare_versions("0.3.10", "0.3.9"), Ordering::Greater);
        assert_eq!(compare_versions("0.3.5", "0.3.5"), Ordering::Equal);
        assert_eq!(compare_versions("v0.4.0", "0.3.99"), Ordering::Greater);
        assert_eq!(compare_versions("0.3.5", "0.3.5+build"), Ordering::Equal);
        assert_eq!(compare_versions("0.3.5-rc.1", "0.3.5"), Ordering::Less);
        assert_eq!(
            compare_versions("0.3.5-rc.2", "0.3.5-rc.10"),
            Ordering::Less
        );
    }

    #[test]
    fn release_validation_checks_domain_and_hash() {
        let valid = release("0.3.6", vec![valid_asset()]);
        assert!(validate_release(&valid, manifest_url()).is_ok());
        assert!(valid.appimage().is_some());

        let mut bad_domain = valid.clone();
        bad_domain.assets[0].url = "https://evil.example/x.AppImage".into();
        assert!(validate_release(&bad_domain, manifest_url()).is_err());

        let mut bad_hash = valid.clone();
        bad_hash.assets[0].sha256 = "zz".into();
        assert!(validate_release(&bad_hash, manifest_url()).is_err());

        let wrong_product = LatestRelease {
            product: "other".into(),
            ..valid.clone()
        };
        assert!(validate_release(&wrong_product, manifest_url()).is_err());

        let mut bad_version = valid.clone();
        bad_version.version = "0.3".into();
        assert!(validate_release(&bad_version, manifest_url()).is_err());
    }

    #[test]
    fn only_linux_appimage_assets_are_selected() {
        let release = release(
            "0.3.6",
            vec![
                asset(
                    "dmg",
                    "darwin",
                    "https://aliyun-oss.yaklang.com/ytray/x.dmg",
                ),
                asset(
                    "appimage",
                    "linux",
                    "https://aliyun-oss.yaklang.com/ytray/x.AppImage",
                ),
            ],
        );
        assert_eq!(release.appimage().unwrap().kind, "appimage");
    }

    #[test]
    fn manifest_without_linux_asset_still_checks() {
        let check = UpdateCheck {
            current: "0.3.5".into(),
            latest: "0.3.6".into(),
            available: true,
            asset: None,
            appimage_url: None,
            notes: None,
            notes_url: None,
            notes_text: None,
        };
        assert!(check.available);
        assert!(default_asset_url(&check).is_none());
    }

    fn serve(body: Vec<u8>) -> (String, std::thread::JoinHandle<()>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 2048];
            let _ = stream.read(&mut request);
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(header.as_bytes()).unwrap();
            stream.write_all(&body).unwrap();
        });
        (format!("http://{address}"), handle)
    }

    fn checksum(bytes: &[u8]) -> String {
        use sha2::Digest;
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    #[test]
    fn http_manifest_check_reports_available() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let base = format!("http://{address}");
        let manifest = serde_json::json!({
            "schema_version": 1,
            "product": "ytray",
            "version": "0.3.6",
            "release_notes": "https://github.com/yaklang/ytray/releases/tag/v0.3.6",
            "release_notes_text": "修复若干问题",
            "assets": [{
                "platform": "linux",
                "architecture": "amd64",
                "kind": "appimage",
                "filename": "YTray-0.3.6-linux-amd64.AppImage",
                "url": format!("{base}/ytray/0.3.6/YTray-0.3.6-linux-amd64.AppImage"),
                "sha256": "b".repeat(64),
                "size": 1024
            }]
        });
        let body = serde_json::to_vec(&manifest).unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 2048];
            let _ = stream.read(&mut request);
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(header.as_bytes()).unwrap();
            stream.write_all(&body).unwrap();
        });
        let check = check_from(&format!("{base}/ytray/latest.json"), "0.3.5").unwrap();
        assert!(check.available);
        assert_eq!(check.latest, "0.3.6");
        assert_eq!(check.notes_text.as_deref(), Some("修复若干问题"));
        server.join().unwrap();
    }

    #[test]
    fn install_downloads_verifies_replaces_and_reports_progress() {
        let dir = std::env::temp_dir().join(format!("ytray-update-http-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("YTray.AppImage");
        std::fs::write(&target, b"old").unwrap();
        let payload = b"new-appimage-bytes".to_vec();
        let (base, server) = serve(payload.clone());
        let asset = ReleaseAsset {
            platform: "linux".into(),
            architecture: "amd64".into(),
            kind: "appimage".into(),
            filename: "YTray-0.3.6-linux-amd64.AppImage".into(),
            url: format!("{base}/ytray/0.3.6/YTray-0.3.6-linux-amd64.AppImage"),
            sha256: checksum(&payload),
            size: payload.len() as u64,
        };
        let mut events = Vec::new();
        install_appimage(&asset, &target, |progress| events.push(progress)).unwrap();
        server.join().unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), payload);
        assert!(events.len() >= 2);
        assert_eq!(events.last().unwrap().downloaded, payload.len() as u64);
        assert!(backup_path(&target).is_file());
        rollback_appimage(&target).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"old");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn install_rejects_checksum_mismatch_without_touching_target() {
        let dir = std::env::temp_dir().join(format!("ytray-update-bad-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("YTray.AppImage");
        std::fs::write(&target, b"old").unwrap();
        let payload = b"tampered".to_vec();
        let (base, server) = serve(payload.clone());
        let asset = ReleaseAsset {
            platform: "linux".into(),
            architecture: "amd64".into(),
            kind: "appimage".into(),
            filename: "YTray-0.3.6-linux-amd64.AppImage".into(),
            url: format!("{base}/ytray/0.3.6/YTray-0.3.6-linux-amd64.AppImage"),
            sha256: "0".repeat(64),
            size: payload.len() as u64,
        };
        let error = install_appimage(&asset, &target, |_| {}).unwrap_err();
        assert!(error.to_string().contains("SHA-256"));
        server.join().unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"old");
        assert!(!dir.join(".part").exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
