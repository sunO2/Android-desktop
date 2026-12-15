# Device Compatibility

This matrix tracks which Android devices have actually been tested with Android
Desktop. It is deliberately conservative: **only the Pixel 4 on Android 13 is
verified by this project.** Other entries are untested. Vendor desktop modes
(Samsung DeX, Motorola Ready For, etc.) are not this product and do not count as
verification.

Machine-readable data: [`compatibility/devices.json`](../compatibility/devices.json).
JSON Schema: [`compatibility/devices.schema.json`](../compatibility/devices.schema.json).

---

## 1. Current matrix

| Device | Android | Status | Virtual display | Freeform | Vendor desktop mode | Notes |
|---|---|---|---|---|---|---|
| Google Pixel 4 | 13 | **Verified** | Yes (verified) | Yes (verified) | None | Virtual display id=7, 1280×800 H.264 decoded; desktop canvas, dock, resize, layout, Tauri launch exercised. Android 13 lacks `wm set-display-windowing-mode`. |
| Google Pixel 6 | 12–14 | Untested | Unknown | Unknown | None | Same platform family, but no test has been run. |
| Samsung Galaxy S23 | 13–14 | Untested | Unknown | Unknown | DeX (vendor docs) | One UI display/multi-window policy may differ; DeX is not used. |
| Xiaomi 13 | 13–14 | Untested | Unknown | Unknown | None assumed | HyperOS/MIUI background policy may affect the server. |
| OnePlus 11 | 13–14 | Untested | Unknown | Unknown | None assumed | OxygenOS display policy may differ. |
| Motorola Edge 40 | 13–14 | Untested | Unknown | Unknown | Ready For (vendor docs) | Ready For is separate from this project. |

No performance, latency, audio, clipboard, DRM, or IME result is recorded for
any device other than the limited Pixel 4 scope above. Do not infer support from
a model name or from another Android version.

---

## 2. Status definitions

| Status | Meaning | Evidence required |
|---|---|---|
| `verified` | End-to-end workflow passed on that exact model and Android build | Linked test record, host OS, commands, date, and pass/fail per capability |
| `untested` | This project has not run the workflow | None; capability values must be `unknown` unless a vendor source is cited |
| `known-incompatible` | A documented limitation blocks the core workflow | Reproducible failure, log, and affected Android/OEM version |

A device can move from `untested` to `verified` only after the procedure in
section 5. A single successful ADB connection is **not** enough.

---

## 3. Schema

`compatibility/devices.json` is described by
`compatibility/devices.schema.json` and must validate against it before merging.
CI checks JSON syntax; use a JSON Schema validator (for example
`check-jsonschema --schemafile compatibility/devices.schema.json
compatibility/devices.json`) for full validation. Top-level fields:

| Field | Type | Meaning |
|---|---|---|
| `schemaVersion` | integer | Matrix format version (currently `1`) |
| `updated` | date | Last edit date, not a test date |
| `description` | string | Human summary |
| `statusDefinitions` | object | Definitions used by the matrix |
| `verificationPolicy` | string | Rules for promoting a device |
| `devices` | array | Device records |

Each device record:

| Field | Type | Meaning |
|---|---|---|
| `id` | string | Stable slug, e.g. `google-pixel-4` |
| `oem` | string | Manufacturer |
| `model` | string | Marketing model |
| `codename` | string | Device codename; use `null` if unknown |
| `androidVersions` | string[] | Android versions the model shipped with or is known to run |
| `status` | enum | `verified`, `untested`, `known-incompatible` |
| `verification` | object/null | Test evidence; **must be null unless status is `verified`** |
| `verification.androidVersion` | string | Exact tested Android version |
| `verification.host` | string | Host OS/display environment |
| `verification.scope` | string[] | What was actually exercised |
| `verification.evidence` | string | Link/path to logs, screenshots, or a test record |
| `verification.recordedIn` | string | Where the evidence lives |
| `verification.testDate` | date/null | Test date; `null` when unknown (do not invent) |
| `capabilities` | object | Per-capability results |
| `inputNotes` | string | Human input observations |
| `knownIssues` | string[] | Concrete issues |

A capability record has:

| Field | Type | Meaning |
|---|---|---|
| `support` | enum | `yes`, `no`, `partial`, `unknown`, `not-applicable` |
| `source` | enum | `verified`, `vendor-docs`, `untested`, `project-status` |
| `notes` | string | Specific behavior, not marketing claims |

Capabilities tracked: `virtualDisplay`, `freeform`, `vendorDesktopMode`,
`secureContent` (DRM/`FLAG_SECURE`), `ime`, `wirelessAdb`, `audio`.

Rules:

- `support: "yes"` requires `source: "verified"` (except `vendorDesktopMode`,
  which may cite vendor documentation).
- `status: "untested"` requires `verification: null` and no implied pass.
- `audio` is `verified` for Opus on Pixel 4 / Android 13; AAC/FLAC are not
  decoded yet. Devices without audio capture (redroid, many emulators) are
  detected automatically: the player restarts the session without audio and
  continues with video/input only. Missing audio there is a product limitation,
  not a failed device result.
- Never copy a result from one Android version to another. Android 14+ adds
  `wm set-display-windowing-mode`; Android 13 does not.

---

## 4. Verified evidence (Pixel 4 / Android 13)

The only verification currently recorded comes from the repository README and
screenshots:

- Device: Pixel 4, Android 13.
- Host: Ubuntu 22.04 with Xvfb.
- Probe observed a virtual display (`id=7`), codec `h264`, 1280×800, config +
  keyframe + P-frames, and decoded 10 frames.
- Screenshots show the desktop canvas, window resize, dock launcher, Tauri
  control panel, and a desktop launched from Tauri (`docs/screenshots/`).
- `am start --windowingMode 5` was accepted on Android 13.
- `wm set-display-windowing-mode` is not available on Android 13; the warning
  is expected.

Not covered by that verification: DRM/secure apps, soft keyboard/IME
composition, audio, clipboard, file transfer, wireless ADB, multi-device
operation, 30-minute soak, formal input-latency measurement, and any OEM other
than Google.

The device serial present in the README is intentionally omitted here; do not
publish device serials in compatibility reports.

---

## 5. How to verify a device

Use a **physical device**, a **data-capable USB cable**, and a **clean build**
from the release commit. Do not use an emulator or a vendor desktop mode as a
substitute.

### 5.1 Record the environment

```bash
date -u
uname -a
adb version
adb devices -l
adb shell getprop ro.product.manufacturer
adb shell getprop ro.product.model
adb shell getprop ro.product.device
adb shell getprop ro.build.version.release
adb shell getprop ro.build.version.sdk
adb shell wm size
adb shell wm density
```

Save this output with the test record. Redact the serial before publishing.

### 5.2 Core checks

| # | Check | Command / action | Pass criteria |
|---|---|---|---|
| 1 | Device discovery | `adb devices -l` | State `device`, correct model |
| 2 | Virtual display | `cargo run -p probe -- --serial <s> --package com.android.settings --frames 5` | Display ID, H.264, ≥1 keyframe, 5 frames |
| 3 | Headless decode | `cargo run -p player -- --serial <s> --package com.android.settings --headless --frames 20` | 20 decoded frames, no repeated decode errors |
| 4 | Native window | `cargo run -p player -- --serial <s> --package com.android.settings` | Video visible, window resizes while keeping aspect |
| 5 | Input | Click, type, scroll in Settings | Touch/key/scroll reach the app; no stuck buttons |
| 6 | Desktop + dock | `--desktop --apps a,b,c` | Three windows, dock focus/minimize/restore, launcher |
| 7 | Window management | Drag, 8-way resize, double-click title, edge snap, controls | All actions work; close stops only that app |
| 8 | Layout | Move/resize, exit, relaunch | Geometry restored per package |
| 9 | Tauri launch | `npm run tauri dev` or release binary | Device/package listing, Open window, Open desktop, Focus/Close |
| 10 | Stability | Use 3 apps + dock for 30 minutes | No crash, no disconnect, no runaway CPU |
| 11 | DRM | Open a known `FLAG_SECURE` app | Document black/protected behavior; do not attempt bypass |
| 12 | IME | Type Latin and CJK; open soft keyboard | Record what works and what does not |
| 13 | Wireless | Pair/connect per User Guide, repeat checks 1–4 | Record latency and stability separately from USB |
| 14 | Cleanup | Exit, `adb reverse --list`, `adb shell ps -A` | No reverse mapping or server process leaked |

### 5.3 Performance (optional, separate record)

- Measure on the same host and device; report resolution, DPI, FPS, bitrate,
  USB vs Wi-Fi, and app count.
- Input latency: film at 120 fps with a visible stopwatch, tap, and count frames
  between click and Android response. State the method.
- Do not compare numbers obtained with different methods.

### 5.4 Publish the result

Add a device entry to `compatibility/devices.json` with:

- `status: "verified"` only if every core check passed;
- exact `verification.androidVersion`, host, scope, evidence link, and date;
- capability values with `source: "verified"` only for checks you ran;
- `knownIssues` for failures, with logs.

If a check is blocked by an app (for example DRM), mark that capability
`unknown` or `partial` rather than failing the whole device. If the virtual
display cannot be created, the device is not usable for this product.

---

## 6. Contribution template

```json
{
  "id": "oem-model",
  "oem": "OEM",
  "model": "Model",
  "codename": null,
  "androidVersions": ["14"],
  "status": "verified",
  "verification": {
    "androidVersion": "14",
    "host": "Ubuntu 24.04 / X11",
    "scope": ["discovery", "virtual display", "decode", "input", "desktop"],
    "evidence": "https://example.invalid/test-record-or-issue",
    "recordedIn": "test record",
    "testDate": "2026-01-01"
  },
  "capabilities": {
    "virtualDisplay": {
      "support": "yes",
      "source": "verified",
      "notes": "Virtual display id=<n>, <w>x<h>, H.264."
    },
    "freeform": {
      "support": "yes",
      "source": "verified",
      "notes": "am start --windowingMode 5 accepted; wm set-display-windowing-mode returned success."
    },
    "vendorDesktopMode": {
      "name": "none",
      "support": "not-applicable",
      "source": "vendor-docs",
      "notes": ""
    },
    "secureContent": {
      "support": "unknown",
      "source": "untested",
      "notes": ""
    },
    "ime": {
      "support": "partial",
      "source": "verified",
      "notes": "Latin keys work; CJK composition not available in 0.1.x."
    },
    "wirelessAdb": {
      "support": "unknown",
      "source": "untested",
      "notes": ""
    },
    "audio": {
      "support": "not-applicable",
      "source": "project-status",
      "notes": "Opus playback verified on Pixel 4; AAC/FLAC not supported yet."
    }
  },
  "inputNotes": "",
  "knownIssues": []
}
```

Replace the example URL/date; do not submit placeholders as real evidence. A
maintainer validates the JSON against the schema and checks that `verified`
entries have evidence.

---

## 7. Known ecosystem risks

These are risks to test, not verified defects:

- **OEM freeform restrictions.** Some ROMs ignore
  `enable_freeform_support`/`force_resizable_activities`, remove them on reboot,
  or refuse to start third-party activities on app-created displays.
- **Android 16 QPR2+ virtual-display windowing.** App-created virtual displays
  may need `wm set-display-windowing-mode -d <id> 5`; behavior varies by build.
  The roadmap flags this as a regression risk.
- **DRM/secure apps.** `FLAG_SECURE` content is black by design; there is no
  supported bypass. This is not a compatibility fix.
- **IME/composition.** Hardware key injection is not full IME integration;
  CJK/emoji/autocorrect may not work until clipboard/IME features ship.
- **Background limits.** Aggressive battery managers can kill the shell/server
  when the screen locks.
- **Wireless ADB.** Higher latency and reconnect fragility; keep it separate
  from USB results.
- **Audio/clipboard/files.** Opus audio and clipboard sync are enabled for desktop sessions; APK pull/install is available in Developer tools, while generic file transfer and notifications are not implemented yet. Device entries must
  not imply they work.

For symptoms and fixes see [TROUBLESHOOTING.md](TROUBLESHOOTING.md).

---

## 8. Emulators, vendor modes, and other non-answers

- **Emulators** are useful for CI boot tests but do not validate USB
  authorization, OEM display policy, hardware encoders, thermal behavior, or
  real input latency. They cannot produce a `verified` entry.
- **Samsung DeX / Motorola Ready For / Huawei PC Mode** are vendor products with
  their own app compatibility lists. Android Desktop does not use them. Their
  presence is not evidence that virtual-display mode works.
- **Another Android version on the same model** is a separate test. Results do
  not carry over, especially across the Android 14 windowing change.
- **A successful `adb devices`** only proves ADB; it says nothing about virtual
  displays or freeform.
