//! On-device performance probes for the Android performance test tool.
//!
//! All probes use read-only `dumpsys` / package-manager commands (plus
//! `am force-stop` / `am start -W` / `input keyevent HOME` for launch tests)
//! and return plain serializable structs for the Tauri control panel. Package
//! names are validated before being interpolated into any shell command.

use serde::Serialize;
use std::time::Duration;

use crate::adb::{validate_package, Adb};
use crate::error::{Error, Result};

const MARK_GFX: &str = "__AD_PERF_GFX__";
const MARK_BATTERY: &str = "__AD_PERF_BATTERY__";
const MARK_CPU: &str = "__AD_PERF_CPU__";
const MARK_MEM: &str = "__AD_PERF_MEM__";
const MARK_POWER: &str = "__AD_PERF_POWER__";
const MARK_SURFACE: &str = "__AD_PERF_SURFACE__";

/// Resolved monitoring session: launcher component and app UID.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PerfSessionInfo {
    pub package: String,
    pub activity: String,
    pub uid: u32,
    pub uid_label: String,
    pub gfx_reset: bool,
    /// SurfaceFlinger layer used for real presented-frame FPS, when available.
    pub surface_layer: Option<String>,
}

/// Result of one timed `am start -W` launch.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LaunchMetrics {
    pub package: String,
    pub activity: String,
    pub launch_state: String,
    pub status: String,
    pub total_ms: u32,
    pub wait_ms: u32,
    pub cold: bool,
}

/// Per-frame statistics from `dumpsys gfxinfo <package>`.
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct GfxInfo {
    pub total_frames: u64,
    pub janky_frames: u64,
    pub janky_percent: f64,
    pub p50_ms: u32,
    pub p90_ms: u32,
    pub p95_ms: u32,
    pub p99_ms: u32,
    pub missed_vsync: u64,
    pub high_input_latency: u64,
    pub slow_ui_thread: u64,
    pub slow_bitmap_uploads: u64,
    pub slow_draw_commands: u64,
    pub frame_deadline_missed: u64,
}

/// Real presented-frame statistics from `dumpsys SurfaceFlinger --latency`.
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct PresentStats {
    pub layer: String,
    pub refresh_hz: f64,
    pub frames: u32,
    pub fps: f64,
    pub latest_present_ns: u64,
}

/// Battery state from `dumpsys battery`.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BatteryInfo {
    pub level: u8,
    pub scale: u8,
    pub temperature_c: f64,
    pub voltage_mv: u32,
    pub status: String,
    pub charging: bool,
    pub ac_powered: bool,
    pub usb_powered: bool,
    pub wireless_powered: bool,
}

impl Default for BatteryInfo {
    fn default() -> Self {
        Self {
            level: 0,
            scale: 100,
            temperature_c: 0.0,
            voltage_mv: 0,
            status: "Unknown".to_string(),
            charging: false,
            ac_powered: false,
            usb_powered: false,
            wireless_powered: false,
        }
    }
}

/// Per-UID power estimate from `dumpsys batterystats --charged`.
///
/// Values are cumulative mAh since the last charge. The frontend takes deltas
/// between samples to compute the average mA/mW during the test window.
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct PowerInfo {
    pub uid_power_mah: f64,
    pub foreground_mah: f64,
    pub background_mah: f64,
    pub foreground_service_mah: f64,
    pub cached_mah: f64,
    pub cpu_mah: f64,
    pub cpu_foreground_mah: f64,
    pub wake_lock_mah: f64,
    pub wifi_mah: f64,
    pub sensors_mah: f64,
}

/// One polling sample of device/app performance counters.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PerfSample {
    pub gfx: GfxInfo,
    pub cpu_percent: f64,
    pub total_cpu_percent: f64,
    pub memory_pss_kb: u64,
    pub memory_rss_kb: u64,
    pub battery: BatteryInfo,
    pub power: Option<PowerInfo>,
    pub present: Option<PresentStats>,
}

fn leading_number(text: &str) -> Option<f64> {
    let trimmed = text.trim_start();
    let mut end = 0;
    let mut seen_dot = false;
    for (index, ch) in trimmed.char_indices() {
        if ch.is_ascii_digit() {
            end = index + ch.len_utf8();
        } else if ch == '.' && !seen_dot {
            seen_dot = true;
            end = index + ch.len_utf8();
        } else {
            break;
        }
    }
    if end == 0 {
        return None;
    }
    trimmed[..end].parse::<f64>().ok()
}

fn leading_u64(text: &str) -> Option<u64> {
    leading_number(text).map(|value| value.max(0.0) as u64)
}

fn value_after_colon<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().find_map(|line| {
        let trimmed = line.trim();
        trimmed
            .strip_prefix(key)
            .map(|rest| rest.trim())
            .filter(|rest| !rest.is_empty())
    })
}

fn line_number(text: &str, key: &str) -> Option<f64> {
    value_after_colon(text, key).and_then(leading_number)
}

fn line_u64(text: &str, key: &str) -> Option<u64> {
    value_after_colon(text, key).and_then(leading_u64)
}

fn percent_in_line(text: &str, key: &str) -> Option<f64> {
    let rest = value_after_colon(text, key)?;
    let open = rest.find('(')?;
    let close = rest[open + 1..].find('%')?;
    rest[open + 1..open + 1 + close].trim().parse::<f64>().ok()
}

/// Parse `dumpsys gfxinfo <package>` summary lines.
pub fn parse_gfxinfo(text: &str) -> GfxInfo {
    let total_frames = line_u64(text, "Total frames rendered:").unwrap_or(0);
    let janky_frames = line_u64(text, "Janky frames:").unwrap_or(0);
    let janky_percent = percent_in_line(text, "Janky frames:").unwrap_or_else(|| {
        if total_frames > 0 {
            janky_frames as f64 / total_frames as f64 * 100.0
        } else {
            0.0
        }
    });
    let mut gfx = GfxInfo {
        total_frames,
        janky_frames,
        janky_percent,
        p50_ms: line_u64(text, "50th percentile:").unwrap_or(0) as u32,
        p90_ms: line_u64(text, "90th percentile:").unwrap_or(0) as u32,
        p95_ms: line_u64(text, "95th percentile:").unwrap_or(0) as u32,
        p99_ms: line_u64(text, "99th percentile:").unwrap_or(0) as u32,
        missed_vsync: line_u64(text, "Number Missed Vsync:").unwrap_or(0),
        high_input_latency: line_u64(text, "Number High input latency:").unwrap_or(0),
        slow_ui_thread: line_u64(text, "Number Slow UI thread:").unwrap_or(0),
        slow_bitmap_uploads: line_u64(text, "Number Slow bitmap uploads:").unwrap_or(0),
        slow_draw_commands: line_u64(text, "Number Slow issue draw commands:").unwrap_or(0),
        frame_deadline_missed: line_u64(text, "Number Frame deadline missed:").unwrap_or(0),
    };
    // After `gfxinfo reset`, Android reports a 4950 ms sentinel percentile
    // until the first frame arrives; don't surface that as a real latency.
    if gfx.total_frames == 0 {
        gfx.p50_ms = 0;
        gfx.p90_ms = 0;
        gfx.p95_ms = 0;
        gfx.p99_ms = 0;
    }
    gfx
}

/// Pick an app's real SurfaceFlinger buffer layer from `--list` output.
pub fn find_surface_layer(text: &str, package: &str) -> Option<String> {
    let mut candidates: Vec<String> = text
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            if !trimmed.starts_with(package)
                || !trimmed.contains('/')
                || !trimmed.contains('#')
                || trimmed.contains("ActivityRecord")
                || trimmed.split_whitespace().count() != 1
            {
                return None;
            }
            if validate_surface_layer(trimmed).is_ok() {
                Some(trimmed.to_string())
            } else {
                None
            }
        })
        .collect();
    candidates.pop()
}

/// Parse the 127-frame SurfaceFlinger latency ring buffer and compute the
/// presented-frame rate in the last `window_ms`.
pub fn parse_surface_latency(text: &str, layer: &str, window_ms: u64) -> Option<PresentStats> {
    let mut lines = text.lines();
    let refresh_ns = lines.next()?.trim().parse::<u64>().ok()?;
    let refresh_hz = if refresh_ns > 0 {
        1_000_000_000.0 / refresh_ns as f64
    } else {
        0.0
    };
    let mut present_times = Vec::new();
    for line in lines {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 3 {
            continue;
        }
        let Ok(actual_present) = fields[1].parse::<u64>() else {
            continue;
        };
        if actual_present > 0 && actual_present < u64::MAX / 2 {
            present_times.push(actual_present);
        }
    }
    if present_times.is_empty() {
        return None;
    }
    let latest = *present_times.iter().max()?;
    let window_start = latest.saturating_sub(window_ms.saturating_mul(1_000_000));
    let mut window_frames: Vec<u64> = present_times
        .into_iter()
        .filter(|time| *time >= window_start)
        .collect();
    window_frames.sort_unstable();
    let frames = window_frames.len() as u32;
    if frames < 2 || (*window_frames.last()? <= window_frames[0]) {
        return Some(PresentStats {
            layer: layer.to_string(),
            refresh_hz,
            frames,
            fps: 0.0,
            latest_present_ns: latest,
        });
    }
    let span_ns = window_frames[window_frames.len() - 1] - window_frames[0];
    let fps = (frames - 1) as f64 * 1_000_000_000.0 / span_ns as f64;
    Some(PresentStats {
        layer: layer.to_string(),
        refresh_hz,
        frames,
        fps,
        latest_present_ns: latest,
    })
}

fn validate_surface_layer(layer: &str) -> Result<()> {
    let valid = !layer.is_empty()
        && layer.len() <= 256
        && layer.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '.' | '/' | '#' | '_' | '-' | ':' | '$')
        });
    if !valid {
        return Err(Error::InvalidArgument(format!(
            "invalid SurfaceFlinger layer: {layer}"
        )));
    }
    Ok(())
}

fn resolve_surface_layer(adb: &Adb, serial: &str, package: &str) -> Option<String> {
    let output = adb.shell(serial, "dumpsys SurfaceFlinger --list").ok()?;
    find_surface_layer(&output, package)
}

/// Parse `dumpsys battery`.
pub fn parse_battery(text: &str) -> BatteryInfo {
    let level = line_u64(text, "level:").unwrap_or(0) as u8;
    let scale = line_u64(text, "scale:").unwrap_or(100) as u8;
    let temperature_c = line_number(text, "temperature:")
        .map(|tenths| tenths / 10.0)
        .unwrap_or(0.0);
    let voltage_mv = line_u64(text, "voltage:").unwrap_or(0) as u32;
    let status_code = line_u64(text, "status:").unwrap_or(1) as u8;
    let ac_powered = value_after_colon(text, "AC powered:") == Some("true");
    let usb_powered = value_after_colon(text, "USB powered:") == Some("true");
    let wireless_powered = value_after_colon(text, "Wireless powered:") == Some("true");
    let status = match status_code {
        2 => "Charging",
        3 => "Discharging",
        4 => "Not charging",
        5 => "Full",
        _ => "Unknown",
    };
    let charging = ac_powered || usb_powered || wireless_powered || status_code == 2;
    BatteryInfo {
        level,
        scale,
        temperature_c,
        voltage_mv,
        status: status.to_string(),
        charging,
        ac_powered,
        usb_powered,
        wireless_powered,
    }
}

/// Parse `dumpsys cpuinfo` for the app package and device total.
pub fn parse_cpuinfo(text: &str, package: &str) -> (f64, f64) {
    let mut app_percent = 0.0;
    let mut total_percent = 0.0;
    for line in text.lines() {
        let trimmed = line.trim();
        let Some(percent_pos) = trimmed.find('%') else {
            continue;
        };
        let Ok(percent) = trimmed[..percent_pos].trim().parse::<f64>() else {
            continue;
        };
        let rest = trimmed[percent_pos + 1..].trim_start();
        if rest.starts_with("TOTAL:") {
            total_percent = percent;
            continue;
        }
        let Some(slash) = rest.find('/') else {
            continue;
        };
        let process_part = &rest[slash + 1..];
        let process = process_part.split(':').next().unwrap_or_default().trim();
        if process == package
            || process
                .strip_prefix(package)
                .is_some_and(|suffix| suffix.starts_with(':'))
        {
            app_percent += percent;
        }
    }
    (app_percent, total_percent)
}

/// Parse `dumpsys meminfo <package>` App Summary totals (KiB).
pub fn parse_meminfo(text: &str) -> (u64, u64) {
    let mut pss_kb = 0;
    let mut rss_kb = 0;
    for line in text.lines() {
        if let Some(pos) = line.find("TOTAL PSS:") {
            let rest = &line[pos + "TOTAL PSS:".len()..];
            pss_kb = leading_u64(rest).unwrap_or(0);
            if let Some(rss_pos) = rest.find("TOTAL RSS:") {
                rss_kb = leading_u64(&rest[rss_pos + "TOTAL RSS:".len()..]).unwrap_or(0);
            }
        }
    }
    (pss_kb, rss_kb)
}

fn field_after(text: &str, marker: &str) -> Option<f64> {
    let pos = text.find(marker)?;
    leading_number(&text[pos + marker.len()..])
}

fn parse_power_line(rest: &str) -> PowerInfo {
    PowerInfo {
        uid_power_mah: leading_number(rest).unwrap_or(0.0),
        foreground_mah: field_after(rest, " fg: ").unwrap_or(0.0),
        background_mah: field_after(rest, " bg: ").unwrap_or(0.0),
        foreground_service_mah: field_after(rest, " fgs: ").unwrap_or(0.0),
        cached_mah: field_after(rest, " cached: ").unwrap_or(0.0),
        cpu_mah: field_after(rest, " cpu=").unwrap_or(0.0),
        cpu_foreground_mah: field_after(rest, " cpu:fg=").unwrap_or(0.0),
        wake_lock_mah: field_after(rest, " wakelock=").unwrap_or(0.0),
        wifi_mah: field_after(rest, " wifi=").unwrap_or(0.0),
        sensors_mah: field_after(rest, " sensors=").unwrap_or(0.0),
    }
}

/// Parse the Estimated power use section of `dumpsys batterystats --charged`
/// for one UID label (for example `u0a135` or `1000`).
pub fn parse_batterystats_uid(text: &str, uid_label: &str) -> Option<PowerInfo> {
    let block_start = text.find("Estimated power use (mAh):")?;
    let prefix = format!("UID {uid_label}:");
    let block = &text[block_start..];
    for line in block.lines().skip(1) {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(&prefix) {
            return Some(parse_power_line(rest));
        }
        // UID lines are indented; a new top-level section (two-space indent)
        // ends the estimated power list.
        if !trimmed.is_empty()
            && !line.starts_with("      ")
            && !line.starts_with("    UID ")
            && !line.starts_with("    Global")
            && !line.starts_with("    Capacity:")
            && !line.starts_with("      ")
        {
            break;
        }
    }
    None
}

/// Format an Android UID the way `batterystats` prints it (`u0a135`, `1000`).
pub fn uid_label(uid: u32) -> String {
    let user = uid / 100_000;
    let app_id = uid % 100_000;
    if app_id >= 10_000 {
        format!("u{user}a{}", app_id - 10_000)
    } else if user == 0 {
        format!("{app_id}")
    } else {
        format!("u{user}a{app_id}")
    }
}

fn marker_position(output: &str, marker: &str) -> Option<usize> {
    if output.starts_with(marker) {
        return Some(0);
    }
    let needle = format!("\n{marker}");
    output.find(&needle).map(|pos| pos + 1)
}

fn extract_section<'a>(output: &'a str, start_marker: &str, end_marker: Option<&str>) -> &'a str {
    let Some(start) = marker_position(output, start_marker) else {
        return "";
    };
    let after_start = if let Some(newline) = output[start..].find('\n') {
        start + newline + 1
    } else {
        output.len()
    };
    let end = end_marker
        .and_then(|marker| marker_position(output, marker))
        .filter(|end| *end >= after_start)
        .unwrap_or(output.len());
    &output[after_start..end]
}

fn validate_uid(uid: u32) -> Result<()> {
    if uid > 999_999 {
        return Err(Error::InvalidArgument(format!("invalid uid: {uid}")));
    }
    Ok(())
}

fn validate_component(component: &str) -> Result<()> {
    let valid = !component.is_empty()
        && component.contains('/')
        && component.len() <= 256
        && component
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '/' | '_' | '$'));
    if !valid {
        return Err(Error::Adb(format!(
            "invalid launcher component from device: {component}"
        )));
    }
    Ok(())
}

fn parse_resolve_activity(output: &str) -> Option<String> {
    output.lines().rev().find_map(|line| {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.contains(' ') {
            return None;
        }
        let (package, activity) = trimmed.split_once('/')?;
        if package.is_empty() || activity.is_empty() {
            return None;
        }
        if !package
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_'))
        {
            return None;
        }
        if !activity
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '$'))
        {
            return None;
        }
        Some(format!("{package}/{activity}"))
    })
}

/// Resolve the launcher component for a package.
pub fn resolve_launcher_activity(adb: &Adb, serial: &str, package: &str) -> Result<String> {
    validate_package(package)?;
    let output = adb.shell(
        serial,
        &format!("cmd package resolve-activity --brief {package}"),
    )?;
    let component = parse_resolve_activity(&output).ok_or_else(|| {
        Error::Adb(format!(
            "could not resolve a launcher activity for {package}: {}",
            output.trim().chars().take(200).collect::<String>()
        ))
    })?;
    validate_component(&component)?;
    Ok(component)
}

/// Parse an exact `package:<pkg> uid:<n>` line from
/// `cmd package list packages -U`.
fn parse_uid_from_package_list(output: &str, package: &str) -> Option<u32> {
    let prefix = format!("package:{package} ");
    output.lines().find_map(|line| {
        let rest = line.trim().strip_prefix(&prefix)?;
        let digits: String = rest
            .trim()
            .strip_prefix("uid:")?
            .chars()
            .take_while(|ch| ch.is_ascii_digit())
            .collect();
        digits.parse::<u32>().ok()
    })
}

/// Parse a `userId=` or `appId=` field from `dumpsys package`.
///
/// Android 17 renamed the package dump field from `userId=` to `appId=` in
/// some builds; both forms are accepted. For user 0 the app ID is the UID;
/// when available, the package-list UID lookup is preferred because it already
/// includes the current Android user.
fn parse_uid_from_package_dump(output: &str) -> Option<u32> {
    let field = |marker: &str| -> Option<u32> {
        let mut search_from = 0;
        while let Some(relative) = output[search_from..].find(marker) {
            let start = search_from + relative + marker.len();
            let digits: String = output[start..]
                .chars()
                .take_while(|ch| ch.is_ascii_digit())
                .collect();
            if let Ok(value) = digits.parse::<u32>() {
                return Some(value);
            }
            search_from = start;
        }
        None
    };
    // Android 17 moves the app id to `appId=`; some builds still print a
    // separate `userId=0`, so appId must win over the old full-UID field.
    field("appId=").or_else(|| field("userId="))
}

/// Resolve the app UID using the package manager, with a dumpsys fallback for
/// OEM/OS versions that do not expose `-U --user current` identically.
fn resolve_uid(adb: &Adb, serial: &str, package: &str) -> Result<u32> {
    let list = adb.shell(
        serial,
        &format!("cmd package list packages -U --user current {package} 2>/dev/null || true"),
    )?;
    if let Some(uid) = parse_uid_from_package_list(&list, package) {
        return Ok(uid);
    }

    let dump = adb.shell(serial, &format!("dumpsys package {package}"))?;
    if let Some(uid) = parse_uid_from_package_dump(&dump) {
        return Ok(uid);
    }

    Err(Error::Adb(format!(
        "could not resolve UID for {package}; tried package-list uid and dumpsys userId/appId"
    )))
}

/// Prepare a performance monitoring session: resolve the launcher component
/// and UID, optionally reset the app's gfxinfo counters.
pub fn prepare(adb: &Adb, serial: &str, package: &str, reset_gfx: bool) -> Result<PerfSessionInfo> {
    validate_package(package)?;
    let activity = resolve_launcher_activity(adb, serial, package)?;
    let uid = resolve_uid(adb, serial, package)?;
    validate_uid(uid)?;
    let uid_label = uid_label(uid);
    if reset_gfx {
        adb.shell(serial, &format!("dumpsys gfxinfo {package} reset"))?;
    }
    let surface_layer = resolve_surface_layer(adb, serial, package);
    Ok(PerfSessionInfo {
        package: package.to_string(),
        activity,
        uid,
        uid_label,
        gfx_reset: reset_gfx,
        surface_layer,
    })
}

/// Take one performance sample with a single ADB shell round-trip.
pub fn sample(
    adb: &Adb,
    serial: &str,
    package: &str,
    uid: u32,
    include_power: bool,
    surface_layer: Option<&str>,
) -> Result<PerfSample> {
    validate_package(package)?;
    validate_uid(uid)?;
    // If the layer was not present when monitoring started, retry resolution
    // on this sample; the app may have been launched in the meantime.
    let surface_layer = match surface_layer {
        Some(layer) => Some(layer.to_string()),
        None => resolve_surface_layer(adb, serial, package),
    };
    let mut command = format!(
        "echo {MARK_GFX}; dumpsys gfxinfo {package}; \
         echo {MARK_BATTERY}; dumpsys battery; \
         echo {MARK_CPU}; dumpsys cpuinfo; \
         echo {MARK_MEM}; dumpsys meminfo {package}"
    );
    if include_power {
        command.push_str(&format!(
            "; echo {MARK_POWER}; dumpsys batterystats --charged"
        ));
    }
    if let Some(layer) = surface_layer.as_deref() {
        validate_surface_layer(layer)?;
        command.push_str(&format!(
            "; echo {MARK_SURFACE}; dumpsys SurfaceFlinger --latency '{layer}'"
        ));
    }
    let output = adb.shell(serial, &command)?;

    let gfx_text = extract_section(&output, MARK_GFX, Some(MARK_BATTERY));
    let battery_text = extract_section(&output, MARK_BATTERY, Some(MARK_CPU));
    let cpu_text = extract_section(&output, MARK_CPU, Some(MARK_MEM));
    let (mem_text, power_text, surface_text) = if include_power {
        let power_end = if surface_layer.is_some() {
            Some(MARK_SURFACE)
        } else {
            None
        };
        (
            extract_section(&output, MARK_MEM, Some(MARK_POWER)),
            extract_section(&output, MARK_POWER, power_end),
            surface_layer
                .as_deref()
                .map(|_| extract_section(&output, MARK_SURFACE, None))
                .unwrap_or(""),
        )
    } else {
        let mem_end = if surface_layer.is_some() {
            Some(MARK_SURFACE)
        } else {
            None
        };
        (
            extract_section(&output, MARK_MEM, mem_end),
            "",
            surface_layer
                .as_deref()
                .map(|_| extract_section(&output, MARK_SURFACE, None))
                .unwrap_or(""),
        )
    };

    let gfx = parse_gfxinfo(gfx_text);
    let battery = parse_battery(battery_text);
    let (cpu_percent, total_cpu_percent) = parse_cpuinfo(cpu_text, package);
    let (memory_pss_kb, memory_rss_kb) = parse_meminfo(mem_text);
    let power = if include_power {
        parse_batterystats_uid(power_text, &uid_label(uid))
    } else {
        None
    };
    let present = surface_layer
        .as_deref()
        .and_then(|layer| parse_surface_latency(surface_text, layer, 1000));

    Ok(PerfSample {
        gfx,
        cpu_percent,
        total_cpu_percent,
        memory_pss_kb,
        memory_rss_kb,
        battery,
        power,
        present,
    })
}

/// Parse the output of `am start -W`.
pub fn parse_launch_output(output: &str, package: &str, cold: bool) -> Result<LaunchMetrics> {
    let status = value_after_colon(output, "Status:")
        .map(str::to_string)
        .ok_or_else(|| {
            Error::Adb(format!(
                "am start -W returned no Status: {}",
                output.trim().chars().take(200).collect::<String>()
            ))
        })?;
    if !status.eq_ignore_ascii_case("ok") {
        return Err(Error::Adb(format!(
            "launch failed with Status: {status}: {}",
            output.trim().chars().take(200).collect::<String>()
        )));
    }
    let launch_state = value_after_colon(output, "LaunchState:")
        .unwrap_or(if cold { "COLD" } else { "UNKNOWN" })
        .split_whitespace()
        .next()
        .unwrap_or("UNKNOWN")
        .to_string();
    let activity = value_after_colon(output, "Activity:")
        .unwrap_or_default()
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_string();
    let total_ms = line_u64(output, "TotalTime:").unwrap_or(0) as u32;
    let wait_ms = line_u64(output, "WaitTime:").unwrap_or(0) as u32;
    Ok(LaunchMetrics {
        package: package.to_string(),
        activity,
        launch_state,
        status,
        total_ms,
        wait_ms,
        cold,
    })
}

/// Measure a cold (force-stop first) or warm/hot (Home first) app launch.
pub fn measure_launch(adb: &Adb, serial: &str, package: &str, cold: bool) -> Result<LaunchMetrics> {
    validate_package(package)?;
    let component = resolve_launcher_activity(adb, serial, package)?;
    if cold {
        adb.shell(serial, &format!("am force-stop {package}"))?;
        std::thread::sleep(Duration::from_millis(400));
    } else {
        adb.shell(serial, "input keyevent KEYCODE_HOME")?;
        std::thread::sleep(Duration::from_millis(700));
    }
    let output = adb.shell(serial, &format!("am start -W -n {component}"))?;
    parse_launch_output(&output, package, cold)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_gfxinfo_summary() {
        let text = "\
** Graphics info for pid 9490 [com.android.settings] **

Total frames rendered: 1071
Janky frames: 131 (12.23%)
Janky frames (legacy): 393 (36.69%)
50th percentile: 12ms
90th percentile: 24ms
95th percentile: 36ms
99th percentile: 48ms
Number Missed Vsync: 21
Number High input latency: 1073
Number Slow UI thread: 75
Number Slow bitmap uploads: 3
Number Slow issue draw commands: 62
Number Frame deadline missed: 131
Number Frame deadline missed (legacy): 127
50th gpu percentile: 3ms
";
        let gfx = parse_gfxinfo(text);
        assert_eq!(gfx.total_frames, 1071);
        assert_eq!(gfx.janky_frames, 131);
        assert!((gfx.janky_percent - 12.23).abs() < 0.01);
        assert_eq!(gfx.p50_ms, 12);
        assert_eq!(gfx.p90_ms, 24);
        assert_eq!(gfx.p95_ms, 36);
        assert_eq!(gfx.p99_ms, 48);
        assert_eq!(gfx.missed_vsync, 21);
        assert_eq!(gfx.high_input_latency, 1073);
        assert_eq!(gfx.slow_ui_thread, 75);
        assert_eq!(gfx.slow_bitmap_uploads, 3);
        assert_eq!(gfx.slow_draw_commands, 62);
        assert_eq!(gfx.frame_deadline_missed, 131);
    }

    #[test]
    fn parses_empty_gfxinfo_as_zeroes() {
        let gfx = parse_gfxinfo("Applications Graphics Acceleration Info:\n");
        assert_eq!(gfx.total_frames, 0);
        assert_eq!(gfx.janky_frames, 0);
        assert_eq!(gfx.p99_ms, 0);
    }

    #[test]
    fn ignores_reset_percentile_sentinel() {
        let text = "\
Total frames rendered: 0
Janky frames: 0 (0.00%)
50th percentile: 4950ms
90th percentile: 4950ms
95th percentile: 4950ms
99th percentile: 4950ms
";
        let gfx = parse_gfxinfo(text);
        assert_eq!(gfx.total_frames, 0);
        assert_eq!(gfx.p50_ms, 0);
        assert_eq!(gfx.p99_ms, 0);
    }

    #[test]
    fn parses_battery_state() {
        let text = "\
Current Battery Service state:
  AC powered: false
  USB powered: true
  Wireless powered: false
  status: 4
  health: 3
  present: true
  level: 81
  scale: 100
  voltage: 4016
  temperature: 308
  technology: Li-ion
";
        let battery = parse_battery(text);
        assert_eq!(battery.level, 81);
        assert_eq!(battery.scale, 100);
        assert_eq!(battery.voltage_mv, 4016);
        assert!((battery.temperature_c - 30.8).abs() < 0.001);
        assert_eq!(battery.status, "Not charging");
        assert!(battery.charging);
        assert!(battery.usb_powered);
        assert!(!battery.ac_powered);
    }

    #[test]
    fn parses_cpuinfo_for_package_and_processes() {
        let text = "\
Load: 2.31 / 2.23 / 2.23
  1.5% 9490/com.android.settings: 1.5% user + 0% kernel / faults: 10 minor
  0.5% 9500/com.android.settings:remote: 0.5% user + 0% kernel
  3.4% 1234/com.other.app: 3% user + 0.4% kernel
  3.4% TOTAL: 1.8% user + 1.2% kernel + 0% iowait + 0.2% irq
";
        let (app, total) = parse_cpuinfo(text, "com.android.settings");
        assert!((app - 2.0).abs() < 0.001);
        assert!((total - 3.4).abs() < 0.001);
    }

    #[test]
    fn parses_meminfo_total_pss_and_rss() {
        let text = "\
               TOTAL    91134    64072    17460      100   194288    49112    18206    26507
           TOTAL PSS:    95750            TOTAL RSS:   199056       TOTAL SWAP PSS:      100

 App Summary
           TOTAL PSS:    91134            TOTAL RSS:   194288       TOTAL SWAP PSS:      100
";
        let (pss, rss) = parse_meminfo(text);
        assert_eq!(pss, 91134);
        assert_eq!(rss, 194288);
    }

    #[test]
    fn parses_batterystats_uid_line() {
        let text = "\
  Estimated power use (mAh):
    Capacity: 1996, Computed drain: 2544, actual drain: 2076-2156
    Global
      screen: 14.6 apps: 14.6 duration: 22m 4s 634ms
    UID 1000: 110 fg: 0.453 cached: 0.0254 ( cpu=123 (1h 14m 49s 646ms) cpu:fg=0.453 (4s 671ms) cpu:cached=0.0254 (125ms) camera=4.44 (17s 778ms) sensors=17.4 (2d 21h 13m 39s 300ms) wakelock=1.10 (12m 14s 336ms) )
    UID u0a135: 110 fg: 43.2 bg: 0.118 fgs: 0.0988 cached: 0.186 ( cpu=44.0 (33m 24s 484ms) cpu:fg=43.2 (11m 50s 551ms) cpu:bg=0.118 (1s 651ms) cpu:fgs=0.0988 (158ms) cpu:cached=0.186 (3s 646ms) system_services=35.3 sensors=14.4 wifi=0.0119 wakelock=13.1 )
  Discharge step durations:
";
        let power = parse_batterystats_uid(text, "u0a135").expect("uid line");
        assert!((power.uid_power_mah - 110.0).abs() < 0.001);
        assert!((power.foreground_mah - 43.2).abs() < 0.001);
        assert!((power.background_mah - 0.118).abs() < 0.001);
        assert!((power.foreground_service_mah - 0.0988).abs() < 0.001);
        assert!((power.cached_mah - 0.186).abs() < 0.001);
        assert!((power.cpu_mah - 44.0).abs() < 0.001);
        assert!((power.cpu_foreground_mah - 43.2).abs() < 0.001);
        assert!((power.wifi_mah - 0.0119).abs() < 0.0001);
        assert!((power.wake_lock_mah - 13.1).abs() < 0.001);
        assert!((power.sensors_mah - 14.4).abs() < 0.001);
        assert!(parse_batterystats_uid(text, "u0a999").is_none());
    }

    #[test]
    fn parses_uid_from_exact_package_line() {
        let text = "\
package:com.example.app.overlay uid:10099
package:com.example.app uid:10233
package:com.example.app.other uid:10001
";
        assert_eq!(
            parse_uid_from_package_list(text, "com.example.app"),
            Some(10233)
        );
        assert_eq!(parse_uid_from_package_list(text, "com.missing"), None);
    }

    #[test]
    fn parses_android_17_app_id_field() {
        assert_eq!(
            parse_uid_from_package_dump("  appId=10233\n  userId=0\n"),
            Some(10233)
        );
        assert_eq!(parse_uid_from_package_dump("  userId=10123\n"), Some(10123));
        assert_eq!(parse_uid_from_package_dump("no uid here\n"), None);
    }

    #[test]
    fn formats_uid_labels() {
        assert_eq!(uid_label(1000), "1000");
        assert_eq!(uid_label(10135), "u0a135");
        assert_eq!(uid_label(100_000 + 10_135), "u1a135");
    }

    #[test]
    fn parses_am_start_w_cold_launch() {
        let text = "\
Starting: Intent { cmp=com.android.settings/.Settings }
Status: ok
LaunchState: COLD
Activity: com.android.settings/.homepage.SettingsHomepageActivity
TotalTime: 440
WaitTime: 443
Complete
";
        let metrics = parse_launch_output(text, "com.android.settings", true).unwrap();
        assert_eq!(metrics.status, "ok");
        assert_eq!(metrics.launch_state, "COLD");
        assert_eq!(
            metrics.activity,
            "com.android.settings/.homepage.SettingsHomepageActivity"
        );
        assert_eq!(metrics.total_ms, 440);
        assert_eq!(metrics.wait_ms, 443);
        assert!(metrics.cold);
        assert!(parse_launch_output("Error: Activity not found", "x", true).is_err());
    }

    #[test]
    fn parses_surface_latency_window() {
        let text = "\
11111111
1000000000 1000000000 1000000000
1100000000 1100000000 1100000000
1200000000 1200000000 1200000000
1300000000 1300000000 1300000000
";
        let present = parse_surface_latency(text, "app/layer#1", 1000).unwrap();
        assert!((present.refresh_hz - 90.0).abs() < 0.1);
        assert_eq!(present.frames, 4);
        assert_eq!(present.latest_present_ns, 1_300_000_000);
        assert!((present.fps - 10.0).abs() < 0.01);
    }

    #[test]
    fn finds_app_surface_layer() {
        let text = "\
Task=1#1
3e52253 com.example.app/com.example.app.MainActivity#42
com.example.app/com.example.app.MainActivity#43
com.example.other/com.example.other.MainActivity#44
";
        assert_eq!(
            find_surface_layer(text, "com.example.app").as_deref(),
            Some("com.example.app/com.example.app.MainActivity#43")
        );
        assert_eq!(find_surface_layer(text, "com.missing"), None);
    }

    #[test]
    fn parses_resolve_activity_output() {
        let output = "\
priority=0 preferredOrder=0 match=0x108000 specificIndex=-1 isDefault=true
com.android.settings/.Settings
";
        assert_eq!(
            parse_resolve_activity(output).as_deref(),
            Some("com.android.settings/.Settings")
        );
        assert_eq!(parse_resolve_activity("No activity found\n"), None);
    }

    #[test]
    fn extracts_marked_sections() {
        let output = "\
__AD_PERF_GFX__
Total frames rendered: 12
__AD_PERF_BATTERY__
  level: 80
__AD_PERF_CPU__
  1% TOTAL: 1% user
";
        assert!(extract_section(output, MARK_GFX, Some(MARK_BATTERY)).contains("12"));
        assert!(extract_section(output, MARK_BATTERY, Some(MARK_CPU)).contains("level: 80"));
        assert!(extract_section(output, MARK_CPU, None).contains("TOTAL"));
    }
}
