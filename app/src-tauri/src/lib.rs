mod settings;

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use scrcpy_engine::{Adb, ScrcpySession, SessionConfig};
use serde::{Deserialize, Serialize};
use tauri::{Manager, State};

/// Launchable app metadata sent to the UI. `icon` is a PNG data URL.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AppInfo {
    package: String,
    label: String,
    #[serde(default)]
    version_name: String,
    #[serde(default)]
    version_code: u64,
    #[serde(default)]
    system: bool,
    #[serde(default)]
    icon: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct DeviceInfo {
    serial: String,
    state: String,
    model: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PacketInfo {
    size: usize,
    key_frame: bool,
    config: bool,
    pts: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProbeResult {
    serial: String,
    display_id: Option<i32>,
    codec: String,
    width: u32,
    height: u32,
    packets: Vec<PacketInfo>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct PlayerInfo {
    pid: u32,
    package: String,
    title: String,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

struct PlayerProcess {
    info: PlayerInfo,
    child: Child,
    rpc_port: Option<u16>,
}

fn allocate_loopback_port() -> Option<u16> {
    std::net::TcpListener::bind(("127.0.0.1", 0))
        .ok()?
        .local_addr()
        .ok()
        .map(|address| address.port())
}

fn rpc_snapshot(port: u16, package: &str) -> Result<Vec<u8>, String> {
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpStream};
    use std::time::Duration;

    let address: SocketAddr = format!("127.0.0.1:{port}")
        .parse()
        .map_err(|error| format!("invalid rpc address: {error}"))?;
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_millis(500))
        .map_err(|error| error.to_string())?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(4)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
    stream
        .write_all(format!("snapshot {package}\n").as_bytes())
        .map_err(|error| error.to_string())?;
    stream.flush().map_err(|error| error.to_string())?;
    let mut length = [0u8; 4];
    stream
        .read_exact(&mut length)
        .map_err(|error| error.to_string())?;
    let length = u32::from_be_bytes(length) as usize;
    if length == 0 || length > 32 * 1024 * 1024 {
        return Err("invalid snapshot payload size".to_string());
    }
    let mut payload = vec![0u8; length];
    stream
        .read_exact(&mut payload)
        .map_err(|error| error.to_string())?;
    if payload.starts_with(b"\x89PNG\r\n\x1a\n") {
        Ok(payload)
    } else {
        Err(String::from_utf8_lossy(&payload).into_owned())
    }
}

fn base64_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        output.push(ALPHABET[((triple >> 18) & 0x3f) as usize] as char);
        output.push(ALPHABET[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            output.push(ALPHABET[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            output.push('=');
        }
        if chunk.len() > 2 {
            output.push(ALPHABET[(triple & 0x3f) as usize] as char);
        } else {
            output.push('=');
        }
    }
    output
}

#[tauri::command]
fn capture_ui_snapshot(
    state: State<'_, PlayerManager>,
    serial: String,
    package: String,
    adb_path: Option<String>,
) -> Result<Option<String>, String> {
    if package.is_empty()
        || package.len() > 128
        || !package
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_'))
    {
        return Err("invalid package name".to_string());
    }

    let mut ports: Vec<(u16, String)> = Vec::new();
    if let Ok(sessions) = state.sessions.lock() {
        for process in sessions.iter() {
            if let Some(port) = process.rpc_port
                && process.info.package == package
            {
                ports.push((port, process.info.package.clone()));
            }
        }
    }
    if let Ok(desktops) = state.desktops.lock() {
        for process in desktops.iter() {
            if let Some(port) = process.rpc_port {
                ports.push((port, "Desktop canvas".to_string()));
            }
        }
    }

    for (port, owner) in ports {
        match rpc_snapshot(port, &package) {
            Ok(png) => {
                eprintln!(
                    "capture_ui_snapshot {package}: {owner} rpc port {port} ({} bytes)",
                    png.len()
                );
                return Ok(Some(format!("data:image/png;base64,{}", base64_encode(&png))));
            }
            Err(error) => {
                eprintln!("snapshot via rpc port {port} failed: {error}");
            }
        }
    }

    // Fallback for apps shown on the physical display: adb screencap.
    let adb = resolve_adb(adb_path)?;
    match adb.screenshot_png(&serial) {
        Ok(png) => {
            eprintln!(
                "capture_ui_snapshot {package}: physical screencap ({} bytes)",
                png.len()
            );
            Ok(Some(format!("data:image/png;base64,{}", base64_encode(&png))))
        }
        Err(error) => {
            eprintln!("ui snapshot fallback failed: {error}");
            Ok(None)
        }
    }
}

#[derive(Default)]
struct PlayerManager {
    sessions: Mutex<Vec<PlayerProcess>>,
    desktops: Mutex<Vec<PlayerProcess>>,
}

impl PlayerManager {
    /// Terminate every spawned player/desktop process. Best effort: ignore
    /// errors for children that already exited.
    fn shutdown(&self) {
        if let Ok(mut sessions) = self.sessions.lock() {
            for process in sessions.iter_mut() {
                let _ = process.child.kill();
                let _ = process.child.wait();
            }
            sessions.clear();
        }

        if let Ok(mut desktops) = self.desktops.lock() {
            for process in desktops.iter_mut() {
                let _ = process.child.kill();
                let _ = process.child.wait();
            }
            desktops.clear();
        }
    }
}

impl Drop for PlayerManager {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[tauri::command]
fn get_settings(app: tauri::AppHandle) -> Result<settings::Settings, String> {
    settings::load(&app)
}

#[tauri::command]
fn set_settings(app: tauri::AppHandle, mut settings: settings::Settings) -> Result<(), String> {
    // The UI only edits display/streaming fields. Preserve machine-level
    // fields (layout path, preferred serial, theme) written outside the UI.
    if let Ok(current) = settings::load(&app) {
        settings.device_serial = current.device_serial;
        settings.layout_path = current.layout_path;
        settings.theme = current.theme;
    }
    settings::save(&app, &settings)
}

/// Resolve the `adb` executable from IPC input through the engine's allowlist.
///
/// The WebView may only pick `adb` / `adb.exe` (from `PATH`) or an absolute
/// path to a file with one of those names; anything else is rejected before it
/// can be spawned.
fn adb_candidates() -> Vec<PathBuf> {
    let name = if cfg!(windows) { "adb.exe" } else { "adb" };
    let mut candidates = Vec::new();

    for variable in ["ANDROID_SDK_ROOT", "ANDROID_HOME"] {
        if let Some(root) = std::env::var_os(variable) {
            candidates.push(
                PathBuf::from(root)
                    .join("platform-tools")
                    .join(name),
            );
        }
    }

    if cfg!(target_os = "macos") {
        if let Some(home) = std::env::var_os("HOME") {
            candidates.push(
                PathBuf::from(home)
                    .join("Library/Android/sdk/platform-tools")
                    .join(name),
            );
        }
        candidates.push(PathBuf::from("/opt/homebrew/bin").join(name));
        candidates.push(PathBuf::from("/usr/local/bin").join(name));
    } else if cfg!(windows) {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            candidates.push(
                PathBuf::from(local)
                    .join("Android/Sdk/platform-tools")
                    .join(name),
            );
        }
        if let Some(home) = std::env::var_os("USERPROFILE") {
            candidates.push(
                PathBuf::from(home)
                    .join("AppData/Local/Android/Sdk/platform-tools")
                    .join(name),
            );
        }
    } else if let Some(home) = std::env::var_os("HOME") {
        candidates.push(
            PathBuf::from(home)
                .join("Android/Sdk/platform-tools")
                .join(name),
        );
    }

    candidates
}

fn resolve_adb(adb_path: Option<String>) -> Result<Adb, String> {
    if let Some(candidate) = adb_path
        .as_deref()
        .map(str::trim)
        .filter(|path| !path.is_empty())
    {
        return Adb::validated(candidate).map_err(|error| error.to_string());
    }

    // GUI apps on macOS (and Windows) often do not inherit the shell PATH.
    // Prefer a real adb under the Android SDK or common package-manager paths,
    // then fall back to resolving `adb` through PATH.
    for candidate in adb_candidates() {
        if candidate.is_file()
            && let Ok(adb) = Adb::validated(candidate)
        {
            return Ok(adb);
        }
    }
    Adb::validated("adb").map_err(|error| error.to_string())
}

#[tauri::command]
fn list_devices(adb_path: Option<String>) -> Result<Vec<DeviceInfo>, String> {
    let adb = resolve_adb(adb_path)?;
    adb.devices()
        .map(|devices| {
            devices
                .into_iter()
                .map(|device| DeviceInfo {
                    serial: device.serial,
                    state: device.state,
                    model: device.model,
                })
                .collect()
        })
        .map_err(|error| error.to_string())
}


/// SHA-256 of the bundled on-device app metadata helper dex.
const HELPER_SHA256: &str = "3d531b9cef85651cfcfa11857f9847fddd4abef41009eac8847db0a06dbec44d";


/// Device information shown in the developer tools panel.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct DeviceDetails {
    serial: String,
    manufacturer: String,
    model: String,
    device: String,
    android_version: String,
    sdk: u32,
    abi: String,
    build_type: String,
    debuggable: bool,
    security_patch: String,
    resolution: String,
    density: u32,
    battery_level: i32,
    battery_status: String,
    battery_temperature_c: f32,
    storage_free_bytes: u64,
    storage_total_bytes: u64,
    wireless: bool,
}

#[tauri::command]
fn device_info(serial: String, adb_path: Option<String>) -> Result<DeviceDetails, String> {
    let adb = resolve_adb(adb_path)?;
    let shell = |command: &str| adb.shell(&serial, command).unwrap_or_default();

    let props = parse_props(&shell("getprop"));
    if props.is_empty() {
        return Err(format!(
            "could not read device properties from {serial}; is the device still connected?"
        ));
    }
    let prop = |key: &str| props.get(key).cloned().unwrap_or_default();

    let resolution = parse_wm_size(&shell("wm size"));
    let density = parse_wm_density(&shell("wm density")).unwrap_or(0);
    let (battery_level, battery_status, battery_temperature_c) =
        parse_battery(&shell("dumpsys battery"));
    let (storage_free_bytes, storage_total_bytes) = parse_storage(&shell("dumpsys diskstats"));

    let wireless = serial.contains(':') || !prop("service.adb.tcp.port").is_empty();
    eprintln!(
        "device_info {serial}: {} {} · Android {} (API {}) · {resolution}",
        prop("ro.product.manufacturer"),
        prop("ro.product.model"),
        prop("ro.build.version.release"),
        prop("ro.build.version.sdk")
    );

    Ok(DeviceDetails {
        serial: serial.clone(),
        manufacturer: prop("ro.product.manufacturer"),
        model: prop("ro.product.model"),
        device: prop("ro.product.device"),
        android_version: prop("ro.build.version.release"),
        sdk: prop("ro.build.version.sdk").parse().unwrap_or(0),
        abi: prop("ro.product.cpu.abi"),
        build_type: prop("ro.build.type"),
        debuggable: prop("ro.debuggable") == "1",
        security_patch: prop("ro.build.version.security_patch"),
        resolution,
        density,
        battery_level,
        battery_status,
        battery_temperature_c,
        storage_free_bytes,
        storage_total_bytes,
        wireless,
    })
}

#[tauri::command]
fn read_logcat(
    serial: String,
    package: Option<String>,
    lines: u32,
    level: Option<String>,
    adb_path: Option<String>,
) -> Result<String, String> {
    let adb = resolve_adb(adb_path)?;
    adb.logcat(&serial, package.as_deref(), lines, level.as_deref())
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn dump_ui_hierarchy(serial: String, adb_path: Option<String>) -> Result<String, String> {
    let adb = resolve_adb(adb_path)?;
    let xml = adb
        .dump_ui_hierarchy(&serial)
        .map_err(|error| error.to_string())?;
    eprintln!(
        "dump_ui_hierarchy {serial}: {} bytes",
        xml.len()
    );
    Ok(xml)
}

#[tauri::command]
fn dump_view_hierarchy(serial: String, adb_path: Option<String>) -> Result<String, String> {
    let adb = resolve_adb(adb_path)?;
    let dump = adb
        .dump_view_hierarchy(&serial)
        .map_err(|error| error.to_string())?;
    eprintln!(
        "dump_view_hierarchy {serial}: {} bytes",
        dump.len()
    );
    Ok(dump)
}

#[tauri::command]
fn perf_prepare(
    serial: String,
    package: String,
    reset_gfx: bool,
    adb_path: Option<String>,
) -> Result<scrcpy_engine::perf::PerfSessionInfo, String> {
    let adb = resolve_adb(adb_path)?;
    let session = match scrcpy_engine::perf::prepare(&adb, &serial, &package, reset_gfx) {
        Ok(session) => session,
        Err(error) => {
            eprintln!("perf_prepare {serial} {package} failed: {error}");
            return Err(error.to_string());
        }
    };
    eprintln!(
        "perf_prepare {serial} {package}: uid {} ({}) activity {}",
        session.uid, session.uid_label, session.activity
    );
    Ok(session)
}

#[tauri::command]
fn perf_sample(
    serial: String,
    package: String,
    uid: u32,
    include_power: bool,
    surface_layer: Option<String>,
    adb_path: Option<String>,
) -> Result<scrcpy_engine::perf::PerfSample, String> {
    let adb = resolve_adb(adb_path)?;
    match scrcpy_engine::perf::sample(
        &adb,
        &serial,
        &package,
        uid,
        include_power,
        surface_layer.as_deref(),
    ) {
        Ok(sample) => {
            if include_power {
                eprintln!(
                    "perf_sample {serial} {package}: frames={} janky={} cpu={:.1}% pss={}KiB",
                    sample.gfx.total_frames,
                    sample.gfx.janky_frames,
                    sample.cpu_percent,
                    sample.memory_pss_kb
                );
            }
            Ok(sample)
        }
        Err(error) => {
            eprintln!("perf_sample {serial} {package} failed: {error}");
            Err(error.to_string())
        }
    }
}

#[tauri::command]
fn perf_launch(
    serial: String,
    package: String,
    cold: bool,
    adb_path: Option<String>,
) -> Result<scrcpy_engine::perf::LaunchMetrics, String> {
    let adb = resolve_adb(adb_path)?;
    let metrics = scrcpy_engine::perf::measure_launch(&adb, &serial, &package, cold)
        .map_err(|error| error.to_string())?;
    eprintln!(
        "perf_launch {serial} {package}: {} total={}ms wait={}ms",
        metrics.launch_state, metrics.total_ms, metrics.wait_ms
    );
    Ok(metrics)
}

#[tauri::command]
fn clear_logcat(serial: String, adb_path: Option<String>) -> Result<(), String> {
    let adb = resolve_adb(adb_path)?;
    adb.clear_logcat(&serial).map_err(|error| error.to_string())
}

#[tauri::command]
fn adb_wireless_pair(address: String, code: String, adb_path: Option<String>) -> Result<String, String> {
    let adb = resolve_adb(adb_path)?;
    adb.pair(&address, &code).map_err(|error| error.to_string())
}

#[tauri::command]
fn adb_wireless_connect(address: String, adb_path: Option<String>) -> Result<String, String> {
    let adb = resolve_adb(adb_path)?;
    adb.connect(&address).map_err(|error| error.to_string())
}

#[tauri::command]
fn adb_disconnect(address: String, adb_path: Option<String>) -> Result<String, String> {
    let adb = resolve_adb(adb_path)?;
    adb.disconnect(&address).map_err(|error| error.to_string())
}

#[tauri::command]
fn force_stop_app(serial: String, package: String, adb_path: Option<String>) -> Result<(), String> {
    let adb = resolve_adb(adb_path)?;
    adb.force_stop(&serial, &package)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn clear_app_data(serial: String, package: String, adb_path: Option<String>) -> Result<(), String> {
    let adb = resolve_adb(adb_path)?;
    adb.clear_data(&serial, &package)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn app_package_info(
    serial: String,
    package: String,
    adb_path: Option<String>,
) -> Result<String, String> {
    let adb = resolve_adb(adb_path)?;
    adb.package_info(&serial, &package)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn pull_apk(serial: String, package: String, adb_path: Option<String>) -> Result<String, String> {
    let adb = resolve_adb(adb_path)?;
    let remote = adb.apk_path(&serial, &package).map_err(|e| e.to_string())?;
    let directory = downloads_dir();
    std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let destination = directory.join(format!("{package}.apk"));
    adb.pull(&serial, &remote, &destination)
        .map_err(|error| error.to_string())?;
    Ok(destination.display().to_string())
}

#[tauri::command]
fn install_apk(serial: String, path: String, adb_path: Option<String>) -> Result<String, String> {
    let adb = resolve_adb(adb_path)?;
    let local = PathBuf::from(&path);
    if !local
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("apk"))
    {
        return Err("select an .apk file".to_string());
    }
    adb.install_apk(&serial, &local)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn capture_screenshot(serial: String, adb_path: Option<String>) -> Result<String, String> {
    let adb = resolve_adb(adb_path)?;
    let png = adb.screenshot_png(&serial).map_err(|e| e.to_string())?;
    let directory = pictures_dir();
    std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let safe_serial = serial.replace([':', '/', '\\'], "-");
    let path = directory.join(format!(
        "android-desktop-{safe_serial}-{}.png",
        unix_timestamp_ms()
    ));
    std::fs::write(&path, png).map_err(|error| error.to_string())?;
    Ok(path.display().to_string())
}

fn parse_props(text: &str) -> HashMap<String, String> {
    let mut props = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix('[') else {
            continue;
        };
        let Some((key, value)) = rest.split_once("]: [") else {
            continue;
        };
        let value = value.strip_suffix(']').unwrap_or(value);
        props.insert(key.to_string(), value.to_string());
    }
    props
}

fn parse_wm_size(text: &str) -> String {
    let mut size = String::new();
    for line in text.lines() {
        if let Some((_, value)) = line.split_once("size:") {
            size = value.trim().to_string();
        }
    }
    size
}

fn parse_wm_density(text: &str) -> Option<u32> {
    let mut density = None;
    for line in text.lines() {
        if let Some((_, value)) = line.split_once("density:") {
            density = value.trim().parse().ok();
        }
    }
    density
}

fn parse_battery(text: &str) -> (i32, String, f32) {
    let mut level = 0;
    let mut status = 0;
    let mut temperature = 0;
    for line in text.lines() {
        let line = line.trim();
        if let Some(value) = line.strip_prefix("level: ") {
            level = value.trim().parse().unwrap_or(0);
        } else if let Some(value) = line.strip_prefix("status: ") {
            status = value.trim().parse().unwrap_or(0);
        } else if let Some(value) = line.strip_prefix("temperature: ") {
            temperature = value.trim().parse().unwrap_or(0);
        }
    }
    let status = match status {
        2 => "Charging",
        3 => "Discharging",
        4 => "Not charging",
        5 => "Full",
        _ => "Unknown",
    };
    (level, status.to_string(), temperature as f32 / 10.0)
}

fn parse_storage(text: &str) -> (u64, u64) {
    for line in text.lines() {
        if let Some(rest) = line.trim().strip_prefix("Data-Free: ") {
            // Example: "33972176K / 52443116K total = 64% free"
            let mut parts = rest.split_whitespace();
            let free = parts.next().and_then(parse_kib);
            let mut total = None;
            for part in parts {
                if part == "/" {
                    continue;
                }
                if let Some(value) = parse_kib(part) {
                    total = Some(value);
                    break;
                }
            }
            if let (Some(free), Some(total)) = (free, total) {
                return (free, total);
            }
        }
    }
    (0, 0)
}

fn parse_kib(value: &str) -> Option<u64> {
    let value = value.trim_end_matches(|c: char| !c.is_ascii_digit());
    value.parse::<u64>().ok().map(|kib| kib * 1024)
}

fn unix_timestamp_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0)
}

fn pictures_dir() -> PathBuf {
    if let Some(path) = std::env::var_os("XDG_PICTURES_DIR").filter(|value| !value.is_empty()) {
        return PathBuf::from(path).join("Android Desktop");
    }
    home_dir().join("Pictures").join("Android Desktop")
}

fn downloads_dir() -> PathBuf {
    home_dir().join("Downloads")
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

#[tauri::command]
fn list_apps(
    app: tauri::AppHandle,
    serial: String,
    third_party_only: bool,
    adb_path: Option<String>,
) -> Result<Vec<AppInfo>, String> {
    let adb = resolve_adb(adb_path)?;

    let helper = resolve_helper_dex(&app).and_then(|dex| {
        adb.run_helper_apps(&serial, &dex)
            .map_err(|error| error.to_string())
    });

    let mut apps = match helper {
        Ok(stdout) => match parse_helper_output(&stdout) {
            Ok(apps) => apps,
            Err(error) => {
                eprintln!("app metadata helper output was invalid: {error}");
                Vec::new()
            }
        },
        Err(error) => {
            eprintln!("app metadata helper unavailable, falling back to pm: {error}");
            Vec::new()
        }
    };

    if apps.is_empty() {
        // Fallback: package names only, so the UI still works on devices where
        // app_process or PackageManager access is restricted.
        apps = adb
            .list_packages(&serial, third_party_only)
            .map_err(|error| error.to_string())?
            .into_iter()
            .map(|package| {
                let label = package
                    .rsplit('.')
                    .next()
                    .filter(|part| !part.is_empty())
                    .unwrap_or(package.as_str())
                    .to_string();
                AppInfo {
                    package,
                    label,
                    version_name: String::new(),
                    version_code: 0,
                    system: false,
                    icon: None,
                }
            })
            .collect();
    } else if third_party_only {
        apps.retain(|app| !app.system);
    }

    apps.sort_by(|left, right| {
        left.label
            .to_lowercase()
            .cmp(&right.label.to_lowercase())
            .then_with(|| left.package.cmp(&right.package))
    });
    let with_icons = apps.iter().filter(|app| app.icon.is_some()).count();
    eprintln!(
        "list_apps for {serial}: {} app(s), {with_icons} with icon(s)",
        apps.len()
    );
    Ok(apps)
}

fn parse_helper_output(stdout: &str) -> Result<Vec<AppInfo>, String> {
    let trimmed = stdout.trim();
    let start = trimmed
        .find('[')
        .ok_or_else(|| "helper output did not contain a JSON array".to_string())?;
    let end = trimmed
        .rfind(']')
        .ok_or_else(|| "helper output did not contain a JSON array".to_string())?;
    if end < start {
        return Err("helper output contained an invalid JSON range".to_string());
    }
    serde_json::from_str::<Vec<AppInfo>>(&trimmed[start..=end])
        .map_err(|error| format!("could not parse helper JSON: {error}"))
}

fn resolve_helper_dex(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let mut candidates = Vec::new();
    if let Ok(resource_dir) = app.path().resource_dir() {
        candidates.push(resource_dir.join("android-desktop-helper.dex"));
        candidates.push(resource_dir.join("resources/android-desktop-helper.dex"));
    }
    candidates.push(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("resources/android-desktop-helper.dex"),
    );

    let mut mismatch: Option<String> = None;
    let mut searched = Vec::new();
    for candidate in candidates {
        if !candidate.is_file() {
            searched.push(candidate);
            continue;
        }
        match scrcpy_engine::verify_sha256(&candidate, HELPER_SHA256) {
            Ok(()) => return Ok(candidate),
            Err(error) => {
                eprintln!("ignoring helper dex {}: {error}", candidate.display());
                if mismatch.is_none() {
                    mismatch = Some(error.to_string());
                }
            }
        }
    }

    Err(mismatch.unwrap_or_else(|| {
        format!(
            "android-desktop-helper.dex not found; looked in {}",
            searched
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        )
    }))
}

#[tauri::command]
fn list_packages(
    serial: String,
    third_party_only: bool,
    adb_path: Option<String>,
) -> Result<Vec<String>, String> {
    let adb = resolve_adb(adb_path)?;
    adb.list_packages(&serial, third_party_only)
        .map_err(|error| error.to_string())
}

/// Proof-of-concept command: start a virtual display, read a few H.264 packets,
/// then stop. The native player command below does the actual rendering.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn run_probe(
    app: tauri::AppHandle,
    serial: String,
    app_package: String,
    width: u32,
    height: u32,
    dpi: u32,
    frames: usize,
    adb_path: Option<String>,
) -> Result<ProbeResult, String> {
    let adb = resolve_adb(adb_path)?;
    let server = resolve_server_jar(&app)?;

    let config = SessionConfig {
        width,
        height,
        dpi,
        start_app: Some(app_package),
        ..SessionConfig::default()
    };

    let mut session =
        ScrcpySession::start(&adb, &serial, &server, &config).map_err(|error| error.to_string())?;

    let mut packets = Vec::new();
    for _ in 0..frames {
        match session.read_packet() {
            Ok(packet) => packets.push(PacketInfo {
                size: packet.data.len(),
                key_frame: packet.key_frame,
                config: packet.config,
                pts: packet.pts,
            }),
            Err(error) => {
                eprintln!("video stream ended: {error}");
                break;
            }
        }
    }

    let result = ProbeResult {
        serial: session.serial.clone(),
        display_id: session.display_id,
        codec: session.codec.name().to_string(),
        width: session.video_session.width,
        height: session.video_session.height,
        packets,
    };

    session.stop().map_err(|error| error.to_string())?;
    Ok(result)
}

/// Spawn one native player window per Android app. The player owns its SDL
/// window; Tauri owns the session list and window layout.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn launch_player(
    app: tauri::AppHandle,
    state: State<'_, PlayerManager>,
    serial: String,
    app_package: String,
    width: u32,
    height: u32,
    dpi: u32,
    adb_path: Option<String>,
    x: Option<i32>,
    y: Option<i32>,
    window_width: Option<u32>,
    window_height: Option<u32>,
    max_fps: Option<u32>,
    bit_rate: Option<u32>,
) -> Result<PlayerInfo, String> {
    let player = resolve_player_binary(&app)?;
    let server = resolve_server_jar(&app)?;
    let server = server.to_string_lossy().into_owned();
    let adb = resolve_adb(adb_path)?;
    let adb = adb.binary().to_string_lossy().into_owned();

    let mut sessions = state
        .sessions
        .lock()
        .map_err(|_| "player state poisoned".to_string())?;
    reap_locked(&mut sessions);

    let index = sessions.len() as i32;
    let x = x.unwrap_or(80 + index * 40);
    let y = y.unwrap_or(80 + index * 40);
    let window_width = window_width.unwrap_or(width);
    let window_height = window_height.unwrap_or(height);

    let mut command = Command::new(&player);
    let width = width.to_string();
    let height = height.to_string();
    let dpi = dpi.to_string();
    let x_string = x.to_string();
    let y_string = y.to_string();
    let window_width_string = window_width.to_string();
    let window_height_string = window_height.to_string();
    let defaults = settings::load(&app).unwrap_or_default();
    let max_fps_string = max_fps.unwrap_or(defaults.fps).to_string();
    let bit_rate_string = bit_rate
        .unwrap_or_else(|| defaults.bitrate.saturating_mul(1_000_000))
        .to_string();
    let rpc_port = allocate_loopback_port();

    command.args([
        "--server",
        server.as_str(),
        "--title",
        app_package.as_str(),
        "--serial",
        serial.as_str(),
        "--package",
        app_package.as_str(),
        "--width",
        width.as_str(),
        "--height",
        height.as_str(),
        "--dpi",
        dpi.as_str(),
        "--x",
        x_string.as_str(),
        "--y",
        y_string.as_str(),
        "--window-width",
        window_width_string.as_str(),
        "--window-height",
        window_height_string.as_str(),
        "--max-fps",
        max_fps_string.as_str(),
        "--bit-rate",
        bit_rate_string.as_str(),
    ]);

    command.args(["--adb", adb.as_str()]);

    let rpc_port_string = rpc_port.map(|port| port.to_string());
    if let Some(port) = rpc_port_string.as_deref() {
        command.args(["--rpc-port", port]);
    }

    let child = command
        .spawn()
        .map_err(|error| format!("could not launch {}: {error}", player.display()))?;

    let info = PlayerInfo {
        pid: child.id(),
        package: app_package.clone(),
        title: app_package,
        x,
        y,
        width: window_width,
        height: window_height,
    };

    sessions.push(PlayerProcess {
        info: info.clone(),
        child,
        rpc_port,
    });

    Ok(info)
}

#[tauri::command]
fn list_players(state: State<'_, PlayerManager>) -> Result<Vec<PlayerInfo>, String> {
    let mut sessions = state
        .sessions
        .lock()
        .map_err(|_| "player state poisoned".to_string())?;
    reap_locked(&mut sessions);
    let mut result: Vec<PlayerInfo> = sessions
        .iter()
        .map(|process| process.info.clone())
        .collect();

    if let Ok(mut desktops) = state.desktops.lock() {
        reap_locked(&mut desktops);
        result.extend(desktops.iter().map(|process| process.info.clone()));
    }

    Ok(result)
}

#[tauri::command]
fn close_player(state: State<'_, PlayerManager>, pid: u32) -> Result<(), String> {
    let mut sessions = state
        .sessions
        .lock()
        .map_err(|_| "player state poisoned".to_string())?;

    if let Some(index) = sessions.iter().position(|process| process.info.pid == pid) {
        let mut process = sessions.remove(index);
        let _ = process.child.kill();
        let _ = process.child.wait();
        return Ok(());
    }

    drop(sessions);

    let mut desktops = state
        .desktops
        .lock()
        .map_err(|_| "desktop state poisoned".to_string())?;
    if let Some(index) = desktops.iter().position(|process| process.info.pid == pid) {
        let mut process = desktops.remove(index);
        let _ = process.child.kill();
        let _ = process.child.wait();
        return Ok(());
    }

    Err(format!("no player with pid {pid}"))
}

/// Best-effort "raise this window". Linux uses wmctrl/xdotool when available.
#[tauri::command]
fn focus_player(state: State<'_, PlayerManager>, pid: u32) -> Result<(), String> {
    let title = {
        let sessions = state
            .sessions
            .lock()
            .map_err(|_| "player state poisoned".to_string())?;
        if let Some(title) = sessions
            .iter()
            .find(|process| process.info.pid == pid)
            .map(|process| process.info.title.clone())
        {
            title
        } else {
            drop(sessions);
            let desktops = state
                .desktops
                .lock()
                .map_err(|_| "desktop state poisoned".to_string())?;
            desktops
                .iter()
                .find(|process| process.info.pid == pid)
                .map(|process| process.info.title.clone())
                .ok_or_else(|| format!("no player with pid {pid}"))?
        }
    };

    #[cfg(target_os = "linux")]
    {
        let wmctrl = Command::new("wmctrl").args(["-a", &title]).status();
        if matches!(wmctrl, Ok(status) if status.success()) {
            return Ok(());
        }

        let xdotool = Command::new("xdotool")
            .args(["search", "--name", &title, "windowactivate"])
            .status();
        if matches!(xdotool, Ok(status) if status.success()) {
            return Ok(());
        }

        Err(
            "install wmctrl or xdotool to focus windows on Linux (or use your window manager)"
                .to_string(),
        )
    }

    #[cfg(target_os = "macos")]
    {
        let script = format!(
            "tell application \"System Events\" to set frontmost of first process whose unix id is {pid} to true"
        );
        let status = Command::new("osascript")
            .args(["-e", &script])
            .status()
            .map_err(|error| error.to_string())?;
        if status.success() {
            return Ok(());
        }
        return Err("osascript could not focus the player window".to_string());
    }

    #[cfg(target_os = "windows")]
    {
        let _ = (state, pid, title);
        return Err("focus is not implemented on Windows yet".to_string());
    }
}

fn reap_locked(sessions: &mut Vec<PlayerProcess>) {
    sessions.retain_mut(|process| match process.child.try_wait() {
        Ok(Some(_)) => false,
        Ok(None) => true,
        Err(_) => false,
    });
}

/// Spawn the single-window desktop compositor (multiple app windows + dock).
#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn launch_desktop(
    app: tauri::AppHandle,
    state: State<'_, PlayerManager>,
    serial: String,
    apps: Vec<String>,
    width: u32,
    height: u32,
    app_width: u32,
    app_height: u32,
    dpi: u32,
    adb_path: Option<String>,
    max_fps: Option<u32>,
    bit_rate: Option<u32>,
    layout_path: Option<String>,
) -> Result<u32, String> {
    let player = resolve_player_binary(&app)?;
    let server = resolve_server_jar(&app)?;
    let server = server.to_string_lossy().into_owned();
    let settings = settings::load(&app).unwrap_or_else(|error| {
        eprintln!("falling back to default settings: {error}");
        settings::Settings::default()
    });
    let adb = resolve_adb(adb_path)?;
    let adb = adb.binary().to_string_lossy().into_owned();
    let desktop_width = width;
    let desktop_height = height;
    let apps = apps.join(",");
    let width = width.to_string();
    let height = height.to_string();
    let app_width = app_width.to_string();
    let app_height = app_height.to_string();
    let dpi = dpi.to_string();
    let max_fps = max_fps.unwrap_or(settings.fps).to_string();
    let bit_rate = bit_rate
        .unwrap_or_else(|| settings.bitrate.saturating_mul(1_000_000))
        .to_string();
    let rpc_port = allocate_loopback_port();

    let mut command = Command::new(&player);
    command.args([
        "--desktop",
        "--title",
        "Android Desktop Canvas",
        "--server",
        server.as_str(),
        "--serial",
        serial.as_str(),
        "--apps",
        apps.as_str(),
        "--desktop-width",
        width.as_str(),
        "--desktop-height",
        height.as_str(),
        "--app-width",
        app_width.as_str(),
        "--app-height",
        app_height.as_str(),
        "--dpi",
        dpi.as_str(),
        "--max-fps",
        max_fps.as_str(),
        "--bit-rate",
        bit_rate.as_str(),
    ]);

    command.args(["--adb", adb.as_str()]);

    if let Ok(helper) = resolve_helper_dex(&app) {
        command.args(["--helper", helper.to_string_lossy().as_ref()]);
    }
    let rpc_port_string = rpc_port.map(|port| port.to_string());
    if let Some(port) = rpc_port_string.as_deref() {
        command.args(["--rpc-port", port]);
    }

    let layout_path = layout_path
        .as_deref()
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(str::to_string)
        .or_else(|| {
            settings
                .layout_path
                .as_deref()
                .map(str::trim)
                .filter(|path| !path.is_empty())
                .map(str::to_string)
        });
    if let Some(layout_path) = layout_path {
        command.args(["--layout", layout_path.as_str()]);
    }

    let mut child = command
        .spawn()
        .map_err(|error| format!("could not launch {}: {error}", player.display()))?;
    let pid = child.id();

    let mut desktops = match state.desktops.lock() {
        Ok(desktops) => desktops,
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err("desktop state poisoned".to_string());
        }
    };
    reap_locked(&mut desktops);
    desktops.push(PlayerProcess {
        info: PlayerInfo {
            pid,
            package: "Desktop canvas".to_string(),
            title: "Android Desktop Canvas".to_string(),
            x: 0,
            y: 0,
            width: desktop_width,
            height: desktop_height,
        },
        child,
        rpc_port,
    });

    Ok(pid)
}

#[tauri::command]
fn clear_layout(app: tauri::AppHandle) -> Result<bool, String> {
    let settings = settings::load(&app).unwrap_or_default();
    let path = settings
        .layout_path
        .as_deref()
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .or_else(|| {
                    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config"))
                })
                .map(|base| base.join("android-desktop").join("layout.json"))
        });

    let Some(path) = path else {
        return Ok(false);
    };
    if !path.exists() {
        return Ok(false);
    }
    std::fs::remove_file(&path).map_err(|error| error.to_string())?;
    Ok(true)
}

fn resolve_player_binary(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let file_name = if cfg!(windows) {
        "player.exe"
    } else {
        "player"
    };
    let triple = env!("ANDROID_DESKTOP_TARGET_TRIPLE");
    let sidecar_name = if cfg!(windows) {
        format!("player-{triple}.exe")
    } else {
        format!("player-{triple}")
    };

    let mut candidates: Vec<PathBuf> = Vec::new();

    if let Some(path) = std::env::var_os("ANDROID_DESKTOP_PLAYER") {
        candidates.push(PathBuf::from(path));
    }

    // Installed layout: Tauri copies external binaries next to the app binary.
    if let Ok(current_exe) = std::env::current_exe()
        && let Some(dir) = current_exe.parent()
    {
        candidates.push(dir.join(file_name));
        candidates.push(dir.join(&sidecar_name));
        // macOS app bundles place resources one level above Contents/MacOS.
        candidates.push(dir.join("../Resources").join(file_name));
    }

    if let Ok(resource_dir) = app.path().resource_dir() {
        candidates.push(resource_dir.join(file_name));
        candidates.push(resource_dir.join(&sidecar_name));
        candidates.push(resource_dir.join("binaries").join(file_name));
        candidates.push(resource_dir.join("binaries").join(&sidecar_name));
    }

    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    candidates.push(manifest_dir.join("binaries").join(&sidecar_name));
    candidates.push(manifest_dir.join("binaries").join(file_name));

    let mut searched = Vec::new();
    for candidate in candidates {
        if candidate.is_file() {
            return Ok(candidate);
        }
        searched.push(candidate);
    }

    if let Some(path) = find_in_path(file_name) {
        return Ok(path);
    }
    searched.push(PathBuf::from(format!("$PATH/{file_name}")));

    // Development fallbacks: `cargo build -p player` artifacts.
    for candidate in [
        manifest_dir.join("../../target/release").join(file_name),
        manifest_dir.join("../../target/debug").join(file_name),
    ] {
        if candidate.is_file() {
            return Ok(candidate);
        }
        searched.push(candidate);
    }

    let searched = searched
        .iter()
        .map(|path| format!("  - {}", path.display()))
        .collect::<Vec<_>>()
        .join("\n");

    Err(format!(
        "could not find the `player` sidecar.\n\
         Build it with `scripts/build-sidecar.sh` (packaged builds) or \
         `cargo build -p player` (development).\nSearched:\n{searched}"
    ))
}

fn find_in_path(file_name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(file_name))
        .find(|candidate| candidate.is_file())
}

fn resolve_server_jar(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    if let Ok(resource_dir) = app.path().resource_dir() {
        for candidate in [
            resource_dir.join("scrcpy-server-v4.1.jar"),
            resource_dir.join("resources/scrcpy-server-v4.1.jar"),
        ] {
            if candidate.is_file() {
                scrcpy_engine::verify_server_jar(&candidate).map_err(|error| error.to_string())?;
                return Ok(candidate);
            }
        }
    }

    // Development fallback: app/src-tauri/resources/scrcpy-server-v4.1.jar
    let dev = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/scrcpy-server-v4.1.jar");
    if dev.is_file() {
        scrcpy_engine::verify_server_jar(&dev).map_err(|error| error.to_string())?;
        return Ok(dev);
    }

    Err(format!(
        "scrcpy-server-v4.1.jar not found; looked in the resource dir and {}",
        dev.display()
    ))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    scrcpy_engine::install_crash_hook("android-desktop");

    let app = tauri::Builder::default()
        .manage(PlayerManager::default())
        .setup(|app| {
            // The window is created in Rust (not from config) so navigation and
            // `window.open` can be locked down: the WebView may only ever show
            // local, bundled assets, never a remote page.
            // QA/debug hook: open a specific route directly (e.g. tools).
            let route = std::env::var("ANDROID_DESKTOP_ROUTE").unwrap_or_default();
            let url = match route.as_str() {
                "overview" | "apps" | "windows" | "inspector" | "perf" | "tools" | "settings" => {
                    tauri::WebviewUrl::App(format!("index.html#{route}").into())
                }
                _ => tauri::WebviewUrl::App("index.html".into()),
            };
            let window = tauri::WebviewWindowBuilder::new(app, "main", url)
            .title("Android Desktop")
            .inner_size(1080.0, 760.0)
            .min_inner_size(860.0, 600.0)
            .resizable(true)
            .center()
            .on_navigation(|url| {
                url.scheme() == "tauri"
                    || (url.scheme() == "http" && url.host_str() == Some("tauri.localhost"))
                    || (cfg!(debug_assertions)
                        && matches!(url.host_str(), Some("localhost") | Some("127.0.0.1")))
            })
            .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
            .build()
            .map_err(|error| error.to_string())?;
            window.show().map_err(|error| error.to_string())?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_devices,
            list_packages,
            list_apps,
            device_info,
            read_logcat,
            dump_ui_hierarchy,
            dump_view_hierarchy,
            capture_ui_snapshot,
            perf_prepare,
            perf_sample,
            perf_launch,
            clear_logcat,
            adb_wireless_pair,
            adb_wireless_connect,
            adb_disconnect,
            force_stop_app,
            clear_app_data,
            app_package_info,
            pull_apk,
            install_apk,
            capture_screenshot,
            run_probe,
            launch_player,
            launch_desktop,
            list_players,
            close_player,
            focus_player,
            get_settings,
            set_settings,
            clear_layout
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application");

    app.run(|app_handle, event| {
        // Kill every spawned player/desktop when the control plane exits so
        // no orphan windows or adb/scrcpy sessions survive.
        if let tauri::RunEvent::Exit = event
            && let Some(state) = app_handle.try_state::<PlayerManager>()
        {
            state.shutdown();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_adb_defaults_to_path_adb() {
        let adb = resolve_adb(None).unwrap();
        assert_eq!(
            adb.binary().file_name().and_then(|name| name.to_str()),
            Some(if cfg!(windows) { "adb.exe" } else { "adb" })
        );
    }

    #[test]
    fn resolve_adb_rejects_non_adb_executables() {
        for candidate in ["/bin/sh", "bash", "adb-wrapper", "sh"] {
            assert!(
                resolve_adb(Some(candidate.to_string())).is_err(),
                "{candidate} should be rejected"
            );
        }
    }

    #[test]
    fn rpc_snapshot_reads_length_prefixed_png() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0u8; 64];
            let read = stream.read(&mut buffer).unwrap();
            let request = String::from_utf8_lossy(&buffer[..read]).to_string();
            let payload = b"\x89PNG\r\n\x1a\nabc";
            stream
                .write_all(&(payload.len() as u32).to_be_bytes())
                .unwrap();
            stream.write_all(payload).unwrap();
            request
        });
        let payload = rpc_snapshot(port, "com.example.app").unwrap();
        let request = server.join().unwrap();
        assert_eq!(request.trim(), "snapshot com.example.app");
        assert_eq!(payload, b"\x89PNG\r\n\x1a\nabc");
    }

    #[test]
    fn base64_encodes_png_header() {
        assert_eq!(base64_encode(b"hello"), "aGVsbG8=");
        assert_eq!(base64_encode(&[0x89, b'P', b'N', b'G']), "iVBORw==");
    }

    #[test]
    fn bundled_helper_dex_matches_pin() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("resources/android-desktop-helper.dex");
        assert!(path.is_file(), "bundled helper dex is missing");
        scrcpy_engine::verify_sha256(&path, HELPER_SHA256).unwrap();
    }

    #[test]
    fn parses_device_properties() {
        let props = parse_props(
            "[ro.product.model]: [Pixel 4]\n[ro.build.version.release]: [13]\n[ro.debuggable]: [1]\n",
        );
        assert_eq!(props.get("ro.product.model").unwrap(), "Pixel 4");
        assert_eq!(props.get("ro.build.version.release").unwrap(), "13");
        assert_eq!(props.get("ro.debuggable").unwrap(), "1");
    }

    #[test]
    fn parses_wm_size_override_and_density() {
        assert_eq!(
            parse_wm_size("Physical size: 1080x2280\nOverride size: 720x1520\n"),
            "720x1520"
        );
        assert_eq!(
            parse_wm_density("Physical density: 440\nOverride density: 320\n"),
            Some(320)
        );
    }

    #[test]
    fn parses_battery_state() {
        let (level, status, temperature) =
            parse_battery("  level: 79\n  status: 2\n  temperature: 228\n");
        assert_eq!(level, 79);
        assert_eq!(status, "Charging");
        assert!((temperature - 22.8).abs() < 0.01);
    }

    #[test]
    fn parses_data_partition_storage() {
        let (free, total) =
            parse_storage("Data-Free: 33972176K / 52443116K total = 64% free\n");
        assert_eq!(free, 33_972_176 * 1024);
        assert_eq!(total, 52_443_116 * 1024);
    }

    #[test]
    fn parses_helper_output_even_with_leading_log_noise() {
        let output = concat!(
            "WARNING: linker: something\n",
            "[{\"package\":\"com.example.app\",\"label\":\"Example \\\"App\\\"\",",
            "\"versionName\":\"1.2.3\",\"versionCode\":123,\"system\":false,",
            "\"icon\":\"data:image/png;base64,AAAA\"}]\n"
        );
        let apps = parse_helper_output(output).unwrap();
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].package, "com.example.app");
        assert_eq!(apps[0].label, "Example \"App\"");
        assert_eq!(apps[0].version_name, "1.2.3");
        assert_eq!(apps[0].version_code, 123);
        assert!(!apps[0].system);
        assert_eq!(apps[0].icon.as_deref(), Some("data:image/png;base64,AAAA"));
    }

    #[test]
    fn helper_output_defaults_optional_fields() {
        let apps = parse_helper_output(r#"[{"package":"a.b","label":"AB"}]"#).unwrap();
        assert_eq!(apps[0].label, "AB");
        assert_eq!(apps[0].version_name, "");
        assert_eq!(apps[0].version_code, 0);
        assert_eq!(apps[0].icon, None);
    }

    #[test]
    fn rejects_helper_output_without_json() {
        assert!(parse_helper_output("not json at all").is_err());
    }

    #[test]
    fn resolve_adb_accepts_bare_adb() {
        assert!(resolve_adb(Some("adb".to_string())).is_ok());
        assert!(resolve_adb(Some("adb.exe".to_string())).is_ok());
    }
}
