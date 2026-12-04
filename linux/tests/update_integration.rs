//! End-to-end check for the in-app update path used by the AppImage build.
//!
//! This deliberately runs outside the unit-test module so Linux CI exercises
//! manifest validation, authenticated-shape download, SHA-256 verification,
//! atomic replacement, `.old` backup and rollback as one flow.

use std::io::{Read, Write};
use std::net::TcpListener;

use sha2::{Digest, Sha256};
use ytray_core::update::{self, ReleaseAsset};

fn checksum(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn serve(listener: TcpListener, manifest: Vec<u8>, asset: Vec<u8>) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        for response in [manifest, asset] {
            let (mut stream, _) = listener.accept().expect("accept update request");
            let mut request = [0u8; 4096];
            let read = stream.read(&mut request).unwrap_or(0);
            let path = String::from_utf8_lossy(&request[..read]);
            let content_type = if path.contains("latest.json") {
                "application/json"
            } else {
                "application/octet-stream"
            };
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: {content_type}\r\nConnection: close\r\n\r\n",
                response.len()
            );
            stream.write_all(header.as_bytes()).expect("write header");
            stream.write_all(&response).expect("write body");
        }
    })
}

#[test]
fn appimage_update_checks_downloads_and_rolls_back() {
    let payload = b"replacement-appimage-payload".to_vec();
    let temporary =
        std::env::temp_dir().join(format!("ytray-update-integration-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&temporary).unwrap();
    let target = temporary.join("YTray.AppImage");
    std::fs::write(&target, b"current-appimage-payload").unwrap();
    let digest = checksum(&payload);

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let base = format!("http://{address}");
    let manifest = serde_json::json!({
        "schema_version": 1,
        "product": "ytray",
        "version": "0.3.6",
        "release_notes_text": "in-app update integration",
        "assets": [{
            "platform": "linux",
            "architecture": "amd64",
            "kind": "appimage",
            "filename": "YTray-0.3.6-x86_64.AppImage",
            "url": format!("{base}/ytray/0.3.6/YTray-0.3.6-x86_64.AppImage"),
            "sha256": digest,
            "size": payload.len(),
        }]
    });
    let server = serve(
        listener,
        serde_json::to_vec(&manifest).unwrap(),
        payload.clone(),
    );

    let check = update::check_from(&format!("{base}/latest.json"), "0.3.5")
        .expect("update manifest should load");
    assert!(check.available);
    assert_eq!(check.latest, "0.3.6");
    assert_eq!(
        check.notes_text.as_deref(),
        Some("in-app update integration")
    );

    let asset: ReleaseAsset = check.asset.expect("linux AppImage asset");
    let mut progress = Vec::new();
    update::install_appimage(&asset, &target, |event| progress.push(event))
        .expect("update should install");
    assert_eq!(std::fs::read(&target).unwrap(), payload);
    assert!(progress.len() >= 2);
    assert_eq!(
        progress.last().map(|event| event.downloaded),
        Some(payload.len() as u64)
    );
    assert!(temporary.join("YTray.AppImage.old").is_file());

    update::rollback_appimage(&target).expect("rollback");
    assert_eq!(std::fs::read(&target).unwrap(), b"current-appimage-payload");
    server.join().unwrap();
    let _ = std::fs::remove_dir_all(temporary);
}
