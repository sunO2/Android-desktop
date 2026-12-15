# Android Desktop (PoC)

**No Shizuku. USB ADB + scrcpy + a Rust engine.**

This repository is the first, runnable slice of a cross-platform Android desktop:
take an Android app, put it on a virtual display, and stream it to a desktop
window. The long-term shell is Tauri + Rust; the hard part (ADB → scrcpy server →
virtual display → H.264) is implemented as a reusable engine and verified on a
real device.

---

## What works today

`crates/probe` runs the full chain on a real phone:

```
adb push scrcpy-server-v4.1.jar
adb reverse localabstract:scrcpy_<scid> tcp:<port>
adb shell CLASSPATH=... app_process ... Server 4.1 new_display=1280x800/240 ...
  → virtual display (id=3)
  → H.264 stream (config + keyframe + P-frames)
adb shell am start --display 3 --windowingMode 5 -n com.android.settings/.Settings
```

`crates/player` adds:

- H.264 Annex-B decoding via **OpenH264**
- RGBA frames in a **native SDL2 window** (no WebView video)
- mouse / keyboard / scroll → scrcpy control messages
- a headless decode mode for CI / remote machines
- **desktop canvas mode**: multiple apps in floating windows inside one
  window, plus a bottom dock (`--desktop --apps ...`)

Screenshots (Ubuntu 22.04 / Xvfb, Pixel 4 / Android 13):

![Android Desktop canvas](docs/screenshots/ubuntu-desktop-canvas-framed.png)

![Window resizing](docs/screenshots/ubuntu-window-resize.png)

![Tauri control panel](docs/screenshots/ubuntu-tauri-control-panel.png)

![Desktop launched from Tauri](docs/screenshots/ubuntu-tauri-desktop-canvas-framed.png)

![Dock launcher](docs/screenshots/ubuntu-dock-launcher.png)

Raw screenshots live in `docs/screenshots/`.

Verified on **Pixel 4 / Android 13**:

```
device: 99161FFAZ00AMH (Pixel 4)
virtual display id=7
display: Some(7), codec: h264, video: 1280x800
frame 1: 1280x800 (4096000 bytes) pts=1390478395386 key=true
frame 2: 1280x800 (4096000 bytes) pts=1390478495386 key=false
...
decoded 10 frame(s)
```

Notes:

- `wm set-display-windowing-mode` is **not available on Android 13**; the probe
  logs a warning and continues. Android 14+ uses it to force freeform on
  app-created virtual displays.
- `enable_freeform_support` / `force_resizable_activities` are persisted via
  `settings put global` (requires shell, i.e. ADB — no Shizuku).
- `am start --windowingMode 5` is accepted on Android 13; the app is launched on
  the virtual display.

---

## Repository layout

```
android-desktop/
├─ assets/
│  └─ scrcpy-server-v4.1.jar        # server pushed to /data/local/tmp
├─ crates/
│  ├─ scrcpy-engine/                # ADB wrapper + scrcpy protocol + session
│  │  ├─ src/adb.rs
│  │  ├─ src/protocol.rs
│  │  └─ src/session.rs
│  ├─ probe/                        # CLI proof-of-concept
│  │  └─ src/main.rs
│  └─ player/                       # native video window + input + compositor
│     ├─ src/decoder.rs             # OpenH264 → RGBA
│     ├─ src/input.rs               # scrcpy control messages
│     ├─ src/keys.rs                # SDL → Android keycodes
│     ├─ src/text.rs                # fontdue → SDL textures
│     ├─ src/desktop.rs             # single-window compositor + dock
│     └─ src/main.rs                # CLI + SDL2 window + event loop
├─ app/                             # Tauri 2 desktop shell (control plane)
│  ├─ src/                          # vanilla TS UI
│  └─ src-tauri/                    # Rust commands: devices, packages, windows
├─ docs/screenshots/                # Ubuntu/Xvfb screenshots
└─ Cargo.toml                       # workspace: engine + probe + player
```

The Tauri app is intentionally **not** part of the Cargo workspace: on Linux it
needs `webkit2gtk-4.1` / `librsvg2-dev`, which are OS packages, not Rust crates.
The engine and probe build without them.

---

## Run the probe

Prerequisites:

- Rust 1.75+
- `adb` in `PATH`
- An Android device with USB debugging enabled and authorized
- `scrcpy-server-v4.1.jar` in `assets/` (already included)

```bash
cd android-desktop

cargo test

cargo run -p probe -- \
  --serial <device-serial> \
  --package com.android.settings \
  --frames 5
```

If `--serial` is omitted, the first online device is used.

Useful flags:

```bash
cargo run -p probe -- --package com.android.chrome --width 1920 --height 1080 --dpi 240
cargo run -p probe -- --no-freeform          # don't touch global developer settings
cargo run -p probe -- --flex                 # resize the virtual display with the client
```

---

## Run the native video window

```bash
# Headless: decode frames, no window (works over SSH / CI)
cargo run -p player -- --serial <serial> --headless --frames 10

# Native SDL2 window
cargo run -p player -- --serial <serial> --package com.android.settings
```

Inside the player window:

- mouse move / left / right / middle → touch events
- wheel → scroll
- keyboard → Android keycodes
- resize the window; the video keeps its aspect ratio
- close the window to stop the session

The player uses **bundled SDL2** (`sdl2` crate feature `bundled`) so it does not
depend on the host SDL version. The first build compiles SDL from source.

Headless smoke test without a display:

```bash
SDL_VIDEODRIVER=dummy cargo run -p player -- --serial <serial> --frames 10
```

Input serialization is unit-tested:

```bash
cargo test -p player
```

Input smoke test against a real device:

```bash
# KEYCODE_BACK (4) should leave Settings
./target/debug/player --serial <serial> --key 4 --hold-seconds 5

# Tap at display coordinates (1280x800)
./target/debug/player --serial <serial> --tap 640,400 --hold-seconds 5
```

---

## Run the desktop canvas

One native window, multiple Android app windows, and a bottom dock:

```bash
cargo run -p player -- --desktop \
  --serial <serial> \
  --apps com.android.settings,com.google.android.deskclock,com.google.android.contacts \
  --desktop-width 1440 --desktop-height 900 \
  --app-width 1024 --app-height 700
```

Window interactions:

- drag the title bar to move
- **drag any border or corner to resize** (8-direction, like a desktop app)
- double-click the title bar to maximize / restore
- drag to the left/right edge to snap to half, top edge to maximize
- click a window to raise/focus it
- red/yellow/green window controls: close / minimize / maximize
- click a dock icon to focus/restore (or minimize the active app)
- `Ctrl+Tab` cycles focus
- click the **+** in the dock to open the app launcher (type to filter, Enter/click to open)
- window positions/sizes are saved per package to
  `~/.config/android-desktop/layout.json` and restored next time
- mouse/keyboard events are routed to the focused app

Each app gets its own Android virtual display and scrcpy session; the player
compositor decodes each stream to an SDL texture and draws it into the frame.

Layout is saved per package on exit and restored on the next launch
(`~/.config/android-desktop/layout.json`). Use `--no-layout` to disable it or
`--layout <path>` to choose a file.

## Run the Tauri shell

Linux prerequisites (Debian/Ubuntu):

```bash
sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev \
  libayatana-appindicator3-dev patchelf \
  autoconf automake libtool
```

Then:

```bash
cd app
npm install
npm run tauri dev
```

> A plain `cargo build` debug binary uses `devUrl` and expects the Vite dev
> server; use `npm run tauri dev` for development. For a self-contained build:
>
> ```bash
> npm run tauri build -- --no-bundle
> ./src-tauri/target/release/android-desktop
> ```
>
> The release build embeds `frontendDist`; Vite uses relative asset paths
> (`base: "./"`) so it loads through Tauri's asset protocol.

The current UI can:

1. list ADB devices,
2. pick a package,
3. create a virtual display and read a few H.264 packets,
4. **Open native window** — spawns the `player` binary as a separate OS
   window and tracks it in the session list (Focus/Close),
5. **Open desktop** — spawns `player --desktop` with the comma-separated app
   list: one SDL window with floating app windows and a bottom dock,
6. print the session log.

Build the player first so the Tauri command can find it:

```bash
cd android-desktop
cargo build -p player
cd app
npm run tauri dev
```

The command looks for `ANDROID_DESKTOP_PLAYER`, then
`android-desktop/target/debug/player`, then `player` in `PATH`. A production
build should bundle it as a Tauri sidecar.

Snap/maximize, the dock launcher, layout persistence, audio, clipboard sync and
release packaging are implemented; see the [user guide](docs/USER_GUIDE.md).

macOS: no extra packages; install Xcode command line tools. Windows: WebView2 +
MSVC build tools; `adb` sidecar is the reliable USB path.

---

## Architecture

```
Tauri UI (WebView)
   │ commands/events
   ▼
Rust DesktopEngine
   ├─ Adb            (adb CLI in v1; adb_client later)
   ├─ ScrcpySession  (push, reverse, start, sockets)
   ├─ VideoPipeline  (H.264 → OpenH264 → RGBA → SDL2)
   ├─ InputMapper    (mouse/keyboard → scrcpy control messages)
   └─ WindowManager  (one native window per app)       ← next
   │
   ▼
adb (USB/Wi-Fi) ──► scrcpy-server.jar (shell uid 2000)
                     ├─ VirtualDisplay
                     ├─ MediaCodec
                     ├─ InputManager.injectInputEvent
                     └─ AudioRecord
```

Why no Shizuku:

- The PC already has ADB. `adb shell` gives shell uid 2000 the same privileges
  Shizuku would proxy.
- scrcpy-server is already an `app_process` daemon running as shell.
- No Android APK is required for the PC-hosted form.
- If you later want on-device mode, add a `ShizukuBridge` / `LocalAdbBridge`
  behind the same `PrivilegedBridge` interface. Shizuku is Apache-2.0, but its
  name/package/icon are restricted and it still needs ADB/root to start.

---

## Next milestones

1. ✅ **Video window**: H.264 → OpenH264 → RGBA → SDL2.
2. ✅ **Input**: mouse/keyboard/scroll → scrcpy control messages.
3. ✅ **Desktop canvas**: multiple apps in floating windows + bottom dock.
4. ✅ **One window per app** (native OS windows): Tauri session manager.
5. ✅ **Dock launcher + layout persistence**: `+` launcher, per-package geometry.
6. ✅ **Audio/clipboard**: Opus audio through SDL2, two-way clipboard sync
   (files/file-drop are still pending).
7. ✅ **Live window resizing**: resizing an app window resizes the Android
   virtual display, so apps reflow instead of only scaling.
8. ✅ **App catalog metadata**: launchable apps show icon, name, version and
   package name, read on-device through a tiny shell-uid helper dex.
9. ✅ **Developer toolbox**: device information, wireless ADB pairing,
   package-filtered logcat, app inspect/force-stop/clear-data, APK pull/install,
   and host-side screenshots.
10. ✅ **Polished dock + App Library**: real app icons and localized names,
    hover magnification/tooltips, running/minimized indicators, searchable
    launcher with All/User/System filters, keyboard shortcuts (`Ctrl+Space`).
11. ✅ **UI 3D inspector (Three.js WebGL + real Android View tree)**: modelling-
    style real-3D exploded view of the active window. Parses the real Android
    `View` hierarchy from `dumpsys activity top` (classes, nesting, visibility,
    bounds) and merges text/flags from `uiautomator`, falling back to the
    accessibility tree when needed. **Every View layer is textured with its
    actual rendered pixels cropped from the native player snapshot**, leaf
    views are opaque and containers are ghosted. The default view keeps every
    layer visible; left-clicking a layer ghosts **all** non-selected layers,
    while right-clicking isolates just that layer's subtree. A bottom-right
    layer counter shows total/visible layers and depth, and a toolbar button
    restores the full stack. Adds a floor grid and glow, a D0…Dn depth ruler, a
    highlighted root-to-selection path line, orbit/pan/zoom, depth-aware picking
    and CSS-3D automatic fallback. Layer Z spacing ranges from 10 to 150 units
    with thicker 5–7.4-unit slabs.
12. ✅ **Performance lab**: cold/warm launch timing from `am start -W` (selectable
    1/3/5 runs with median/min/max), render FPS and jank from `dumpsys gfxinfo`
    counter deltas plus **real presented Display FPS from SurfaceFlinger**, app
    CPU and PSS/RSS memory, battery level/temperature/voltage, per-UID
    batterystats power estimates, live SVG charts, sample table and CSV export.
    See [docs/PERFORMANCE_TESTING.md](docs/PERFORMANCE_TESTING.md) for the
    methodology and accuracy limits.
7. **Desktop canvas polish**: per-window thumbnails, multiple desktops.
8. **Optional Android shell**: external-display Launcher/Taskbar for form A
   (needs a Kotlin/Compose app, not Tauri).

---

## Security / licensing

- ADB is root-equivalent on debug builds. Keep the app local (USB or
  localhost), verify the server jar hash, and clean up `adb reverse` on exit.
- scrcpy is **Apache-2.0**; keep its LICENSE/NOTICE when distributing the
  server jar.
- Tauri is MIT/Apache-2.0.
- FFmpeg must be built **LGPL** (do not enable `--enable-gpl`) if you link it
  into a closed-source product.
- Do not copy GPL-3 code from Dextop/MagicDesk/xdesk/Termux:X11/YoukiDEX.

---

## References

- scrcpy developer docs: <https://github.com/Genymobile/scrcpy/blob/master/doc/develop.md>
- scrcpy virtual display: <https://github.com/Genymobile/scrcpy/blob/v4.1/doc/virtual-display.md>
- adb_client (MIT): <https://github.com/cocool97/adb_client>
- Tauri 2: <https://v2.tauri.app/>
- Design notes: `../ANDROID_DESKTOP_TAURI_ADB_DESIGN.md`
- Research: `../ANDROID_DESKTOP_RESEARCH.md`
