//! Integration harness for the new audio/clipboard modules.
//!
//! `crates/player/src/main.rs` is owned by another workstream, so it does not
//! declare `mod audio;` / `mod clipboard;` yet. To keep `cargo test -p player`
//! meaningful (and to exercise the modules end to end) the sources are
//! included here by path. Once the modules are declared in `main.rs`, this
//! file can stay as the integration-test entry point, or the declarations can
//! be removed.
//!
//! The audio tests decode real Opus packets and never open an audio device;
//! the clipboard tests use in-memory mocks and never touch X11/Wayland.

#![allow(dead_code)]

#[path = "../src/audio.rs"]
mod audio;

#[path = "../src/clipboard.rs"]
mod clipboard;
