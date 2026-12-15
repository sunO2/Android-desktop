# Release Checklist

Use this checklist for every release. A **1.0** release gates on the full list;
developer previews may ship with items explicitly marked "known limitation" in
the release notes, but security and legal items are never optional.

Copy this file into the release tracking issue and record who signed off.

---

## 1. Scope and versioning

- [ ] Release type decided: developer preview / beta / 1.0 / patch.
- [ ] Version follows SemVer and is identical in:
  - [ ] root `Cargo.toml` (`workspace.package.version`)
  - [ ] `app/package.json`
  - [ ] `app/src-tauri/Cargo.toml`
  - [ ] `app/src-tauri/tauri.conf.json`
  - [ ] installer metadata / About screen
- [ ] Changelog written for users (features, fixes, breaking changes, known
      limitations).
- [ ] Git tag created from the reviewed commit; tag is signed.
- [ ] Commit hash and build date embedded in the app or About screen.
- [ ] Bundle identifier changed from `com.example.androiddesktop` to the real
      reverse-DNS identifier (one-time, before signing/updates).
- [ ] Upgrade path from the previous release tested, including config/layout
      compatibility.
- [ ] Deprecations announced and documented.

---

## 2. Installers and packaging

For **each** platform/architecture (Windows x64, macOS arm64, macOS x64 if
supported, Linux x64, Linux arm64 if supported):

- [ ] Installer exists and installs on a **clean** VM (no Rust/Node/ADB SDK).
- [ ] App launches from the Start menu / Dock / application menu, not only from
      a terminal.
- [ ] `player` sidecar is present, executable, and tracked by the app.
- [ ] `scrcpy-server-v4.1.jar` resource is present and hash-matches
      [SECURITY.md](SECURITY.md#5-server-jar-integrity-release-blocker).
- [ ] No dependency on the source tree, Cargo target directory, `PATH`, or
      environment variables in a production install.
- [ ] Uninstall removes binaries, shortcuts, and (by user choice) local data.
- [ ] Installer upgrade preserves settings/layout and does not duplicate
      binaries.
- [ ] Paths with spaces and non-ASCII characters work.
- [ ] No debug symbols, `node_modules`, `.env`, certificates, or private keys in
      the package.
- [ ] Installer size and architecture are labeled correctly.
- [ ] SHA-256 checksums generated and published.
- [ ] Windows: Authenticode signature verifies on a clean machine.
- [ ] macOS: Developer ID signature, hardened runtime, notarization, staple,
      Gatekeeper pass.
- [ ] Linux: AppImage/deb signature or detached GPG signature; repository
      metadata signed if an APT repo is used.
- [ ] License, third-party notices, and privacy policy are included in the
      installer and reachable from the app.
- [ ] Release artifacts uploaded by the protected CI job, not from a developer
      laptop.

Known current gaps (must be fixed before 1.0):

- [ ] Runtime sidecar lookup is not sidecar-aware yet; test from a clean install.
- [ ] No signed installers or updater.
- [ ] Bundle identifier is still the placeholder; replace it before signing.

---

## 3. Device matrix

- [ ] Minimum 20 real devices across at least 5 OEMs and Android 8–16
      (target; 1.0 gate).
- [ ] Every entry in `compatibility/devices.json` is either verified with
      evidence or explicitly `untested`; no invented results.
- [ ] Pixel 4 / Android 13 regression suite passes (the current verified
      baseline).
- [ ] At least one Android 14+ device passes `wm set-display-windowing-mode`.
- [ ] At least one Android 16 QPR2+ device tested for virtual-display freeform.
- [ ] One Samsung/One UI, one Xiaomi/HyperOS, one OPPO/ColorOS/vivo, and one
      Motorola device tested for freeform/background limits.
- [ ] Notification/status bar behavior on the virtual display checked.
- [ ] Tablets/foldables checked for DPI and aspect-ratio handling.
- [ ] Wireless ADB pairing tested on Android 11+; latency recorded separately.
- [ ] Multi-device selection tested (two phones or phone + emulator).
- [ ] Device reboot, unplug/replug, and screen lock during a session tested.
- [ ] DRM/banking app behavior documented as unsupported/black, not "fixed".
- [ ] OEM freeform settings are restored or the user is told they were changed.
- [ ] Test records include model, build fingerprint, host OS, commands, and
      pass/fail per check.

---

## 4. Functional quality

### Desktop and input

- [ ] First-run wizard discovers a device and explains authorization failures.
- [ ] 3 apps + dock run for 30 minutes without crash, hang, or disconnect.
- [ ] 5 apps tested; CPU/memory/thermal behavior recorded.
- [ ] Dock focus/minimize/restore/launcher work with 1, 3, and 5 apps.
- [ ] Window move, 8-direction resize, maximize, snap, close, focus cycling.
- [ ] Layout restores exactly after restart; corrupt/missing layout falls back
      safely.
- [ ] Mouse buttons, drag, wheel, keyboard, and focus routing are correct.
- [ ] Text input limitations (IME/CJK/emoji) are documented in the UI or guide.
- [ ] No stuck modifier keys after focus changes or disconnect.
- [ ] HiDPI/scale-factor changes do not blur or misalign input.
- [ ] Empty, loading, error, and disconnected states have clear copy in both
      English and Chinese (if shipped).
- [ ] UI is usable at the minimum window size; no clipped controls.
- [ ] Reconnect after cable pull works or fails with a clear, actionable error.

### Audio, clipboard, files (1.0 gate)

- [ ] Audio decode/playback works on all three host OSes.
- [ ] Volume, mute, and output-device routing work; no crackling/drift.
- [ ] Audio can be disabled; disabling does not break video.
- [ ] Clipboard text sync works both directions (opt-in).
- [ ] Clipboard does not log contents; clears on disconnect.
- [ ] File transfer is user-initiated, shows progress, handles cancel/errors,
      and enforces size/path limits.
- [ ] Notifications (if shipped) are opt-in and do not leak content on the lock
      screen.

### Performance (1.0 targets)

- [ ] 1080p30 stable for 3 apps on the target device.
- [ ] USB input latency < 80 ms; Wi-Fi < 180 ms (same measurement method).
- [ ] Idle CPU < 15% on the reference host.
- [ ] Memory stable over a 30-minute soak (no unbounded frame queue).
- [ ] Thermal throttling documented; no device overheating.
- [ ] Performance results include host, device, resolution, DPI, FPS, bitrate,
      and app count.

---

## 5. Security

- [x] `scrcpy-server.jar` SHA-256 pinned and verified before push; tampered jar
      is rejected (release blocker).
- [x] Hash check covers both bundled and development paths; tests exist.
- [x] Tauri IPC has no arbitrary shell/command/file access.
- [x] `adb_path` allowlisted (`adb`/`adb.exe` only); player path is bundled only.
- [x] Strict CSP; no remote navigation, remote scripts, or `withGlobalTauri`.
- [x] Capabilities are minimal and scoped to the main window (empty permission
      set; the frontend only invokes app commands).
- [ ] Loopback-only listener; no LAN/internet exposure.
- [ ] ADB reverse mappings and server processes cleaned up on normal exit and
      on startup after a crash.
- [ ] Logs redact serials, IPs, paths, and package names where appropriate.
- [ ] Diagnostic export is opt-in, previewable, and excludes screen content and
      ADB keys.
- [ ] No app secrets, signing keys, or tokens in repo, logs, or CI artifacts.
- [ ] `cargo audit` and `npm audit` run; findings triaged or fixed.
- [ ] Dependency lockfiles updated intentionally; no unexplained new crates.
- [ ] Release jobs run in a protected environment; secrets are not available to
      pull requests.
- [ ] Wireless ADB warning and cleanup documented.
- [ ] Threat model reviewed for every new data flow (clipboard/files/audio).
- [ ] Vulnerability disclosure channel is published.

---

## 6. Legal and compliance

- [ ] `docs/THIRD_PARTY_NOTICES.md` updated for the exact dependency inventory.
- [ ] Full license texts included for scrcpy (Apache-2.0), SDL2 (zlib),
      OpenH264 (BSD-2-Clause), fontdue, DejaVu, Tauri, serde, and all
      MPL/ISC/Unicode dependencies.
- [ ] scrcpy LICENSE/NOTICE retained; jar modifications (if any) marked and
      source published.
- [ ] DejaVu font license text shipped with `DejaVuSans.ttf`.
- [ ] MPL-2.0 source-availability statement included; crates unmodified.
- [ ] No GPL/AGPL/SSPL/BUSL/NC code linked. Confirm Dextop/MagicDesk/xdesk/
      Termux:X11/YoukiDEX remain reference-only.
- [ ] FFmpeg is not linked, or is an LGPL build with source/offer (no
      `--enable-gpl`, no `--enable-nonfree`).
- [ ] H.264 patent licensing reviewed for OpenH264 and the device encoder.
- [ ] Project `LICENSE` / `LICENSE-MIT` / `LICENSE-APACHE` files present and
      correct.
- [ ] Privacy policy published and linked from the app/store listing.
- [ ] EULA/terms reviewed (if distributed commercially).
- [ ] Export-control/cryptography classification reviewed (TLS, signing, etc.).
- [ ] Store listings (if any) do not imply Google/Samsung/Genymobile
      endorsement or use restricted names/icons.
- [ ] `./scripts/check-licenses.sh` passes with no denied licenses.

Known current risks:

- OpenH264 patent licensing is separate from its BSD copyright license.
- The DejaVu license text is collected in `docs/licenses/DejaVu.txt`; ensure it
  is copied into the installer.
- Confirm the project copyright holder and dual-license choice before release.

---

## 7. Reliability, crash rate, and support

- [ ] Crash-free session rate ≥ 99% (target crash rate < 1%).
- [ ] ANR/hang rate < 0.5% (target).
- [ ] Crash reporting is **opt-in** and off by default; privacy policy matches.
- [ ] Crash/diagnostic payload previewed and redacted.
- [ ] Session recovery: server crash, USB unplug, phone reboot, host sleep.
- [ ] At least 30 minutes of 3-app soak per platform; logs attached.
- [ ] User can export diagnostics and clear local data.
- [ ] Known-issues list is accurate and user-facing.
- [ ] Support channel and response expectations are published.
- [ ] Rollback plan: previous signed version and checksums remain available.
- [ ] Yank procedure: revoke bad artifacts, publish advisory, bump version.

---

## 8. CI and build provenance

- [ ] CI green on the release commit (fmt, tests, build, frontend).
- [ ] Windows/macOS optional jobs green or explicitly waived with a tracked
      issue (they are `continue-on-error` in the current workflow).
- [ ] Release artifacts built from the tagged commit, not a local tree.
- [ ] Toolchain versions recorded (Rust, Node, OS image, CMake/NASM).
- [ ] `--locked` / `npm ci` used everywhere.
- [ ] Artifact checksums and signed provenance/SBOM attached.
- [ ] CI has no repository secrets in pull-request workflows.
- [ ] Signing/updater keys are available only to the protected release job.
- [ ] No artifact contains CI tokens, environment dumps, or `.git` metadata.

---

## 9. Release notes and launch

- [ ] Release notes include: what's new, supported devices, known limitations,
      security notes, checksums, and install instructions.
- [ ] Audio/clipboard/file limitations are stated honestly for previews.
- [ ] Screenshots/recordings contain no personal data.
- [ ] Download page links to privacy, security, and compatibility docs.
- [ ] Updater manifest (if enabled) is signed and points to the new version.
- [ ] Post-release smoke test: download the public artifact, verify checksum and
      signature, install on a clean VM, connect a device, open 2 apps.
- [ ] Monitor crash reports (if opted in), issue tracker, and security channel
      for 72 hours.
- [ ] Tag and GitHub/GitLab release are immutable.

---

## 10. Sign-off

| Area | Owner | Result | Date / commit |
|---|---|---|---|
| Build & installers | | | |
| Device matrix | | | |
| Desktop/input | | | |
| Audio/clipboard/files | | | |
| Performance | | | |
| Security | | | |
| Legal/compliance | | | |
| Privacy | | | |
| Reliability/crash rate | | | |
| Release communications | | | |

Final decision:

- [ ] **Go** — all mandatory items pass; known limitations documented.
- [ ] **Conditional go** — only preview; security/legal items pass; limitations
      are explicit.
- [ ] **No-go** — any security/legal blocker, missing installer, or unverified
      1.0 gate.

Release manager: ____________________  Date: __________

Commit/tag: ________________________  Version: __________
