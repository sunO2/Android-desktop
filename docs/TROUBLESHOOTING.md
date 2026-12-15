# Troubleshooting

This guide is for the 0.1.x developer preview. Commands assume Linux/macOS
shell syntax; on Windows use PowerShell or Git Bash and replace `grep` with
`Select-String` where needed.

General rules:

- Always start with `adb devices -l`.
- Reproduce with the command line player (`cargo run -p player -- ...`) instead
  of the Tauri shell. It removes the WebView and sidecar from the equation.
- Prefer `--headless --frames 5` when diagnosing video: it proves whether the
  problem is transport/decode or windowing.
- Do not run `adb` as root or with `sudo`. If plain `adb` cannot see the device,
  fix permissions rather than elevating.
- Collect logs before disconnecting; display IDs and reverse mappings disappear
  when the session stops.

Useful baseline:

```bash
adb version
adb devices -l
adb shell getprop ro.product.manufacturer
adb shell getprop ro.product.model
adb shell getprop ro.build.version.release
adb shell getprop ro.build.version.sdk
adb shell wm size
adb shell wm density
```

---

## 1. Device is `unauthorized`

**Symptoms:** `adb devices -l` lists the serial with state `unauthorized`; the
Tauri device row is disabled; sessions fail with `no online adb device`.

**Causes:** the RSA prompt was dismissed, "Always allow" was not checked, the
authorization timed out, or the host key changed.

**Fix:**

1. Unlock the phone and look for **Allow USB debugging?**. Check **Always allow
   from this computer**, then **Allow**.
2. If no prompt appears:
   ```bash
   adb kill-server
   adb start-server
   adb devices -l
   ```
3. On the phone: **Developer options → Revoke USB debugging authorizations**.
   Reconnect the cable. Accept the new prompt.
4. Delete a stale host key only as a last resort. This invalidates all device
   authorizations for this user:
   ```bash
   # Back up first; never share these files.
   mv ~/.android/adbkey ~/.android/adbkey.bak
   mv ~/.android/adbkey.pub ~/.android/adbkey.pub.bak
   adb kill-server && adb start-server
   ```
5. On Android 11+, enable **Disable adb authorization timeout** in Developer
   options so the authorization survives long sessions.

If the prompt never appears, try another cable/port, set USB mode to **File
transfer**, and check the OEM driver (Windows) or udev rules (Linux).

---

## 2. Device is `offline`, missing, or `no permissions`

### `offline`

```bash
adb reconnect offline
adb devices -l
```

If that fails, unplug/replug, then:

```bash
adb kill-server
adb start-server
adb devices -l
```

An `offline` device can also mean the phone is still booting, the screen is
locked during a user switch, or another program (Android Studio, an emulator,
a phone manager) is talking to the same ADB server.

### Empty list

- Use a **data** cable; test it with file transfer.
- On the phone, change **USB configuration** to **File transfer (MTP)** and
  back to **Charging**.
- Windows: install the OEM USB driver and check Device Manager for a yellow
  warning. Google's driver works for Pixel/Nexus only.
- macOS: no driver is normally needed; check `system_profiler SPUSBDataType`.
- Linux: install udev rules, add your user to `plugdev`, then log out/in:
  ```bash
  lsusb | grep -i -E 'google|samsung|xiaomi|oneplus|motorola'
  sudo udevadm control --reload-rules
  sudo udevadm trigger
  ```

### `no permissions` (Linux)

```bash
sudo usermod -aG plugdev "$USER"
# log out and back in, then:
adb kill-server && adb start-server
```

Some distributions use group `adbusers` instead of `plugdev`. Follow the
distribution's `android-udev` package.

### Multiple devices

Every player/Tauri call must target a serial if more than one device is online:

```bash
adb devices -l
cargo run -p player -- --serial <serial> --package com.android.settings
```

The Tauri UI passes the selected serial. The CLI picks the **first online**
device only when `--serial` is omitted, which can be the wrong phone or an
emulator.

---

## 3. No display / "could not parse a virtual display id"

**Symptoms:** the session starts, then times out waiting for the video socket,
or logs `could not parse a virtual display id from scrcpy logs`; the app may
open on the phone instead of in a window.

**Checks:**

```bash
adb shell getprop ro.build.version.sdk
adb shell wm size
adb shell dumpsys display | head -60
```

Virtual displays require Android 8.0+ and an OEM that has not disabled
multi-display support. Android 13 does **not** have
`wm set-display-windowing-mode`; the engine logs a warning and continues. That
warning is expected on Android 13.

Try in this order:

1. Confirm the server jar exists and is readable:
   ```bash
   ls -l assets/scrcpy-server-v4.1.jar
   sha256sum assets/scrcpy-server-v4.1.jar
   # expected: deacb991ed2509715160ffdc7907e47b4160eb30d1566217e9047fd5b8850cae
   ```
2. Run the probe directly, with a known-good app:
   ```bash
   cargo run -p probe -- --serial <serial> \
     --package com.android.settings --frames 5
   ```
3. Disable developer-setting writes to isolate OEM policy:
   ```bash
   cargo run -p player -- --serial <serial> \
     --package com.android.settings --no-freeform --headless --frames 5
   ```
4. Increase the launch delay by using a simpler app first. Heavy apps can take
   longer than the encoder attach window to draw.
5. Reboot the phone. Some ROMs leak virtual displays after a crashed session;
   `adb shell dumpsys display | grep -i 'DisplayDeviceInfo'` should not show
   stale `scrcpy` displays after a reboot.
6. Update Android Platform Tools. The scrcpy server is 4.1; very old `adb`
   binaries mishandle `adb reverse` and `app_process` arguments.

**Server process check:**

```bash
adb shell ls -l /data/local/tmp/scrcpy-server.jar
adb shell sha256sum /data/local/tmp/scrcpy-server.jar
adb shell ps -A | grep -E 'app_process|scrcpy'
```

The hash should match the value in [SECURITY.md](SECURITY.md) before the jar is
trusted. If the file is missing, the push failed or the ROM blocks
`/data/local/tmp`.

**Android 14+ / Android 16 QPR2:** app-created virtual displays may need
freeform windowing mode. The engine calls
`wm set-display-windowing-mode -d <id> 5` and ignores failure. If apps still
launch full-screen on the phone display, see section 6.

---

## 4. Black frames, frozen video, or decode errors

### Isolate transport and decode

```bash
# Decode without a window; prints frame sizes and keyframe flags
cargo run -p player -- --serial <serial> \
  --package com.android.settings --headless --frames 10

# Save one frame to inspect the decoder output
cargo run -p player -- --serial <serial> \
  --package com.android.settings --headless --frames 3 \
  --screenshot /tmp/frame.png --screenshot-frame 1
```

If headless decode prints frames but the window is black, the problem is the
SDL renderer/window, not ADB. If headless decode prints nothing:

- Check the session line: `display: Some(id) · codec=h264 · 1280x800`.
- A config packet and keyframe must arrive first. `--record stream.h264` writes
  the raw Annex-B stream; `ffprobe stream.h264` (if installed) can validate it.
- Try `--mirror` to test the entire pipeline without a virtual display. If
  mirroring works but virtual displays do not, focus on OEM multi-display
  policy.

### Renderer problems (Linux/remote desktop)

The player requests an accelerated vsync canvas and falls back to software. In
a VM, Xvfb, or remote session, force the dummy driver for headless tests:

```bash
SDL_VIDEODRIVER=dummy cargo run -p player -- --serial <serial> --frames 5
```

For a real window over X11 forwarding, prefer a local session or VNC with
GL/EGL. Wayland users should have XWayland installed; SDL may need
`SDL_VIDEODRIVER=x11`.

### Windows do not reflow when resized

The app window frame scales the current frame immediately; the Android UI
reflows after the device-side resize completes (about 0.3–0.6 s, debounced by
the scrcpy server). Check the log for `video capture session reset: WxH` or
`video resized for <package>`. Resizing requires a virtual display session
(new display); mirror mode (`--mirror`) only scales. Devices on Android < 12 may
not support flexible virtual displays; on those the window still scales the
video.

### App catalog has no icons or names

Icons, labels and versions come from `android-desktop-helper.dex` running under
`app_process` as the shell user. If it cannot run (restricted OEM ROM, missing
`app_process` access), the catalog falls back to raw package names. The Tauri
log prints `app metadata helper unavailable, falling back to pm: ...` with the
underlying error. You can test the helper manually:

```bash
adb push assets/android-desktop-helper.dex /data/local/tmp/android-desktop-helper.dex
adb shell "CLASSPATH=/data/local/tmp/android-desktop-helper.dex app_process / com.androiddesktop.helper.Apps" | head -c 300
```

### Decoder errors

`decode error:` lines from OpenH264 usually mean a corrupted or mid-stream
join. Stop all sessions, confirm only one player is using the serial, and
retry. Old sessions can leave a server process holding the display; clean up:

```bash
adb reverse --remove-all
adb shell pkill -f com.genymobile.scrcpy.Server
```

If errors persist across apps and cables, test another USB port (avoid hubs),
lower `--bit-rate`, and record the stream for a bug report.

---

## 5. DRM, banking, and "secure" apps are black

**This is expected and is not a bug.** Apps that set `FLAG_SECURE` (banking,
Netflix, Disney+, some password managers, corporate email) block screenshots
and non-default displays. The encoder receives protected/black content, or the
app refuses to render on a virtual display.

There is no supported bypass. Do not attempt to disable DRM, hook the app, or
use a rooted device to capture protected frames; that may violate terms of
service and law. Options:

- Use the app on the phone itself.
- Use the vendor's official desktop mode if it supports that app.
- For enterprise apps, ask the vendor about virtual desktop/external display
  policy.

Ordinary apps can also show black if they have not drawn their first frame yet.
Wait a few seconds, resize the window, or relaunch the app.

---

## 6. Apps open on the phone, or windows cannot resize

Virtual-display desktops need **freeform/multi-window** support. The engine
persists three global settings (unless `--no-freeform`):

```bash
adb shell settings get global enable_freeform_support
adb shell settings get global force_resizable_activities
adb shell settings get global enable_non_resizable_multi_window
```

Expected values are `1`. To apply manually:

```bash
adb shell settings put global enable_freeform_support 1
adb shell settings put global force_resizable_activities 1
adb shell settings put global enable_non_resizable_multi_window 1
```

These are **developer settings** and require shell/ADB. Some OEM ROMs ignore
them, remove them on reboot, or restrict them to debuggable builds.

Then try launching explicitly:

```bash
adb shell am start --display <id> --windowingMode 5 \
  -n com.android.settings/.Settings
```

- If the command fails, remove `--windowingMode 5` and retry.
- If the app launches on display `0`, the ROM does not allow third-party apps
  to start activities on app-created displays.
- On Android 14+, also try:
  ```bash
  adb shell wm set-display-windowing-mode -d <id> 5
  ```
  Failure on Android 13 and older is expected.

OEM notes (from vendor documentation, **not verified by this project**):

- Samsung One UI: DeX has its own desktop stack; freeform behavior for
  app-created displays varies by model and policy.
- Xiaomi/HyperOS and OPPO/ColorOS: aggressive background limits may kill the
  scrcpy server when the screen locks. Disable battery optimization for the
  shell/ADB path if the ROM allows it.
- Huawei/EMUI: multi-display/freeform support is frequently restricted.
- Android Go and heavily customized TV/tablet ROMs may lack freeform entirely.

Please add verified results to [COMPATIBILITY.md](COMPATIBILITY.md) rather than
assuming a vendor will behave like Pixel.

---

## 7. On-screen keyboard and text input

Current builds inject hardware key events; the phone's soft keyboard is not
shown in the desktop window.

**Symptoms:** letters work but CJK/emoji/autocorrect do not; some fields ignore
typing; keyboard shortcuts trigger Android system actions.

**Try:**

```bash
# List enabled input methods
adb shell ime list -s

# Show the IME picker on the phone
adb shell am start -a android.settings.INPUT_METHOD_SETTINGS
```

- Use a hardware-keyboard-aware IME (for example Gboard with physical keyboard
  support) and configure the layout on the phone.
- For text fields that need composition, type on the phone or use the phone's
  clipboard. Clipboard sync is in development and is not enabled in the current
  player CLI.
- `Ctrl+Tab` is reserved by the desktop canvas for focus cycling. Use the
  Android app's own shortcut conventions for everything else.
- If keyboard input goes to the wrong app, click the target window once to
  focus it. In the Tauri shell, the player window must also be OS-focused.

Full IME support (server-side text injection and clipboard integration) is a
roadmap item and should be treated as a known limitation when evaluating the
product.

---

## 8. Wireless ADB

Wireless debugging is supported by `adb`, so the engine works over Wi-Fi. It
has higher latency and is more fragile than USB.

### Android 11+ pairing

1. Phone and computer on the same trusted network.
2. **Developer options → Wireless debugging → Pair device with pairing code**.
3. On the host:
   ```bash
   adb pair <phone-ip>:<pair-port>
   # enter the 6-digit code when prompted
   adb connect <phone-ip>:<debug-port>
   adb devices -l
   ```
   The pairing port and the debug port are different; read both from the phone.
4. Run the player with the resulting serial:
   ```bash
   cargo run -p player -- --serial <phone-ip>:<debug-port> \
     --package com.android.settings
   ```

### Android 10 and older (USB required once)

```bash
adb tcpip 5555
adb shell ip route                 # find the phone IP
adb connect <phone-ip>:5555
adb devices -l
```

To return to USB: `adb usb`.

**Security:** wireless ADB exposes a root-equivalent debugging channel on the
LAN. Use a trusted network, disable wireless debugging when finished, and never
port-forward ADB to the internet. Android Desktop itself only listens on
`127.0.0.1`; it does not open a LAN port.

**Reliability:** if the connection drops, reconnect and rerun the player.
Virtual displays and scrcpy servers do not survive an ADB reconnect cleanly.
Lower `--bit-rate` and `--max-fps 30` for Wi-Fi.

---

## 9. Audio

Audio is enabled by default: the scrcpy Opus stream is decoded with libopus and
played through the host output device. The desktop canvas lets one app own the
device-wide audio stream at a time; closing that app releases audio for the next
one opened.

**Devices without audio capture** (redroid, many emulators, some TV boxes) make
`AudioRecord` fail on the device. The scrcpy server exits in that case, so the
player automatically restarts the session **without audio**; video and input
keep working. You will see:

```
starting the session with audio failed: ...; retrying without audio
```

or, in the canvas:

```
audio disabled: protocol error: server reported an audio configuration error
```

This is expected on those devices. Pass `--no-audio` to skip the first attempt.
AAC/FLAC streams are not decoded yet; scrcpy uses Opus by default.

If audio is silent on a device that should support it, collect:

```bash
adb shell dumpsys media.audio_flinger | head -80
adb shell getprop ro.build.version.sdk
```

and note the host audio backend (PipeWire/PulseAudio/CoreAudio/WASAPI).

---

## 9.0 Picture shifted toward the lower-right on macOS Retina

SDL's renderer output can be a 2× pixel surface while `window.size()` is in
logical points. The player now detects when `renderer.output_size()` differs
from the window size and calls `SDL_RenderSetLogicalSize(window_width,
window_height)` at startup and on every resize. Layout, copy destinations and
mouse mapping stay in logical window coordinates, and SDL scales them into the
full Retina drawable.

Expected log on a Retina display:

```text
high-DPI renderer output 2880x1800 for window 1440x900; using logical window coordinates
```

This applies to both standalone player windows and the desktop canvas.

## 9.1 Player window does not appear on macOS / audio handshake timeout

The player reads the audio codec header from the scrcpy audio socket before it
creates the window. If the server accepts the audio socket but never delivers
that header, the old 300 s socket timeout made the window appear to hang.

The player now waits at most **5 s** for the audio handshake; on failure it
stops the audio-enabled session and retries automatically with `audio=false`.
Expected logs include:

```text
audio disabled after 5s handshake timeout: ...
starting the session with audio failed: ...
retrying without audio
```

If the log instead contains `Resource temporarily unavailable` (os error 35),
the accepted ADB-forwarded socket was non-blocking and the first read hit
`EAGAIN`. This is fixed by explicitly switching accepted sockets to blocking
mode before applying the read timeout; use a build newer than `1a5f0f9` (the
fix is in the next commit). Older builds can work around it with `--no-audio`.

To isolate the problem manually, launch the player with `--no-audio`:

```bash
cd android-desktop
cargo run -p player -- --serial <serial> --package <package> --no-audio
```

If the video window appears with `--no-audio`, the device or host audio path is
the cause; check `dumpsys media.audio_flinger`, the macOS output device, and
the player log. If it still fails, the problem is not audio (inspect the
video/ADB handshake).

## 10. Performance and latency

Baseline targets from the roadmap: 1080p30 stutter-free, USB input under 80 ms,
Wi-Fi under 180 ms, idle CPU under 15%, 3–5 apps on the target device. These
are goals, not guarantees on every OEM.

**Reduce cost:**

```bash
cargo run -p player -- --desktop \
  --serial <serial> \
  --apps com.android.settings,com.google.android.deskclock \
  --desktop-width 1280 --desktop-height 800 \
  --app-width 900 --app-height 600 \
  --max-fps 30 --bit-rate 4000000 \
  --dpi 160
```

- Lower per-app resolution before lowering frame rate; Android UI scales.
- 30 fps is usually enough for productivity apps.
- Each app is a separate encoder/decoder. Close unused windows; the dock keeps
  them alive.
- Avoid 4K/high-DPI virtual displays on integrated GPUs.
- On Linux, check `intel_gpu_top`, `nvidia-smi`, or `radeontop`; on Windows use
  Task Manager GPU tab; on macOS Activity Monitor.
- USB 2.0 ports and unpowered hubs cause frame drops; use a direct USB 3 port.
- Thermal throttling on the phone shows up as a gradual frame-rate collapse.
  Let the phone cool and retest.
- Wi-Fi: 5 GHz, same access point, no VPN, `--max-fps 30`.

**Measure input latency:** record the desktop at 60/120 fps with a phone
stopwatch visible on screen, tap, and count frames between the click and the
Android response. Report the method and device; do not compare numbers from
different measurement methods.

**Log noise:** scrcpy logs are printed at `info`. For performance runs, redirect
stderr to a file to avoid terminal overhead:

```bash
cargo run -p player -- --desktop ... 2>/tmp/player.log
```

If CPU is high while idle, check for a crashed session reconnecting in a loop,
multiple player processes, or a compositor redrawing at full speed. Kill
orphaned processes and retry.

### UI 3D uses the CSS fallback or feels slow

The UI 3D viewport uses Three.js/WebGL when the system WebView can create a
WebGL context; otherwise it automatically switches to the CSS-3D renderer. The
badge in the top-right corner of the viewport shows **WebGL 3D** or **CSS 3D
fallback**.

- **Badge says CSS 3D fallback:** the graphics driver or remote desktop session
  has no usable WebGL. This is fully functional (rotate/zoom/native content
  still work) but has less depth/shading. On Linux, do not start the app with
  `WEBKIT_DISABLE_COMPOSITING_MODE=1` if you want WebGL; update Mesa/GPU drivers
  or enable 3D acceleration in the VM/remote session.
- **WebGL is slow on software rendering (VMs, llvmpipe, RDP):** the scene only
  redraws on interaction, but large hierarchies still cost more than CSS.
  Limit camera movement, close other GPU-heavy apps, or use CSS fallback via
  `WEBKIT_DISABLE_COMPOSITING_MODE=1` on Linux when visual fidelity is less
  important than CPU usage.
- Three.js is bundled into the app assets; the 3D view fetches no remote
  scripts, fonts or textures and works offline.
- **Performance FPS is 0 or jank counters do not move:** `gfxinfo` only counts
  frames actually drawn by the app. Interact with or scroll the app during the
  test; a static screen legitimately renders zero new frames. Starting
  monitoring resets the app's counters, so old frames are excluded.
- **Performance power shows a placeholder:** `batterystats --charged` may have
  no UID entry (just charged / no stats / OEM restriction) and its mAh values
  are coarse. Run longer (one minute or more) and keep the app in the
  foreground. CPU, memory, FPS and jank still work without it.
- **Toolbar summary says Accessibility tree instead of Android View tree:**
  the device/OEM did not return a matching `View Hierarchy:` from
  `dumpsys activity top` (or another display's window size did not match the
  `uiautomator` capture). The inspector still works with the flatter
  accessibility tree; verify with `adb shell dumpsys activity top | grep -A5
  "View Hierarchy:"`.

---

## 11. Collecting a useful bug report

```bash
{
  echo "== versions =="
  adb version
  uname -a
  echo "== devices =="
  adb devices -l
  echo "== props =="
  adb shell getprop ro.product.manufacturer
  adb shell getprop ro.product.model
  adb shell getprop ro.build.version.release
  adb shell getprop ro.build.version.sdk
  echo "== display =="
  adb shell wm size
  adb shell wm density
  adb shell dumpsys display | head -100
  echo "== freeform =="
  adb shell settings get global enable_freeform_support
  adb shell settings get global force_resizable_activities
  echo "== reverse =="
  adb reverse --list
  echo "== processes =="
  adb shell ps -A | grep -E 'app_process|scrcpy'
} > /tmp/android-desktop-diag.txt 2>&1
```

Then reproduce with:

```bash
cargo run -p player -- --serial <serial> \
  --package <package> --headless --frames 20 2>/tmp/player.log
```

Redact serial numbers, IP addresses, package names, and anything from the log
that identifies a person before posting publicly. See [SECURITY.md](SECURITY.md)
and [PRIVACY.md](PRIVACY.md).
