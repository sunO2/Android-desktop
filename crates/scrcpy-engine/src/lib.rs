//! A minimal, Shizuku-free scrcpy session engine.
//!
//! The engine talks to a device through the `adb` CLI (v1) and speaks the
//! scrcpy 4.x server protocol. It is intentionally independent from Tauri so
//! the hard part (ADB + virtual display + video stream) can be tested from a
//! plain CLI first.

pub mod adb;
pub mod audio;
pub mod diagnostics;
pub mod error;
pub mod integrity;
pub mod perf;
pub mod protocol;
pub mod session;

pub use adb::{Adb, Device};
pub use audio::{
    read_audio_codec, read_audio_packet, AudioCodec, AudioMetadata, AudioPacket, AudioStreamReader,
    OpusHead,
};
pub use diagnostics::{crash_log_path, install_crash_hook, state_dir};
pub use error::{Error, Result};
pub use integrity::{sha256_file, verify_server_jar, verify_sha256, SCRCPY_SERVER_SHA256};
pub use protocol::{Codec, MediaPacket, VideoSession};
pub use session::{ScrcpySession, SessionConfig};
