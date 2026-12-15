//! Local crash diagnostics.
//!
//! GUI launches have no terminal, so a panic would otherwise vanish. The hook
//! appends a timestamped record plus a backtrace to a per-user state directory.
//! Paths are chosen per platform and never include device data or screen
//! content. Nothing is uploaded.

use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

/// Directory for local logs/crash records for `app` (e.g. `android-desktop`).
///
/// - Linux/BSD: `$XDG_STATE_HOME/<app>` or `~/.local/state/<app>`
/// - macOS: `~/Library/Logs/<app>`
/// - Windows: `%LOCALAPPDATA%\<app>`
pub fn state_dir(app: &str) -> Option<PathBuf> {
    let base = if cfg!(target_os = "windows") {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|home| PathBuf::from(home).join("Library/Logs"))
    } else {
        std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state"))
            })
    }?;
    Some(base.join(app))
}

/// Path of the crash log for `app`.
pub fn crash_log_path(app: &str) -> Option<PathBuf> {
    state_dir(app).map(|dir| dir.join("crash.log"))
}

/// Install a panic hook that keeps the default output and also appends to the
/// crash log. Failures to write the log are ignored: crashing must not crash.
pub fn install_crash_hook(app: &'static str) {
    let path = crash_log_path(app);
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        previous(info);

        let Some(path) = path.as_ref() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        else {
            return;
        };

        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_secs())
            .unwrap_or_default();
        let _ = writeln!(file, "[{timestamp}] {app} panicked: {info}");
        if let Some(location) = info.location() {
            let _ = writeln!(
                file,
                "  at {}:{}:{}",
                location.file(),
                location.line(),
                location.column()
            );
        }
        let backtrace = std::backtrace::Backtrace::force_capture();
        let _ = writeln!(file, "{backtrace}");
        let _ = file.flush();
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crash_log_path_uses_state_dir() {
        let path = crash_log_path("android-desktop").expect("state dir should resolve in tests");
        assert!(path.ends_with("android-desktop/crash.log"));
    }

    #[test]
    fn appending_a_record_creates_the_file() {
        let dir = std::env::temp_dir().join(format!("crash-log-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("crash.log");
        {
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .unwrap();
            writeln!(file, "record one").unwrap();
        }
        {
            let mut file = std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap();
            writeln!(file, "record two").unwrap();
        }
        let contents = std::fs::read_to_string(&path).unwrap();
        assert_eq!(contents, "record one\nrecord two\n");
        std::fs::remove_dir_all(dir).ok();
    }
}
