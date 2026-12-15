//! Persistent user settings for the Tauri control plane.
//!
//! Stored as JSON in the app's config directory (on Linux
//! `~/.config/<identifier>/settings.json`). Kept intentionally small so the
//! frontend can add fields later without a migration framework.

use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tauri::Manager;

const FILE_NAME: &str = "settings.json";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// Desktop canvas width in pixels.
    pub desktop_width: u32,
    /// Desktop canvas height in pixels.
    pub desktop_height: u32,
    /// Default per-app virtual display width.
    pub app_width: u32,
    /// Default per-app virtual display height.
    pub app_height: u32,
    /// Virtual display density.
    pub dpi: u32,
    /// Target capture frame rate (30 or 60).
    pub fps: u32,
    /// Video bit rate in megabits per second.
    pub bitrate: u32,
    /// Preferred ADB serial; `None` means "pick the first online device".
    pub device_serial: Option<String>,
    /// Optional override for the desktop layout JSON path.
    pub layout_path: Option<String>,
    /// UI theme name, e.g. `system`, `light`, `dark`.
    pub theme: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            desktop_width: 1440,
            desktop_height: 900,
            app_width: 960,
            app_height: 600,
            dpi: 240,
            fps: 30,
            bitrate: 6,
            device_serial: None,
            layout_path: None,
            theme: "system".to_string(),
        }
    }
}

/// Absolute path of the settings file.
pub fn path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_config_dir()
        .map(|dir| dir.join(FILE_NAME))
        .map_err(|error| format!("could not resolve the app config directory: {error}"))
}

pub fn load(app: &tauri::AppHandle) -> Result<Settings, String> {
    let path = path(app)?;
    match fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|error| format!("invalid settings at {}: {error}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(error) => Err(format!("could not read {}: {error}", path.display())),
    }
}

pub fn save(app: &tauri::AppHandle, settings: &Settings) -> Result<(), String> {
    let path = path(app)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("could not create {}: {error}", parent.display()))?;
    }

    let text = serde_json::to_string_pretty(settings)
        .map_err(|error| format!("could not serialize settings: {error}"))?;

    // Write to a temporary file first so a crash cannot truncate the settings.
    let temp = path.with_extension("json.tmp");
    fs::write(&temp, text)
        .map_err(|error| format!("could not write {}: {error}", temp.display()))?;

    // `rename` replaces atomically on Unix. Windows refuses to replace an
    // existing destination, so remove it first there.
    #[cfg(not(windows))]
    {
        fs::rename(&temp, &path)
            .map_err(|error| format!("could not replace {}: {error}", path.display()))
    }

    #[cfg(windows)]
    {
        if path.exists() {
            fs::remove_file(&path)
                .map_err(|error| format!("could not replace {}: {error}", path.display()))?;
        }
        fs::rename(&temp, &path)
            .map_err(|error| format!("could not replace {}: {error}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_json_uses_defaults_for_missing_fields() {
        let parsed: Settings =
            serde_json::from_str(r#"{"desktopWidth":1280,"fps":60,"bitrate":8}"#).unwrap();
        assert_eq!(parsed.desktop_width, 1280);
        assert_eq!(parsed.fps, 60);
        assert_eq!(parsed.bitrate, 8);
        assert_eq!(parsed.app_width, 960);
        assert_eq!(parsed.dpi, 240);
        assert_eq!(parsed.theme, "system");
        assert_eq!(parsed.layout_path, None);
    }

    #[test]
    fn legacy_settings_json_still_parses_with_defaults() {
        // Older builds wrote snake/camel fields that no longer exist; unknown
        // fields are ignored and missing new fields fall back to defaults.
        let parsed: Settings =
            serde_json::from_str(r#"{"appWidth":1024,"appHeight":700,"maxFps":30}"#).unwrap();
        assert_eq!(parsed.app_width, 1024);
        assert_eq!(parsed.app_height, 700);
        assert_eq!(parsed.fps, 30);
    }
}
