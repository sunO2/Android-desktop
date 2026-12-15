//! scrcpy clipboard / device-message support.
//!
//! The scrcpy *control* socket is bidirectional: input events and clipboard
//! updates are written by the client, while clipboard changes and
//! acknowledgements are pushed by the device. This module implements the
//! clipboard half of that protocol and keeps the host operating system
//! clipboard in sync through a small trait, so the logic is testable on a
//! headless machine (no X11/Wayland required).
//!
//! # Wire formats
//!
//! Device → client messages (`DeviceMessage`), first byte is the type:
//!
//! | type | name             | payload                                      |
//! |------|------------------|----------------------------------------------|
//! | 0    | `CLIPBOARD`      | `u32 len` + UTF-8 text (scrcpy 2.x+)         |
//! | 1    | `ACK_CLIPBOARD`  | `u64 sequence`                               |
//! | 2    | `UHID_OUTPUT`    | `u16 id`, `u16 len`, `len` bytes              |
//! | 8    | `GET_CLIPBOARD`  | `u8 copyKey` (0 none, 1 copy, 2 cut)         |
//! | 9    | `SET_CLIPBOARD`  | `i64 sequence`, `u8 paste`, `u32 len`, text  |
//!
//! Client → device messages (`ClientMessage`):
//!
//! | type | name            | payload                                       |
//! |------|-----------------|-----------------------------------------------|
//! | 8    | `GET_CLIPBOARD` | `u8 copyKey`                                  |
//! | 9    | `SET_CLIPBOARD` | `i64 sequence`, `u8 paste`, `u32 len`, text   |
//!
//! Types 8/9 are the scrcpy *control* messages (`ControlMessage` types 8 and
//! 9). scrcpy's real device → client clipboard push is type 0; type 9 is
//! accepted in both directions because several scrcpy forks and older
//! integrations send the richer `SET_CLIPBOARD` layout to the host. Both are
//! parsed and handled.
//!
//! # Integration
//!
//! [`ClipboardWorker::spawn`] owns a cloned read handle of the control socket
//! and writes messages through any [`Write`] (for example a control-stream
//! clone, or a `LockedWriter` shared with the input thread). It never touches
//! the host clipboard until a message actually arrives, so headless tests can
//! use [`MessageReader`] + [`ClipboardBridge`] with a mock clipboard.
// This module is a self-contained API surface: the player uses part of
// it, while diagnostics, tests and future UI keep the rest available.
#![allow(dead_code)]

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use tracing::{debug, info, warn};

/// Maximum size of one control message, matching scrcpy (`1 << 18`).
pub const MAX_MESSAGE_SIZE: usize = 1 << 18; // 256 KiB

/// Device → client `CLIPBOARD` type.
pub const DEVICE_MSG_CLIPBOARD: u8 = 0;
/// Device → client `ACK_CLIPBOARD` type.
pub const DEVICE_MSG_ACK_CLIPBOARD: u8 = 1;
/// Device → client `UHID_OUTPUT` type (not clipboard related).
pub const DEVICE_MSG_UHID_OUTPUT: u8 = 2;
/// Client → device and device → client `GET_CLIPBOARD` type.
pub const MSG_GET_CLIPBOARD: u8 = 8;
/// Client → device and device → client `SET_CLIPBOARD` type.
pub const MSG_SET_CLIPBOARD: u8 = 9;

/// `copyKey` value: no copy/cut shortcut (plain paste).
pub const COPY_KEY_NONE: u8 = 0;
/// `copyKey` value: Ctrl+C / copy.
pub const COPY_KEY_COPY: u8 = 1;
/// `copyKey` value: Ctrl+X / cut.
pub const COPY_KEY_CUT: u8 = 2;

/// Maximum UTF-8 text length for a `SET_CLIPBOARD` control message
/// (`type: 1 byte; sequence: 8 bytes; paste flag: 1 byte; length: 4 bytes`).
pub const MAX_SET_CLIPBOARD_LEN: usize = MAX_MESSAGE_SIZE - 14;
/// Maximum UTF-8 text length for a device `CLIPBOARD` message (`type + len`).
pub const MAX_DEVICE_CLIPBOARD_LEN: usize = MAX_MESSAGE_SIZE - 5;

/// The `copyKey` field of a `GET_CLIPBOARD` message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyKey {
    /// Plain clipboard read (paste).
    None,
    /// Copy (Ctrl+C) was requested.
    Copy,
    /// Cut (Ctrl+X) was requested.
    Cut,
    /// A value this client does not know; preserved for forward compatibility.
    Other(u8),
}

impl CopyKey {
    pub fn from_u8(value: u8) -> Self {
        match value {
            COPY_KEY_NONE => Self::None,
            COPY_KEY_COPY => Self::Copy,
            COPY_KEY_CUT => Self::Cut,
            other => Self::Other(other),
        }
    }

    pub fn as_u8(self) -> u8 {
        match self {
            Self::None => COPY_KEY_NONE,
            Self::Copy => COPY_KEY_COPY,
            Self::Cut => COPY_KEY_CUT,
            Self::Other(value) => value,
        }
    }

    /// Whether this key represents an explicit copy/cut action.
    pub fn is_copy(self) -> bool {
        matches!(self, Self::Copy | Self::Cut)
    }
}

/// A message pushed by the device on the control socket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceMessage {
    /// Type 0: the device clipboard changed (`CLIPBOARD`).
    Clipboard { text: String },
    /// Type 1: the device applied a `SET_CLIPBOARD` we sent (`ACK_CLIPBOARD`).
    AckClipboard { sequence: u64 },
    /// Type 2: raw UHID output (keyboard/mouse passthrough); ignored by the
    /// clipboard bridge but parsed so the stream stays framed.
    UhidOutput { id: u16, data: Vec<u8> },
    /// Type 9: richer clipboard push (sequence + paste flag + text).
    SetClipboard {
        sequence: u64,
        paste: bool,
        text: String,
    },
    /// Type 8: the device asks for the host clipboard.
    GetClipboard { copy_key: CopyKey },
}

/// Result of parsing a buffer that may contain a partial message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseOutcome {
    /// A full message and the number of bytes it consumed.
    Complete(DeviceMessage, usize),
    /// The buffer does not contain a complete message yet.
    Incomplete,
}

impl DeviceMessage {
    /// Parse one message from the start of `buffer`.
    ///
    /// Returns [`ParseOutcome::Incomplete`] when the buffer is too short;
    /// malformed or oversized messages are rejected so the stream never
    /// desynchronises silently.
    pub fn parse(buffer: &[u8]) -> Result<ParseOutcome, ClipboardError> {
        let Some(&type_id) = buffer.first() else {
            return Ok(ParseOutcome::Incomplete);
        };

        match type_id {
            DEVICE_MSG_CLIPBOARD => {
                let Some(len_bytes) = buffer.get(1..5) else {
                    return Ok(ParseOutcome::Incomplete);
                };
                let len = u32::from_be_bytes(len_bytes.try_into().expect("4 bytes")) as usize;
                if len > MAX_DEVICE_CLIPBOARD_LEN {
                    return Err(ClipboardError::MessageTooLarge);
                }
                let total = 5 + len;
                let Some(text_bytes) = buffer.get(5..total) else {
                    return Ok(ParseOutcome::Incomplete);
                };
                let text = decode_text(text_bytes)?;
                Ok(ParseOutcome::Complete(
                    DeviceMessage::Clipboard { text },
                    total,
                ))
            }
            DEVICE_MSG_ACK_CLIPBOARD => {
                let Some(sequence_bytes) = buffer.get(1..9) else {
                    return Ok(ParseOutcome::Incomplete);
                };
                let sequence = u64::from_be_bytes(sequence_bytes.try_into().expect("8 bytes"));
                Ok(ParseOutcome::Complete(
                    DeviceMessage::AckClipboard { sequence },
                    9,
                ))
            }
            DEVICE_MSG_UHID_OUTPUT => {
                let Some(header) = buffer.get(1..5) else {
                    return Ok(ParseOutcome::Incomplete);
                };
                let id = u16::from_be_bytes(header[0..2].try_into().expect("2 bytes"));
                let size = u16::from_be_bytes(header[2..4].try_into().expect("2 bytes")) as usize;
                let total = 5 + size;
                let Some(data) = buffer.get(5..total) else {
                    return Ok(ParseOutcome::Incomplete);
                };
                Ok(ParseOutcome::Complete(
                    DeviceMessage::UhidOutput {
                        id,
                        data: data.to_vec(),
                    },
                    total,
                ))
            }
            MSG_GET_CLIPBOARD => {
                let Some(&copy_key) = buffer.get(1) else {
                    return Ok(ParseOutcome::Incomplete);
                };
                Ok(ParseOutcome::Complete(
                    DeviceMessage::GetClipboard {
                        copy_key: CopyKey::from_u8(copy_key),
                    },
                    2,
                ))
            }
            MSG_SET_CLIPBOARD => {
                let Some(header) = buffer.get(1..14) else {
                    return Ok(ParseOutcome::Incomplete);
                };
                let sequence = u64::from_be_bytes(header[0..8].try_into().expect("8 bytes"));
                let paste = header[8] != 0;
                let len = u32::from_be_bytes(header[9..13].try_into().expect("4 bytes")) as usize;
                if len > MAX_SET_CLIPBOARD_LEN {
                    return Err(ClipboardError::MessageTooLarge);
                }
                let total = 14 + len;
                let Some(text_bytes) = buffer.get(14..total) else {
                    return Ok(ParseOutcome::Incomplete);
                };
                let text = decode_text(text_bytes)?;
                Ok(ParseOutcome::Complete(
                    DeviceMessage::SetClipboard {
                        sequence,
                        paste,
                        text,
                    },
                    total,
                ))
            }
            other => Err(ClipboardError::UnsupportedMessageType(other)),
        }
    }
}

/// A message the client writes to the device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientMessage {
    /// Type 9: replace the device clipboard (`paste` asks the device to paste).
    SetClipboard {
        sequence: u64,
        paste: bool,
        text: String,
    },
    /// Type 8: request the device clipboard (optionally copy/cut).
    GetClipboard { copy_key: CopyKey },
}

impl ClientMessage {
    pub fn type_id(&self) -> u8 {
        match self {
            Self::SetClipboard { .. } => MSG_SET_CLIPBOARD,
            Self::GetClipboard { .. } => MSG_GET_CLIPBOARD,
        }
    }

    /// Serialize the control message.
    ///
    /// Text longer than [`MAX_SET_CLIPBOARD_LEN`] is truncated on a UTF-8
    /// character boundary, matching the reference scrcpy client.
    pub fn encode(&self) -> Vec<u8> {
        match self {
            Self::SetClipboard {
                sequence,
                paste,
                text,
            } => {
                let bytes = text.as_bytes();
                let len = utf8_truncate_len(bytes, MAX_SET_CLIPBOARD_LEN);
                let mut out = Vec::with_capacity(14 + len);
                out.push(MSG_SET_CLIPBOARD);
                out.extend_from_slice(&(*sequence as i64).to_be_bytes());
                out.push(u8::from(*paste));
                out.extend_from_slice(&(len as u32).to_be_bytes());
                out.extend_from_slice(&bytes[..len]);
                out
            }
            Self::GetClipboard { copy_key } => vec![MSG_GET_CLIPBOARD, copy_key.as_u8()],
        }
    }
}

/// Errors raised while framing, parsing or synchronising the clipboard.
#[derive(Debug, thiserror::Error)]
pub enum ClipboardError {
    #[error(transparent)]
    Io(#[from] io::Error),

    #[error("malformed clipboard message: {0}")]
    Protocol(String),

    #[error("unsupported device message type {0}")]
    UnsupportedMessageType(u8),

    #[error("clipboard text is not valid UTF-8")]
    InvalidText,

    #[error("clipboard message exceeds the {MAX_MESSAGE_SIZE} byte limit")]
    MessageTooLarge,

    #[error("clipboard stream closed")]
    Closed,

    #[error("host clipboard error: {0}")]
    Host(String),
}

impl ClipboardError {
    /// Whether a transient host clipboard failure should be retried.
    pub fn is_host_error(&self) -> bool {
        matches!(self, Self::Host(_))
    }
}

fn decode_text(bytes: &[u8]) -> Result<String, ClipboardError> {
    std::str::from_utf8(bytes)
        .map(str::to_owned)
        .map_err(|_| ClipboardError::InvalidText)
}

fn utf8_truncate_len(bytes: &[u8], max: usize) -> usize {
    if bytes.len() <= max {
        return bytes.len();
    }

    // bytes[max] is the first excluded byte; if it is a UTF-8 continuation
    // byte, step back to the start of that character.
    let mut len = max;
    while len > 0 && (bytes[len] & 0xc0) == 0x80 {
        len -= 1;
    }
    len
}

/// Buffered reader that turns a byte stream into [`DeviceMessage`]s.
///
/// Reads are performed on demand, so a socket read timeout (`WouldBlock` /
/// `TimedOut`) simply yields `Ok(None)` from [`MessageReader::try_read_message`]
/// while partial data is kept for the next call.
#[derive(Debug)]
pub struct MessageReader<R> {
    reader: R,
    buffer: Vec<u8>,
}

impl<R: Read> MessageReader<R> {
    pub fn new(reader: R) -> Self {
        Self {
            reader,
            buffer: Vec::new(),
        }
    }

    /// Bytes buffered for the message currently being assembled.
    pub fn buffered_len(&self) -> usize {
        self.buffer.len()
    }

    /// Blocking read of exactly one message.
    pub fn read_message(&mut self) -> Result<DeviceMessage, ClipboardError> {
        loop {
            if let Some(message) = self.try_read_message()? {
                return Ok(message);
            }
        }
    }

    /// Read one message if enough bytes are available.
    ///
    /// Returns `Ok(None)` when the underlying reader would block or times out;
    /// returns [`ClipboardError::Closed`] when the stream ends.
    pub fn try_read_message(&mut self) -> Result<Option<DeviceMessage>, ClipboardError> {
        loop {
            match DeviceMessage::parse(&self.buffer)? {
                ParseOutcome::Complete(message, consumed) => {
                    self.buffer.drain(..consumed);
                    return Ok(Some(message));
                }
                ParseOutcome::Incomplete => {}
            }

            let mut chunk = [0u8; 4096];
            match self.reader.read(&mut chunk) {
                Ok(0) => return Err(ClipboardError::Closed),
                Ok(read) => self.buffer.extend_from_slice(&chunk[..read]),
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    return Ok(None)
                }
                Err(error) => return Err(error.into()),
            }
        }
    }

    pub fn into_inner(self) -> R {
        self.reader
    }
}

/// Host clipboard access, implemented by [`SystemClipboard`] in production and
/// by in-memory mocks in tests.
pub trait ClipboardAccess {
    /// Read the current host clipboard text (`None` when empty/unsupported).
    fn read_text(&mut self) -> Result<Option<String>, ClipboardError>;

    /// Replace the host clipboard text.
    fn write_text(&mut self, text: &str) -> Result<(), ClipboardError>;
}

/// Host clipboard backed by `arboard`.
///
/// The platform clipboard object is created lazily on first use, so
/// constructing this type (and running headless tests) never opens an
/// X11/Wayland connection.
pub struct SystemClipboard {
    inner: Option<arboard::Clipboard>,
}

impl SystemClipboard {
    pub fn new() -> Self {
        Self { inner: None }
    }

    fn clipboard(&mut self) -> Result<&mut arboard::Clipboard, ClipboardError> {
        if self.inner.is_none() {
            self.inner = Some(
                arboard::Clipboard::new()
                    .map_err(|error| ClipboardError::Host(error.to_string()))?,
            );
        }
        Ok(self.inner.as_mut().expect("initialised above"))
    }
}

impl Default for SystemClipboard {
    fn default() -> Self {
        Self::new()
    }
}

impl ClipboardAccess for SystemClipboard {
    fn read_text(&mut self) -> Result<Option<String>, ClipboardError> {
        match self.clipboard()?.get_text() {
            Ok(text) => Ok(Some(text)),
            Err(arboard::Error::ContentNotAvailable) => Ok(None),
            Err(error) => Err(ClipboardError::Host(error.to_string())),
        }
    }

    fn write_text(&mut self, text: &str) -> Result<(), ClipboardError> {
        self.clipboard()?
            .set_text(text.to_owned())
            .map_err(|error| ClipboardError::Host(error.to_string()))
    }
}

/// Direction and polling configuration for the clipboard bridge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipboardSyncConfig {
    /// Apply device clipboard changes to the host clipboard.
    pub device_to_host: bool,
    /// Push host clipboard changes to the device.
    pub host_to_device: bool,
    /// How often the host clipboard is polled.
    pub poll_interval: Duration,
    /// Read timeout installed on the control-socket clone.
    pub read_timeout: Duration,
}

impl Default for ClipboardSyncConfig {
    fn default() -> Self {
        Self {
            device_to_host: true,
            host_to_device: true,
            poll_interval: Duration::from_millis(300),
            read_timeout: Duration::from_millis(100),
        }
    }
}

/// Counters exposed by the bridge and worker.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ClipboardStats {
    /// Clipboard texts received from the device.
    pub received: u64,
    /// Clipboard texts written to the host clipboard.
    pub applied: u64,
    /// `SET_CLIPBOARD` messages sent to the device.
    pub sent: u64,
    /// `GET_CLIPBOARD` messages sent to the device.
    pub requested: u64,
    /// `ACK_CLIPBOARD` messages received from the device.
    pub acks: u64,
    /// Transient host clipboard errors.
    pub host_errors: u64,
}

/// Synchronises the host clipboard with the device over the control socket.
///
/// The bridge is I/O-agnostic: it reads framed messages from a
/// [`MessageReader`] and writes [`ClientMessage`]s to any [`Write`]. That
/// makes the state machine unit-testable without X11 or a live device.
pub struct ClipboardBridge<C: ClipboardAccess, W: Write> {
    clipboard: C,
    writer: W,
    config: ClipboardSyncConfig,
    next_sequence: u64,
    last_remote_text: Option<String>,
    last_local_text: Option<String>,
    last_ack: Option<u64>,
    last_sent_sequence: Option<u64>,
    stats: ClipboardStats,
}

impl<C: ClipboardAccess, W: Write> ClipboardBridge<C, W> {
    pub fn new(clipboard: C, writer: W) -> Self {
        Self::with_config(clipboard, writer, ClipboardSyncConfig::default())
    }

    pub fn with_config(clipboard: C, writer: W, config: ClipboardSyncConfig) -> Self {
        Self {
            clipboard,
            writer,
            config,
            next_sequence: 1, // scrcpy reserves 0 as SEQUENCE_INVALID
            last_remote_text: None,
            last_local_text: None,
            last_ack: None,
            last_sent_sequence: None,
            stats: ClipboardStats::default(),
        }
    }

    pub fn stats(&self) -> ClipboardStats {
        self.stats
    }

    /// Last acknowledged `SET_CLIPBOARD` sequence (device `ACK_CLIPBOARD`).
    pub fn last_ack(&self) -> Option<u64> {
        self.last_ack
    }

    /// Last sequence sent to the device.
    pub fn last_sent_sequence(&self) -> Option<u64> {
        self.last_sent_sequence
    }

    /// Text most recently received from the device.
    pub fn last_remote_text(&self) -> Option<&str> {
        self.last_remote_text.as_deref()
    }

    /// Handle one device → client message, writing replies as needed.
    pub fn handle_device_message(&mut self, message: DeviceMessage) -> Result<(), ClipboardError> {
        match message {
            DeviceMessage::Clipboard { text } => {
                self.stats.received += 1;
                self.last_remote_text = Some(text.clone());
                self.apply_remote_text(&text)?;
            }
            DeviceMessage::SetClipboard {
                sequence,
                paste: _,
                text,
            } => {
                debug!(sequence, "device pushed SET_CLIPBOARD");
                self.stats.received += 1;
                self.last_remote_text = Some(text.clone());
                self.apply_remote_text(&text)?;
            }
            DeviceMessage::AckClipboard { sequence } => {
                self.stats.acks += 1;
                self.last_ack = Some(sequence);
            }
            DeviceMessage::UhidOutput { .. } => {
                // Not clipboard related; the framing was consumed by the
                // parser so the stream stays aligned.
            }
            DeviceMessage::GetClipboard { copy_key } => {
                if self.config.host_to_device {
                    self.send_host_clipboard(copy_key.is_copy())?;
                }
            }
        }
        Ok(())
    }

    /// Read and handle all messages currently available from `reader`.
    ///
    /// Returns the number of messages handled (including ignored UHID output).
    pub fn poll_device<R: Read>(
        &mut self,
        reader: &mut MessageReader<R>,
    ) -> Result<usize, ClipboardError> {
        let mut handled = 0;
        while let Some(message) = reader.try_read_message()? {
            self.handle_device_message(message)?;
            handled += 1;
        }
        Ok(handled)
    }

    /// Poll the host clipboard; send `SET_CLIPBOARD` when it changed.
    ///
    /// Returns `true` when a message was written. Text that originated from
    /// the device is not echoed back.
    pub fn push_local_clipboard(&mut self) -> Result<bool, ClipboardError> {
        if !self.config.host_to_device {
            return Ok(false);
        }

        let current = match self.clipboard.read_text() {
            Ok(text) => text,
            Err(error) if error.is_host_error() => {
                self.stats.host_errors += 1;
                return Err(error);
            }
            Err(error) => return Err(error),
        };

        let Some(text) = current else {
            return Ok(false);
        };

        if self.last_local_text.as_deref() == Some(text.as_str()) {
            return Ok(false);
        }
        if self.last_remote_text.as_deref() == Some(text.as_str()) {
            // Echo of a device clipboard push: remember it and do not loop.
            self.last_local_text = Some(text);
            return Ok(false);
        }

        self.send_set_clipboard(text, false)?;
        Ok(true)
    }

    /// Ask the device for its clipboard (client `GET_CLIPBOARD`).
    pub fn request_clipboard(&mut self, copy_key: CopyKey) -> Result<u64, ClipboardError> {
        let sequence = 0; // GET_CLIPBOARD carries no sequence
        self.write_message(&ClientMessage::GetClipboard { copy_key })?;
        self.stats.requested += 1;
        Ok(sequence)
    }

    /// Send the host clipboard to the device and ask it to paste (Ctrl+V).
    ///
    /// Returns the sequence to match against `ACK_CLIPBOARD`.
    pub fn paste_to_device(&mut self) -> Result<u64, ClipboardError> {
        let text = self
            .clipboard
            .read_text()?
            .ok_or_else(|| ClipboardError::Host("host clipboard is empty".into()))?;
        self.send_set_clipboard(text, true)
    }

    /// Access the wrapped clipboard and writer (e.g. to shut the writer down).
    pub fn into_inner(self) -> (C, W) {
        (self.clipboard, self.writer)
    }

    pub fn writer_mut(&mut self) -> &mut W {
        &mut self.writer
    }

    fn apply_remote_text(&mut self, text: &str) -> Result<(), ClipboardError> {
        if !self.config.device_to_host {
            return Ok(());
        }

        match self.clipboard.write_text(text) {
            Ok(()) => {
                self.stats.applied += 1;
                // The host may normalise the text; remember what we wrote so
                // the next poll does not echo it straight back.
                self.last_local_text = Some(text.to_owned());
                Ok(())
            }
            Err(error) if error.is_host_error() => {
                self.stats.host_errors += 1;
                Err(error)
            }
            Err(error) => Err(error),
        }
    }

    fn send_host_clipboard(&mut self, paste: bool) -> Result<u64, ClipboardError> {
        let text = match self.clipboard.read_text()? {
            Some(text) => text,
            None => return Ok(0),
        };
        self.send_set_clipboard(text, paste)
    }

    fn send_set_clipboard(&mut self, text: String, paste: bool) -> Result<u64, ClipboardError> {
        let sequence = self.next_sequence;
        self.next_sequence = self.next_sequence.wrapping_add(1).max(1);

        self.write_message(&ClientMessage::SetClipboard {
            sequence,
            paste,
            text: text.clone(),
        })?;

        self.stats.sent += 1;
        self.last_sent_sequence = Some(sequence);
        self.last_local_text = Some(text);
        Ok(sequence)
    }

    fn write_message(&mut self, message: &ClientMessage) -> Result<(), ClipboardError> {
        let bytes = message.encode();
        self.writer.write_all(&bytes)?;
        self.writer.flush()?;
        Ok(())
    }
}

/// Snapshot shared with the UI thread by a [`ClipboardWorker`].
struct WorkerState {
    running: AtomicBool,
    stats: Mutex<ClipboardStats>,
    last_ack: Mutex<Option<u64>>,
    last_error: Mutex<Option<String>>,
}

impl WorkerState {
    fn new() -> Self {
        Self {
            running: AtomicBool::new(true),
            stats: Mutex::new(ClipboardStats::default()),
            last_ack: Mutex::new(None),
            last_error: Mutex::new(None),
        }
    }

    fn publish(&self, stats: ClipboardStats, last_ack: Option<u64>) {
        *lock(&self.stats) = stats;
        if last_ack.is_some() {
            *lock(&self.last_ack) = last_ack;
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Commands the UI thread can send to a running [`ClipboardWorker`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardCommand {
    /// Ask the device for its clipboard (device Ctrl+C / copy, or "paste into
    /// host"). Sent as a control `GET_CLIPBOARD` message.
    RequestDeviceClipboard(CopyKey),
    /// Send the host clipboard to the device and ask the device to paste
    /// (host Ctrl+V).
    Paste,
    /// Immediately check the host clipboard and push it if it changed.
    SyncHost,
}

/// Background clipboard synchroniser.
///
/// The worker owns a cloned *read* handle of the control socket (a TCP socket
/// clone shares the file description, so reads and writes remain
/// independent) and writes through the supplied [`Write`]. The socket read
/// timeout is set to [`ClipboardSyncConfig::read_timeout`], which bounds
/// shutdown latency.
pub struct ClipboardWorker {
    shutdown: Arc<AtomicBool>,
    state: Arc<WorkerState>,
    commands: mpsc::Sender<ClipboardCommand>,
    thread: Option<JoinHandle<()>>,
}

impl ClipboardWorker {
    /// Spawn a worker with a caller-provided clipboard implementation.
    pub fn spawn<C, W>(
        control: TcpStream,
        writer: W,
        clipboard: C,
        config: ClipboardSyncConfig,
    ) -> Result<Self, ClipboardError>
    where
        C: ClipboardAccess + Send + 'static,
        W: Write + Send + 'static,
    {
        Self::spawn_with(control, writer, config, move || clipboard)
    }

    /// Spawn a worker backed by the host clipboard (`arboard`).
    pub fn spawn_system<W: Write + Send + 'static>(
        control: TcpStream,
        writer: W,
        config: ClipboardSyncConfig,
    ) -> Result<Self, ClipboardError> {
        Self::spawn_with(control, writer, config, SystemClipboard::new)
    }

    /// Spawn a worker creating its clipboard inside the worker thread.
    ///
    /// Useful for platform clipboards that must be created on the thread that
    /// uses them.
    pub fn spawn_with<C, W, F>(
        control: TcpStream,
        writer: W,
        config: ClipboardSyncConfig,
        create_clipboard: F,
    ) -> Result<Self, ClipboardError>
    where
        C: ClipboardAccess,
        W: Write + Send + 'static,
        F: FnOnce() -> C + Send + 'static,
    {
        let read_stream = control.try_clone()?;
        read_stream.set_read_timeout(Some(config.read_timeout))?;

        let shutdown = Arc::new(AtomicBool::new(false));
        let state = Arc::new(WorkerState::new());
        let (commands, command_rx) = mpsc::channel();

        let thread_shutdown = shutdown.clone();
        let thread_state = state.clone();
        let thread = thread::Builder::new()
            .name("scrcpy-clipboard".to_string())
            .spawn(move || {
                let bridge = ClipboardBridge::with_config(create_clipboard(), writer, config);
                worker_loop(
                    MessageReader::new(read_stream),
                    bridge,
                    config,
                    command_rx,
                    thread_shutdown,
                    thread_state,
                );
            })
            .map_err(|error| ClipboardError::Host(error.to_string()))?;

        Ok(Self {
            shutdown,
            state,
            commands,
            thread: Some(thread),
        })
    }

    /// Queue a command for the worker thread. Returns `false` if it stopped.
    pub fn send(&self, command: ClipboardCommand) -> bool {
        self.commands.send(command).is_ok()
    }

    /// Ask the device for its clipboard (control `GET_CLIPBOARD`).
    pub fn request_device_clipboard(&self, copy_key: CopyKey) -> bool {
        self.send(ClipboardCommand::RequestDeviceClipboard(copy_key))
    }

    /// Send the host clipboard and ask the device to paste (host Ctrl+V).
    pub fn paste_to_device(&self) -> bool {
        self.send(ClipboardCommand::Paste)
    }

    /// Poll the host clipboard now instead of waiting for the next interval.
    pub fn sync_host(&self) -> bool {
        self.send(ClipboardCommand::SyncHost)
    }

    /// Latest counters published by the worker thread.
    pub fn stats(&self) -> ClipboardStats {
        *lock(&self.state.stats)
    }

    pub fn last_ack(&self) -> Option<u64> {
        *lock(&self.state.last_ack)
    }

    pub fn last_error(&self) -> Option<String> {
        lock(&self.state.last_error).clone()
    }

    pub fn is_running(&self) -> bool {
        self.state.running.load(Ordering::Relaxed)
    }

    /// Signal the worker to stop and wait for it (bounded by the read timeout).
    pub fn shutdown(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for ClipboardWorker {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn worker_loop<C: ClipboardAccess, W: Write>(
    mut reader: MessageReader<TcpStream>,
    mut bridge: ClipboardBridge<C, W>,
    config: ClipboardSyncConfig,
    commands: mpsc::Receiver<ClipboardCommand>,
    shutdown: Arc<AtomicBool>,
    state: Arc<WorkerState>,
) {
    let mut last_poll = Instant::now();

    while !shutdown.load(Ordering::Relaxed) {
        // UI requests (Ctrl+V, clipboard "pull", immediate sync) first.
        while let Ok(command) = commands.try_recv() {
            let result = match command {
                ClipboardCommand::RequestDeviceClipboard(copy_key) => {
                    bridge.request_clipboard(copy_key).map(|_| ())
                }
                ClipboardCommand::Paste => bridge.paste_to_device().map(|_| ()),
                ClipboardCommand::SyncHost => bridge.push_local_clipboard().map(|_| ()),
            };

            match result {
                Ok(()) => {}
                Err(error) if error.is_host_error() => {
                    debug!("clipboard command failed (host): {error}");
                    *lock(&state.last_error) = Some(error.to_string());
                }
                Err(error) => {
                    warn!("clipboard command failed: {error}");
                    *lock(&state.last_error) = Some(error.to_string());
                    state.publish(bridge.stats(), bridge.last_ack());
                    state.running.store(false, Ordering::Relaxed);
                    return;
                }
            }
        }

        match bridge.poll_device(&mut reader) {
            Ok(_) => {}
            Err(ClipboardError::Closed) => {
                debug!("control socket closed; clipboard worker stopping");
                break;
            }
            Err(ClipboardError::Io(error))
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            Err(error) => {
                warn!("clipboard read failed: {error}");
                *lock(&state.last_error) = Some(error.to_string());
                break;
            }
        }

        if config.host_to_device && last_poll.elapsed() >= config.poll_interval {
            last_poll = Instant::now();
            match bridge.push_local_clipboard() {
                Ok(_) => {}
                Err(error) if error.is_host_error() => {
                    // Clipboard backends come and go (X11 restarts, Wayland
                    // focus changes); keep the session alive.
                    debug!("host clipboard unavailable: {error}");
                    *lock(&state.last_error) = Some(error.to_string());
                }
                Err(error) => {
                    warn!("clipboard update failed: {error}");
                    *lock(&state.last_error) = Some(error.to_string());
                    break;
                }
            }
        }

        state.publish(bridge.stats(), bridge.last_ack());

        // Keep the loop polite even if the socket never times out.
        thread::sleep(Duration::from_millis(5));
    }

    state.publish(bridge.stats(), bridge.last_ack());
    state.running.store(false, Ordering::Relaxed);
    info!(stats = ?bridge.stats(), "clipboard worker stopped");
}

/// Writer that serialises access to a shared stream with a mutex.
///
/// Each `write`/`write_all` call is atomic, which is enough for
/// [`ClipboardBridge`] (it emits one message per `write_all`).
///
/// **Important:** the input side (`ControlChannel`) emits each input message
/// with several consecutive `write` calls. Sharing a socket with it through a
/// `LockedWriter` can therefore interleave a clipboard message in the middle
/// of a touch/key message. When the same socket carries both input and
/// clipboard traffic, write through a single thread instead and hand it the
/// encoded messages with [`ChannelWriter`].
///
/// ```no_run
/// # use std::net::TcpStream;
/// # use player::clipboard::LockedWriter;
/// let stream = TcpStream::connect("127.0.0.1:27183").unwrap();
/// let writer = LockedWriter::new(stream);
/// // `writer.clone()` is cheap; each individual write is serialised.
/// ```
#[derive(Debug)]
pub struct LockedWriter<W> {
    inner: Arc<Mutex<W>>,
}

impl<W> LockedWriter<W> {
    pub fn new(inner: W) -> Self {
        Self {
            inner: Arc::new(Mutex::new(inner)),
        }
    }

    /// Shut down the underlying stream without taking the lock forever.
    pub fn shutdown(&self, how: Shutdown)
    where
        W: Shutdownable,
    {
        let _ = lock(&self.inner).shutdown(how);
    }
}

impl<W> Clone for LockedWriter<W> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

/// Minimal trait so [`LockedWriter`] can shut a `TcpStream` down.
pub trait Shutdownable {
    fn shutdown(&self, how: Shutdown) -> io::Result<()>;
}

impl Shutdownable for TcpStream {
    fn shutdown(&self, how: Shutdown) -> io::Result<()> {
        TcpStream::shutdown(self, how)
    }
}

impl<W: Write> Write for LockedWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        lock(&self.inner).write(buf)
    }

    fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
        lock(&self.inner).write_all(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        lock(&self.inner).flush()
    }
}

/// Forwards each complete message to a single writer thread through a channel.
///
/// Use this when the control socket also carries input: the receiver thread is
/// the only writer, so a clipboard `SET_CLIPBOARD` can never be spliced into
/// the middle of a multi-`write` input message.
///
/// The receiving side owns the socket and should write each received chunk
/// with one `write_all` (and flush), e.g.:
///
/// ```no_run
/// # use std::sync::mpsc;
/// # use std::net::TcpStream;
/// # use std::io::Write;
/// # let (tx, rx) = mpsc::channel::<Vec<u8>>();
/// let mut stream = TcpStream::connect("127.0.0.1:27183").unwrap();
/// while let Ok(message) = rx.try_recv() {
///     stream.write_all(&message)?;
///     stream.flush()?;
/// }
/// # Ok::<(), std::io::Error>(())
/// ```
pub struct ChannelWriter {
    sender: mpsc::Sender<Vec<u8>>,
}

impl ChannelWriter {
    pub fn new(sender: mpsc::Sender<Vec<u8>>) -> Self {
        Self { sender }
    }
}

impl Write for ChannelWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        self.sender.send(buf.to_vec()).map_err(|_| {
            io::Error::new(
                io::ErrorKind::BrokenPipe,
                "control writer thread has stopped",
            )
        })?;
        Ok(buf.len())
    }

    fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
        self.write(buf).map(|_| ())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn text_message(type_id: u8, text: &str) -> Vec<u8> {
        let mut bytes = vec![type_id];
        match type_id {
            DEVICE_MSG_CLIPBOARD => bytes.extend_from_slice(&(text.len() as u32).to_be_bytes()),
            MSG_SET_CLIPBOARD => {
                bytes.extend_from_slice(&7i64.to_be_bytes());
                bytes.push(1); // paste
                bytes.extend_from_slice(&(text.len() as u32).to_be_bytes());
            }
            _ => unreachable!(),
        }
        bytes.extend_from_slice(text.as_bytes());
        bytes
    }

    #[derive(Debug, Default)]
    struct MockState {
        text: Option<String>,
        writes: Vec<String>,
        fail_read: bool,
        fail_write: bool,
    }

    #[derive(Debug, Clone, Default)]
    struct MockClipboard {
        state: Arc<Mutex<MockState>>,
    }

    impl MockClipboard {
        fn set_host(&self, text: &str) {
            lock(&self.state).text = Some(text.to_string());
        }

        fn writes(&self) -> Vec<String> {
            lock(&self.state).writes.clone()
        }

        fn fail_reads(&self, fail: bool) {
            lock(&self.state).fail_read = fail;
        }

        fn fail_writes(&self, fail: bool) {
            lock(&self.state).fail_write = fail;
        }
    }

    impl ClipboardAccess for MockClipboard {
        fn read_text(&mut self) -> Result<Option<String>, ClipboardError> {
            let state = lock(&self.state);
            if state.fail_read {
                return Err(ClipboardError::Host("mock read failure".into()));
            }
            Ok(state.text.clone())
        }

        fn write_text(&mut self, text: &str) -> Result<(), ClipboardError> {
            let mut state = lock(&self.state);
            if state.fail_write {
                return Err(ClipboardError::Host("mock write failure".into()));
            }
            state.writes.push(text.to_string());
            state.text = Some(text.to_string());
            Ok(())
        }
    }

    #[test]
    fn parses_device_clipboard_message() {
        let text = "你好, scrcpy 🎉";
        let bytes = text_message(DEVICE_MSG_CLIPBOARD, text);

        match DeviceMessage::parse(&bytes).unwrap() {
            ParseOutcome::Complete(message, consumed) => {
                assert_eq!(consumed, 5 + text.len());
                assert_eq!(message, DeviceMessage::Clipboard { text: text.into() });
            }
            ParseOutcome::Incomplete => panic!("complete message expected"),
        }
    }

    #[test]
    fn parses_ack_clipboard_message() {
        let mut bytes = vec![DEVICE_MSG_ACK_CLIPBOARD];
        bytes.extend_from_slice(&42u64.to_be_bytes());

        assert_eq!(
            DeviceMessage::parse(&bytes).unwrap(),
            ParseOutcome::Complete(DeviceMessage::AckClipboard { sequence: 42 }, 9)
        );
    }

    #[test]
    fn parses_uhid_output_message() {
        let mut bytes = vec![DEVICE_MSG_UHID_OUTPUT];
        bytes.extend_from_slice(&7u16.to_be_bytes());
        bytes.extend_from_slice(&3u16.to_be_bytes());
        bytes.extend_from_slice(&[0xaa, 0xbb, 0xcc]);

        assert_eq!(
            DeviceMessage::parse(&bytes).unwrap(),
            ParseOutcome::Complete(
                DeviceMessage::UhidOutput {
                    id: 7,
                    data: vec![0xaa, 0xbb, 0xcc],
                },
                8
            )
        );
    }

    #[test]
    fn parses_set_clipboard_device_message() {
        let text = "device copy";
        let bytes = text_message(MSG_SET_CLIPBOARD, text);

        match DeviceMessage::parse(&bytes).unwrap() {
            ParseOutcome::Complete(message, consumed) => {
                assert_eq!(consumed, 14 + text.len());
                assert_eq!(
                    message,
                    DeviceMessage::SetClipboard {
                        sequence: 7,
                        paste: true,
                        text: text.into(),
                    }
                );
            }
            ParseOutcome::Incomplete => panic!("complete message expected"),
        }
    }

    #[test]
    fn parses_get_clipboard_device_message() {
        for (raw, expected) in [
            (COPY_KEY_NONE, CopyKey::None),
            (COPY_KEY_COPY, CopyKey::Copy),
            (COPY_KEY_CUT, CopyKey::Cut),
            (9, CopyKey::Other(9)),
        ] {
            assert_eq!(
                DeviceMessage::parse(&[MSG_GET_CLIPBOARD, raw]).unwrap(),
                ParseOutcome::Complete(DeviceMessage::GetClipboard { copy_key: expected }, 2)
            );
        }
    }

    #[test]
    fn reports_incomplete_messages() {
        assert_eq!(DeviceMessage::parse(&[]).unwrap(), ParseOutcome::Incomplete);
        assert_eq!(
            DeviceMessage::parse(&[DEVICE_MSG_CLIPBOARD, 0, 0]).unwrap(),
            ParseOutcome::Incomplete
        );

        let bytes = text_message(DEVICE_MSG_CLIPBOARD, "hello");
        assert_eq!(
            DeviceMessage::parse(&bytes[..bytes.len() - 1]).unwrap(),
            ParseOutcome::Incomplete
        );

        let bytes = text_message(MSG_SET_CLIPBOARD, "hello");
        assert_eq!(
            DeviceMessage::parse(&bytes[..10]).unwrap(),
            ParseOutcome::Incomplete
        );
    }

    #[test]
    fn rejects_unknown_message_types_and_oversize_payloads() {
        assert!(matches!(
            DeviceMessage::parse(&[42]),
            Err(ClipboardError::UnsupportedMessageType(42))
        ));

        let mut bytes = vec![DEVICE_MSG_CLIPBOARD];
        bytes.extend_from_slice(&((MAX_MESSAGE_SIZE) as u32).to_be_bytes());
        assert!(matches!(
            DeviceMessage::parse(&bytes),
            Err(ClipboardError::MessageTooLarge)
        ));

        let mut bytes = vec![MSG_SET_CLIPBOARD];
        bytes.extend_from_slice(&1i64.to_be_bytes());
        bytes.push(0);
        bytes.extend_from_slice(&((MAX_MESSAGE_SIZE) as u32).to_be_bytes());
        assert!(matches!(
            DeviceMessage::parse(&bytes),
            Err(ClipboardError::MessageTooLarge)
        ));
    }

    #[test]
    fn rejects_invalid_utf8() {
        let mut bytes = vec![DEVICE_MSG_CLIPBOARD];
        bytes.extend_from_slice(&2u32.to_be_bytes());
        bytes.extend_from_slice(&[0xff, 0xfe]);
        assert!(matches!(
            DeviceMessage::parse(&bytes),
            Err(ClipboardError::InvalidText)
        ));
    }

    #[test]
    fn serializes_set_clipboard_client_message() {
        let message = ClientMessage::SetClipboard {
            sequence: 0x0102_0304_0506_0708,
            paste: true,
            text: "héllo".into(),
        };
        let bytes = message.encode();
        let text = "héllo";

        assert_eq!(message.type_id(), MSG_SET_CLIPBOARD);
        assert_eq!(bytes[0], MSG_SET_CLIPBOARD);
        assert_eq!(
            i64::from_be_bytes(bytes[1..9].try_into().unwrap()),
            0x0102_0304_0506_0708
        );
        assert_eq!(bytes[9], 1);
        assert_eq!(
            u32::from_be_bytes(bytes[10..14].try_into().unwrap()) as usize,
            text.len()
        );
        assert_eq!(&bytes[14..], text.as_bytes());
        assert_eq!(bytes.len(), 14 + text.len());
    }

    #[test]
    fn serializes_get_clipboard_client_message() {
        let bytes = ClientMessage::GetClipboard {
            copy_key: CopyKey::Copy,
        }
        .encode();
        assert_eq!(bytes, vec![MSG_GET_CLIPBOARD, COPY_KEY_COPY]);
    }

    #[test]
    fn truncates_oversized_clipboard_text_on_a_char_boundary() {
        // Fill to one byte below the limit, then append a 2-byte character
        // that must be dropped whole.
        let mut text = "a".repeat(MAX_SET_CLIPBOARD_LEN - 1);
        text.push('é');

        let bytes = ClientMessage::SetClipboard {
            sequence: 1,
            paste: false,
            text,
        }
        .encode();

        assert!(bytes.len() <= 14 + MAX_SET_CLIPBOARD_LEN);
        let payload = &bytes[14..];
        let decoded = std::str::from_utf8(payload).expect("valid UTF-8");
        assert_eq!(decoded.len(), MAX_SET_CLIPBOARD_LEN - 1);
        assert!(decoded.chars().all(|character| character == 'a'));
    }

    #[test]
    fn message_reader_frames_multiple_messages() {
        let mut bytes = text_message(DEVICE_MSG_CLIPBOARD, "one");
        bytes.extend_from_slice(&text_message(DEVICE_MSG_CLIPBOARD, "two"));
        bytes.extend_from_slice(&[DEVICE_MSG_ACK_CLIPBOARD]);
        bytes.extend_from_slice(&5u64.to_be_bytes());

        let mut reader = MessageReader::new(io::Cursor::new(bytes));
        assert_eq!(
            reader.read_message().unwrap(),
            DeviceMessage::Clipboard { text: "one".into() }
        );
        assert_eq!(
            reader.read_message().unwrap(),
            DeviceMessage::Clipboard { text: "two".into() }
        );
        assert_eq!(
            reader.read_message().unwrap(),
            DeviceMessage::AckClipboard { sequence: 5 }
        );
        assert!(matches!(reader.read_message(), Err(ClipboardError::Closed)));
    }

    #[test]
    fn message_reader_waits_for_partial_messages() {
        let bytes = text_message(MSG_SET_CLIPBOARD, "hello");
        let mut reader = MessageReader::new(io::Cursor::new(bytes));

        let message = reader.read_message().unwrap();
        assert_eq!(
            message,
            DeviceMessage::SetClipboard {
                sequence: 7,
                paste: true,
                text: "hello".into(),
            }
        );
        assert_eq!(reader.buffered_len(), 0);
    }

    #[test]
    fn bridge_applies_device_clipboard_to_host() {
        let clipboard = MockClipboard::default();
        let mut bridge = ClipboardBridge::new(clipboard.clone(), Vec::new());

        bridge
            .handle_device_message(DeviceMessage::Clipboard {
                text: "from device".into(),
            })
            .unwrap();

        assert_eq!(clipboard.writes(), vec!["from device".to_string()]);
        assert_eq!(bridge.stats().received, 1);
        assert_eq!(bridge.stats().applied, 1);
        assert_eq!(bridge.last_remote_text(), Some("from device"));
    }

    #[test]
    fn bridge_does_not_echo_device_clipboard_back() {
        let clipboard = MockClipboard::default();
        let mut bridge = ClipboardBridge::new(clipboard.clone(), Vec::new());

        bridge
            .handle_device_message(DeviceMessage::Clipboard {
                text: "from device".into(),
            })
            .unwrap();

        assert!(!bridge.push_local_clipboard().unwrap());
        assert!(bridge.stats().sent == 0);
        assert!(bridge.writer_mut().is_empty());
    }

    #[test]
    fn bridge_pushes_host_clipboard_changes() {
        let clipboard = MockClipboard::default();
        clipboard.set_host("host text");

        let mut bridge = ClipboardBridge::new(clipboard.clone(), Vec::new());
        assert!(bridge.push_local_clipboard().unwrap());

        let bytes = bridge.writer_mut();
        assert_eq!(bytes[0], MSG_SET_CLIPBOARD);
        assert_eq!(i64::from_be_bytes(bytes[1..9].try_into().unwrap()), 1);
        assert_eq!(bytes[9], 0); // paste = false
        assert_eq!(&bytes[14..], b"host text");
        assert_eq!(bridge.stats().sent, 1);
        assert_eq!(bridge.last_sent_sequence(), Some(1));

        // Unchanged clipboard: no second message.
        assert!(!bridge.push_local_clipboard().unwrap());
    }

    #[test]
    fn bridge_answers_device_get_clipboard() {
        let clipboard = MockClipboard::default();
        clipboard.set_host("paste me");

        let mut bridge = ClipboardBridge::new(clipboard, Vec::new());
        bridge
            .handle_device_message(DeviceMessage::GetClipboard {
                copy_key: CopyKey::Copy,
            })
            .unwrap();

        let bytes = bridge.writer_mut();
        assert_eq!(bytes[0], MSG_SET_CLIPBOARD);
        assert_eq!(bytes[9], 1); // copy => paste requested
        assert_eq!(&bytes[14..], b"paste me");
    }

    #[test]
    fn bridge_tracks_acknowledgements() {
        let clipboard = MockClipboard::default();
        clipboard.set_host("clip");
        let mut bridge = ClipboardBridge::new(clipboard, Vec::new());

        bridge.push_local_clipboard().unwrap();
        let sequence = bridge.last_sent_sequence().unwrap();
        assert_eq!(bridge.last_ack(), None);

        bridge
            .handle_device_message(DeviceMessage::AckClipboard { sequence })
            .unwrap();
        assert_eq!(bridge.last_ack(), Some(sequence));
        assert_eq!(bridge.stats().acks, 1);
    }

    #[test]
    fn bridge_sends_get_clipboard_requests() {
        let clipboard = MockClipboard::default();
        let mut bridge = ClipboardBridge::new(clipboard, Vec::new());

        bridge.request_clipboard(CopyKey::Cut).unwrap();
        assert_eq!(bridge.writer_mut(), &vec![MSG_GET_CLIPBOARD, COPY_KEY_CUT]);
        assert_eq!(bridge.stats().requested, 1);
    }

    #[test]
    fn bridge_respects_direction_configuration() {
        let clipboard = MockClipboard::default();
        clipboard.set_host("host only");
        let config = ClipboardSyncConfig {
            device_to_host: false,
            host_to_device: false,
            ..ClipboardSyncConfig::default()
        };
        let mut bridge = ClipboardBridge::with_config(clipboard.clone(), Vec::new(), config);

        bridge
            .handle_device_message(DeviceMessage::Clipboard {
                text: "ignored".into(),
            })
            .unwrap();
        assert!(clipboard.writes().is_empty());
        assert!(!bridge.push_local_clipboard().unwrap());
        assert!(bridge.writer_mut().is_empty());
    }

    #[test]
    fn bridge_surfaces_host_errors_and_counts_them() {
        let clipboard = MockClipboard::default();
        clipboard.set_host("host");
        clipboard.fail_reads(true);

        let mut bridge = ClipboardBridge::new(clipboard, Vec::new());
        let error = bridge.push_local_clipboard().unwrap_err();
        assert!(error.is_host_error());
        assert_eq!(bridge.stats().host_errors, 1);
    }

    #[test]
    fn system_clipboard_is_lazy_and_safe_headless() {
        // Building the clipboard must not open X11/Wayland (which would fail
        // on CI). Only the first read/write touches the platform.
        let clipboard = SystemClipboard::new();
        assert!(clipboard.inner.is_none());
    }

    #[test]
    fn locked_writer_serialises_writes() {
        let writer = LockedWriter::new(Vec::new());
        let mut a = writer.clone();
        let mut b = writer.clone();

        a.write_all(b"hello").unwrap();
        b.write_all(b" world").unwrap();

        let inner = writer.inner;
        assert_eq!(&*lock(&inner), b"hello world");
    }

    #[test]
    fn channel_writer_forwards_one_chunk_per_message() {
        let (tx, rx) = mpsc::channel();
        let mut writer = ChannelWriter::new(tx);

        // Mirror what ClipboardBridge does: one write_all per control message.
        writer
            .write_all(
                &ClientMessage::GetClipboard {
                    copy_key: CopyKey::Copy,
                }
                .encode(),
            )
            .unwrap();
        writer
            .write_all(
                &ClientMessage::SetClipboard {
                    sequence: 1,
                    paste: false,
                    text: "hello".into(),
                }
                .encode(),
            )
            .unwrap();

        let first = rx.recv().unwrap();
        let second = rx.recv().unwrap();
        assert_eq!(first, vec![MSG_GET_CLIPBOARD, COPY_KEY_COPY]);
        assert_eq!(second[0], MSG_SET_CLIPBOARD);
        assert_eq!(&second[14..], b"hello");
    }

    #[test]
    fn worker_reads_and_writes_over_tcp() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let mut device_side = TcpStream::connect(address).unwrap();
        let (control, _) = listener.accept().unwrap();

        let clipboard = MockClipboard::default();
        let (tx, rx) = mpsc::channel::<Vec<u8>>();

        struct ChannelWriter(mpsc::Sender<Vec<u8>>);
        impl Write for ChannelWriter {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                let _ = self.0.send(buf.to_vec());
                Ok(buf.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        let config = ClipboardSyncConfig {
            poll_interval: Duration::from_millis(10),
            read_timeout: Duration::from_millis(50),
            ..ClipboardSyncConfig::default()
        };

        let mut worker =
            ClipboardWorker::spawn(control, ChannelWriter(tx), clipboard.clone(), config).unwrap();

        // Device pushes its clipboard.
        device_side
            .write_all(&text_message(DEVICE_MSG_CLIPBOARD, "device clip"))
            .unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        while clipboard.writes().is_empty() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(clipboard.writes(), vec!["device clip".to_string()]);

        // Host clipboard change is written back to the device.
        clipboard.set_host("host clip");
        let mut sent = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Ok(chunk) = rx.recv_timeout(Duration::from_millis(50)) {
                sent.extend_from_slice(&chunk);
                if sent.len() >= 14 + "host clip".len() {
                    break;
                }
            }
        }
        assert_eq!(sent[0], MSG_SET_CLIPBOARD);
        assert_eq!(&sent[14..14 + "host clip".len()], b"host clip");

        let stats = worker.stats();
        assert!(stats.received >= 1);
        assert!(stats.sent >= 1);

        worker.shutdown();
        assert!(!worker.is_running());
    }

    #[test]
    fn worker_handles_paste_and_request_commands() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let _device_side = TcpStream::connect(address).unwrap();
        let (control, _) = listener.accept().unwrap();

        let clipboard = MockClipboard::default();
        clipboard.set_host("pasted text");

        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        struct ChannelWriter(mpsc::Sender<Vec<u8>>);
        impl Write for ChannelWriter {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                let _ = self.0.send(buf.to_vec());
                Ok(buf.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        let config = ClipboardSyncConfig {
            poll_interval: Duration::from_secs(60), // commands only
            read_timeout: Duration::from_millis(20),
            ..ClipboardSyncConfig::default()
        };
        let mut worker =
            ClipboardWorker::spawn(control, ChannelWriter(tx), clipboard, config).unwrap();

        assert!(worker.paste_to_device());

        let deadline = Instant::now() + Duration::from_secs(5);
        let mut sent = Vec::new();
        while Instant::now() < deadline && sent.len() < 14 + "pasted text".len() {
            if let Ok(chunk) = rx.recv_timeout(Duration::from_millis(50)) {
                sent.extend_from_slice(&chunk);
            }
        }
        assert_eq!(sent[0], MSG_SET_CLIPBOARD);
        assert_eq!(sent[9], 1, "paste flag must be set");
        assert_eq!(&sent[14..], b"pasted text");

        assert!(worker.request_device_clipboard(CopyKey::Cut));
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut request = Vec::new();
        while Instant::now() < deadline && request.len() < 2 {
            if let Ok(chunk) = rx.recv_timeout(Duration::from_millis(50)) {
                request.extend_from_slice(&chunk);
            }
        }
        assert_eq!(request, vec![MSG_GET_CLIPBOARD, COPY_KEY_CUT]);
        // Stats are published once per worker loop iteration.
        let deadline = Instant::now() + Duration::from_secs(5);
        while worker.stats().requested < 1 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(worker.stats().requested, 1);

        worker.shutdown();
    }
}
