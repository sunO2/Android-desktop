# Build and Package

This document describes how to build Android Desktop from source on Linux,
Windows, and macOS, and what a release package must contain.

The repository is split into three build units:

| Unit | Location | Notes |
|---|---|---|
| Rust workspace | `Cargo.toml` | `scrcpy-engine`, `probe`, `player`; no WebKit dependency |
| Frontend | `app/` | Vanilla TypeScript + Vite |
| Tauri shell | `app/src-tauri/` | Separate Cargo workspace; needs OS WebView packages |

The app metadata helper (`helper/`, built into
`assets/android-desktop-helper.dex`) is prebuilt and committed, so normal builds
do not need the Android SDK. To rebuild it after editing the Java source, run
`./scripts/build-helper.sh`; it needs `javac` and an Android SDK with
`build-tools` (`d8.jar`) and a platform `android.jar` (set `ANDROID_HOME`). The script prints the SHA-256 and automatically updates
`HELPER_SHA256` in `app/src-tauri/src/lib.rs`; a Tauri unit test fails if the
checked-in dex and the pin drift apart.

The Tauri shell is deliberately **not** a member of the root workspace. On
Linux it needs `webkit2gtk-4.1` / `librsvg2-dev`, which are OS packages rather
than Rust crates. The engine, probe, and player build without them.

> **Status:** no signed installers are published yet. The commands below
> produce development and unsigned release builds.

---

## 1. Toolchain versions

| Tool | Version |
|---|---|
| Rust | Workspace MSRV: **1.75**. Tauri shell: **1.85+** (edition 2024). Use current stable (tested with 1.92). |
| Cargo | Same toolchain as Rust |
| Node.js | **20 LTS or newer** (tested with 22) |
| npm | 10+ (ships with Node 20/22) |
| Android Platform Tools | 35+ recommended; `adb` must be on `PATH` |
| CMake | 3.20+ (SDL2 and OpenH264 build from source) |
| NASM | 2.15+ on x86_64 (OpenH264 assembly) |
| C/C++ compiler | GCC/Clang/MSVC, C11/C++14 capable |
| Autoconf / Automake / Libtool / Make | Linux audio build: compiles the bundled libopus |

Useful runtime environment variables while developing:

| Variable | Effect |
|---|---|
| `ANDROID_DESKTOP_ROUTE=tools` | Open a specific Tauri route on launch (overview/apps/windows/inspector/perf/tools/settings) |
| `ANDROID_DESKTOP_SCRCPY_LOG=verbose` | Ask the scrcpy server for verbose logs |
| `ANDROID_DESKTOP_PLAYER=/path/to/player` | Override the player sidecar path |
| `ANDROID_DESKTOP_SCREENSHOT=/path.png` | Capture the desktop canvas after a few seconds (CI/docs) |

There is currently no `rust-toolchain.toml`. Release builds should pin a
specific stable version in CI and record it in the release notes.

Install Rust:

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
rustup default stable
rustc --version
```

---

## 2. Linux

Tested on Ubuntu 22.04/24.04 with X11 and XWayland. Debian/Ubuntu packages:

```bash
sudo apt update
sudo apt install -y \
  build-essential curl wget file pkg-config libssl-dev \
  libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev \
  libayatana-appindicator3-dev libxdo-dev patchelf \
  cmake nasm libasound2-dev libudev-dev \
  autoconf automake libtool \
  android-tools-adb
```

Notes:

- `libwebkit2gtk-4.1-dev` is required by Tauri 2. Older distros may only ship
  `4.0`; Tauri 2 needs `4.1`. Use a newer distribution or a Tauri-supported
  container.
- `libasound2-dev` and `libudev-dev` are needed by the bundled SDL2 build.
- `patchelf` is used by Tauri's AppImage bundler.
- `autoconf`, `automake`, `libtool` and `make` build the bundled libopus
  (`audiopus_sys`) that decodes audio in real time. The result is linked
  statically, so installed players need no `libopus.so` at runtime.
- On Windows and macOS the player currently falls back to the pure-Rust Opus
  decoder; audio works but uses noticeably more CPU. Shipping prebuilt libopus
  for those platforms is tracked in the release checklist. `audiopus` is a
  Linux-only dependency, so macOS does not need autotools or a system libopus
  to compile.
- If the player window does not appear on macOS, the audio handshake now times
  out after 5 seconds and the player retries video-only. See
  `docs/TROUBLESHOOTING.md` section 9.1.
- `wmctrl` or `xdotool` is optional; it powers the Tauri **Focus** button on
  Linux.
- Wayland sessions need XWayland. SDL may still prefer X11; force it with
  `SDL_VIDEODRIVER=x11` for diagnosis.

Build:

```bash
git clone <repository> android-desktop
cd android-desktop

# Engine, probe, native player (bundled SDL2 + OpenH264 are compiled once)
cargo build --release --locked -p probe -p player

# Tauri shell
cd app
npm ci
npm run build                  # tsc + vite
npm run tauri:build            # sidecar + frontend + deb/rpm/AppImage
# or, for a self-contained binary without installers:
npm run tauri build -- --no-bundle
```

Launcher note: a plain `cargo build` of the Tauri shell uses `devUrl` and needs
the Vite dev server (`npm run tauri dev`). The bundled release embeds
`frontendDist` from `app/dist`.

Minimum runtime libraries for the Tauri binary: GTK 3, WebKitGTK 4.1, librsvg,
and the AppIndicator library if tray support is enabled. SDL2 and OpenH264 are
statically linked, so the host does not need matching versions.

---

## 3. Windows

Recommended: Windows 10/11 x86_64, Visual Studio 2022 Build Tools, WebView2
Runtime (included in Windows 11; Evergreen runtime on Windows 10).

Install:

1. **Visual Studio Build Tools** with **Desktop development with C++** and the
   Windows 10/11 SDK. Install the MSVC v143 toolset and a Windows SDK.
2. **Rust** with the MSVC toolchain:
   ```powershell
   rustup default stable-msvc
   ```
3. **CMake** and **NASM**:
   ```powershell
   winget install Kitware.CMake
   winget install NASM.NASM
   ```
   Ensure both are on `PATH` in the shell that runs Cargo.
4. **Node.js 20+**.
5. **Android Platform Tools**; add the folder containing `adb.exe` to `PATH`.
   Install the Google USB driver for Pixel/Nexus, or the OEM driver otherwise.
6. **WebView2 Runtime** if missing:
   `winget install Microsoft.EdgeWebView2Runtime`.

Build (PowerShell):

```powershell
cd android-desktop
cargo build --release --locked -p probe -p player

cd app
npm ci
npm run build

# Stage the sidecar manually (scripts/build-sidecar.sh needs bash/Git Bash):
New-Item -ItemType Directory -Force src-tauri\binaries | Out-Null
Copy-Item ..\target\release\player.exe `
  src-tauri\binaries\player-x86_64-pc-windows-msvc.exe -Force
npm run tauri build
```

Alternatively, run `npm run tauri:build` from **Git Bash** (or another bash),
which invokes `scripts/build-sidecar.sh`. A plain `cmd.exe`/PowerShell npm
script cannot execute the bash sidecar helper.

Artifacts normally appear in `app/src-tauri/target/release/bundle/msi/` and
`.../nsis/`. The Tauri CLI downloads WiX/NSIS on first use, so the build machine
needs network access or a warm cache.

Windows-specific checks:

- Build from a path without non-ASCII characters if the C toolchain or WiX
  fails. Long paths should be enabled.
- The SDL2 and OpenH264 builds require the MSVC environment; use a **Developer
  Command Prompt** if CMake cannot find `cl.exe`.
- Do not run the app as Administrator. ADB does not need elevation, and the
  player should not inherit elevated privileges.

---

## 4. macOS

Requirements: macOS 12+, Xcode Command Line Tools, Rust, Node 20+, CMake, NASM,
and `adb` (Android Platform Tools). The Tauri app searches `ANDROID_SDK_ROOT`,
`ANDROID_HOME`, `~/Library/Android/sdk/platform-tools`, `/opt/homebrew/bin` and
`/usr/local/bin` when launched from Finder, but a custom location should be
exported through one of those variables or launched from a terminal.

```bash
xcode-select --install
brew install cmake nasm pkg-config
brew install --cask android-platform-tools
rustup default stable
```

Build:

```bash
cd android-desktop
# Keep SDL2/CMake and Rust on the same macOS deployment target. The sidecar
# script also defaults this to 12.0 if it is unset.
export MACOSX_DEPLOYMENT_TARGET=12.0

# Important after changing the deployment target or pulling this fix:
# remove cached SDL2 objects built for the old target.
cargo clean -p sdl2-sys

cargo build --release --locked -p probe -p player

cd app
npm ci
npm run build
npm run tauri:build
```

If the linker reports an object file was built for a newer macOS version than
the one being linked (for example `13.6` vs `10.12`), clean the cached SDL2
build (`cargo clean -p sdl2-sys`, or a full `cargo clean`) and rebuild with one
consistent `MACOSX_DEPLOYMENT_TARGET` value. `tauri.conf.json` sets the bundled
macOS minimum system version to `12.0`; override both the environment and
`bundle.macOS.minimumSystemVersion` if you need a different minimum.

For Apple Silicon, build on Apple Silicon; for Intel, build on Intel. A
universal binary requires both Rust targets and careful lipo/`cargo tauri`
configuration:

```bash
rustup target add x86_64-apple-darwin aarch64-apple-darwin
# Native per-architecture builds are the supported path for now.
```

Artifacts appear in `app/src-tauri/target/release/bundle/dmg/` and `.../macos/`.

macOS checks:

- Gatekeeper blocks unsigned apps. Sign and notarize before distribution
  (section 8).
- The app needs no special USB entitlement; it talks to the `adb` process, not
  directly to USB.
- The app searches common Android SDK/platform-tools locations when launched
  from Finder, so a standard `brew install --cask android-platform-tools` or
  SDK install works. For a custom location, export `ANDROID_SDK_ROOT` /
  `ANDROID_HOME`, or launch from a terminal where `adb` is on `PATH`.
- The macOS CI job builds the Rust workspace, frontend and a no-bundle Tauri
  app; signed/notarized DMG verification is still a release-only step.

---

## 5. Sidecar expectations

A release install must be self-contained. The repository now stages the player
as a Tauri sidecar:

```bash
cd app
npm run sidecar        # builds player and copies it to src-tauri/binaries/
npm run tauri:build    # sidecar + frontend + bundle
```

`scripts/build-sidecar.sh` copies
`target/release/player` to
`app/src-tauri/binaries/player-<target-triple>[.exe]`, which matches
`bundle.externalBin: ["binaries/player"]` in `tauri.conf.json`. This is the
supported packaging path. The helper is bash-based; on Windows use Git Bash or
copy `player.exe` manually as shown above.

Runtime resolution in `app/src-tauri/src/lib.rs` is still development-oriented:

1. `ANDROID_DESKTOP_PLAYER` environment variable, if it points to a file;
2. `<repo>/target/release/player`;
3. `<repo>/target/debug/player`;
4. `player` (`player.exe` on Windows) on `PATH`.

The bundled sidecar sits next to the main executable, so step 4 only works if
the app is launched with the install directory on `PATH` (or on Windows, from
that directory). **Before release, the backend must resolve the sidecar
relative to the running executable or via Tauri's sidecar API.** Do not depend
on the source tree, Cargo target directory, `PATH`, or environment variables in
a production install. Track this as a release blocker and test it from a clean
install.

The scrcpy server jar is already a bundled resource:

```
app/src-tauri/resources/scrcpy-server-v4.1.jar
```

`tauri.conf.json` maps `resources/scrcpy-server-v4.1.jar` into the bundle.
`resolve_server_jar` looks in the Tauri resource directory, then the
development path. The file must be present in every installer.

The sidecar and resource are version-coupled:

- `player` speaks the scrcpy protocol implemented by `scrcpy-engine`.
- The server jar version must match `SessionConfig::server_version` (`4.1`) and
  the expected SHA-256 in [SECURITY.md](SECURITY.md).
- Bumping any of these requires re-running the device matrix.

---

## 6. Tests and quality gates

From the repository root:

```bash
cargo fmt --all -- --check
cargo test --workspace --locked
cargo clippy --workspace --all-targets -- -D warnings   # recommended, not yet enforced
cargo build --release --workspace --locked

cd app
npm ci
npm run build
```

Useful one-shot script:

```bash
./scripts/smoke-test.sh
```

License scan (requires `cargo`, `python3`, and Node/npm):

```bash
./scripts/check-licenses.sh
```

The player has a headless mode that works over SSH/CI:

```bash
SDL_VIDEODRIVER=dummy cargo run -p player -- --help
SDL_VIDEODRIVER=dummy cargo run -p player -- --serial <serial> --headless --frames 5
```

The second command needs a device. CI only runs `--help` and unit tests.

---

## 7. Reproducible builds

- Always use `--locked` with Cargo. Commit `Cargo.lock` and
  `app/package-lock.json`.
- Use `npm ci`, never `npm install`, in release automation.
- Pin the Rust toolchain and Node version in CI (`rust-toolchain.toml` is
  recommended; pin `node-version` in the workflow).
- Record the OS image, toolchain versions, and git commit in the release notes.
- Build each platform on its native OS. Cross-compiling SDL2/OpenH264/WebKit is
  not supported by this project.
- Publish SHA-256 checksums for every installer and sidecar.
- Do not embed build-machine paths or secrets; strip symbols in release
  profiles (already configured).
- Generate an SBOM (for example `cargo cyclonedx` and `npm sbom`) when the
  release process is finalized.

---

## 8. Release signing

Signing keys and certificates are **never** committed and never available to
pull-request builds. Use an offline or access-controlled CI environment.

### Windows

- Obtain an OV/EV code-signing certificate (hardware token or cloud HSM).
- Sign `android-desktop.exe`, the bundled `player.exe`, and the MSI/NSIS
  installers with `signtool` and a trusted timestamp server.
- Tauri can sign bundles through its Windows signing configuration; keep the
  certificate thumbprint and timestamp URL in CI variables, not the repository.
- Verify with `signtool verify /pa /v <file>` and test on a clean VM.

### macOS

- Enroll in the Apple Developer Program; create a **Developer ID Application**
  certificate.
- Enable the hardened runtime; sign the app and the sidecar player with the
  same identity and appropriate entitlements.
- Notarize with `notarytool` and staple the ticket to the DMG/app.
- Verify with `codesign --verify --deep --strict`, `spctl --assess`, and
  `stapler validate`.
- Do not ship an ad-hoc signed build as a release.

### Linux

- Build `.deb` and `.AppImage` on the oldest supported distribution.
- Sign the AppImage (embedded signature or detached `.sig`) and publish a
  detached GPG signature plus SHA-256 for every artifact.
- If hosting an APT repository, sign the repository metadata; do not rely on
  HTTPS alone.
- Document the public key fingerprint in the release notes.

### Tauri updater (future)

If auto-update is enabled, Tauri requires a separate minisign key pair. Keep the
private key offline, publish only the public key in the app configuration, and
set `TAURI_SIGNING_PRIVATE_KEY` / `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` only in
the protected release job. Never print the key or passphrase. Updater manifests
must be signed and served over HTTPS.

---

## 9. Packaging checklist

For each platform, the installer must contain:

- [ ] Main Tauri executable
- [ ] `player` sidecar (target-triple naming, executable bit preserved)
- [ ] `scrcpy-server-v4.1.jar` resource with the expected hash
- [ ] Icons, desktop entry/Start menu shortcut, uninstaller
- [ ] License and third-party notices ([THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md))
- [ ] Privacy policy ([PRIVACY.md](PRIVACY.md))
- [ ] Version, commit hash, and build date discoverable in the app/installer
- [ ] No debug symbols, target directories, `.env` files, signing keys, or
      `node_modules`
- [ ] Correct architecture label (x86_64/aarch64/universal)

Test install, launch, upgrade, repair, and uninstall on a clean VM for every
supported OS. See [RELEASE_CHECKLIST.md](RELEASE_CHECKLIST.md).
