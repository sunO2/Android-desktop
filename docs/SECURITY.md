# Security

Android Desktop controls an Android device through ADB. That is a powerful
capability: an authorized ADB connection can install apps, read data from
debuggable apps, inject input, and change system settings. This document
explains the trust model, the controls that exist today, and the controls that
must be completed before a commercial release.

> **Do not treat 0.1.x as hardened.** It is a developer preview. The most
> important gap is that the scrcpy server jar is not currently hash-verified
> before it is pushed to the device. See section 5.

---

## 1. Security principles

1. **Local only by default.** The host never exposes a listening port beyond
   loopback and never talks to a cloud service.
2. **Least privilege.** The app uses `adb shell` (uid 2000), not root. No
   persistent on-device daemon is installed.
3. **Explicit device trust.** The user authorizes the host on the phone via the
   Android USB debugging prompt. The app must never silently accept a new key.
4. **No arbitrary command surface.** The WebView can call a fixed set of typed
   commands, not a general-purpose shell.
5. **Fail closed.** Missing/corrupt server artifacts, unexpected device state,
   and signature failures must stop the session, not degrade silently.
6. **Data minimization.** No telemetry, no accounts, no screen recording without
   an explicit user action.

---

## 2. ADB is root-equivalent

`adb shell` runs as the `shell` user, but for practical purposes an authorized
ADB host has near-root control over the user's data:

- It can install/uninstall apps and grant runtime permissions.
- It can read `/sdcard`, logs, and data of debuggable apps.
- It can inject input, capture the screen, and change global settings.
- It can enable wireless debugging and reconnect later if the device remains
  authorized.

Therefore:

- Treat the host computer, the USB cable, and the ADB authorization as one
  trusted unit.
- Do not run Android Desktop on a shared or untrusted machine while a phone is
  authorized. Other local users may be able to talk to the same ADB server.
- Do not expose the ADB server or wireless debugging port to a LAN, VPN, or the
  internet. `adb` itself binds to localhost by default; do not change that.
- Revoke USB debugging authorizations on the phone when the host is retired or
  the phone is sold.
- The app does **not** require root. Running the host app as root/Administrator
  adds risk without benefit and is unsupported.

Android Desktop binds its reverse-tunnel listener to `127.0.0.1` on an ephemeral
port and removes the `adb reverse` mapping on clean shutdown. The device
initiates the connection to the host through the reverse tunnel; the host does
not accept inbound connections from the network.

---

## 3. Trust boundaries

```
[Untrusted]                    [Trusted after user action]         [Trusted]
Internet / LAN  ──X──►  Host OS user + Android Desktop  ──ADB──►  Phone
                              │
                              ├─ Tauri WebView (local assets only)
                              ├─ player process (SDL2)
                              └─ scrcpy server jar (must be verified)
```

| Asset | Why it matters | Primary protection |
|---|---|---|
| Phone user data | Photos, messages, accounts, app data | ADB authorization, local-only host, no exfiltration |
| Screen content | May contain secrets/DRM | Rendered only locally; no recording unless requested; FLAG_SECURE respected |
| ADB private key (`~/.android/adbkey`) | Grants access to authorized devices | OS file permissions; never logged or bundled |
| Host filesystem | Layout, logs, screenshots | User-scoped paths; no secrets in layout |
| Server jar | Executes as shell on the phone | SHA-256 pinning (required; not yet implemented) |
| Installer/update | Runs with user privileges | Code signing, notarization, checksums |
| Clipboard (future) | Passwords, tokens | Opt-in, never logged, clear on disconnect |

---

## 4. Threat model

| # | Threat | Impact | Mitigation | Status |
|---|---|---|---|---|
| T1 | Malicious/compromised host with authorized ADB | Full device compromise | User-controlled authorization; revoke when done; do not use shared hosts | User responsibility |
| T2 | Network attacker on wireless ADB | Full device compromise | Prefer USB; trusted network; pairing; disable wireless debugging after use | Documented; not enforced |
| T3 | Tampered `scrcpy-server.jar` in install dir or repo | Code execution as shell on phone | Pin SHA-256; verify before push; signed installers | **Not implemented — release blocker** |
| T4 | Compromised WebView invokes privileged commands | Arbitrary ADB operations via IPC | Local assets, strict CSP, no remote navigation, minimal capabilities, remove `adb_path` input | Partial: `csp: null`, `adb_path` accepted |
| T5 | Log leakage of serials, package names, device name | Privacy loss in bug reports | Redaction, structured logs, opt-in diagnostics | **Not implemented** |
| T6 | Orphaned reverse tunnel/server after crash | Device remains reachable/listening; confusion | RAII cleanup on normal exit; startup cleanup planned | Partial |
| T7 | Malicious installer/update | Host compromise | Code signing, notarization, signed updater manifest | Not configured |
| T8 | Dependency supply-chain compromise | Host compromise | `Cargo.lock`/`package-lock.json`, `--locked`/`npm ci`, audit, SBOM | Lockfiles present; audit/SBOM pending |
| T9 | Clipboard/file transfer exfiltration (future) | Secret leakage | Opt-in, size/type limits, no logging, explicit destination | Not implemented |
| T10 | DRM bypass attempt | Legal/ToS violation | Do not bypass; document black frames as expected | Policy |
| T11 | Root/Shizuku misuse (optional future) | Elevated device access | Opt-in, scoped APIs, no shell, explicit warning | Not implemented |
| T12 | Host user runs app elevated | Larger blast radius | Refuse/warn when elevated; document no-root requirement | Documented; not enforced |

Out of scope: a physically compromised phone, a malicious Android app with
existing shell/root access, and a compromised OS/kernel on the host.

---

## 5. Server jar integrity (release blocker)

Every session pushes a jar to `/data/local/tmp/scrcpy-server.jar` and executes
it with `app_process` as shell. If that file is replaced on the host or in the
repository, the phone runs attacker-controlled code.

**Current behavior (implemented):** `ScrcpySession::start` calls
`integrity::verify_server_jar` *before* `adb push`. The hash is pinned as
`SCRCPY_SERVER_SHA256` in `crates/scrcpy-engine/src/integrity.rs`; a missing,
unreadable, or mismatched jar aborts session start with an actionable error.
After the push, the device-side copy is checked with `adb shell sha256sum`
(`verify_remote_jar`): a mismatch is fatal, a missing `sha256sum` (some OEM
builds) logs a warning. Unit tests cover the pin, a tampered file, a missing
file, the `sha256sum` parser, and assert that both bundled jar copies match the
pin.

**Expected SHA-256 (scrcpy 4.1 jar in this repository):**

```
deacb991ed2509715160ffdc7907e47b4160eb30d1566217e9047fd5b8850cae  scrcpy-server-v4.1.jar
```

Both copies must match:

```
assets/scrcpy-server-v4.1.jar
app/src-tauri/resources/scrcpy-server-v4.1.jar
```

Manual verification:

```bash
sha256sum assets/scrcpy-server-v4.1.jar \
          app/src-tauri/resources/scrcpy-server-v4.1.jar
```

Required implementation before 1.0:

1. [x] Embed the expected hash as a constant in `scrcpy-engine`.
2. [x] Compute the hash of the resolved jar **before** `adb push`; refuse on
   mismatch with an actionable error.
3. [x] Compare `adb shell sha256sum /data/local/tmp/scrcpy-server.jar` after
   the push (best-effort warning if the device lacks `sha256sum`).
4. [x] Fail closed if the file cannot be read or the hash differs.
5. [x] Cover both the resource-dir path and the development fallback path
   (`resolve_server_jar` verifies in both places; the session verifies again).
6. [x] Unit tests with a known fixture, a tampered fixture, and both bundled
   copies.
7. [ ] Sign the installer so the embedded jar cannot be swapped at rest.

Do not "download the latest scrcpy server at runtime"; that turns a supply-chain
pin into a remote-code-execution channel.

---

## 6. No shell exposure

The Tauri IPC surface is fixed and typed:

| Command | Argument validation |
|---|---|
| `list_devices` | Optional `adb_path`, allowlisted (see below) |
| `list_packages` | `serial`, `third_party_only`, optional `adb_path` |
| `run_probe` | Typed numbers and package name, optional `adb_path` |
| `launch_player` | Typed numbers, package name, optional `adb_path` |
| `launch_desktop` | Typed numbers, package list, optional `adb_path` |
| `list_apps` | serial, third-party flag; helper dex hash-pinned |
| `device_info` / `read_logcat` / `clear_logcat` | serial; package filter validated; line/level capped |
| `adb_wireless_pair` / `adb_wireless_connect` / `adb_disconnect` | `host:port` validated; pairing code digits only |
| `app_package_info` / `force_stop_app` / `clear_app_data` | package validated (alphanumeric, `.`, `_`) |
| `pull_apk` / `install_apk` | package validated; APK path is a user-selected file passed as an argv |
| `capture_screenshot` | serial only; writes to the user's Pictures directory |
| `dump_ui_hierarchy` / `dump_view_hierarchy` | serial only; fixed `uiautomator dump` / `dumpsys activity top` commands, View dump capped at 4 MiB |
| `capture_ui_snapshot` | serial + validated package; snapshot RPC binds loopback only and uses a 32 MiB payload cap |
| `perf_prepare` / `perf_sample` | package, UID and SurfaceFlinger layer validated; fixed `cmd package`, `dumpsys gfxinfo/battery/cpuinfo/meminfo/batterystats` and `SurfaceFlinger --latency` commands only |
| `perf_launch` | package validated; user-initiated `am force-stop`, `input keyevent HOME` and `am start -W` only |
| `list_players` / `close_player` / `focus_player` | PID only |

There is no `run_command`, `shell`, or arbitrary-file command. The engine's
`Adb::shell` is internal. Dynamic values inserted into shell command strings are
restricted to validated package/component characters:

- package: ASCII alphanumeric, `.`, `_`
- component: ASCII alphanumeric, `.`, `/`, `_`, `$`, `-`

Other commands use fixed strings or numeric values passed as separate `Command`
arguments, not through a shell. This prevents shell metacharacter injection.

**`adb_path` allowlist (implemented):** the optional `adb_path` still crosses
the WebView boundary, but `Adb::validated` accepts only `adb` / `adb.exe` (bare
name, resolved via `PATH`) or a path to an existing file with one of those
names. Arbitrary executables are rejected before `Command::spawn`, and the
validated path is what gets forwarded to the player sidecar, which validates it
again. The player binary itself is always the bundled sidecar; no player path
is accepted from the WebView.

**WebView hardening (implemented):**

- Strict CSP in `tauri.conf.json`: `default-src 'self'`, `script-src 'self'`,
  no remote `connect-src` (only Tauri IPC), `object-src 'none'`,
  `frame-ancestors 'none'`, `form-action 'none'`. A separate `devCsp` allows
  only the Vite dev server during development.
- The main window is created in Rust with `on_navigation` allowing only the
  local Tauri origin (plus `localhost` in debug builds) and
  `on_new_window` denying every `window.open`.
- Capabilities grant **no** core permissions (`permissions: []`): the frontend
  only calls app-defined commands through `invoke`, so it needs none. Keep it
  that way — do not add `core:default` back without a concrete need.
- `withGlobalTauri` stays disabled; only local, bundled assets are served.

---

## 7. Logging and redaction

Current logging is development-grade:

- `tracing` writes to stderr at `info`.
- scrcpy's stdout/stderr is forwarded, including serials, display IDs, package
  names, codec details, and possibly the 64-byte device name.
- ADB errors include command stderr and partial stdout.
- No screen frames, clipboard contents, or ADB private keys are logged.
- The only file written for diagnostics is a local panic record (message,
  source location, backtrace) under the user's state directory; it is never
  uploaded and contains no frames, clipboard text, or ADB keys.

The on-device app metadata helper dex is pinned the same way as the scrcpy jar
(`HELPER_SHA256` in `app/src-tauri/src/lib.rs`) and verified before every push.

**No automatic redaction exists.** Until it does:

- Do not paste raw logs publicly without removing serials, IP addresses,
  device names, package names, and file paths.
- Never attach `~/.android/adbkey`, `adbkey.pub`, or a full `adb bugreport`.
- Diagnostic export (planned) must be explicit, previewable, and redacted:
  hash serials, normalize home paths, strip command output that may contain
  personal data, and exclude screen content by default.

Release requirements:

- Structured logs with levels; default `warn` for release, opt-in `info`/`debug`.
- Redact serials (stable hash with a per-install salt is acceptable), IPs,
  package names when they are third-party, and user paths.
- Never log clipboard contents, typed text, or frame data.
- Rotate and cap log size if files are added.
- Provide "Clear logs" and "Export diagnostics" actions.

---

## 8. Clipboard, files, and content (future)

- Clipboard sync must be **off by default** or explicitly enabled; clipboard
  data commonly contains passwords and tokens.
- Never write clipboard contents to logs, crash reports, or layout files.
- Clear synced clipboard state on disconnect.
- File transfer must be user-initiated, show source/destination, enforce size
  limits, and never allow the WebView to specify arbitrary device paths.
- Screen recording/screenshot is user-initiated only and must indicate where the
  file is saved.
- DRM/`FLAG_SECURE` content remains black. Do not add bypasses.

---

## 9. Optional Shizuku or root

Neither is required, and neither is implemented. If added:

- Make it strictly opt-in and visibly different from the default ADB path.
- Prefer Shizuku's scoped APIs over a root shell. Never ship a generic `su -c`
  bridge.
- Request the minimum permissions and explain each one.
- Treat the on-device bridge as a separate trust boundary with authentication
  (caller verification, UID checks, nonce).
- Do not weaken the default: a device without Shizuku/root must remain fully
  usable.
- Root mode, if ever supported, should be documented as unsupported/at your own
  risk and never enabled by default.
- Shizuku is Apache-2.0, but its name/package/icon are subject to its project
  policy; do not imply endorsement.

---

## 10. Wireless ADB

Wireless debugging is a network service with the same power as USB ADB.

- Use it only on a trusted network; prefer USB for sensitive devices.
- Android 11+ pairing codes are required; do not reuse pairing ports.
- Disable wireless debugging when finished.
- Never port-forward ADB through a router, VPN, container, or cloud tunnel.
- Android Desktop's own tunnel listener is loopback-only; the wireless hop is
  between the host's ADB server and the phone, created by `adb connect`.
- A dropped/reconnected session must not silently trust a different device with
  the same IP; verify the serial/fingerprint when available.

---

## 11. Host and installer hardening

- Distribute signed installers and signed update manifests.
- Verify SHA-256 checksums before installation.
- Do not request Administrator/root; ADB does not need it.
- Store signing keys offline or in an HSM; never in CI logs or the repository.
- Build with `--locked` and `npm ci`; review dependency changes.
- Keep Rust, Node, Tauri, SDL2, and OpenH264 updated; monitor advisories
  (`cargo audit`, `npm audit`).
- Publish an SBOM and third-party notices with each release.
- Remove debug symbols and development endpoints from release builds.
- The current bundle identifier is a placeholder; set a real reverse-DNS ID
  before signing, so OS permissions/updaters are stable.

---

## 12. Incident response and disclosure

If you find a vulnerability:

- Do **not** open a public issue with exploit details, device serials, or
  personal data.
- Use the repository's private security advisory / maintainer contact channel.
- Include affected version/commit, host OS, Android version/model, reproduction
  steps, and impact.
- Allow time for a fix and coordinated disclosure. Do not test on devices or
  accounts you do not own.

If a release is compromised:

1. Revoke signing/update keys and publish a security advisory.
2. Remove affected artifacts and publish checksums of good builds.
3. Ask users to revoke USB debugging authorizations on affected phones.
4. Ship a fixed build with an incremented version and a signed manifest.
5. Document the root cause and add a regression test.

---

## 13. Pre-release security gate

- [x] Server jar hash pinned and enforced before push (T3)
- [x] `adb_path` allowlisted and re-validated in the player (T4)
- [x] Strict CSP, no remote navigation, empty capability set (T4)
- [ ] Log redaction and opt-in diagnostics (T5)
- [ ] Startup cleanup of stale reverse mappings/server processes (T6)
- [ ] Signed Windows/macOS/Linux artifacts and signed updater manifest (T7)
- [ ] `cargo audit` / `npm audit` clean or triaged (T8)
- [ ] Privacy policy and third-party notices shipped
- [ ] No secrets in repo or CI; release jobs use protected environments
- [ ] Threat model reviewed for any new clipboard/audio/file feature
