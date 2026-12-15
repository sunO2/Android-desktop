# Architecture

Android Desktop is a host-side Android desktop environment. It creates Android
virtual displays through the scrcpy server, decodes each display's H.264 stream
natively, and composites the result into desktop windows. No Android application
or root daemon runs on the phone.

This document describes the **current** 0.1.x implementation, including known
gaps, so that design, security, and release decisions are based on the real
system rather than the target architecture.

---

## 1. Component map

```
┌────────────────────────────────────────────────────────────────────┐
│ Tauri control plane (app/src-tauri, separate Cargo workspace)       │
│  list_devices · list_packages · run_probe · launch_player           │
│  launch_desktop · list_players · close_player · focus_player        │
│  PlayerManager: Mutex<Vec<PlayerProcess>>                           │
└───────────────┬────────────────────────────────────────────────────┘
                │ spawn (Command)
                ▼
┌────────────────────────────────────────────────────────────────────┐
│ Native player process (crates/player)                               │
│  main.rs        CLI, single-window event loop                       │
│  desktop.rs     virtual desktop compositor, windows, dock, launcher │
│  decoder.rs     OpenH264 → RGB24 frames                             │
│  audio.rs       Opus (libopus) / raw → PCM → SDL audio, jitter buffer │
│  clipboard.rs   host↔device clipboard bridge (desktop sessions)     │
│  input.rs       SDL events → scrcpy control messages (incl. resize) │
│  keys.rs        SDL key → Android keycode/meta                      │
│  text.rs        fontdue → SDL textures                              │
│  layout.rs      per-package geometry persistence                   │
└───────────────┬────────────────────────────────────────────────────┘
                │ uses
                ▼
┌────────────────────────────────────────────────────────────────────┐
│ scrcpy-engine (crates/scrcpy-engine)                                │
│  adb.rs         adb CLI wrapper, device/package/display commands    │
│  protocol.rs    scrcpy handshake and video packet framing           │
│  audio.rs       scrcpy audio header/packet framing                  │
│  integrity.rs   pinned SHA-256 of the server jar, pre-push check    │
│  session.rs     verify → push → reverse → app_process → cleanup     │
│  error.rs       typed errors                                        │
└───────────────┬────────────────────────────────────────────────────┘
                │ adb (separate OS process)
                ▼
        USB / Wi-Fi ADB daemon
                │
                ▼
┌────────────────────────────────────────────────────────────────────┐
│ Phone: scrcpy-server-v4.1.jar via app_process (shell uid 2000)      │
│  VirtualDisplay → MediaCodec (H.264) → reverse TCP socket           │
│  InputManager.injectInputEvent ← control socket                     │
│  (Opus audio is consumed by the player; AAC/FLAC are rejected)      │
└────────────────────────────────────────────────────────────────────┘
```

### Why two binaries?

The Tauri shell owns product UI, device/package discovery, and session
lifecycle. The player is a plain Rust + SDL2 binary because native video
rendering into one window per app (or one composited desktop) is substantially
simpler and cheaper than embedding multiple WebView video surfaces.

The player can be used standalone; the Tauri app is a control plane and process
supervisor, not a rendering layer. This boundary also keeps the heavy SDL /
OpenH264 build out of the Tauri shell, so the engine and probe build on machines
without WebKitGTK.

---

## 2. Control plane (Tauri)

Entry point: `app/src-tauri/src/lib.rs`.

| Command | Behavior |
|---|---|
| `list_devices` | Runs `adb devices -l`, returns serial, state, model |
| `list_packages` | Runs `pm list packages` (optionally third-party only) |
| `run_probe` | Starts a session, reads N video packets, stops; proof-of-concept |
| `launch_player` | Spawns `player` for one package, with geometry and optional `adb` path |
| `launch_desktop` | Spawns `player --desktop` with a comma-separated package list |
| `list_players` | Reaps exited children, returns live sessions |
| `close_player` | Kills and waits for the child |
| `focus_player` | Raises the window via `wmctrl`/`xdotool` (Linux), `osascript` (macOS) |

`PlayerManager` stores `PlayerInfo` plus the `Child` handle. Tauri is not the
parent of the desktop process in a structured-concurrency sense: it starts an
external process and polls it. If Tauri exits, children are not guaranteed to
be reaped by the OS on all platforms; the player's own cleanup runs when it
exits, but orphaned processes must be handled by the user or by a future job
object/process group implementation.

The Tauri UI is vanilla TypeScript (`app/src/main.ts`) and uses only
`@tauri-apps/api`. It does not load remote content. The capability file grants
`core:default` to the main window only.

Known gaps in the control plane:

- No automatic reconnect or device health monitor.
- No cross-platform focus on Windows.
- No signed updater or diagnostic bundle.
- The bundle identifier is a placeholder (`com.example.androiddesktop`) and must
  change before release.
- Installers are unsigned (Linux has no GPG signature yet; Windows/macOS
  signing and notarization are pending).

Security invariants already enforced: strict CSP, empty Tauri capability set,
local-only navigation, allowlisted `adb` path, pinned SHA-256 checks of both the
scrcpy server jar and the app-metadata helper dex before they are pushed.

## App metadata helper

`helper/src/com/androiddesktop/helper/Apps.java` compiles to a ~7 KB dex that is
pushed to `/data/local/tmp/android-desktop-helper.dex` and executed with
`app_process` as the ADB shell user (the same mechanism as the scrcpy server).
It opens a shell-scoped `PackageManager` context, lists launchable apps, reads
label/version and renders each icon to a 128×128 PNG data URL, then prints a
JSON array. Tauri (`list_apps`) verifies the dex hash, parses the JSON and
falls back to `pm list packages` if the helper is unavailable.

## Developer toolbox

The Tauri control plane exposes a fixed set of typed developer commands (no
arbitrary shell): `device_info`, `read_logcat` / `clear_logcat`,
`adb_wireless_pair` / `adb_wireless_connect` / `adb_disconnect`,
`app_package_info`, `force_stop_app`, `clear_app_data`, `pull_apk`,
`install_apk` and `capture_screenshot`. Package names, wireless `host:port`
addresses and pairing codes are validated in `scrcpy-engine` before use; file
paths are only passed as separate `adb` arguments. Screenshots and pulled APKs
are written to the user's Pictures/Downloads directories.

## UI 3D inspector and native snapshots

The **UI 3D** page combines three data sources:

- `dump_view_hierarchy` runs `dumpsys activity top` on the device and returns
  the active activity's real Android `View` hierarchy (`View Hierarchy:`).
  The frontend parser extracts the resumed/focused activity whose window bounds
  match the current capture, parses each View's class, resource id, visibility
  flags and parent-relative bounds, converts them to window coordinates, clips
  each View to its ancestor clip rect (dropping off-screen RecyclerView rows),
  and keeps real View depth.
- `dump_ui_hierarchy` runs `uiautomator dump` (following the active window,
  including apps on our virtual display) and returns the accessibility XML.
  The frontend parses it and merges text, content descriptions and input flags
  onto matching real Views by resource id + bounds, class + bounds, or unique
  bounds. This is also the sole tree when the View dump is unavailable, and
  the toolbar summary shows whether the source is **Android View tree** or
  **Accessibility tree**.
- `capture_ui_snapshot` supplies the native rendered pixels. Each player
  process is launched with a loopback-only `--rpc-port` (Tauri picks a free
  port and tracks it in `PlayerProcess`). On `snapshot <package>` the player
  reads back the app's video region from its SDL render target before the
  buffer swap, encodes PNG and replies with a length-prefixed payload. Tauri
  tries the matching player(s) first and falls back to `adb screencap` for the
  physical display. The frontend accepts the image only when its aspect ratio
  matches the hierarchy root bounds, then uses it as the base plane and as a
  per-View UV crop texture (every View layer shows its actual rendered pixels;
  leaf views opaque, containers ghosted) plus the sidebar preview. The RPC
  listener binds `127.0.0.1` only and validates package names.

The 3D viewport (`app/src/inspector3d.ts`) is rendered with Three.js/WebGL and
has two tiers:

- **Primary (WebGL)**: `WebGLRenderer` + `PerspectiveCamera` +
  `OrbitControls` (rotate, right-drag pan, zoom), `MeshStandardMaterial` slabs
  with thickness by node kind, `EdgesGeometry` outlines, hemisphere/key/rim
  lights, an XZ floor grid with a soft additive glow, a D0…Dn depth ruler on
  the stack edge, a highlighted root-to-selected path line, and `CSS2DRenderer`
  for crisp selected-layer and depth labels. Depth is mapped to Z from the real
  View-hierarchy depth, so parents and children separate along the stack. A
  single snapshot texture is reused by the base plane and by UV-cropped meshes
  for **all** Views (leaf views opaque, containers ghosted, selected containers
  fully textured). Picking uses `Raycaster` and prefers the smallest (deepest)
  hit because transparent container slabs cover their children; selection
  highlights ancestors and descendants while unrelated layers fade, and the
  depth ruler marks the selected depth. Rendering is on-demand (dirty flag),
  and the camera pose is preserved across same-hierarchy re-renders (for
  example when the native snapshot arrives).
- **Fallback (CSS 3D)**: when WebGL context creation fails or throws, the same
  DOM plane stack with CSS `perspective`/`translateZ` transforms is used, with
  the same pointer rotate/zoom/reset and selection behavior. The viewport
  badge shows which renderer is active (`WebGL 3D` or `CSS 3D fallback`).

## Performance lab

The **Performance** page is backed by `crates/scrcpy-engine/src/perf.rs` and
three Tauri commands:

- `perf_prepare` validates the package, resolves its launcher component with
  `cmd package resolve-activity --brief`, resolves the current user's exact
  `package:<pkg> uid:<n>` entry with `cmd package list packages -U --user
  current`, and falls back to `dumpsys package` (`userId=` on older releases,
  `appId=` on Android 17+). It then optionally resets `dumpsys gfxinfo <pkg>`
  so live counters start at zero.
- `perf_sample` runs one combined ADB shell command that dumps gfxinfo, battery,
  cpuinfo and meminfo (plus `batterystats --charged` every fifth sample and
  `SurfaceFlinger --latency <layer>`) between unique markers. The frontend
  computes render FPS and windowed jank from the delta of `Total frames
  rendered` / `Janky frames`, while P50/P90/P95/P99 and miss counters are
  cumulative since the reset. The SurfaceFlinger latency ring buffer is reduced
  to a presented-frame count/rate over the last second, with the compositor
  refresh period; if the app layer was not present at prepare time, later
  samples retry layer resolution. Power deltas use the finer-grained foreground
  UID mAh when available, falling back to the integer UID total; average mA/mW
  is `delta_mAh / elapsed_hours` multiplied by battery voltage.
- `perf_launch` resolves and validates the launcher component, optionally runs
  `am force-stop <pkg>` (cold) or `input keyevent KEYCODE_HOME` (warm/hot),
  then executes `am start -W -n <component>` and parses Status, LaunchState,
  Activity, TotalTime and WaitTime.

All shell commands are fixed and parameterized only with package names / UIDs
that are validated first; the performance page never exposes arbitrary shell.
Charts are rendered as local SVG in the WebView, samples and launch history can
be copied as CSV, and no performance data leaves the host. The methodology and
accuracy limits are documented in `docs/PERFORMANCE_TESTING.md`.

## Dynamic display resizing

Sessions that create a virtual display pass `flex_display=true` to the scrcpy
4.1 server. Resizing an app window sends `TYPE_RESIZE_DISPLAY` (control message
21: width/height as big-endian u16) through the same message-atomic control
writer as input. The server resizes the VirtualDisplay and starts a new capture
session on the video socket; `ScrcpySession::read_packet` absorbs the mid-stream
session packet (bit 63) and updates `video_session`, and the player recreates
its RGBA texture when frame dimensions change.

---

## 3. Session lifecycle

`ScrcpySession::start` is the core of the transport:

1. **Validate** the server jar path exists.
2. **Push** the jar to `/data/local/tmp/scrcpy-server.jar` (`adb push`).
3. **Allocate** a random SCID and a local ephemeral port:
   - `TcpListener::bind(("127.0.0.1", 0))`
   - remote abstract socket `localabstract:scrcpy_<scid:08x>`
4. **Reverse** the device socket to the host:
   `adb reverse localabstract:scrcpy_<scid> tcp:<port>`.
   The listener must exist before the server starts.
5. **Spawn** `adb shell` running:
   ```
   CLASSPATH=/data/local/tmp/scrcpy-server.jar \
   app_process / com.genymobile.scrcpy.Server 4.1 \
     scid=<scid> log_level=info audio=<bool> control=<bool> \
     new_display=1280x800/240 vd_system_decorations=false
   ```
6. **Accept** the video socket, then audio/control sockets in scrcpy's expected
   order if enabled.
7. **Handshake:** read the optional 64-byte device name, the codec ID, and the
   video session header (width, height).
8. **Parse the display ID** from scrcpy's stdout/stderr (`(id=N)`); this is a
   text side channel, not a protocol field. If it cannot be parsed, the session
   still carries video but cannot launch an app on that display.
9. **Prepare windowing** (virtual display only):
   - persist `enable_freeform_support`, `force_resizable_activities`,
     `enable_non_resizable_multi_window` via `settings put global`;
   - call `wm set-display-windowing-mode -d <id> 5` on Android 14+ (ignore
     failure);
   - launch the package with `am start --display <id> --windowingMode 5`, or
     send `START_APP` on the control socket when requested.
10. Return a live `ScrcpySession` owning the sockets, child process, ADB handle,
    and reverse mapping.

Cleanup is RAII-based. `ChildGuard` rolls back a partially started session;
`Drop for ScrcpySession` shuts down sockets, kills/waits the server, and removes
the reverse mapping. `stop()` is idempotent. A crash or `SIGKILL` of the host
process can leave the device-side server and reverse mapping behind; the next
run or the user must clean them up.

### Display launch path

```
player --package com.example
        │
        ├─ ScrcpySession::start ──► new virtual display (id=7)
        │
        ├─ START_APP control msg (preferred in player)
        │   or adb shell am start --display 7 --windowingMode 5 -n pkg/.Activity
        │
        └─ read_packet loop ──► H264Decoder ──► SDL texture
```

The probe and Tauri `run_probe` use `am start`; the interactive player defaults
to scrcpy's `START_APP` control message for the single-window path. Desktop
mode starts each app through its own session and launch strategy (`desktop.rs`).

---

## 4. Player and compositor

### Single-window mode (`crates/player/src/main.rs`)

- A dedicated **video thread** reads packets, decodes with OpenH264, and sends
  RGB24/RGBA frames through an `mpsc` channel.
- The **main thread** owns SDL: window, renderer, texture, event pump, and input
  serialization.
- A cloned control socket is drained on a background thread so the server never
  blocks on clipboard/device messages. Clipboard sync is in development and is
  not enabled by the current player; messages are drained, not applied.
- SDL events are mapped to Android coordinates, then encoded as scrcpy touch,
  scroll, key, and text messages. `input.rs` contains the control-message
  writer; `keys.rs` maps SDL keycodes and modifiers.
- The renderer requests accelerated + vsync, then falls back to software for
  Xvfb/remote sessions.
- Closing the window shuts down the video socket to unblock the video thread,
  joins it, and lets `Drop` clean up the session.

### Desktop canvas (`crates/player/src/desktop.rs`)

- One SDL window, one compositor, N app windows.
- Each app window owns an independent virtual display and `ScrcpySession`.
- Each session has its own decoder and latest-frame texture; the compositor
  draws visible windows in z-order, plus the dock and launcher.
- Window state lives in a per-app structure: package, geometry, minimized,
  maximized, z-order, frame, texture.
- Input is routed to the focused app after hit-testing the compositor's window
  rectangles; title-bar/border hit zones implement drag, 8-direction resize,
  snap, maximize, minimize, close, and focus cycling.
- Geometry is persisted per package through `layout.rs` when the canvas exits.
  The path is `$XDG_CONFIG_HOME/android-desktop/layout.json` or
  `~/.config/android-desktop/layout.json`.
- Dock icons are derived from the package list; the launcher filters package
  names and starts a new session on selection.

Cost model: every app is a separate encoder + network stream + decoder +
texture. Decode and compositing happen on the host CPU/GPU; the phone encodes N
streams. This is why 3–5 apps is a realistic target and 20 apps is not.

### Threading and backpressure

- Video threads block on socket reads with a long read timeout (300 s for the
  interactive player). A dead stream ends when the socket closes or an error is
  returned.
- Frames are sent through an unbounded `mpsc` channel. A slow renderer can grow
  memory; future work should bound the queue and drop stale P-frames.
- SDL must be initialized and pumped on the main thread on macOS, which the
  current single-window and desktop loops respect.
- Tauri commands run on Tauri's async runtime but spawn OS processes; blocking
  ADB calls in `list_devices`/`list_packages` are synchronous and should move to
  `spawn_blocking` before large package lists become a UX problem.

---

## 5. ADB and privilege model

The design intentionally uses the **official `adb` binary** instead of a pure
Rust USB stack. This delegates USB authorization, Windows drivers, and the ADB
server lifecycle to the Android SDK tooling.

Privilege facts:

- `adb shell` runs as the **shell user (uid 2000)**, not root on production
  builds. It can start `app_process`, create virtual displays, inject input, and
  change many global settings.
- `adb` is nevertheless **root-equivalent for the user's data** on a debug-enabled
  device. A host with authorized ADB can install apps, read app data via
  backups/debuggable apps, and control the UI. Treat the host and USB cable as
  trusted.
- The scrcpy server is an `app_process` daemon running as shell. It is not
  installed as a persistent service and does not survive a reboot.
- The server jar lives in `/data/local/tmp/scrcpy-server.jar`. It is readable by
  shell and should be hash-verified by the host before pushing (see
  [SECURITY.md](SECURITY.md); this check is a release gate, not yet implemented).
- `settings put global` changes persist on the device until changed. The app
  should offer a "restore settings" action or document the values.
- No root, Shizuku, or on-device APK is required. Optional Shizuku/root support
  is a future extension behind the same privileged-bridge boundary; it must not
  weaken the default model.

The engine exposes a narrow set of operations (`devices`, `shell`, `push`,
`reverse`, `list_packages`, `resolve_launcher`, `start_on_display`,
`force_freeform`, `set_display_windowing_mode`). `Adb::shell` takes a command
string; the only dynamic values interpolated into it are validated package and
component names. There is no generic "run command" Tauri command.

---

## 6. Data flow

### Discovery

```
UI ──invoke──► list_devices ──► adb devices -l ──► parse serial/state/model
UI ──invoke──► list_packages ──► adb shell pm list packages ──► package list
```

### Video

```
Android app
  → SurfaceFlinger / virtual display
  → MediaCodec H.264 encoder (device)
  → scrcpy server
  → adb reverse TCP (USB or Wi-Fi)
  → 127.0.0.1:<ephemeral> on host
  → scrcpy video socket framing
  → H264Decoder (OpenH264)
  → RGB24 frame
  → SDL streaming texture
  → compositor / window
```

### Input

```
SDL mouse/keyboard event
  → coordinate mapping (window → virtual display)
  → scrcpy control message (touch/key/scroll)
  → control socket
  → phone InputManager.injectInputEvent
  → foreground app
```

### Control plane

```
Tauri UI (local WebView)
  ↔ invoke commands / events
  ↔ Rust PlayerManager
  ↔ spawn/kill player process
  ↔ player's own ADB/scrcpy sessions
```

There is no cloud service, account, analytics endpoint, or remote API in the
data path. The only network socket is the loopback listener created for the
reverse tunnel.

---

## 7. Failure boundaries

| Boundary | Failure behavior | Current mitigation |
|---|---|---|
| USB/ADB | Device disappears, `offline`, unauthorized | Typed errors surfaced in UI/log; user reconnects |
| Server start | Jar missing, `app_process` fails, no display ID | Timeout + `ChildGuard` rollback; warning if only display ID parsing fails |
| Video socket | Timeout, stream ends, corrupt packet | Read timeout; decode errors logged; session stops |
| Renderer | No GPU, Wayland/X11 mismatch | Accelerated→software fallback; dummy driver for CI |
| App launch | OEM ignores display/windowing mode | Falls back without `--windowingMode`; warning on `wm` failure |
| Tauri child | Player exits/crashes | `list_players` reaps; UI shows sessions; manual close |
| Host crash | Orphan server/reverse mapping | Documented cleanup (`adb reverse --remove-all`, `pkill`) |
| DRM | Protected content is black | Documented limitation; no bypass |

Reconnect and crash recovery are roadmap items. A production session manager
should own device health, retry with backoff, and clean up stale device state on
startup.

---

## 8. Extensibility and in-progress modules

The tree already contains audio and clipboard modules, but the current player
The CLI starts sessions with audio and clipboard enabled by default (`--no-audio` / `--no-clipboard` to disable). One audio owner is chosen in the desktop canvas to avoid playing the device-wide audio stream multiple times.
They must be treated as in progress until release notes say otherwise.

- **Audio:** consume the scrcpy audio socket (Opus/raw), decode, and route to
  the host output device; `SessionConfig::audio` exists and defaults off. The
  audio and clipboard are wired into the desktop canvas and single-window player; AAC/FLAC decoding and per-app audio capture remain future work.
- **Clipboard:** implement scrcpy control messages for get/set clipboard and
  route them to the SDL/host clipboard. A bridge module exists; the current
  player drains device messages without applying them.
- **File transfer:** use `adb push/pull` with explicit user consent and size
  limits; never expose arbitrary paths from the WebView.
- **Settings:** persist host preferences in a platform-appropriate config
  directory; do not put secrets in `layout.json`.
- **On-device shell (optional):** a separate Android app (Kotlin/Compose) or a
  Shizuku bridge behind a `PrivilegedBridge` interface. This is not part of the
  PC-hosted form and must remain opt-in.

The protocol crate should remain free of UI and process-supervision concerns so
that engine changes can be tested headlessly.
