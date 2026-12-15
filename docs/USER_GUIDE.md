# Android Desktop — User Guide

Android Desktop shows Android apps in windows on your computer. The phone and
computer are connected with USB (or ADB over Wi-Fi); no Android app, Shizuku,
or root access is required on the phone.

> **Release status:** this repository is a **developer preview (0.1.x)**. The
> engine, native player, desktop canvas, Tauri control panel, Opus audio,
> clipboard sync and Linux installers work; signed installers and automatic
> updates are not shipped yet. Commands marked *"from source"* below are the
> supported path today. See [BUILD.md](BUILD.md) and the
> [release checklist](RELEASE_CHECKLIST.md).

---

## 1. What you need

| Item | Requirement |
|---|---|
| Computer | Windows 10/11, macOS 12+, or a modern Linux desktop (X11 or Wayland with XWayland) |
| Phone | Android 8.0 or newer for virtual-display mode. Android 13 on Pixel 4 is the only configuration verified end-to-end so far. See [COMPATIBILITY.md](COMPATIBILITY.md). |
| Cable | A USB **data** cable. Charge-only cables are the most common cause of "device not found". |
| ADB | Android Platform Tools, version 35 or newer recommended, on `PATH` |
| Host packages | Linux needs WebKitGTK and SDL build dependencies; see [BUILD.md](BUILD.md) |
| Disk | About 3 GB for build artifacts; about 150 MB for a packaged install |

Virtual-display mode is not the same as screen mirroring. Mirroring the phone
display (`player --mirror`) is also supported, but the desktop canvas creates
one virtual display per app.

---

## 2. Install

### 2.1 Packaged installers (planned)

When a release is published, use the installer for your platform:

- Windows: `.msi` or `.exe` (NSIS)
- macOS: `.dmg` (universal or per-architecture)
- Linux: `.deb` or `.AppImage`

Verify the SHA-256 checksum published next to the installer before running it.
Do not disable Gatekeeper or SmartScreen permanently; if the publisher
signature is missing, stop and report it.

> Current builds are **not signed** and no installers are attached to the
> repository yet. Treat any binary from an unofficial source as untrusted,
> because this application drives ADB.

### 2.2 From source (supported today)

```bash
# 1. Build the engine, probe, and native player
cd android-desktop
cargo build --release -p player -p probe

# 2. Build the Tauri control panel
cd app
npm ci
npm run sidecar
npm run tauri build -- --no-bundle
```

On Windows, `npm run sidecar` needs Git Bash; alternatively copy
`target\release\player.exe` to
`app\src-tauri\binaries\player-x86_64-pc-windows-msvc.exe` before
`npm run tauri build`.

The self-contained binary is `app/src-tauri/target/release/android-desktop`
(`android-desktop.exe` on Windows). The player is
`target/release/player`. Keep the player next to the app, put it on `PATH`, or
set `ANDROID_DESKTOP_PLAYER` to its absolute path.

For a packaged build, use `npm run tauri:build`, which stages the player as a
Tauri sidecar before bundling. Current development builds search
`ANDROID_DESKTOP_PLAYER`, the Cargo target directory, then `PATH`; the bundled
sidecar is next to the executable and runtime lookup must be verified. See
[BUILD.md](BUILD.md#sidecar-expectations).

### 2.3 Install ADB

- **Linux:** `sudo apt install android-tools-adb` (or install Google Platform
  Tools and add it to `PATH`).
- **macOS:** `brew install --cask android-platform-tools`.
- **Windows:** download Google Platform Tools, extract it, and add the folder
  to `PATH`. Keep the Google USB driver installed for Nexus/Pixel devices; OEM
  phones may need the vendor driver.

Check:

```bash
adb version
adb devices -l
```

---

## 3. Prepare the phone

1. Open **Settings → About phone**.
2. Tap **Build number** seven times. Enter your PIN if asked.
3. Open **Settings → System → Developer options**.
4. Turn on **USB debugging**.
5. Optional but recommended: turn on **Stay awake while charging** and
   **Disable adb authorization timeout** (Android 11+).
6. Connect the phone with a data cable.
7. On the phone, tap **Allow** on the "Allow USB debugging?" prompt. Tick
   **Always allow from this computer**.

The host sees one of these states:

| `adb devices` state | Meaning |
|---|---|
| `device` | Authorized and ready |
| `unauthorized` | Accept the prompt on the phone |
| `offline` | Cable/ADB daemon problem, or the phone is still booting |
| `no permissions` | Linux udev rules are missing |
| *(empty list)* | Cable, driver, or USB mode problem |

If no prompt appears, revoke authorizations and reconnect:

```bash
adb kill-server
adb start-server
adb devices -l
```

On the phone: **Developer options → Revoke USB debugging authorizations**,
then reconnect. Some OEMs require **USB configuration → File transfer (MTP)**
before debugging works.

Linux udev fix (one time):

```bash
sudo usermod -aG plugdev "$USER"        # log out and back in
# Google's udev rules are usually installed by the android-sdk package
sudo udevadm control --reload-rules
```

---

## 4. First desktop

### 4.1 Tauri control panel (recommended)

```bash
cd app
npm run tauri dev          # development
# or run the release binary built in section 2.2
```

1. Click **Refresh** (the app also scans on startup) and pick your device. The
   device list shows `serial — model (state)`; only `device` rows are selectable.
2. Click **Load apps** to list installed packages. This runs
   `pm list packages` on the phone and may take a few seconds.
3. Type or select a package, for example `com.android.settings`.
4. Set width, height, and DPI. Defaults: `1280 × 800 @ 240 dpi`.
5. Click **Open native window** for one app, or enter a comma-separated list in
   **desktop apps** and click **Open desktop** for a canvas with a dock.
6. The **Sessions** list shows running processes. **Focus** raises a window
   (Linux requires `wmctrl` or `xdotool`); **Close** terminates it.

The log pane shows device discovery, package listing, display IDs, and scrcpy
output. Copy it when filing a bug, but remove serial numbers or app names you
consider private.

### 4.2 Command line

Single app:

```bash
cargo run -p player -- \
  --serial <serial> \
  --package com.android.settings \
  --width 1280 --height 800 --dpi 240
```

Desktop canvas with three apps and a dock:

```bash
cargo run -p player -- --desktop \
  --serial <serial> \
  --apps com.android.settings,com.google.android.deskclock,com.google.android.contacts \
  --desktop-width 1440 --desktop-height 900 \
  --app-width 1024 --app-height 700
```

Headless verification (no window):

```bash
cargo run -p player -- --serial <serial> --headless --frames 10
```

Useful player flags:

| Flag | Purpose |
|---|---|
| `--serial` | Target device; the first online device is used if omitted |
| `--server` | Path to `scrcpy-server-v4.1.jar` |
| `--adb` | Path to the `adb` executable |
| `--mirror` | Mirror the phone display instead of creating a virtual display |
| `--system-decorations` | Show status/navigation bars on the virtual display |
| `--no-freeform` | Do not write freeform developer settings |
| `--width/--height/--dpi` | Virtual display geometry |
| `--bit-rate`, `--max-fps` | Encoder tuning (defaults 8 Mbps / 60 fps) |
| `--no-layout`, `--layout <path>` | Disable or relocate layout persistence |
| `--screenshot <png>`, `--screenshot-frame N` | Save one decoded frame |
| `--record <h264>` | Save the raw Annex-B H.264 stream (headless) |
| `--seconds`, `--frames` | Stop automatically |

---

## 5. Using the desktop

### Dock and App Library (Launchpad style)

- The dock shows a real icon and localized name for every running app (loaded
  through the bundled on-device helper; letter badges are used as a fallback
  until metadata arrives or if the helper is unavailable).
- Click an icon to focus its window. Click the active icon to minimize it.
  Minimized apps stay in the dock with a dimmed icon and indicator.
- Hovering magnifies icons and shows the app name. Click the **grid** button
  (or press `Ctrl+Space`) to open the **App Library**.
- The App Library uses a macOS Launchpad-style full-screen grid: the desktop
  wallpaper is dimmed behind large app icons with names underneath (up to two
  lines), running apps get a small blue dot, and extra apps paginate with page
  dots at the bottom.
- Search apps from the centered search pill (app name, package or version) and
  use the `All / User / System` filter pills below it; click a pill or press
  `Tab` to cycle. The `×` button in the search pill clears the query.
- Click any icon to launch/focus the app (the launcher closes). Keyboard:
  arrow keys move around the grid, `PageUp`/`PageDown` or the mouse wheel
  switch pages, `Home`/`End` jump to the first/last app, `Enter` opens the
  selected app, `Esc` or clicking empty space closes the launcher.
- Launching an app that is already open just focuses it; if a session ended,
  opening it again restarts a fresh session.

### Windows

| Action | Result |
|---|---|
| Drag the title bar | Move the window |
| Drag any edge or corner | Resize (8 directions); the Android display reflows to the new size |
| Double-click the title bar | Maximize / restore |
| Drag to the left or right edge | Snap to half screen |
| Drag to the top edge | Maximize |
| Click a window | Raise and focus it |
| Red control | Close the app window |
| Yellow control | Minimize |
| Green control | Maximize / restore |
| `Ctrl+Tab` | Cycle focus between windows |
| Mouse move / buttons / wheel | Touch, tap, long-press, scroll on the phone |
| Keyboard | Android key events to the focused app |

Windows are composited inside one native player window. Each app still has its
own Android virtual display and scrcpy session, so closing a window stops only
that app. Resizing, snapping or maximizing a window asks the device to resize
that app's virtual display to match the window content area, so the Android UI
reflows instead of only being scaled. Single-window mode behaves the same way
when you resize the native window.

The app catalog shows each launchable app's icon, name, version and package
name. That metadata is read on the phone by a small helper dex that runs under
the normal ADB shell user (no root or Shizuku) and is cached per scan. If the
helper cannot run on a device, the catalog falls back to package names only.

### Audio and clipboard

- **Audio** is decoded on the host (Opus) and played through your normal output
  device. On the desktop canvas only one app owns the device-wide audio stream
  at a time — the first app opened with audio enabled. Closing that app frees
  audio for the next app you open. AAC/FLAC streams are not decoded yet, so a
  device configured for them plays silence.
- **Clipboard** text is synced in both directions while a session is open: copy
  on the phone and paste on the PC, or the other way round. There is no history
  and nothing is written to disk. Files/images are not synced.
- Disable either feature for a session with `--no-audio` / `--no-clipboard`
  (CLI), or keep sensitive clipboard content on the phone when screen-sharing.

### Developer tools

The **Developer** page (terminal icon in the sidebar) adds everyday Android
development helpers on top of the device connection:

- **Device information**: model, Android/API level, build type (and whether it is
  debuggable), ABI, display size and density, security patch, battery, free/total
  data partition, serial and USB vs wireless connection.
- **Wireless ADB**: connect to `host:5555`, disconnect, or pair with Android
  11+ wireless debugging (enter the pairing port and 6-digit code from the
  phone). After a successful connect the device list refreshes automatically.
- **Logcat**: read the last 100–5000 lines, optionally filtered to one package
  and a minimum level (V/D/I/W/E/F), with manual or 2.5 s auto refresh, copy and
  clear-buffer buttons.
- **App actions**: inspect a package (`versionCode`/`versionName`, min/target
  SDK, codePath, dataDir, installer, update time), force-stop it, clear its data
  (two-step confirmation), pull its base APK into `~/Downloads`, install an APK
  from a host path, and capture a device screenshot into
  `~/Pictures/Android Desktop`.
- **Package pickers** are populated from the app catalog, so labels, icons and
  versions line up with the Apps page.

All actions go through the same allowlisted `adb` path; package names and
wireless addresses are validated on the Rust side. Logcat and device info are
read-only.

### UI 3D inspector (layered layout view)

The **UI 3D** page shows the active window's accessibility/UI hierarchy as a
modelling-style real-3D exploded stack (Three.js/WebGL), similar to Xcode's
view debugger. The top-right badge reads **WebGL 3D** when the GPU path is
active; if the system WebView cannot create a WebGL context, the page
automatically switches to the CSS-3D fallback (badge **CSS 3D fallback**).

1. Open or focus the Android app you want to inspect — an app on the desktop
   canvas, a single-window app, or the phone's current screen. The capture
   combines `dumpsys activity top` (the real Android `View` hierarchy: classes,
   nesting, visibility, bounds) with `uiautomator dump` (text and input flags),
   and follows the currently active window/display. The toolbar summary shows
   **Android View tree** when the real View hierarchy was parsed, or
   **Accessibility tree** if the device rejected the View dump.
2. Open **UI 3D** in the sidebar (it captures automatically) or click
   **Capture layout** to refresh.
3. Drag the view to rotate, right-drag to pan, scroll the wheel to zoom, and
   use the **Layer spacing** slider to explode/compress the stack (animated in
   WebGL mode). **Double-click** the view or click **Reset view** to restore
   the default angle. In WebGL mode each View layer is a lit thin slab with
   crisp edges above a floor grid/glow, with a **D0…Dn depth ruler** on the
   left edge and a highlighted root-to-selection path line. Hovering shows a
   layer tooltip and the smallest View under the cursor wins clicks.
4. **Actual View content**: when the inspected app is running in the player
   (desktop canvas or single-window), the player serves its latest rendered
   frame over a loopback-only snapshot channel. The inspector uses those real
   pixels as the base plane **and textures every View layer with its own
   cropped region**: leaf views (text, icons, buttons, images) are opaque,
   container views are ghosted so inner layers stay visible, and the selected
   container shows full content. For apps on the physical phone screen the
   control panel falls back to `adb screencap`. Use the **Native content**
   button to toggle all snapshot planes/textures on/off; the screenshot is only
   used when its aspect matches the hierarchy bounds.
5. Click a 3D layer or a row in the **Layer tree** to select it: the layer gets
   a bright white outline and depth/size label, its parent path and descendants
   stay bright while unrelated layers fade, the depth ruler marks its level,
   and its real cropped pixels are shown. The scrollable **Node details** card
   shows class, text, content description, resource id, bounds, depth, child
   count and flags, plus a **crop preview of that layer from the native
   snapshot**. Layers are colour-coded (layout, text/button, image, WebView,
   other). Capture starts with **no layer selected** and the full 3D stack
   visible; **left-click** a layer or tree row to focus it and fade all other
   layers. **Right-click** instead isolates the selected layer plus its
   descendants; use **Exit isolate** or click the same layer again to restore
   the full stack. The bottom-right counter shows the visible/total layer count
   and depth. The **Layer spacing** slider spans a wide 10–150-unit range and
   the slabs use thicker 5–7.4-unit geometry for easier reading.
6. The layer tree has a quick filter by class, text or resource id.
7. The **View path** breadcrumb above the node details shows the root-to-View
   chain; click any ancestor chip to jump to that layer. Selecting a layer
   ghosts all non-selected layers so the focused slab stands out in 3D.
8. On the physical phone screen `adb screencap` includes the navigation bar
   while the hierarchy stops above it; the snapshot is cropped to the hierarchy
   aspect (not stretched) so per-View textures stay pixel-aligned.

The primary source is the real Android `View` tree from `dumpsys activity top`:
it includes real ViewGroups, TextViews, ImageViews, WebViews, RecyclerViews and
custom Views, clipped to the visible window, with text/flags merged from
`uiautomator`. Jetpack Compose and fully custom-drawn surfaces appear as their
host View (for example `AndroidComposeView` / a custom View) rather than each
internal composable; the layer still shows the real rendered pixels. If the
View dump is unavailable the inspector falls back to the accessibility tree.
Rotation/zoom/layer-spacing preferences are kept while you stay on the page.
Devices where `uiautomator` is unavailable show a clear error with retry.

### Performance lab

Open **Performance** in the sidebar, choose an app package (datalist is filled
from the app catalog), and click **Start monitoring**:

1. Starting resolves the launcher activity and UID and resets that app's
   `gfxinfo` counters, so live counters start clean. The session chips show the
   launcher activity, UID and sample count.
2. Live metrics: **Display FPS** / **render FPS** (SurfaceFlinger presented
   frames vs `gfxinfo` app-rendered frames, with refresh rate), **jank rate**
   (janky frames in the same window), CPU (app and device total), memory PSS/RSS,
   **app power** (average mA/mW from `batterystats` deltas) and battery level /
   temperature / voltage. When a sampling window contains no new frames, the
   chart leaves a **gap** and labels the sample **idle** instead of drawing a
   misleading 0 FPS drop; cumulative gfxinfo counters remain available.
3. Charts show render FPS + display FPS, jank % versus CPU %, and power mW; the
   **Samples** table keeps the recent history with P50/P90/P99. Use the interval
   selector for 0.5 s, 1 s or 2 s polling. **Clear** resets samples/launch
   results (and the monitoring baseline if it is running); **Copy CSV** exports
   samples and launch history.
4. Stop monitoring before launch tests. **Cold launch test** force-stops the
   app and measures a cold `am start -W`; **Warm launch test** presses Home and
   launches again (WARM/HOT). Select 1/3/5 **Runs** to benchmark repeatedly; the
   cards show the median and min/max, while every result goes into the
   recent-launch table with TotalTime, WaitTime, LaunchState and Activity.
5. `batterystats` is only read every fifth sample, and its mAh estimates are
   coarse: run a longer test (one minute or more) before comparing power
   numbers. FPS/jank are meaningful only while the app is actually drawing.
   See `docs/PERFORMANCE_TESTING.md` for the industry-standard equivalents
   (Macrobenchmark, FrameTimeline, JankStats, Perfetto, batterystats) and a
   recommended test protocol; use Perfetto and an external power monitor for
   deep/absolute analysis.

### Layout persistence

Window position, size, minimized/maximized state, and stacking order are saved
per package when the desktop exits and restored on the next launch.

Default location:

```
$XDG_CONFIG_HOME/android-desktop/layout.json
# or, when XDG_CONFIG_HOME is unset:
~/.config/android-desktop/layout.json
```

The current implementation uses the same path on Linux, macOS, and Windows. On
Windows, set `HOME` (for example in Git Bash) or use `--layout` if persistence
does not work.

Reset the layout with **Settings → Workspace → Clear saved layout**, delete the
file, or start with `--no-layout` to leave it untouched. Layout files contain package names and geometry only — never screen
content.

### Text input and IME

Keystrokes are injected as Android key events. Latin text works for many apps,
but the phone's on-screen keyboard is not mirrored into the window. If an app
requires composition (CJK, emoji, autocorrect), focus the field and use the
phone, or switch to a hardware-keyboard-friendly IME. Full IME/clipboard
integration is on the roadmap.

---

## 6. Quick troubleshooting

| Symptom | First thing to try |
|---|---|
| `unauthorized` | Accept the USB debugging prompt; revoke and reconnect |
| `offline` or empty list | Replug the cable, `adb kill-server`, check USB mode/driver |
| `no online adb device` | `adb devices -l`; another ADB/emulator may hold the device |
| No display ID / timeout | Update platform-tools; try `--no-freeform`; check OEM freeform support |
| Black or frozen window | Use `--headless --screenshot` to test decode; DRM apps stay black by design |
| Apps open on the phone | OEM ignores `am start --display`; see the freeform section in [TROUBLESHOOTING.md](TROUBLESHOOTING.md) |
| Stutter / high CPU | Lower resolution, DPI, frame rate, or bitrate; close unused apps |
| No sound | Audio is disabled in current player builds; do not expect sound until the release notes say it is enabled |

Full procedures: [TROUBLESHOOTING.md](TROUBLESHOOTING.md). Device notes:
[COMPATIBILITY.md](COMPATIBILITY.md).

---

## 7. Uninstall and clean up

1. Close all player windows, then quit Android Desktop.
2. Confirm no sessions remain:

   ```bash
   adb reverse --list
   adb shell ps -A | grep -E 'app_process|scrcpy'
   ```

   `adb reverse --remove-all` removes leftover mappings. Kill a leftover server
   with `adb shell pkill -f com.genymobile.scrcpy.Server` if necessary.
3. Remove the pushed server jar:

   ```bash
   adb shell rm -f /data/local/tmp/scrcpy-server.jar
   ```

4. Remove the app and player binary:
   - Linux: delete the extracted AppImage or `sudo apt remove android-desktop`.
   - macOS: drag the app to Trash.
   - Windows: **Settings → Apps → Installed apps → Android Desktop → Uninstall**.
   - From source: delete the build tree and installed launcher/shortcut.
5. Remove local user data:

   ```bash
   rm -f ~/.config/android-desktop/layout.json
   rmdir ~/.config/android-desktop 2>/dev/null || true
   ```

   On Windows the path is `%XDG_CONFIG_HOME%\android-desktop` or
   `%HOME%\.config\android-desktop` for current builds.
6. Optional: undo developer settings written by the app:

   ```bash
   adb shell settings delete global enable_freeform_support
   adb shell settings delete global force_resizable_activities
   adb shell settings delete global enable_non_resizable_multi_window
   ```

   This is safe for most devices but can change multi-window behavior; only do
   it if you want the previous state restored.
7. On the phone, revoke this computer under **Developer options → Revoke USB
   debugging authorizations**, and turn off **USB debugging** if no longer
   needed.

Android Desktop does not install an APK, a device administrator, or a
background service on the phone. Uninstalling the host app leaves no daemon
running; the scrcpy server only lives as long as an active session.

---

## 8. Getting help

When reporting a problem, include:

- Host OS and version, Android Desktop version (`--version` when available;
  otherwise the commit hash).
- Phone model, Android version, OEM skin, and [COMPATIBILITY.md](COMPATIBILITY.md)
  status.
- `adb devices -l`, `adb version`, and the exact command.
- Player/Tauri logs with serial numbers redacted.
- Whether USB or wireless ADB was used, and whether audio/clipboard were
  involved.

Do not attach full screen recordings of personal apps, and do not paste ADB
authorization keys or `~/.android/adbkey`.
