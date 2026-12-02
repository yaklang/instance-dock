use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use uuid::Uuid;

use crate::error::{IoContext, Result};
use crate::models::split_proxy_server;

/// Generate a per-instance Manifest V3 extension that answers proxy auth
/// challenges once for the configured endpoint.
pub fn write(
    instance_id: Uuid,
    username: &str,
    password: &str,
    proxy_server: &str,
    application_directory: &Path,
) -> Result<PathBuf> {
    if username.is_empty() && password.is_empty() {
        return Err(crate::YTrayError::InvalidProxy("代理账号为空".into()));
    }
    let endpoint = split_proxy_server(proxy_server)?;
    let directory = extension_directory(instance_id, application_directory);
    if directory.exists() {
        fs::remove_dir_all(&directory).ctx(directory.clone())?;
    }
    fs::create_dir_all(&directory).ctx(directory.clone())?;

    let manifest = serde_json::json!({
        "manifest_version": 3,
        "name": "YTray Proxy Authentication",
        "version": "1.0.0",
        "permissions": ["webRequest", "webRequestAuthProvider"],
        "host_permissions": ["<all_urls>"],
        "background": { "service_worker": "background.js" },
    });
    let host = endpoint.host.trim_matches(['[', ']']).to_lowercase();
    let script = format!(
        r#"const username = {};
const password = {};
const proxyHost = {};
const proxyPort = {};

const attempts = new Map();

chrome.webRequest.onAuthRequired.addListener(
  (details, callback) => {{
    if (!details.isProxy || String(details.challenger?.host || '').toLowerCase().replace(/^\[|\]$/g, '') !== proxyHost
        || details.challenger?.port !== proxyPort) {{
      callback({{}});
      return;
    }}
    const count = (attempts.get(details.requestId) || 0) + 1;
    attempts.set(details.requestId, count);
    if (count > 1) {{
      callback({{ cancel: true }});
      return;
    }}
    callback({{ authCredentials: {{ username, password }} }});
  }},
  {{ urls: ["<all_urls>"] }},
  ["asyncBlocking"]
);

const clearAttempt = details => attempts.delete(details.requestId);
chrome.webRequest.onCompleted.addListener(clearAttempt, {{ urls: ["<all_urls>"] }});
chrome.webRequest.onErrorOccurred.addListener(clearAttempt, {{ urls: ["<all_urls>"] }});
"#,
        js_literal(username),
        js_literal(password),
        js_literal(&host),
        endpoint.port,
    );

    let manifest_path = directory.join("manifest.json");
    let script_path = directory.join("background.js");
    fs::write(
        &manifest_path,
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .ctx(manifest_path.clone())?;
    fs::write(&script_path, script).ctx(script_path.clone())?;
    fs::set_permissions(&directory, fs::Permissions::from_mode(0o700)).ctx(directory.clone())?;
    fs::set_permissions(&manifest_path, fs::Permissions::from_mode(0o600)).ctx(manifest_path)?;
    fs::set_permissions(&script_path, fs::Permissions::from_mode(0o600)).ctx(script_path)?;
    Ok(directory)
}

/// JSON-encode a string for safe embedding in JavaScript. `serde_json` handles
/// quotes, backslashes, control characters and the `</script>` class of issues.
fn js_literal(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".into())
}

pub fn remove(instance_id: Uuid, application_directory: &Path) {
    let _ = fs::remove_dir_all(extension_directory(instance_id, application_directory));
}

pub fn extension_directory(instance_id: Uuid, application_directory: &Path) -> PathBuf {
    application_directory
        .join("ProxyAuth")
        .join(instance_id.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!("ytray-proxy-{tag}-{}", Uuid::new_v4()));
        fs::create_dir_all(&directory).unwrap();
        directory
    }

    #[test]
    fn writes_manifest_and_matching_script() {
        let root = temp_dir("write");
        let directory = write(
            Uuid::new_v4(),
            "user\"name",
            "pa\\ss",
            "http://10.0.0.1:8080",
            &root,
        )
        .unwrap();
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(directory.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(manifest["manifest_version"], 3);
        assert!(manifest["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|value| value == "webRequestAuthProvider"));
        let script = fs::read_to_string(directory.join("background.js")).unwrap();
        assert!(script.contains(r#""user\"name""#));
        assert!(script.contains("const proxyPort = 8080;"));
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&directory).unwrap().permissions().mode() & 0o777,
            0o700
        );
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn rejects_empty_credentials() {
        let root = temp_dir("empty");
        assert!(write(Uuid::new_v4(), "", "", "http://127.0.0.1:1", &root).is_err());
        fs::remove_dir_all(root).ok();
    }
}
