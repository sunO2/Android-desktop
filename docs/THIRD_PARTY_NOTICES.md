# Third-Party Notices

Android Desktop is distributed under the terms declared in the repository
(`MIT OR Apache-2.0` for the Rust workspace). It includes or links the
third-party components below. This file is a notice index, **not** a substitute
for the full license texts. Every binary distribution must ship the applicable
license texts and copyright notices.

> This is not legal advice. H.264 patent licensing, font redistribution, and
> Apache NOTICE obligations should be reviewed by counsel before a commercial
> release. See section 7 for known open items. Collected license texts live in
> [`docs/licenses/`](licenses/README.md); a few upstream texts still need to be
> copied from the exact dependency versions at packaging time.

---

## 1. Bundled Android component

### scrcpy server (`scrcpy-server-v4.1.jar`)

- **Project:** scrcpy by Genymobile
- **License:** Apache License 2.0
- **Copyright:** Copyright (C) 2018 Genymobile; contributors
- **Bundled at:** `assets/scrcpy-server-v4.1.jar`,
  `app/src-tauri/resources/scrcpy-server-v4.1.jar`
- **SHA-256:** `deacb991ed2509715160ffdc7907e47b4160eb30d1566217e9047fd5b8850cae`
- **Upstream:** <https://github.com/Genymobile/scrcpy>
- **License text:** <https://www.apache.org/licenses/LICENSE-2.0>

The jar is pushed to the Android device and executed with `app_process` under
the shell user. It is not linked into the host binary. Apache 2.0 requires that
recipients receive a copy of the license, retain copyright/patent/attribution
notices, and are informed of modifications. If the jar is rebuilt or patched,
mark it as modified and publish the corresponding source and notices.

---

## 2. Video, windowing, and text

### SDL2

- **Component:** Simple DirectMedia Layer 2, built through the `sdl2` /
  `sdl2-sys` crates with the `bundled` and `static-link` features
- **License:** zlib License
- **Copyright:** Copyright (C) 1997-2025 Sam Lantinga and SDL contributors
- **Upstream:** <https://www.libsdl.org/>
- **License text:** <https://www.libsdl.org/license.php>
- **Rust bindings:** `sdl2` crate, MIT; `sdl2-sys`, MIT AND Zlib

SDL2 is statically linked into the player. The zlib license requires that the
origin of the software not be misrepresented, that modified versions be marked,
and that the notice is retained. Do not claim SDL2 is an original product of
this project.

### OpenH264

- **Components:** `openh264` 0.9.10 and `openh264-sys2` 0.9.10
- **License:** BSD 2-Clause
- **Copyright:** Copyright (c) 2013, Cisco Systems
- **Upstream:** <https://github.com/cisco/openh264>
- **License text:** <https://github.com/cisco/openh264/blob/master/LICENSE>

OpenH264 is compiled from source and linked into the player. Redistribution must
retain the copyright notice, the list of conditions, and the disclaimer.

**Patent note:** the BSD license grants copyright permissions, not H.264 patent
rights. Cisco's published binary distribution has separate patent arrangements
for binaries obtained from Cisco; this project builds the library from source.
Commercial distributors should evaluate MPEG LA / Access Advance H.264 patent
licensing for their distribution model. This is a business/legal decision, not a
software-license condition.

### fontdue

- **Component:** `fontdue` 0.9.5
- **License:** MIT OR Apache-2.0 OR Zlib (choose one; this project relies on the
  MIT option)
- **Copyright:** Copyright (c) 2019 Joe Johnston and contributors
- **Upstream:** <https://github.com/mooman219/fontdue>

Used to rasterize UI labels and the dock/launcher text.

### DejaVu Sans

- **Component:** `crates/player/assets/DejaVuSans.ttf`
- **License:** DejaVu Fonts License (Bitstream Vera derivative; permissive)
- **Copyright:** Copyright (c) 2003 Bitstream, Inc.; DejaVu changes are in the
  public domain
- **Upstream:** <https://dejavu-fonts.github.io/>
- **License text:** <https://dejavu-fonts.github.io/License.html>

The license permits use, copying, modification, merging, publishing, and
distribution, including in commercial software, provided the copyright and
permission notice are included and the font is not sold by itself. Modified
versions must not use the "Bitstream" or "Vera" names. The font file is bundled
as a resource; the full license text is collected in
[`docs/licenses/DejaVu.txt`](licenses/DejaVu.txt) and must be included in the
installer before release.

---

## 3. Desktop shell

### Tauri

- **Components:** `tauri` 2.x, `tauri-build` 2.x, `@tauri-apps/api` 2.x,
  `@tauri-apps/cli` 2.x
- **License:** MIT OR Apache-2.0 (this project relies on both being available;
  choose one for distribution and include its text)
- **Copyright:** Copyright (c) 2019-2025 Tauri Programme within the Commons
  Conservancy
- **Upstream:** <https://github.com/tauri-apps/tauri>
- **Licenses:** <https://github.com/tauri-apps/tauri/blob/dev/LICENSE_MIT>,
  <https://github.com/tauri-apps/tauri/blob/dev/LICENSE_APACHE-2.0>

The Tauri runtime embeds/links the operating system WebView. Tauri's own code is
MIT/Apache-2.0; the OS WebView is governed by the OS vendor (WebView2,
WKWebView, WebKitGTK). Linux distributions' WebKitGTK packages carry their own
licenses (LGPL-2.1+ and others). This project does **not** statically link
WebKitGTK; it is a system dependency.

---

## 4. Rust dependencies

All direct and transitive Rust dependencies are pinned in `Cargo.lock` and
`app/src-tauri/Cargo.lock`.

### Direct workspace dependencies

| Crate | Version | License |
|---|---|---|
| `anyhow` | 1.x | MIT OR Apache-2.0 |
| `clap` | 4.x | MIT OR Apache-2.0 |
| `thiserror` | 2.x | MIT OR Apache-2.0 |
| `tracing` | 0.1.x | MIT |
| `tracing-subscriber` | 0.3.x | MIT |
| `serde` / `serde_json` | 1.x | MIT OR Apache-2.0 |
| `png` | 0.18.x | MIT OR Apache-2.0 |
| `fontdue` | 0.9.x | MIT OR Apache-2.0 OR Zlib |
| `opus-decoder` | 0.1.x | MIT OR Apache-2.0 |
| `arboard` | 3.x | MIT OR Apache-2.0 |
| `openh264` / `openh264-sys2` | 0.9.x | BSD-2-Clause |
| `sdl2` | 0.39.x | MIT |
| `sdl2-sys` | 0.39.x | MIT AND Zlib |

### Audio and clipboard

Audio and clipboard are enabled in the player. Their third-party dependencies
are:

| Component | License |
|---|---|
| `audiopus` (safe libopus bindings, Linux) | ISC |
| `audiopus_sys` (builds/links libopus, Linux) | MIT |
| libopus (bundled and statically linked on Linux) | BSD-3-Clause; see [`licenses/Opus-BSD-3-Clause.txt`](licenses/Opus-BSD-3-Clause.txt) |
| `opus-decoder` (pure-Rust Opus fallback, RFC 8251) | MIT OR Apache-2.0 |
| `arboard` (host clipboard) | MIT OR Apache-2.0 |
| `x11rb` / `x11rb-protocol` (Linux/X11 clipboard) | MIT OR Apache-2.0 |
| `clipboard-win` / `error-code` (Windows clipboard) | BSL-1.0 |
| SDL2 audio subsystem | zlib (same SDL2 notice above) |

Keep this notice, the libopus BSD text, the BSL-1.0 text, and the
privacy/security review for clipboard contents up to date. Windows and macOS
builds use the pure-Rust fallback until prebuilt libopus binaries are bundled.

### Notable transitive licenses

The dependency graph also contains permissive and weak-copyleft components:

| License family | Examples | Obligations |
|---|---|---|
| MIT / Apache-2.0 / BSD | `libc`, `windows-sys`, `objc2-*`, `brotli`, `num_enum` | Retain copyright and permission notices |
| Zlib / 0BSD | `miniz_oxide`, `zlib-rs`, `foldhash`, `adler2` | Retain notice; mark modifications |
| BSL-1.0 | `clipboard-win`, `error-code` | Retain copyright and permission notice (permissive) |
| ISC | `libloading` | Retain copyright and permission notice |
| Unicode-3.0 | `icu_*`, `unicode-ident`, `zerovec`, `yoke`, `tinystr` | Retain Unicode copyright/permission notice |
| MPL-2.0 | `cssparser`, `cssparser-macros`, `selectors`, `dtoa-short`, `option-ext` | File-level copyleft; see section 5 |

`r-efi` is offered under `MIT OR Apache-2.0 OR LGPL-2.1-or-later`. This project
relies on the MIT/Apache option and does not elect LGPL for it. No dependency is
GPL/AGPL/SSPL.

### Frontend packages

Bundled into the Tauri WebView assets at runtime:

- `three` 0.160.0 — MIT (Three.js, including `OrbitControls` and
  `CSS2DRenderer` examples). License text collected in
  [`docs/licenses/Three.js-MIT.txt`](licenses/Three.js-MIT.txt).
- `@tauri-apps/api` — MIT OR Apache-2.0 (runtime dependency)

Build-time only (not shipped in the application bundle):

- TypeScript — Apache-2.0
- Vite — MIT
- Rolldown — MIT
- Lightning CSS — MPL-2.0 (build tool; generated CSS is not a covered work)
- PostCSS, nanoid, picocolors, picomatch, source-map-js, tinyglobby — MIT
- `@types/three` — MIT (type definitions only)

`npm ci` installs only what `package-lock.json` pins. Run
`scripts/check-licenses.sh` for the current machine-readable inventory.

---

## 5. MPL-2.0 components

`cssparser`, `cssparser-macros`, `selectors`, `dtoa-short`, and `option-ext` are
licensed under the Mozilla Public License 2.0. They arrive through the Tauri
dependency graph and are used unmodified.

MPL-2.0 is **file-level** copyleft, not GPL-style whole-work copyleft. It permits
linking into a larger proprietary work provided that:

- the MPL-covered source files remain under MPL-2.0;
- recipients are informed where to obtain that source;
- modifications to MPL-covered files are made available under MPL-2.0.

This project does not modify these crates. If you patch them, publish the
patched files and keep the notices. Include the MPL-2.0 text and source
availability statement in the distribution.

---

## 6. No GPL code

The following projects are **reference only** for architecture, protocol
research, and UX comparison:

- Dextop
- MagicDesk
- xdesk
- Termux:X11
- YoukiDEX

No source code from these projects is copied, linked, vendored, or translated
into Android Desktop. They are not dependencies. This repository contains no
GPL, AGPL, or SSPL-licensed dependency in either Cargo workspace, and no GPL
code is linked into the closed-source product.

Related clarifications:

- **scrcpy** is Apache-2.0, not GPL.
- **Shizuku** is Apache-2.0; it is not required or bundled. Its name, package,
  and icon are subject to its project policy; no endorsement is implied.
- **FFmpeg** is **not** linked. If it is added later, use an LGPL build (do not
  enable `--enable-gpl` or `--enable-nonfree`), link dynamically where required,
  and provide the LGPL source/offer. GPL builds are incompatible with a
  closed-source distribution.
- **ADB / Android Platform Tools** are not redistributed by this project. Users
  install them under Google's terms. If a release bundles `adb`, review the
  Android SDK license and redistribution terms separately.

Run `./scripts/check-licenses.sh` to verify the current lockfiles. The script
fails on GPL/AGPL/SSPL and reports unknown or review-needed licenses.

---

## 7. Distribution obligations and open items

Before shipping binaries:

- [ ] Include this notice and the full text of every license above.
- [ ] Include scrcpy's Apache-2.0 LICENSE and any NOTICE from the jar's source
      release; mark any modifications.
- [ ] Include SDL2's zlib notice and OpenH264's BSD-2-Clause text.
- [ ] Include the DejaVu font license text with the bundled font.
- [ ] Include Tauri's MIT or Apache-2.0 text and the chosen license for the
      project's own code.
- [ ] Include MPL-2.0 text and source-availability information for the
      MPL-covered crates.
- [ ] Include Unicode-3.0, ISC, BSL-1.0 (clipboard-win/error-code), Zlib/0BSD,
      and other transitive notices from the exact locked versions.
- [ ] Verify the exact dependency inventory at release time with
      `cargo metadata` and `npm ls`; this document is a summary, not a
      generated bill of materials.
- [ ] Obtain legal review of H.264 patent licensing for OpenH264 and the
      device-side encoder.
- [ ] Confirm no GPL/AGPL code has entered the tree (scan plus code review).
- [ ] Publish an SBOM and SHA-256 checksums with the release.

Open compliance risks:

1. **H.264 patents** — software licenses do not grant patent rights; commercial
   distribution may require a patent pool license.
2. **Apache NOTICE retention** — scrcpy/Tauri notices must be preserved and
   shipped.
3. **MPL source availability** — distributors must be able to point recipients
   at the unmodified crate sources and any modifications.
4. **Font license file placement** — the DejaVu license text is collected in
   `docs/licenses/DejaVu.txt`; include it in the installer even though the font
   itself is permissively licensed.
5. **Project license texts** — root `LICENSE`, `LICENSE-MIT`, and
   `LICENSE-APACHE` are present; confirm the copyright holder and chosen
   licensing model with the project owner before commercial distribution.
