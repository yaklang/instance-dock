//! Yak engine native-messaging host.
//!
//! The bundled Yakit Browser Agent can open a native port named
//! `com.yaklang.ytray_engine`. Chrome launches this executable with the caller
//! origin as its first argument. The host exposes the local Yak engine unix
//! sockets to the extension, matching the macOS implementation.
//!
//! Wire format for the native port is a 4-byte little-endian length followed by
//! a JSON object. The relay after `yak_engine_open` is a raw byte pipe.

use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::io::{FromRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Value};

use crate::error::{IoContext, Result};

pub const HOST_NAME: &str = "com.yaklang.ytray_engine";
/// The manifest `key` in the bundled extension fixes this ID.
pub const EXTENSION_ID: &str = "mcnaombmlombekhbonfndagbcfhmoail";
const PREFIX: &str = "yak-browser-bridge-v1-";
const MAX_FRAME: usize = 4096;
const CONNECT_TIMEOUT: Duration = Duration::from_millis(400);

fn directory() -> PathBuf {
    PathBuf::from(format!("/tmp/yak-be-{}", unsafe { libc::geteuid() }))
}

/// Register the host in the browser profile so only that isolated instance can
/// launch it. Chrome resolves `NativeMessagingHosts` under its user-data-dir.
pub fn register(profile: &Path, executable: &Path, extension_id: &str) -> Result<()> {
    if extension_id.len() != 32
        || !extension_id
            .chars()
            .all(|value| ('a'..='p').contains(&value))
    {
        return Err(crate::YTrayError::ExtensionInstallFailed(
            "插件 ID 不是有效的 Chromium 扩展 ID".into(),
        ));
    }
    let directory = profile.join("NativeMessagingHosts");
    fs::create_dir_all(&directory).ctx(directory.clone())?;
    let executable = fs::canonicalize(executable).unwrap_or_else(|_| executable.to_path_buf());
    let manifest = json!({
        "name": HOST_NAME,
        "description": "YTray Yak engine bridge",
        "path": executable.display().to_string(),
        "type": "stdio",
        "allowed_origins": [format!("chrome-extension://{extension_id}/")],
    });
    let target = directory.join(format!("{HOST_NAME}.json"));
    let temporary = target.with_extension("json.tmp");
    fs::write(
        &temporary,
        serde_json::to_vec_pretty(&manifest).expect("manifest"),
    )
    .ctx(temporary.clone())?;
    let _ = fs::set_permissions(&temporary, fs::Permissions::from_mode(0o600));
    fs::rename(&temporary, &target).ctx(target)
}

/// Handle a Chrome native-messaging launch. Returns false when the first
/// argument is not a Chrome extension origin.
pub fn run_if_requested(caller: &str) -> bool {
    if !caller.starts_with("chrome-extension://") {
        return false;
    }
    let extension_id = caller
        .trim_start_matches("chrome-extension://")
        .trim_end_matches('/');
    if extension_id.len() != 32
        || !extension_id
            .chars()
            .all(|value| ('a'..='p').contains(&value))
    {
        eprintln!("YTray Native Messaging: invalid caller origin");
        std::process::exit(2);
    }
    let origin = format!("chrome-extension://{extension_id}");
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }
    let result = handle(&origin);
    if let Err(error) = result {
        eprintln!("YTray Native Messaging: {error}");
        std::process::exit(2);
    }
    true
}

fn handle(origin: &str) -> io::Result<()> {
    let mut input = io::stdin();
    let mut output = io::stdout();
    let request = read_frame(&mut input)?;
    match request.get("type").and_then(Value::as_str) {
        Some("yak_engine_discover") => {
            write_frame(&mut output, &json!({ "targets": discover(&directory()) }))
        }
        Some("yak_engine_open") => relay(&request, origin, &directory(), input, output),
        _ => Err(invalid("unknown native request")),
    }
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Target {
    socket_name: String,
    engine_identity_id: String,
    engine_instance_id: String,
    frontend_id: String,
    frontend_name: String,
    pid: i32,
    protocol_version: i64,
    #[serde(rename = "type")]
    kind: String,
}

impl Target {
    fn valid(&self) -> bool {
        self.kind == "engine"
            && self.protocol_version == 3
            && self.pid > 0
            && !self.engine_identity_id.is_empty()
            && self.engine_identity_id.len() <= 160
            && !self.frontend_id.is_empty()
            && self.frontend_id.len() <= 160
            && !self.frontend_name.is_empty()
            && self.frontend_name.len() <= 160
            && valid_socket(&self.socket_name, &self.engine_instance_id)
    }

    fn wire(&self) -> Value {
        json!({
            "mode": "engine",
            "exactInstance": true,
            "socketName": self.socket_name,
            "engineIdentityId": self.engine_identity_id,
            "engineInstanceId": self.engine_instance_id,
            "frontendId": self.frontend_id,
            "frontendName": self.frontend_name,
        })
    }
}

fn valid_socket(name: &str, instance_id: &str) -> bool {
    if instance_id.len() != 39 || !instance_id.starts_with("engine-") {
        return false;
    }
    let suffix = &instance_id["engine-".len()..];
    suffix.len() == 32
        && suffix
            .chars()
            .all(|value| value.is_ascii_digit() || ('a'..='f').contains(&value))
        && name == format!("{PREFIX}{instance_id}.sock")
}

fn discover(directory: &Path) -> Vec<Value> {
    if !private_path(directory, true) {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.starts_with(PREFIX) && name.ends_with(".json"))
        .collect();
    names.sort();
    names
        .into_iter()
        .filter_map(|name| {
            let hint: Target = read_private_json(&directory.join(&name))?;
            if !hint.valid() || name != format!("{PREFIX}{}.json", hint.engine_instance_id) {
                return None;
            }
            let (mut socket, pid) =
                connect_socket(&directory.join(&hint.socket_name), CONNECT_TIMEOUT).ok()?;
            if pid != hint.pid {
                return None;
            }
            write_frame(
                &mut socket,
                &json!({
                    "type": "discover",
                    "engineInstanceId": hint.engine_instance_id,
                    "engineIdentityId": hint.engine_identity_id,
                }),
            )
            .ok()?;
            let reply = read_frame(&mut socket).ok()?;
            let target: Target = serde_json::from_value(reply).ok()?;
            if !target.valid()
                || target.socket_name != hint.socket_name
                || target.pid != pid
                || target.engine_identity_id != hint.engine_identity_id
                || target.engine_instance_id != hint.engine_instance_id
            {
                return None;
            }
            Some(target.wire())
        })
        .collect()
}

fn relay<R, W>(
    request: &Value,
    origin: &str,
    directory: &Path,
    input: R,
    output: W,
) -> io::Result<()>
where
    R: Read + Send + 'static,
    W: Write + Send,
{
    let name = request
        .get("socketName")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("socketName is required"))?;
    let instance = request
        .get("engineInstanceId")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("engineInstanceId is required"))?;
    if !valid_socket(name, instance) {
        return Err(invalid("invalid engine socket"));
    }
    let identity = request
        .get("engineIdentityId")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty() && value.len() <= 160)
        .ok_or_else(|| invalid("engineIdentityId is required"))?;
    let purpose = request
        .get("purpose")
        .and_then(Value::as_str)
        .filter(|value| *value == "pair" || *value == "connect")
        .ok_or_else(|| invalid("purpose must be pair or connect"))?;

    let (mut engine, _) = connect_socket(&directory.join(name), Duration::ZERO)?;
    write_frame(
        &mut engine,
        &json!({
            "type": "open",
            "origin": origin,
            "purpose": purpose,
            "engineInstanceId": instance,
            "engineIdentityId": identity,
        }),
    )?;
    let mut writer = engine.try_clone()?;
    // The browser owns stdin; when it closes, propagate EOF to the engine so a
    // half-closed relay can finish instead of hanging until the browser exits.
    std::thread::spawn(move || {
        let mut input = input;
        let _ = io::copy(&mut input, &mut writer);
        let _ = writer.shutdown(std::net::Shutdown::Write);
    });
    let mut output = output;
    let mut engine_reader = engine;
    io::copy(&mut engine_reader, &mut output)?;
    output.flush()
}

fn read_frame(reader: &mut impl Read) -> io::Result<Value> {
    let mut header = [0u8; 4];
    reader.read_exact(&mut header)?;
    let length = u32::from_le_bytes(header) as usize;
    if length == 0 || length > MAX_FRAME {
        return Err(invalid("invalid frame length"));
    }
    let mut data = vec![0u8; length];
    reader.read_exact(&mut data)?;
    let value: Value = serde_json::from_slice(&data)
        .map_err(|error| invalid(&format!("invalid frame: {error}")))?;
    if !value.is_object() {
        return Err(invalid("frame is not a JSON object"));
    }
    Ok(value)
}

fn write_frame(writer: &mut impl Write, value: &Value) -> io::Result<()> {
    let data = serde_json::to_vec(value).map_err(|error| invalid(&format!("frame: {error}")))?;
    if data.is_empty() || data.len() > MAX_FRAME {
        return Err(invalid("frame is too large"));
    }
    writer.write_all(&(data.len() as u32).to_le_bytes())?;
    writer.write_all(&data)?;
    writer.flush()
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn private_path(path: &Path, directory: bool) -> bool {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return false;
    };
    let expected_mode = if directory { 0o700 } else { 0o600 };
    metadata.uid() == unsafe { libc::geteuid() }
        && metadata.permissions().mode() & 0o777 == expected_mode
        && if directory {
            metadata.is_dir()
        } else {
            metadata.file_type().is_socket()
        }
}

fn read_private_json(path: &Path) -> Option<Target> {
    let metadata = fs::symlink_metadata(path).ok()?;
    if metadata.uid() != unsafe { libc::geteuid() }
        || !metadata.is_file()
        || metadata.len() == 0
        || metadata.len() > MAX_FRAME as u64
    {
        return None;
    }
    let fd = unsafe {
        libc::open(
            std::ffi::CString::new(path.as_os_str().as_encoded_bytes())
                .ok()?
                .as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return None;
    }
    let mut file = unsafe { fs::File::from_raw_fd(fd) };
    let mut data = Vec::new();
    file.read_to_end(&mut data).ok()?;
    serde_json::from_slice(&data).ok()
}

fn connect_socket(path: &Path, timeout: Duration) -> io::Result<(UnixStream, i32)> {
    if !private_path(path.parent().unwrap_or(Path::new("/")), true) || !private_path(path, false) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "engine socket is not private",
        ));
    }
    let bytes = path.as_os_str().as_encoded_bytes();
    let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    if bytes.len() + 1 > address.sun_path.len() {
        return Err(invalid("engine socket path is too long"));
    }
    address.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (index, byte) in bytes.iter().enumerate() {
        address.sun_path[index] = *byte as libc::c_char;
    }
    let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let set_timeout = |fd: RawFd, option: libc::c_int, value: Duration| {
        let timeval = libc::timeval {
            tv_sec: value.as_secs() as _,
            tv_usec: value.subsec_micros() as _,
        };
        unsafe {
            libc::setsockopt(
                fd,
                libc::SOL_SOCKET,
                option,
                &timeval as *const _ as *const libc::c_void,
                std::mem::size_of::<libc::timeval>() as libc::socklen_t,
            );
        }
    };
    if !timeout.is_zero() {
        set_timeout(fd, libc::SO_SNDTIMEO, timeout);
        set_timeout(fd, libc::SO_RCVTIMEO, timeout);
    }
    let connected = unsafe {
        libc::connect(
            fd,
            &address as *const _ as *const libc::sockaddr,
            std::mem::size_of::<libc::sockaddr_un>() as libc::socklen_t,
        )
    };
    if connected != 0 {
        let error = io::Error::last_os_error();
        unsafe { libc::close(fd) };
        return Err(error);
    }
    let mut credentials: libc::ucred = unsafe { std::mem::zeroed() };
    let mut length = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let result = unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            &mut credentials as *mut _ as *mut libc::c_void,
            &mut length,
        )
    };
    if result != 0 || credentials.uid != unsafe { libc::geteuid() } || credentials.pid <= 0 {
        unsafe { libc::close(fd) };
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "engine peer is not the current user",
        ));
    }
    if !timeout.is_zero() {
        set_timeout(fd, libc::SO_SNDTIMEO, Duration::ZERO);
        set_timeout(fd, libc::SO_RCVTIMEO, Duration::ZERO);
    }
    Ok((unsafe { UnixStream::from_raw_fd(fd) }, credentials.pid))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::os::unix::net::UnixListener;

    fn temp_dir(_tag: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!("yh{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&directory).unwrap();
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o700)).unwrap();
        directory
    }

    #[test]
    fn frame_roundtrip_rejects_oversized_and_non_object_frames() {
        let mut buffer = Vec::new();
        write_frame(&mut buffer, &json!({ "type": "discover" })).unwrap();
        let mut cursor = Cursor::new(buffer);
        assert_eq!(read_frame(&mut cursor).unwrap()["type"], "discover");

        let mut cursor = Cursor::new(vec![0u8; 4]);
        assert!(read_frame(&mut cursor).is_err());
        let mut oversized = Vec::new();
        oversized.extend_from_slice(&((MAX_FRAME as u32) + 1).to_le_bytes());
        assert!(read_frame(&mut Cursor::new(oversized)).is_err());
        let mut scalar = Vec::new();
        scalar.extend_from_slice(&4u32.to_le_bytes());
        scalar.extend_from_slice(b"true");
        assert!(read_frame(&mut Cursor::new(scalar)).is_err());
    }

    #[test]
    fn socket_names_must_match_the_instance() {
        let instance = format!("engine-{}", "a".repeat(32));
        assert!(valid_socket(&format!("{PREFIX}{instance}.sock"), &instance));
        assert!(!valid_socket("other.sock", &instance));
        assert!(!valid_socket(
            &format!("{PREFIX}engine-{}.sock", "A".repeat(32)),
            &format!("engine-{}", "A".repeat(32))
        ));
    }

    #[test]
    fn register_writes_private_manifest() {
        let profile = temp_dir("register");
        register(&profile, Path::new("/usr/bin/ytray"), EXTENSION_ID).unwrap();
        let path = profile
            .join("NativeMessagingHosts")
            .join(format!("{HOST_NAME}.json"));
        let manifest: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(manifest["name"], HOST_NAME);
        assert_eq!(manifest["type"], "stdio");
        assert_eq!(
            manifest["allowed_origins"][0],
            format!("chrome-extension://{EXTENSION_ID}/")
        );
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        fs::remove_dir_all(profile).ok();
    }

    #[test]
    fn discovery_and_relay_use_the_engine_socket() {
        let directory = temp_dir("discover");
        let instance = format!("engine-{}", "b".repeat(32));
        let socket_path = directory.join(format!("{PREFIX}{instance}.sock"));
        let listener = UnixListener::bind(&socket_path).unwrap();
        fs::set_permissions(&socket_path, fs::Permissions::from_mode(0o600)).unwrap();
        let hint = json!({
            "socketName": format!("{PREFIX}{instance}.sock"),
            "engineIdentityId": "identity",
            "engineInstanceId": instance,
            "frontendId": "frontend",
            "frontendName": "Frontend",
            "pid": std::process::id(),
            "protocolVersion": 3,
            "type": "engine",
        });
        let hint_path = directory.join(format!("{PREFIX}{instance}.json"));
        fs::write(&hint_path, serde_json::to_vec(&hint).unwrap()).unwrap();
        fs::set_permissions(&hint_path, fs::Permissions::from_mode(0o600)).unwrap();

        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let request = read_frame(&mut stream).unwrap();
            assert_eq!(request["type"], "discover");
            write_frame(&mut stream, &hint).unwrap();
            // Second connection: open then raw relay.
            let (mut stream, _) = listener.accept().unwrap();
            let open = read_frame(&mut stream).unwrap();
            assert_eq!(open["type"], "open");
            assert_eq!(open["origin"], format!("chrome-extension://{EXTENSION_ID}"));
            let mut buffer = [0u8; 4];
            stream.read_exact(&mut buffer).unwrap();
            stream.write_all(b"pong").unwrap();
            drop(stream);
        });

        let targets = discover(&directory);
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0]["engineInstanceId"], instance);

        let request = json!({
            "socketName": format!("{PREFIX}{instance}.sock"),
            "engineInstanceId": instance,
            "engineIdentityId": "identity",
            "purpose": "connect",
        });
        let mut output = Vec::new();
        relay(
            &request,
            &format!("chrome-extension://{EXTENSION_ID}"),
            &directory,
            Cursor::new(b"ping".to_vec()),
            &mut output,
        )
        .unwrap();
        assert_eq!(output, b"pong".to_vec());
        server.join().unwrap();
        fs::remove_dir_all(directory).ok();
    }
}
