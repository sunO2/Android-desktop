# Privacy

Android Desktop is a local desktop application. It has **no telemetry, no
accounts, no analytics, and no cloud service**. The app does not send data to
the project maintainers or to third parties.

This document describes what the current 0.1.x developer preview stores, what
it does not store, and what a future release must preserve.

---

## 1. Summary

| Data | Collected? | Where it goes | Retention |
|---|---|---|---|
| Telemetry / analytics | **No** | — | — |
| Account / identity | **No** | — | — |
| Crash reports | **No** uploader; a local crash log is written | Local state directory only | Until the user deletes it |
| Screen frames | Only in RAM for display | Local GPU/window | Not persisted |
| Screenshots/recordings | Only when the user passes `--screenshot` / `--record` | User-chosen file | User-controlled |
| Desktop layout | Yes, at exit | `layout.json` | Until deleted |
| Logs | stderr only | Terminal/OS capture | User-controlled |
| Device serial | Displayed and passed to ADB | UI/logs; not persisted by current UI | Session |
| Package names | Fetched and shown | `layout.json`, logs, UI | Until deleted |
| Clipboard contents | **Yes, in memory only** (desktop clipboard sync) | OS clipboard, device clipboard | Cleared on disconnect; never written to config/logs |
| Audio | Device audio only, decoded in RAM | Local speakers | Not persisted |

The app does not include a networking client other than the local ADB/scrcpy
transport. It does not load remote web content.

---

## 2. What is stored locally

### 2.1 Desktop layout (`layout.json`)

When the desktop canvas exits, the player saves window geometry and state per
package:

```json
{
  "windows": [
    {
      "package": "com.android.settings",
      "x": 40,
      "y": 40,
      "width": 1024,
      "height": 700,
      "minimized": false,
      "maximized": false,
      "z": 0
    }
  ]
}
```

Location:

```
$XDG_CONFIG_HOME/android-desktop/layout.json
# fallback when XDG_CONFIG_HOME is unset:
~/.config/android-desktop/layout.json
```

On Windows and macOS the current implementation also uses
`$XDG_CONFIG_HOME`/`$HOME` because `layout.rs` does not yet use platform config
directories. If neither variable is set on Windows, layout persistence is
disabled. Use `--layout <path>` or `--no-layout` to control it.

This file contains **package names and window geometry**, not screen content,
typed text, clipboard data, accounts, or device serials. Package names can still
reveal interests or work context; delete the file if that matters to you.

### 2.2 Application settings

The UI persists settings in the WebView's `localStorage` and mirrors the
display/streaming fields to `settings.json` in the app config directory
(`~/.config/com.example.androiddesktop/settings.json` on Linux). Stored values:

- desktop/app window dimensions, DPI, FPS, and bitrate;
- the selected package list;
- the selected device serial;
- the interface language;
- an optional desktop layout path.

These values stay on the local machine and are never transmitted. The device
serial is a hardware identifier; clear it before sharing a machine or a
diagnostic bundle. Nothing here contains screen content, typed text, clipboard
data, or account information.

No settings are stored on the phone by this app. The engine does write three
Android global developer settings when freeform support is enabled
(`enable_freeform_support`, `force_resizable_activities`,
`enable_non_resizable_multi_window`). Those are device configuration, not user
content, and can be removed as described in the [User Guide](USER_GUIDE.md).

### 2.3 Logs

The player and Tauri backend log to **stderr**; the UI shows a session log in
memory. The only file the app writes for diagnostics is a local panic record
(see [4. Crash reporting](#4-crash-reporting-and-diagnostics)); nothing is
uploaded. However:

- terminals, IDE consoles, journald, or crash reporters may capture stderr;
- logs can contain device serials, model/device names, package names, display
  IDs, IP addresses (wireless ADB), and file paths;
- logs never contain decoded frame pixels, clipboard contents, or ADB private
  keys.

Automatic redaction and an opt-in diagnostic export are **not implemented**.
See [SECURITY.md](SECURITY.md#7-logging-and-redaction) for the required
redaction behavior before release.

### 2.4 Screenshots and recordings

The player only writes an image or stream if you explicitly pass:

```bash
--screenshot /path/frame.png
--record /path/stream.h264
```

The file is written to the path you choose with your user permissions. The app
does not scan, upload, or index it. Recordings contain the Android screen and
may contain personal information; handle them accordingly.

### 2.5 WebView data

Tauri uses the operating system's WebView (WebView2 on Windows, WKWebView on
macOS, WebKitGTK on Linux). The WebView may keep a cache, cookies, and local
storage in the OS application-data directory. The app loads only bundled local
assets and sets no cookies. Clearing the app's WebView data (or uninstalling
the app) removes this profile. The bundle identifier is currently a placeholder
(`com.example.androiddesktop`); it will change before release, which may reset
WebView storage.

### 2.6 No data on the phone after exit

Android Desktop does not install an APK, create an account, or run a persistent
service. During a session it pushes `scrcpy-server.jar` to
`/data/local/tmp/` and starts it as `app_process`. The process exits when the
session ends. The jar remains on the device until removed; the
[User Guide](USER_GUIDE.md#7-uninstall-and-clean-up) includes the removal
command. No app data, clipboard, or files are copied to the host by 0.1.x.

---

## 3. Network behavior

- The host creates a TCP listener on `127.0.0.1` with an ephemeral port for the
  scrcpy reverse tunnel. It is not reachable from the LAN.
- `adb` communicates with the phone over USB or over a wireless ADB connection
  that **you** configure. Wireless ADB traffic is not end-to-end encrypted by
  the app; use a trusted network and prefer USB.
- There is no update check, license check, font download, crash upload, or
  "phone home" request.
- The UI does not load remote scripts, images, or fonts.
- Building from source and installing packages uses the network (crates.io,
  npm, OS repositories); that is build tooling, not runtime telemetry.

---

## 4. Crash reporting and diagnostics

Current builds have **no crash upload**. A Rust panic keeps the normal stderr
output and also appends a timestamped record with a backtrace to a local file:

- Linux: `$XDG_STATE_HOME/android-desktop/crash.log` (or
  `~/.local/state/android-desktop/crash.log`), and
  `android-desktop-player/crash.log` for the native player;
- macOS: `~/Library/Logs/android-desktop/crash.log`;
- Windows: `%LOCALAPPDATA%\android-desktop\crash.log`.

The file contains the panic message, source location, and stack backtrace. It
never contains screen pixels, clipboard text, typed text, or ADB keys. Delete
it at any time; it is not re-created until the next crash.

Planned behavior:

- Crash/diagnostic upload must be **opt-in**, off by default, with a preview of
  exactly what will be sent.
- Diagnostics must exclude screen content, clipboard, typed text, ADB keys, and
  unredacted serials/IPs/paths.
- Users must be able to delete previously uploaded diagnostics and withdraw
  consent.
- Crash reporting must never be a condition of using the app.

Until then, bug reports are manual. Redact logs before posting; see
[TROUBLESHOOTING.md](TROUBLESHOOTING.md#11-collecting-a-useful-bug-report).

---

## 5. Clipboard, audio, files, and notifications

These features are not enabled in current builds. Before they ship:

- **Clipboard:** off by default or explicitly enabled; never logged; cleared on
  disconnect; user can disable per direction. Clipboard often contains
  passwords and tokens.
- **Audio:** routed only to the local output device; not recorded unless the
  user starts a recording.
- **Files:** user-initiated, with visible source/destination and size limits; no
  background scanning.
- **Notifications:** if mirrored, stored only in memory unless the user opts in
  to history.

Any new data flow must be added to this document and to
[SECURITY.md](SECURITY.md) before release.

---

## 6. Children and sensitive data

Android Desktop is a general-purpose utility, not directed at children. It does
not knowingly collect personal information from anyone. Because it can display
any Android app, users should avoid displaying sensitive accounts on shared or
recorded screens. DRM/`FLAG_SECURE` apps remain black by design.

---

## 7. Your choices and deletion

| Goal | Action |
|---|---|
| Disable layout persistence | Start the player with `--no-layout`; delete `layout.json` |
| Move layout storage | `--layout <path>` |
| Clear the UI session log | Click **Clear** in the Tauri log panel |
| Remove all local app data | Delete `layout.json` and the app's WebView profile; uninstall the app |
| Remove the device-side jar | `adb shell rm -f /data/local/tmp/scrcpy-server.jar` |
| Remove freeform settings | `settings delete global ...` commands in the User Guide |
| Avoid leaving a serial in WebView storage | Clear app WebView data; delete the app profile |
| Avoid network exposure | Use USB; disable wireless debugging when done |

Uninstalling the application does not automatically revoke the phone's ADB
authorization. Do that on the phone under **Developer options → Revoke USB
debugging authorizations**.

---

## 8. Changes and contact

This policy describes 0.1.x. Material changes will be documented in the release
notes and in this file. Because the project does not operate a backend, there is
no privacy request portal; privacy questions can be raised through the project's
public issue tracker without including personal data.

If a future release adds telemetry, crash upload, accounts, or cloud sync, it
must update this document, default to off, and require explicit consent.
