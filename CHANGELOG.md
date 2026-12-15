# Changelog

All notable changes to Android Desktop. This project follows
[Semantic Versioning](https://semver.org/); pre-1.0 releases may change behavior
with a minor bump.

## 0.1.0 — unreleased developer preview

First end-to-end, no-Shizuku build: USB ADB → scrcpy 4.1 server → H.264 →
native player, driven from a Tauri control panel.

### Added

- **Desktop canvas**: multiple Android apps in floating, staggered windows with
  a shared wallpaper, top status bar, bottom dock, and a package launcher.
- **Window management**: drag, 8-direction resize, maximize/restore,
  double-click title bar, edge snapping, minimize/close, focus cycling, and
  per-package layout persistence in `layout.json`.
- **Single-window mode** for one app in its own native OS window.
- **Opus audio** decoded with libopus (statically linked on Linux; pure-Rust
  fallback elsewhere) and played through SDL2, with a jitter buffer and one
  audio owner per desktop canvas.
- **Two-way clipboard sync** over the scrcpy control socket, with one
  message-atomic writer shared by input and clipboard.
- **Tauri control panel**: device and package discovery, app selection,
  desktop/window launch, live session list, focus/close, bilingual UI (English
  and Chinese), and persisted display/streaming settings.
- **Packaging**: Linux `.deb` and `.AppImage` bundles with the player sidecar
  and scrcpy server jar embedded; helper script to stage the sidecar.
- **Docs**: user guide, build guide, architecture, compatibility matrix,
  privacy policy, security policy, troubleshooting, release checklist, and
  third-party notices.

### Security

- scrcpy server jar SHA-256 pinned in `scrcpy-engine` and verified before
  `adb push`, with a post-push device-side comparison; tampered jars are
  rejected.
- `adb` path from settings/IPC is allowlisted to `adb`/`adb.exe` and
  re-validated in the player.
- Strict CSP, no remote navigation, `window.open` denied, and an empty Tauri
  capability set (the UI only invokes app-defined commands).
- Local panic log with a backtrace for GUI launches; no telemetry and no
  network access beyond ADB.

- **Dynamic window resizing**: desktop-canvas windows and single-window mode
  resize the Android virtual display (`TYPE_RESIZE_DISPLAY` on a flex display),
  so apps reflow to the window size; the player handles mid-stream capture
  session resets and recreates textures on resolution changes.
- **App catalog metadata**: launchable apps now show icon, label, version name
  and version code, read on-device by a bundled shell-uid helper dex
  (`assets/android-desktop-helper.dex`), with a `pm list packages` fallback.
- Stream settings (`max_fps`, `video_bit_rate`) are now actually passed to the
  scrcpy server; they were previously accepted but ignored.
- `ANDROID_DESKTOP_SCRCPY_LOG=verbose` enables verbose scrcpy server logs.

- **Developer toolbox** page: live device information, wireless ADB connect and
  Android 11+ pairing, package-filtered logcat with auto refresh/copy/clear,
  package inspection, force-stop, clear-data (confirmed), APK pull/install and
  host-side device screenshots.
- **Performance lab**: new **Performance** page for an app package with:
  cold launch (`force-stop` + `am start -W`) and warm/hot launch (`Home` +
  `am start -W`) timings; live FPS and jank rate from `dumpsys gfxinfo` counter
  deltas plus cumulative P50/P90/P95/P99, missed-vsync and slow-frame counters;
  app CPU % / device CPU %, PSS/RSS memory; battery level, temperature, voltage
  and status; per-UID `batterystats --charged` power with average mA/mW from
  sample deltas; SVG charts and a recent-sample table. Adds **real presented
  FPS** by resolving the app's SurfaceFlinger buffer layer and parsing its
  latency ring buffer (shown alongside render FPS and refresh rate), selectable
  1/3/5-run launch benchmarks with median/min/max, and **Copy CSV** export of
  all samples plus launch history. Empty sampling windows are plotted as
  **gaps + idle** rather than 0 FPS, so static screens do not fabricate frame
  drops; cumulative gfxinfo percentiles remain visible. gfxinfo is reset when
  monitoring starts; power is read every fifth sample; all package names/surface
  layer names are validated in the Rust engine. See
  `docs/PERFORMANCE_TESTING.md`.
- `ANDROID_DESKTOP_SCRCPY_LOG=verbose` is documented for scrcpy diagnostics.

- **Desktop launcher and dock refresh**: the App Library is now a macOS
  Launchpad-style full-screen icon grid (paginated, page dots, two-line
  labels, running dots, search pill, All/User/System filter pills), and the
  dock shows real app icons and localized names loaded from the on-device
  helper dex. New shortcuts: `Ctrl+Space` opens the launcher, `Tab` cycles
  filters, arrows/PageUp/PageDown/Home/End navigate the grid; minimized apps
  keep a dimmed dock indicator.

- **UI 3D hierarchy inspector (Three.js WebGL + real Android View tree)**: new
  **UI 3D** page parses the active window's actual Android `View` hierarchy
  from `dumpsys activity top` (real View classes, nesting, visibility flags and
  parent-relative bounds, clipped to the visible window) and merges
  text/content-description/input flags from `uiautomator`; if the View dump is
  unavailable it falls back to the accessibility tree. Every View layer is
  textured with its **real rendered pixels** cropped from the native snapshot
  (player loopback RPC for virtual-display apps, `adb screencap` fallback for
  the physical screen): leaves are opaque, containers are ghosted, selected
  containers show full content. The Three.js/WebGL viewport adds lit slabs with
  topology edges, a floor grid and soft glow, a D0…Dn depth ruler, a
  highlighted root-to-selection path line, `OrbitControls` rotate/right-drag
  pan/zoom, smooth layer-spacing transitions, depth-aware smallest-layer
  picking, white selection outline with depth/size label, a left-click focus
  mode that ghosts every non-selected layer, a right-click subtree isolation
  mode that shows only the selected layer and its descendants, a bottom-right
  layer-count/depth badge and a **Show all layers** / **Exit isolate** toolbar
  action. Clicking the selected layer again also restores all layers. Adds a
  clickable root-to-View path breadcrumb in the details card, a much larger
  10–150-unit layer-spacing range, thicker 5–7.4-unit slabs, and
  physical-screenshot aspect cropping
  (navigation-bar area removed instead of stretching View textures), and a
  native-content toggle. WebGL failure automatically falls back to the CSS-3D
  renderer (badge **CSS 3D fallback**; WebGL shows **WebGL 3D**).

### Fixed

- macOS builds now pin the sidecar deployment target (`MACOSX_DEPLOYMENT_TARGET`,
  default `12.0` in `scripts/build-sidecar.sh`) and set
  `bundle.macOS.minimumSystemVersion` to `12.0`, preventing CMake-built SDL2
  objects from targeting the host version (for example 13.6) while Rust links
  for an older target (for example 10.12).
- Player rendering now maps renderer output through SDL's logical window size
  when the drawable is larger than the window (Retina/high-DPI macOS). Both
  single-window video and the desktop canvas use window point coordinates for
  layout, copy destinations and mouse input, so the picture is no longer
  shifted toward the lower-right on Retina displays.
- macOS/Windows builds no longer pull the Linux-only `audiopus` FFI dependency;
  those platforms use the pure-Rust Opus fallback, so a Mac build does not need
  autotools or a system libopus.
- Accepted ADB-forwarded sockets are now explicitly switched to blocking mode
  before setting their read timeout. On macOS an accepted socket could inherit
  the listener's non-blocking flag, causing the first read to fail immediately
  with `Resource temporarily unavailable` / `EAGAIN` (os error 35). Session
  metadata/codec reads also use the shorter connect timeout, then restore the
  long streaming timeout.
- Player startup now uses a short **5 s audio handshake timeout** before the
  first window is created. If the device/host audio path never delivers the
  codec header, the session falls back to video-only instead of blocking for
  the 300 s video read timeout. This is separate from the Android 17 UID fix
  and primarily removes the macOS/desktop "window never appears while waiting
  for audio" failure.
- Performance UID resolution now accepts the Android 17 `appId=` package
  dump field (preferring it over a separate `userId=`), and first uses the
  current user's exact `cmd package list packages -U` entry. This fixes
  "could not resolve UID" failures when starting performance monitoring on
  Android 17.
- macOS Finder launches now discover `adb` under `ANDROID_SDK_ROOT`,
  `ANDROID_HOME`, `~/Library/Android/sdk/platform-tools`, `/opt/homebrew/bin`
  and `/usr/local/bin` when the shell PATH is not inherited.
- Video frames are now uploaded as RGBA textures with the matching pitch.
  Earlier builds interpreted RGBA data as RGB24, which produced colour noise on
  real devices.
- Devices without an audio HAL (redroid, many emulators) no longer close the
  player: the session is retried once without audio and video/input continue.

### Known limitations

- Installers are unsigned; Windows/macOS signing and notarization are pending.
- AAC/FLAC audio streams are not decoded yet; scrcpy's default Opus works.
- File drag-and-drop and image clipboard sync are not implemented.
- Focus on existing player windows uses `wmctrl`/`xdotool` on Linux.
- The bundle identifier is still a placeholder and must change before release.
