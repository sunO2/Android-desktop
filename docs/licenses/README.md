# License texts for distribution

Every binary installer must include the full license texts for the components it
contains. This directory collects the texts that are not already at the
repository root or in an upstream package.

| File | Component | Applies to |
|---|---|---|
| `../../LICENSE-MIT`, `../../LICENSE-APACHE` | Android Desktop | Project code |
| `SDL2.txt` | SDL2 | Bundled player |
| `OpenH264-BSD-2-Clause.txt` | OpenH264 | Bundled player |
| `DejaVu.txt` | DejaVu Sans | Bundled font |
| `Three.js-MIT.txt` | Three.js (three, OrbitControls, CSS2DRenderer) | Bundled frontend JS |
| `MPL-2.0.txt` | cssparser, selectors, dtoa-short, option-ext, lightningcss | Host app / build |
| `../THIRD_PARTY_NOTICES.md` | All components | Notice index |

Not stored here because they are generated or owned by the upstream package:

- scrcpy Apache-2.0 text and NOTICE: obtain from the scrcpy release matching
  `scrcpy-server-v4.1.jar`; the canonical Apache text is
  `../../LICENSE-APACHE`.
- Tauri MIT/Apache-2.0: use the texts from the `tauri` crate release (or the
  project root texts).
- serde, clap, anyhow, thiserror, tracing, png, fontdue, opus-decoder, arboard,
  x11rb, and transitive crates: copy the `LICENSE*` files from the exact
  versions in `Cargo.lock`.
- Unicode-3.0, ISC, BSL-1.0 (clipboard-win/error-code), Zlib/0BSD notices, and
  other transitive notices: copy from the exact crate versions in `Cargo.lock`.
- npm build tooling: not shipped in the app; still collect notices if the
  installer contains the frontend build tool or source.

A release script should assemble these texts into the installer's
`licenses/` directory and verify that every entry in
`docs/THIRD_PARTY_NOTICES.md` has a corresponding file. The metadata scanner
(`scripts/check-licenses.sh`) lists the exact inventory; it does not copy texts.
