//! App metadata (label, version, icon) loaded from the on-device helper dex.
//!
//! The helper runs as the shell user via `app_process` (same mechanism as the
//! Tauri control plane uses) and prints a JSON array. Icons are rendered on the
//! device to 128x128 PNG data URLs and decoded here into raw RGBA for SDL
//! textures.

use std::io::Cursor;
use std::path::Path;

use anyhow::{anyhow, Context, Result};
use scrcpy_engine::Adb;
use serde::Deserialize;

#[derive(Debug, Clone)]
pub struct AppIcon {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct AppMeta {
    pub package: String,
    pub label: String,
    pub version_name: String,
    pub version_code: u64,
    pub system: bool,
    pub icon: Option<AppIcon>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawApp {
    package: String,
    #[serde(default)]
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

/// Run the helper on the device and decode its metadata.
pub fn load(adb: &Adb, serial: &str, helper: &Path) -> Result<Vec<AppMeta>> {
    let stdout = adb
        .run_helper_apps(serial, helper)
        .with_context(|| format!("run app metadata helper {}", helper.display()))?;
    parse(&stdout)
}

/// Parse the helper's JSON output tolerating stray log lines around it.
pub fn parse(stdout: &str) -> Result<Vec<AppMeta>> {
    let trimmed = stdout.trim();
    let start = trimmed
        .find('[')
        .ok_or_else(|| anyhow!("helper output did not contain a JSON array"))?;
    let end = trimmed
        .rfind(']')
        .ok_or_else(|| anyhow!("helper output did not contain a JSON array"))?;
    if end < start {
        return Err(anyhow!("helper output contained an invalid JSON range"));
    }
    let raw: Vec<RawApp> =
        serde_json::from_str(&trimmed[start..=end]).context("could not parse helper JSON")?;

    Ok(raw
        .into_iter()
        .map(|app| {
            let label = if app.label.trim().is_empty() {
                app.package.clone()
            } else {
                app.label
            };
            let icon = app
                .icon
                .as_deref()
                .and_then(decode_png_data_url)
                .filter(|icon| icon.width > 0 && icon.height > 0);
            AppMeta {
                package: app.package,
                label,
                version_name: app.version_name,
                version_code: app.version_code,
                system: app.system,
                icon,
            }
        })
        .collect())
}

fn decode_png_data_url(data_url: &str) -> Option<AppIcon> {
    let (_, encoded) = data_url.split_once("base64,")?;
    let bytes = decode_base64(encoded)?;
    decode_png(&bytes)
}

fn decode_png(bytes: &[u8]) -> Option<AppIcon> {
    let decoder = png::Decoder::new(Cursor::new(bytes));
    let mut reader = decoder.read_info().ok()?;
    let mut buffer = vec![0u8; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buffer).ok()?;
    let data = &buffer[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => data.to_vec(),
        png::ColorType::Rgb => data
            .chunks_exact(3)
            .flat_map(|pixel| [pixel[0], pixel[1], pixel[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => data
            .chunks_exact(2)
            .flat_map(|pixel| [pixel[0], pixel[0], pixel[0], pixel[1]])
            .collect(),
        png::ColorType::Grayscale => data
            .iter()
            .flat_map(|&gray| [gray, gray, gray, 255])
            .collect(),
        png::ColorType::Indexed => return None,
    };
    let expected = info.width as usize * info.height as usize * 4;
    if rgba.len() != expected {
        return None;
    }
    Some(AppIcon {
        width: info.width,
        height: info.height,
        rgba,
    })
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut output = Vec::with_capacity(input.len() * 3 / 4);
    let mut accumulator = 0u32;
    let mut bits = 0u32;
    for byte in input.bytes() {
        if byte == b'=' {
            break;
        }
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'\n' | b'\r' | b' ' | b'\t' => continue,
            _ => return None,
        };
        accumulator = (accumulator << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            output.push((accumulator >> bits) as u8);
            accumulator &= (1 << bits) - 1;
        }
    }
    Some(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    // 2x2 RGBA PNG generated with Pillow (red, blue, transparent white, green@50%).
    const ICON_PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAF0lEQVR4nAXBAQEAAACCIKb33EBEqcgOTEYIeVs6kwQAAAAASUVORK5CYII=";

    #[test]
    fn decodes_base64_with_padding() {
        assert_eq!(decode_base64("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(decode_base64("AAEC").unwrap(), vec![0, 1, 2]);
        assert!(decode_base64("not base64!").is_none());
    }

    #[test]
    fn parses_helper_json_with_noise_and_icon() {
        let json = format!(
            "WARNING: linker noise\n[{{\"package\":\"com.example\",\"label\":\"Example\",\
             \"versionName\":\"1.2.3\",\"versionCode\":42,\"system\":false,\
             \"icon\":\"data:image/png;base64,{ICON_PNG}\"}}]\n"
        );
        let apps = parse(&json).unwrap();
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].label, "Example");
        assert_eq!(apps[0].version_name, "1.2.3");
        assert_eq!(apps[0].version_code, 42);
        let icon = apps[0].icon.as_ref().unwrap();
        assert_eq!((icon.width, icon.height), (2, 2));
        assert_eq!(&icon.rgba[0..4], &[255, 0, 0, 255]);
        assert_eq!(&icon.rgba[12..16], &[0, 255, 0, 128]);
    }

    #[test]
    fn missing_label_falls_back_to_package() {
        let apps = parse(r#"[{"package":"a.b"}]"#).unwrap();
        assert_eq!(apps[0].label, "a.b");
        assert!(apps[0].icon.is_none());
    }

    #[test]
    fn rejects_output_without_json() {
        assert!(parse("nothing here").is_err());
    }
}
