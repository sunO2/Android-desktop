use std::ffi::OsStr;
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};

use crate::error::{Error, Result};

/// A device reported by `adb devices -l`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub serial: String,
    pub state: String,
    pub model: Option<String>,
}

impl Device {
    pub fn is_online(&self) -> bool {
        self.state == "device"
    }
}

/// Thin wrapper around the `adb` executable.
///
/// v1 deliberately uses the official `adb` binary instead of a pure-Rust USB
/// implementation: it handles USB authorization, Windows drivers and the adb
/// server lifecycle for us. The wrapper is small enough to swap for
/// `adb_client` later without changing the session layer.
#[derive(Debug, Clone)]
pub struct Adb {
    binary: std::path::PathBuf,
}

impl Default for Adb {
    fn default() -> Self {
        Self::from_env()
    }
}

impl Adb {
    pub fn new(binary: impl Into<std::path::PathBuf>) -> Self {
        Self {
            binary: binary.into(),
        }
    }

    pub fn from_env() -> Self {
        Self::new("adb")
    }

    /// Validate a user-supplied `adb` location before using it.
    ///
    /// The value crosses a trust boundary (settings file or WebView IPC), so
    /// only the bare names `adb` / `adb.exe` (resolved via `PATH`) or a path to
    /// an existing file with one of those names are accepted. This prevents a
    /// compromised frontend or config from turning the app into a launcher for
    /// an arbitrary local binary.
    pub fn validated(binary: impl Into<std::path::PathBuf>) -> Result<Self> {
        let binary = binary.into();
        let name = binary
            .file_name()
            .and_then(OsStr::to_str)
            .unwrap_or_default()
            .to_ascii_lowercase();

        if name != "adb" && name != "adb.exe" {
            return Err(Error::InvalidArgument(format!(
                "refusing to run {}: expected an adb executable named adb or adb.exe",
                binary.display()
            )));
        }

        if binary.components().count() > 1 && !binary.is_file() {
            return Err(Error::InvalidArgument(format!(
                "adb binary not found: {}",
                binary.display()
            )));
        }

        Ok(Self::new(binary))
    }

    pub fn binary(&self) -> &Path {
        &self.binary
    }

    fn run<I, S>(&self, args: I) -> Result<Output>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let output = Command::new(&self.binary).args(args).output()?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let stdout = String::from_utf8_lossy(&output.stdout);
            return Err(Error::Adb(format!(
                "{} (stdout: {})",
                stderr.trim(),
                stdout.trim()
            )));
        }
        Ok(output)
    }

    /// List devices, including offline/unauthorized ones.
    pub fn devices(&self) -> Result<Vec<Device>> {
        let output = self.run(["devices", "-l"])?;
        let text = String::from_utf8_lossy(&output.stdout);
        let mut devices = Vec::new();

        for line in text.lines().skip(1) {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }

            let mut parts = line.split_whitespace();
            let Some(serial) = parts.next() else {
                continue;
            };
            let Some(state) = parts.next() else {
                continue;
            };

            let model = parts
                .find_map(|part| part.strip_prefix("model:"))
                .map(|model| model.replace('_', " "));

            devices.push(Device {
                serial: serial.to_string(),
                state: state.to_string(),
                model,
            });
        }

        Ok(devices)
    }

    /// Pick the first online device, or fail.
    pub fn first_online_device(&self) -> Result<Device> {
        self.devices()?
            .into_iter()
            .find(Device::is_online)
            .ok_or(Error::NoDevice)
    }

    pub fn shell(&self, serial: &str, command: &str) -> Result<String> {
        let output = self.run(["-s", serial, "shell", command])?;
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    /// Push the bundled metadata helper dex and run it as the shell user.
    ///
    /// The helper prints a JSON array of launchable apps (label, version,
    /// rendered icon) to stdout. It uses the same `app_process` mechanism as
    /// the scrcpy server, so no root or Shizuku is required.
    pub fn run_helper_apps(&self, serial: &str, helper_dex: &Path) -> Result<String> {
        const REMOTE: &str = "/data/local/tmp/android-desktop-helper.dex";
        self.push(serial, helper_dex, REMOTE)?;
        self.shell(
            serial,
            &format!("CLASSPATH={REMOTE} app_process / com.androiddesktop.helper.Apps"),
        )
    }

    pub fn push(&self, serial: &str, local: &Path, remote: &str) -> Result<()> {
        let local = local.to_string_lossy();
        self.run(["-s", serial, "push", local.as_ref(), remote])?;
        Ok(())
    }

    /// Pair with a device for wireless ADB (Android 11+).
    pub fn pair(&self, address: &str, code: &str) -> Result<String> {
        validate_address(address)?;
        if code.is_empty() || code.len() > 12 || !code.chars().all(|c| c.is_ascii_digit()) {
            return Err(Error::InvalidArgument(
                "pairing code must be 1-12 digits".to_string(),
            ));
        }
        let output = self.run(["pair", address, code])?;
        let text = command_text(&output);
        let lower = text.to_ascii_lowercase();
        if lower.contains("failed") || lower.contains("cannot") || lower.contains("unable") {
            return Err(Error::Adb(text));
        }
        Ok(text)
    }

    /// Connect to a device over TCP/IP (usually port 5555).
    pub fn connect(&self, address: &str) -> Result<String> {
        validate_address(address)?;
        let output = self.run(["connect", address])?;
        let text = command_text(&output);
        let lower = text.to_ascii_lowercase();
        if lower.contains("failed") || lower.contains("cannot") || lower.contains("unable") {
            return Err(Error::Adb(text));
        }
        Ok(text)
    }

    /// Disconnect a TCP/IP device.
    pub fn disconnect(&self, address: &str) -> Result<String> {
        validate_address(address)?;
        let output = self.run(["disconnect", address])?;
        let text = command_text(&output);
        let lower = text.to_ascii_lowercase();
        if lower.contains("error") || lower.contains("failed") || lower.contains("no such device") {
            return Err(Error::Adb(text));
        }
        Ok(text)
    }

    /// Capture a PNG screenshot of the physical display.
    pub fn screenshot_png(&self, serial: &str) -> Result<Vec<u8>> {
        let output = self.run(["-s", serial, "exec-out", "screencap", "-p"])?;
        if output.stdout.is_empty() {
            return Err(Error::Adb("screencap returned no data".to_string()));
        }
        Ok(output.stdout)
    }

    /// Copy a file from the device to the host.
    pub fn pull(&self, serial: &str, remote: &str, local: &Path) -> Result<()> {
        if !remote.starts_with('/')
            || remote.len() > 4096
            || remote.chars().any(|c| c.is_whitespace() || c == '\0')
        {
            return Err(Error::InvalidArgument(format!(
                "invalid device path: {remote}"
            )));
        }
        let local = local.to_string_lossy();
        self.run(["-s", serial, "pull", remote, local.as_ref()])?;
        Ok(())
    }

    /// Stop an app (equivalent to swiping it away / force stop).
    pub fn force_stop(&self, serial: &str, package: &str) -> Result<()> {
        validate_package(package)?;
        let output = self.shell(serial, &format!("am force-stop {package}"))?;
        let lower = output.to_ascii_lowercase();
        if lower.contains("error") || lower.contains("exception") || lower.contains("failed") {
            return Err(Error::Adb(output.trim().to_string()));
        }
        Ok(())
    }

    /// Clear all app data (`pm clear`). Destructive; the UI must confirm.
    pub fn clear_data(&self, serial: &str, package: &str) -> Result<()> {
        validate_package(package)?;
        let output = self.shell(serial, &format!("pm clear {package}"))?;
        if output.to_ascii_lowercase().contains("failed") {
            return Err(Error::Adb(output.trim().to_string()));
        }
        Ok(())
    }

    /// Read recent logcat lines, optionally filtered to an app and level.
    pub fn logcat(
        &self,
        serial: &str,
        package: Option<&str>,
        lines: u32,
        level: Option<&str>,
    ) -> Result<String> {
        let lines = lines.clamp(50, 5000);
        let mut command = format!("logcat -d -v threadtime -t {lines}");
        if let Some(package) = package.map(str::trim).filter(|package| !package.is_empty()) {
            validate_package(package)?;
            // `pidof` exits non-zero when the app is not running; tolerate it
            // so the UI gets a helpful message instead of an adb error.
            let pid = self.shell(serial, &format!("pidof {package} 2>/dev/null || true"))?;
            let pid = pid.split_whitespace().next().unwrap_or_default();
            if pid.is_empty() || !pid.chars().all(|c| c.is_ascii_digit()) {
                return Ok(format!(
                    "(no running process for {package}; start the app and refresh)"
                ));
            }
            command.push_str(&format!(" --pid={pid}"));
        }
        if let Some(level) = level.map(str::trim).filter(|level| !level.is_empty()) {
            let level = level.to_ascii_uppercase();
            if !matches!(level.as_str(), "V" | "D" | "I" | "W" | "E" | "F") {
                return Err(Error::InvalidArgument(format!(
                    "invalid log level: {level}"
                )));
            }
            command.push_str(&format!(" '*:{level}'"));
        }
        let output = self.shell(serial, &command)?;
        const MAX_LOG_BYTES: usize = 512 * 1024;
        if output.len() > MAX_LOG_BYTES {
            // Keep the newest lines (the tail), never the oldest ones.
            let mut start = output.len() - MAX_LOG_BYTES;
            while start < output.len() && !output.is_char_boundary(start) {
                start += 1;
            }
            if let Some(newline) = output[start..].find('\n') {
                start += newline + 1;
            }
            Ok(format!("… (older lines truncated) …\n{}", &output[start..]))
        } else {
            Ok(output)
        }
    }

    /// Dump the active window's accessibility/UI hierarchy as XML.
    ///
    /// On multi-display devices this follows the currently active window, so
    /// an app running our virtual display is captured when it is focused.
    pub fn dump_ui_hierarchy(&self, serial: &str) -> Result<String> {
        const REMOTE: &str = "/data/local/tmp/android-desktop-ui.xml";
        // Remove any stale dump so a failed run cannot return an old hierarchy.
        let _ = self.shell(serial, &format!("rm -f {REMOTE}"));
        let dump = self.shell(serial, &format!("uiautomator dump {REMOTE}"))?;
        let lower = dump.to_ascii_lowercase();
        if lower.contains("error") && !lower.contains("dumped") {
            return Err(Error::Adb(dump.trim().to_string()));
        }
        let output = self.run(["-s", serial, "exec-out", "cat", REMOTE])?;
        let xml = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let start = xml
            .find("<hierarchy")
            .or_else(|| xml.find("<?xml"))
            .ok_or_else(|| {
                Error::Adb(format!(
                    "uiautomator did not return UI XML: {}",
                    xml.chars().take(200).collect::<String>()
                ))
            })?;
        Ok(xml[start..].to_string())
    }

    /// Dump the active window's real Android `View` hierarchy via
    /// `dumpsys activity top`.
    ///
    /// `uiautomator dump` only exposes the accessibility tree (which flattens
    /// or omits views); this dump contains the actual View classes, nesting,
    /// visibility flags and parent-relative bounds. The caller combines it
    /// with the accessibility XML for text/flags and falls back cleanly when
    /// a device or OEM does not provide the hierarchy.
    pub fn dump_view_hierarchy(&self, serial: &str) -> Result<String> {
        let dump = self.shell(serial, "dumpsys activity top")?;
        const MAX_VIEW_DUMP_BYTES: usize = 4 * 1024 * 1024;
        if dump.len() > MAX_VIEW_DUMP_BYTES {
            return Err(Error::Adb(format!(
                "dumpsys activity top output is too large ({} bytes)",
                dump.len()
            )));
        }
        if !dump.contains("View Hierarchy:") {
            return Err(Error::Adb(
                "dumpsys activity top returned no View Hierarchy".to_string(),
            ));
        }
        Ok(dump)
    }

    /// Clear the logcat buffers.
    pub fn clear_logcat(&self, serial: &str) -> Result<()> {
        self.shell(serial, "logcat -c")?;
        Ok(())
    }

    /// Return the subset of `dumpsys package` useful to developers.
    pub fn package_info(&self, serial: &str, package: &str) -> Result<String> {
        validate_package(package)?;
        let output = self.shell(serial, &format!("dumpsys package {package}"))?;
        let keys = [
            "versionCode=",
            "versionName=",
            "minSdk=",
            "targetSdk=",
            "codePath=",
            "dataDir=",
            "firstInstallTime=",
            "lastUpdateTime=",
            "installerPackageName=",
            "primaryCpuAbi=",
            "pkgFlags=",
            "privateFlags=",
            "signatures=",
        ];
        let info: Vec<&str> = output
            .lines()
            .filter(|line| keys.iter().any(|key| line.trim_start().starts_with(key)))
            .collect();
        if info.is_empty() {
            Err(Error::Adb(format!("no package info found for {package}")))
        } else {
            Ok(info.join("\n"))
        }
    }

    /// Resolve the installed APK path of a package.
    pub fn apk_path(&self, serial: &str, package: &str) -> Result<String> {
        validate_package(package)?;
        let output = self.shell(serial, &format!("pm path {package}"))?;
        let path = output
            .lines()
            .filter_map(|line| line.strip_prefix("package:"))
            .map(str::trim)
            .find(|path| path.ends_with("base.apk"))
            .or_else(|| {
                output
                    .lines()
                    .filter_map(|line| line.strip_prefix("package:"))
                    .map(str::trim)
                    .next()
            })
            .ok_or_else(|| Error::Adb(format!("APK path not found for {package}")))?;
        if !path.starts_with('/') {
            return Err(Error::Adb(format!(
                "device returned an invalid APK path: {path}"
            )));
        }
        Ok(path.to_string())
    }

    /// Install or replace an APK from the host.
    pub fn install_apk(&self, serial: &str, local: &Path) -> Result<String> {
        if !local.is_file() {
            return Err(Error::InvalidArgument(format!(
                "APK not found: {}",
                local.display()
            )));
        }
        let local = local.to_string_lossy();
        let output = self.run(["-s", serial, "install", "-r", local.as_ref()])?;
        let text = command_text(&output);
        if text.to_ascii_lowercase().contains("failure") {
            return Err(Error::Adb(text));
        }
        Ok(text)
    }

    /// Set up `adb reverse` so the device connects to a host TCP port.
    pub fn reverse(&self, serial: &str, remote: &str, host_port: u16) -> Result<()> {
        let local = format!("tcp:{host_port}");
        self.run(["-s", serial, "reverse", remote, local.as_str()])?;
        Ok(())
    }

    pub fn reverse_remove(&self, serial: &str, remote: &str) -> Result<()> {
        self.run(["-s", serial, "reverse", "--remove", remote])?;
        Ok(())
    }

    /// Spawn `adb shell <command>` with piped stdout/stderr.
    pub fn spawn_shell(&self, serial: &str, command: &str) -> Result<Child> {
        let child = Command::new(&self.binary)
            .args(["-s", serial, "shell", command])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        Ok(child)
    }

    /// List installed package names (`pm list packages`).
    pub fn list_packages(&self, serial: &str, third_party_only: bool) -> Result<Vec<String>> {
        let command = if third_party_only {
            "pm list packages -3"
        } else {
            "pm list packages"
        };

        let output = self.shell(serial, command)?;
        Ok(output
            .lines()
            .filter_map(|line| line.strip_prefix("package:"))
            .map(str::trim)
            .filter(|package| !package.is_empty())
            .map(str::to_string)
            .collect())
    }

    /// Resolve the launcher activity of a package, e.g. `com.android.settings/.Settings`.
    pub fn resolve_launcher(&self, serial: &str, package: &str) -> Result<String> {
        validate_package(package)?;
        let output = self.shell(
            serial,
            &format!(
                "cmd package resolve-activity --brief -c android.intent.category.LAUNCHER {package}"
            ),
        )?;

        output
            .lines()
            .rev()
            .map(str::trim)
            .find(|line| line.contains('/') && !line.contains(' '))
            .map(str::to_string)
            .ok_or_else(|| {
                Error::InvalidArgument(format!(
                    "could not resolve a launcher activity for {package}"
                ))
            })
    }

    /// Start an activity on a specific display, in freeform when supported.
    pub fn start_on_display(&self, serial: &str, display_id: i32, component: &str) -> Result<()> {
        validate_component(component)?;
        let display = display_id.to_string();

        // `--windowingMode` is recognized on Android 10+; if an OEM rejects it,
        // retry without it so the app still opens on the target display.
        let with_mode = [
            "-s",
            serial,
            "shell",
            "am",
            "start",
            "--display",
            display.as_str(),
            "--windowingMode",
            "5",
            "-f",
            "0x18000000",
            "-n",
            component,
        ];
        if self.run(with_mode).is_ok() {
            return Ok(());
        }

        self.run([
            "-s",
            serial,
            "shell",
            "am",
            "start",
            "--display",
            display.as_str(),
            "-f",
            "0x18000000",
            "-n",
            component,
        ])?;
        Ok(())
    }

    /// Persist the developer settings that enable freeform windows.
    pub fn force_freeform(&self, serial: &str) -> Result<()> {
        for (key, value) in [
            ("enable_freeform_support", "1"),
            ("force_resizable_activities", "1"),
            ("enable_non_resizable_multi_window", "1"),
        ] {
            self.shell(serial, &format!("settings put global {key} {value}"))?;
        }
        Ok(())
    }

    /// `wm set-display-windowing-mode -d <id> 5` (Android 14+; absent on older ROMs).
    pub fn set_display_windowing_mode(
        &self,
        serial: &str,
        display_id: i32,
        mode: u32,
    ) -> Result<()> {
        let display = display_id.to_string();
        let mode = mode.to_string();
        self.run([
            "-s",
            serial,
            "shell",
            "wm",
            "set-display-windowing-mode",
            "-d",
            display.as_str(),
            mode.as_str(),
        ])?;
        Ok(())
    }
}

fn command_text(output: &Output) -> String {
    let mut text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr_lossy = String::from_utf8_lossy(&output.stderr);
    let stderr = stderr_lossy.trim();
    if !stderr.is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(stderr);
    }
    text
}

fn validate_address(address: &str) -> Result<()> {
    let valid_chars = address.len() <= 128
        && address
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | ':' | '-' | '_' | '[' | ']'));
    let (host, port) = address.rsplit_once(':').unwrap_or_default();
    let valid_port = !port.is_empty()
        && port.len() <= 5
        && port.chars().all(|c| c.is_ascii_digit())
        && port.parse::<u16>().is_ok_and(|port| port > 0);
    if !valid_chars || host.is_empty() || !valid_port {
        return Err(Error::InvalidArgument(format!(
            "invalid adb address (expected host:port): {address}"
        )));
    }
    Ok(())
}

pub(crate) fn validate_package(package: &str) -> Result<()> {
    if package.is_empty()
        || !package
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_')
    {
        return Err(Error::InvalidArgument(format!(
            "invalid package name: {package}"
        )));
    }
    Ok(())
}

fn validate_component(component: &str) -> Result<()> {
    if component.is_empty()
        || !component
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '/' | '_' | '$' | '-'))
    {
        return Err(Error::InvalidArgument(format!(
            "invalid component name: {component}"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validated_accepts_bare_adb_names() {
        assert_eq!(Adb::validated("adb").unwrap().binary(), Path::new("adb"));
        assert_eq!(
            Adb::validated("adb.exe").unwrap().binary(),
            Path::new("adb.exe")
        );
    }

    #[test]
    fn validated_rejects_arbitrary_executables() {
        for candidate in ["sh", "bash", "adb-wrapper", "/bin/sh", "~/bin/adb"] {
            assert!(
                Adb::validated(candidate).is_err(),
                "{candidate} should be rejected"
            );
        }
    }

    #[test]
    fn validated_rejects_missing_absolute_path() {
        let error = Adb::validated("/nonexistent/platform-tools/adb").unwrap_err();
        assert!(error.to_string().contains("not found"));
    }

    #[test]
    fn wireless_addresses_are_validated() {
        for address in [
            "192.168.1.5:5555",
            "localhost:5555",
            "[::1]:5555",
            "redroid:37000",
        ] {
            assert!(
                validate_address(address).is_ok(),
                "{address} should be accepted"
            );
        }
        for address in [
            "",
            "192.168.1.5",
            "host;rm -rf",
            "host space:5555",
            "host:5555;id",
        ] {
            assert!(
                validate_address(address).is_err(),
                "{address} should be rejected"
            );
        }
    }

    #[test]
    fn validated_accepts_existing_adb_path() {
        // The test binary itself is a real file, but its name is not adb, so
        // use a temp file named adb.
        let dir = std::env::temp_dir().join(format!("adb-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("adb");
        std::fs::write(&path, b"#!/bin/sh\nexit 0\n").unwrap();
        assert_eq!(Adb::validated(&path).unwrap().binary(), path.as_path());
        std::fs::remove_dir_all(dir).ok();
    }
}
