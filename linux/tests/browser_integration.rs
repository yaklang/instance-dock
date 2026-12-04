//! Integration tests against a real Chromium-family browser.
//!
//! Run explicitly:
//!   YTRAY_TEST_BROWSER=/path/to/chrome cargo test --test browser_integration -- --ignored --nocapture
//!
//! Tests are ignored by default because they start real browser processes.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ytray_core::engine::Engine;
use ytray_core::models::{BrowserInstance, InstanceStatus, LaunchMode, LaunchSettings};

fn browser_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("YTRAY_TEST_BROWSER") {
        return Some(PathBuf::from(path));
    }
    let candidates = [
        "/usr/bin/google-chrome-stable",
        "/usr/bin/google-chrome",
        "/usr/bin/chromium",
        "/opt/google/chrome/chrome",
    ];
    candidates
        .iter()
        .map(PathBuf::from)
        .find(|path| path.is_file())
}

fn setup(tag: &str) -> (Arc<Mutex<Engine>>, PathBuf) {
    let directory = std::env::temp_dir().join(format!(
        "ytray-it-{tag}-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    let mut engine = Engine::load(directory.clone()).unwrap();
    let browser = browser_path().expect("set YTRAY_TEST_BROWSER");
    let runtime =
        ytray_core::runtime::inspect_selected(&browser).expect("browser must run --version");
    engine.state.runtimes = vec![runtime.clone()];
    engine.state.settings = LaunchSettings {
        default_runtime_id: Some(runtime.id),
        home_url: "about:blank".into(),
        debug_port: 9400,
        profile_root: Some(directory.join("Profiles")),
        additional_flags: {
            let extra = std::env::var("YTRAY_TEST_EXTRA_FLAGS").unwrap_or_default();
            format!("--headless=new\n--no-sandbox\n--disable-gpu\n{extra}")
                .trim()
                .to_string()
        },
        ..Default::default()
    };
    (Arc::new(Mutex::new(engine)), directory)
}

fn wait_running(engine: &Arc<Mutex<Engine>>, id: uuid::Uuid) -> BrowserInstance {
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    loop {
        if let Ok(engine) = engine.lock() {
            if let Some(instance) = engine.instance(id) {
                if instance.status == InstanceStatus::Running {
                    return instance.clone();
                }
            }
        }
        assert!(
            std::time::Instant::now() < deadline,
            "instance did not start"
        );
        std::thread::sleep(Duration::from_millis(150));
    }
}

#[test]
#[ignore]
fn launches_isolated_instance_and_captures() {
    let (engine, directory) = setup("launch");
    let id = {
        let mut engine = engine.lock().unwrap();
        let settings = engine.state.settings.clone();
        let record = engine.launch(LaunchMode::Quick, &settings, None).unwrap();
        assert_eq!(record.status, InstanceStatus::Running);
        assert!(record.profile_path.starts_with(&directory));
        assert!(record.profile_path.exists());
        assert!(record.debug_port >= 9400);
        record.id
    };
    {
        let mut engine = engine.lock().unwrap();
        engine.finish_launch(id).unwrap();
    }
    let instance = wait_running(&engine, id);
    println!(
        "started pid={} port={} profile={}",
        instance.process_id,
        instance.debug_port,
        instance.profile_path.display()
    );

    let version = ytray_core::cdp::version_info(instance.debug_port).unwrap();
    println!("browser: {}", version["Browser"]);
    assert!(version["webSocketDebuggerUrl"].is_string());

    let targets = ytray_core::cdp::targets(instance.debug_port).unwrap();
    assert!(!targets.is_empty(), "no CDP targets");

    let screenshot = {
        let mut engine = engine.lock().unwrap();
        engine.capture(id).unwrap()
    };
    let bytes = std::fs::read(&screenshot).unwrap();
    assert!(bytes.starts_with(&[0x89, b'P', b'N', b'G']));
    println!(
        "screenshot: {} bytes at {}",
        bytes.len(),
        screenshot.display()
    );

    let thumbnail_path = directory.join("Thumbnails").join(format!("{id}.png"));
    let thumbnail = ytray_core::screenshot::capture_thumbnail(instance.debug_port, &thumbnail_path)
        .unwrap()
        .expect("thumbnail");
    assert!(thumbnail.is_file());

    {
        let mut engine = engine.lock().unwrap();
        engine.stop(id).unwrap();
    }
    std::thread::sleep(Duration::from_millis(400));
    assert!(!ytray_core::launcher::process_alive(instance.process_id));
    let engine = engine.lock().unwrap();
    let record = engine.instance(id).expect("history retained");
    assert_eq!(record.status, InstanceStatus::Stopped);
    drop(engine);
    std::fs::remove_dir_all(directory).ok();
}

fn write_test_extension(root: &std::path::Path, marker_port: u16) -> PathBuf {
    let directory = root.join("extension");
    std::fs::create_dir_all(&directory).unwrap();
    // The same public key as the bundled extension makes the derived ID stable
    // and valid for Chromium's manifest parser.
    let key = concat!(
        "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEA1bj9d0jEOY87aT9nk4Ov7svZVnrFPD0dJsS3",
        "9exzqMIJGMkGmqQ7J4TfFLlAV3Ckm9uszkMyw1oKKM/5ejd662B2uTcolHcSzmEVKLTGLvwUylWE6YJW",
        "cb3b5G88bzkcQepnNdz3gg3JvMhwPBNMk4qeSAHtX7u6S5zjoX4AyvQg5/qs29zViUTZoPcSEprJidaM",
        "ilKwGxsJ5VpgtUXCE7JoKgadm/CK4iwJF5yCmKrkCi6xFwrt/qfrLAd6qXae7d5PDztxNyU+KSHX6FUHF",
        "fvJx9cmeIjIIJiZ35RHV78oT2beATSrU70uxg6in2JMy0z9SnpoV4euJ4Xyh6f/cwIDAQAB"
    );
    std::fs::write(
        directory.join("manifest.json"),
        serde_json::to_vec(&serde_json::json!({
            "manifest_version": 3,
            "name": "YTray Probe Extension",
            "version": "0.2.22",
            "key": key,
            "content_scripts": [{
                "matches": ["<all_urls>"],
                "js": ["content.js"],
                "run_at": "document_start"
            }]
        }))
        .unwrap(),
    )
    .unwrap();
    std::fs::write(
        directory.join("content.js"),
        format!("fetch('http://127.0.0.1:{marker_port}/hit').catch(() => {{}});"),
    )
    .unwrap();
    directory
}

#[test]
#[ignore]
fn loads_extension_and_pins_toolbar() {
    let (engine, directory) = setup("extension");
    let hit = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    let hit_flag = hit.clone();
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            if request.url().starts_with("/hit") {
                hit_flag.store(true, std::sync::atomic::Ordering::SeqCst);
                let _ = request.respond(tiny_http::Response::empty(204));
            } else {
                let _ = request.respond(tiny_http::Response::from_string(
                    "<title>probe</title>probe",
                ));
            }
        }
    });
    let extension = write_test_extension(&directory, port);
    let plugin = ytray_core::models::BrowserPlugin::new(
        "YTray Probe Extension",
        "0.2.22",
        extension.clone(),
        3,
    );
    let extension_id = ytray_core::extensions::chromium_extension_id_for_plugin(&plugin).unwrap();
    let id = {
        let mut engine = engine.lock().unwrap();
        engine.state.plugins = vec![plugin.clone()];
        engine.state.settings.plugin_ids = vec![plugin.id];
        engine.state.settings.home_url = format!("http://127.0.0.1:{port}/page");
        let settings = engine.state.settings.clone();
        engine
            .launch(LaunchMode::Quick, &settings, None)
            .unwrap()
            .id
    };
    engine.lock().unwrap().finish_launch(id).unwrap();
    let instance = wait_running(&engine, id);

    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    while !hit.load(std::sync::atomic::Ordering::SeqCst) && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(
        hit.load(std::sync::atomic::Ordering::SeqCst),
        "extension content script did not run"
    );

    let preferences: serde_json::Value = serde_json::from_slice(
        &std::fs::read(instance.profile_path.join("Default").join("Preferences")).unwrap(),
    )
    .unwrap();
    let pinned: Vec<&str> = preferences["extensions"]["pinned_extensions"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect();
    assert!(pinned.contains(&extension_id.as_str()), "pinned={pinned:?}");

    println!("loaded {extension_id} from {}", extension.display());

    engine.lock().unwrap().stop(id).unwrap();
    std::fs::remove_dir_all(directory).ok();
}

#[test]
#[ignore]
fn mcp_serves_browser_tools_over_http() {
    let (engine, directory) = setup("mcp");
    let port = 19_240;
    let mut server = ytray_core::mcp::McpServer::start(engine.clone(), port).unwrap();
    let url = format!("http://127.0.0.1:{port}/mcp");

    let initialize = ureq::post(&url)
        .set("Content-Type", "application/json")
        .send_json(serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "protocolVersion": "2025-06-18" }
        }))
        .unwrap()
        .into_json::<serde_json::Value>()
        .unwrap();
    assert_eq!(initialize["result"]["protocolVersion"], "2025-06-18");

    let tools = ureq::post(&url)
        .set("Content-Type", "application/json")
        .send_json(serde_json::json!({
            "jsonrpc": "2.0", "id": 2, "method": "tools/list"
        }))
        .unwrap()
        .into_json::<serde_json::Value>()
        .unwrap();
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert!(names.contains(&"list_browser_runtimes"));
    assert!(names.contains(&"open_browser_instance"));

    let runtimes = ureq::post(&url)
        .set("Content-Type", "application/json")
        .send_json(serde_json::json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": { "name": "list_browser_runtimes", "arguments": {} }
        }))
        .unwrap()
        .into_json::<serde_json::Value>()
        .unwrap();
    let text = runtimes["result"]["content"][0]["text"].as_str().unwrap();
    let payload: serde_json::Value = serde_json::from_str(text).unwrap();
    assert_eq!(payload["runtimes"].as_array().unwrap().len(), 1);

    let forbidden = ureq::post(&url)
        .set("Content-Type", "application/json")
        .set("Host", "evil.example")
        .send_json(serde_json::json!({ "jsonrpc": "2.0", "id": 4, "method": "ping" }));
    match forbidden {
        Err(ureq::Error::Status(status, _)) => assert_eq!(status, 403),
        other => panic!("expected 403, got {other:?}"),
    }

    server.stop();
    std::fs::remove_dir_all(directory).ok();
}

#[test]
#[ignore]
fn restores_history_with_original_profile() {
    let (engine, directory) = setup("restore");
    let (id, profile) = {
        let mut engine = engine.lock().unwrap();
        let settings = engine.state.settings.clone();
        let record = engine.launch(LaunchMode::Quick, &settings, None).unwrap();
        engine.finish_launch(record.id).ok();
        (record.id, record.profile_path)
    };
    std::thread::sleep(Duration::from_millis(600));
    {
        let mut engine = engine.lock().unwrap();
        let _ = engine.stop(id);
    }
    {
        let mut engine = engine.lock().unwrap();
        let settings = engine.instance(id).unwrap().settings.clone();
        let record = engine
            .launch(LaunchMode::Quick, &settings, Some(id))
            .unwrap();
        assert_eq!(record.id, id);
        assert_eq!(record.profile_path, profile);
        engine.finish_launch(id).ok();
    }
    let instance = wait_running(&engine, id);
    assert_eq!(instance.profile_path, profile);
    println!(
        "restored pid={} port={}",
        instance.process_id, instance.debug_port
    );
    {
        let mut engine = engine.lock().unwrap();
        let _ = engine.stop(id);
    }
    std::fs::remove_dir_all(directory).ok();
}
