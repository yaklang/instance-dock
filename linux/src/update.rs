use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

use crate::error::{Result, YTrayError};

pub const RELEASE_BASE_URL: &str = "https://aliyun-oss.yaklang.com/ytray";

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
    pub fn appimage(&self) -> Option<&ReleaseAsset> {
        self.assets.iter().find(|asset| {
            asset.platform == "linux" && asset.kind == "appimage" && asset.architecture == "amd64"
        })
    }
}

/// Compare dotted numeric versions. Prerelease suffixes sort before the
/// release, matching the macOS updater's strict numeric check.
pub fn compare_versions(left: &str, right: &str) -> std::cmp::Ordering {
    fn parts(value: &str) -> Vec<u64> {
        value
            .split(['-', '+'])
            .next()
            .unwrap_or("")
            .split('.')
            .map(|part| part.parse::<u64>().unwrap_or(0))
            .collect()
    }
    let left_parts = parts(left);
    let right_parts = parts(right);
    for index in 0..left_parts.len().max(right_parts.len()) {
        let left = *left_parts.get(index).unwrap_or(&0);
        let right = *right_parts.get(index).unwrap_or(&0);
        if left != right {
            return left.cmp(&right);
        }
    }
    std::cmp::Ordering::Equal
}

pub fn validate_release(release: &LatestRelease) -> Result<()> {
    if release.product != "ytray" {
        return Err(YTrayError::Update("更新清单产品不匹配".into()));
    }
    let valid_version = !release.version.is_empty()
        && release
            .version
            .split('.')
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()));
    if !valid_version {
        return Err(YTrayError::Update("更新清单版本号无效".into()));
    }
    for asset in &release.assets {
        if !asset.sha256.chars().all(|c| c.is_ascii_hexdigit()) || asset.sha256.len() != 64 {
            return Err(YTrayError::Update(format!(
                "{} 的 SHA-256 无效",
                asset.filename
            )));
        }
        if asset.size == 0 || asset.filename.contains('/') || asset.filename.contains('\\') {
            return Err(YTrayError::Update(format!(
                "{} 的元数据无效",
                asset.filename
            )));
        }
        if !asset.url.starts_with(RELEASE_BASE_URL) {
            return Err(YTrayError::Update(format!(
                "{} 不在发布域内",
                asset.filename
            )));
        }
    }
    Ok(())
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(10))
        .build()
}

pub fn fetch_latest() -> Result<LatestRelease> {
    let url = format!("{RELEASE_BASE_URL}/latest.json");
    let response = agent()
        .get(&url)
        .call()
        .map_err(|error| YTrayError::Update(format!("获取更新清单失败：{error}")))?;
    let release: LatestRelease = response
        .into_json()
        .map_err(|error| YTrayError::Update(format!("更新清单解析失败：{error}")))?;
    validate_release(&release)?;
    Ok(release)
}

#[derive(Debug, Clone)]
pub struct UpdateCheck {
    pub current: String,
    pub latest: String,
    pub available: bool,
    pub appimage_url: Option<String>,
    pub notes: Option<String>,
}

pub fn check(current: &str) -> Result<UpdateCheck> {
    let release = fetch_latest()?;
    let available = compare_versions(&release.version, current) == std::cmp::Ordering::Greater;
    let appimage_url = release.appimage().map(|asset| asset.url.clone());
    Ok(UpdateCheck {
        current: current.to_string(),
        latest: release.version,
        available,
        appimage_url,
        notes: release.release_notes,
    })
}

/// Download and replace the running AppImage. Returns the new path. Package
/// manager installs (deb/rpm) are intentionally not replaced in place.
pub fn install_appimage(release: &LatestRelease, destination: &Path) -> Result<PathBuf> {
    let asset = release
        .appimage()
        .ok_or_else(|| YTrayError::Update("该版本没有 Linux AppImage 产物".into()))?;
    validate_release(release)?;
    let temporary = destination.with_extension("AppImage.new");
    if let Some(parent) = temporary.parent() {
        std::fs::create_dir_all(parent).map_err(|error| YTrayError::io(parent, error))?;
    }
    let mut reader = agent()
        .get(&asset.url)
        .call()
        .map_err(|error| YTrayError::Update(format!("下载更新失败：{error}")))?
        .into_reader();
    let mut file =
        std::fs::File::create(&temporary).map_err(|error| YTrayError::io(&temporary, error))?;
    std::io::copy(&mut reader, &mut file).map_err(|error| YTrayError::io(&temporary, error))?;
    drop(file);

    let actual = crate::extensions::sha256_file(&temporary)?;
    if !actual.eq_ignore_ascii_case(&asset.sha256) {
        let _ = std::fs::remove_file(&temporary);
        return Err(YTrayError::Update("下载文件 SHA-256 校验失败".into()));
    }
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o755))
        .map_err(|error| YTrayError::io(&temporary, error))?;
    std::fs::rename(&temporary, destination).map_err(|error| YTrayError::io(destination, error))?;
    Ok(destination.to_path_buf())
}

pub fn is_appimage() -> bool {
    std::env::var_os("APPIMAGE").is_some_and(|value| !value.is_empty())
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
        ReleaseAsset {
            platform: platform.into(),
            architecture: "amd64".into(),
            kind: kind.into(),
            filename: format!("YTray-0.3.5-linux-amd64.{kind}"),
            url: url.into(),
            sha256: "a".repeat(64),
            size: 10,
        }
    }

    #[test]
    fn version_comparison_is_numeric() {
        use std::cmp::Ordering;
        assert_eq!(compare_versions("0.3.6", "0.3.5"), Ordering::Greater);
        assert_eq!(compare_versions("0.3.10", "0.3.9"), Ordering::Greater);
        assert_eq!(compare_versions("0.3.5", "0.3.5"), Ordering::Equal);
        assert_eq!(compare_versions("0.4.0", "0.3.99"), Ordering::Greater);
    }

    #[test]
    fn release_validation_checks_domain_and_hash() {
        let valid = release(
            "0.3.6",
            vec![asset(
                "appimage",
                "linux",
                "https://aliyun-oss.yaklang.com/ytray/0.3.6/YTray-0.3.6-linux-amd64.appimage",
            )],
        );
        assert!(validate_release(&valid).is_ok());
        assert!(valid.appimage().is_some());

        let bad_domain = release(
            "0.3.6",
            vec![asset("appimage", "linux", "https://evil.example/x")],
        );
        assert!(validate_release(&bad_domain).is_err());

        let mut bad_hash = valid.clone();
        bad_hash.assets[0].sha256 = "zz".into();
        assert!(validate_release(&bad_hash).is_err());

        let wrong_product = LatestRelease {
            product: "other".into(),
            ..valid
        };
        assert!(validate_release(&wrong_product).is_err());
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
}
