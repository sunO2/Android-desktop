# Android Desktop — Tauri shell

This is the Tauri 2 control plane for Android Desktop. It uses the
`scrcpy-engine` crate from `../../crates/scrcpy-engine` and drives the native
player binary (`--desktop` or per-app windows).

## UI

The front end in `src/` is a dependency-free TypeScript module (no UI
framework) with two locales (`en`, `zh-CN`).

- **Overview** — device connection card with USB debugging steps, scan/refresh,
  clear unauthorized / offline / ADB-error states. Primary actions open the
  desktop canvas or a single app window. Live counters and an optional
  diagnostics log (virtual-display probe) sit below.
- **App catalog** — package search, all / third-party filter, multi-select with
  persisted selection, per-app *Open*, and a sticky action bar for launching the
  canvas.
- **Windows** — native player windows with *Focus* / *Close*, empty, loading and
  error states, plus a 3-second refresh while the window is visible.
- **Settings** — canvas size (default 1440×900), per-app virtual display
  (default 960×600) and DPI (240), FPS (30/60), bitrate, language, workspace
  resets. Sizes and DPI apply to new sessions; FPS/bitrate are reserved until the
  backend accepts them (see gaps). Values persist in `localStorage`.

UI state is stored under `android-desktop.*` keys in `localStorage`
(settings, app selection, locale, last device serial). Nothing is uploaded;
all data stays local.

Keyboard: all controls are native buttons, links, inputs or checkboxes with
visible `:focus-visible` rings. Navigation is hash-based (`#overview`,
`#apps`, `#windows`, `#settings`), so the back/forward keys work.

### Build & typecheck

```bash
npm install
npx tsc --noEmit
npm run build
```

Run the desktop shell:

```bash
npm run tauri dev
```

Linux prerequisites:

```bash
sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev \
  libayatana-appindicator3-dev patchelf
```

The engine and CLI probe build without these packages:

```bash
cd ..
cargo run -p probe -- --serial <serial> --frames 5
```

## Tauri commands used

- `list_devices` — `adb devices -l`
- `list_packages(serial, thirdPartyOnly)` — installed package names
- `run_probe` — virtual display + H.264 packet probe
- `launch_player` — one native window per app
- `launch_desktop` — desktop canvas process
- `list_players` — running player windows
- `close_player`, `focus_player`

The UI always passes `adbPath: null`, so the backend uses `adb` from `PATH`.
There is no ADB path picker in this version.

## Known backend / UI gaps

- **FPS and bitrate are not sent yet.** `launch_desktop` currently hardcodes
  `--max-fps 30 --bit-rate 6000000`, and `launch_player` has no rate arguments.
  The Settings values are persisted and reserved, and the UI says so.
- **Layout persistence is missing.** There are no `save_layout` /
  `reset_layout` / `clear_layout` commands, so *Reset window layout* and
  *Clear saved layout* are disabled with an explanatory note. Windows still open
  with the backend's staggered defaults.
- **Desktop canvas process is not managed.** `launch_desktop` returns a PID, but
  that process is not in `list_players`, so it cannot be focused or closed from
  the Windows list. The Overview and Windows pages show the PID and point to the
  canvas window's own title bar.
- **Focus is platform-limited.** On Linux the backend tries `wmctrl` then
  `xdotool`; on Windows focusing is not implemented and returns an error, which
  the UI surfaces as a toast/log entry.
- **Package list only.** `list_packages` returns package names, not labels or
  icons, so the catalog shows package names and a package-derived monogram
  instead of inventing app names.
- The app catalog only refreshes on demand or when the active device changes; it
  does not auto-sync after installing an app on the phone.
- Selection is global (not per device) and can include packages from a previous
  device. Hidden-by-filter selections still count toward the canvas.

## Verified

- `npx tsc --noEmit`
- `npm run build`
- Headless Chrome smoke test against a local IPC mock (not shipped): navigation,
  device scan, catalog filter/search/select, canvas launch, window focus/close,
  settings persistence, locale switch, first-run/unauthorized/error states, and
  keyboard tab order, with no runtime console errors from the app.
