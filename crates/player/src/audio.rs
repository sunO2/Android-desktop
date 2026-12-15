//! Opus decoding and playback for the scrcpy audio stream.
//!
//! This module is deliberately UI-free: it consumes an audio [`Read`]
//! (normally the `TcpStream` accepted as the scrcpy *audio* socket) and plays
//! the decoded PCM through SDL2, which the player already links for video.
//!
//! # Design
//!
//! ```text
//!  audio socket ──► decode thread ──► JitterBuffer ──► SDL audio callback
//!  (12-byte hdr)     opus-decoder      (50 ms target)     (48 kHz stereo i16)
//! ```
//!
//! * **Decoding** uses [`opus_decoder`], a pure-Rust, `#![forbid(unsafe_code)]`
//!   port of libopus. No external C library, no build-time network access.
//! * **Playback** uses `sdl2::audio` (SDL2 is already a dependency of the
//!   player and is bundled/static-linked). SDL2 converts the requested
//!   48 kHz stereo layout to the real device format, so device sample-rate
//!   differences and channel layouts are handled by SDL.
//! * **Buffering** uses [`JitterBuffer`], a bounded FIFO with a target latency
//!   of 50 ms by default. Overflow is trimmed back to the target (bounded
//!   latency), underrun emits silence (no stale audio) and is accounted for.
//! * **Volume/mute** are applied on the audio thread from atomics, so UI
//!   changes are lock-free and take effect immediately.
//!
//! # Supported codecs
//!
//! * `opus` — decoded by `opus-decoder`.
//! * `raw` — 16-bit little-endian PCM passthrough (`--audio-codec=raw`).
//! * `aac` / `flac` — return [`AudioError::UnsupportedCodec`]. The server
//!   supports them, but decoding them would require an additional decoder
//!   (symphonia/FFmpeg); see `docs/AUDIO_CLIPBOARD_INTEGRATION.md`.
//!
//! # Usage
//!
//! ```no_run
//! # use std::net::TcpStream;
//! # fn demo(audio: TcpStream) -> Result<(), player::audio::AudioError> {
//! let player = player::audio::AudioPlayer::start(audio)?;
//! player.set_volume(0.6);
//! // ... run the event loop ...
//! player.shutdown().unwrap();
//! # Ok(())
//! # }
//! ```
//!
//! Call [`AudioPlayer::start`] on the thread that owns the SDL context (the
//! main thread in this application). If the application already initialised
//! SDL, prefer [`AudioPlayer::start_with_subsystem`].
// This module is a self-contained API surface: the player uses part of
// it, while diagnostics, tests and future UI keep the rest available.
#![allow(dead_code)]

use std::collections::VecDeque;
use std::io::{self, Read};
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use opus_decoder::OpusDecoder;
use scrcpy_engine::audio::{self as wire, AudioCodec, AudioPacket};
use sdl2::audio::{AudioCallback, AudioDevice, AudioSpec, AudioSpecDesired};
use sdl2::AudioSubsystem;
use tracing::{debug, info, warn};

/// PCM sample rate used by scrcpy for every audio codec.
pub const SAMPLE_RATE: u32 = 48_000;
/// Output channel count (stereo, interleaved `i16`).
pub const CHANNELS: usize = 2;
/// Maximum Opus frame size: 120 ms at 48 kHz.
pub const MAX_FRAME_SAMPLES_PER_CHANNEL: usize = 5_760;
/// Default target jitter-buffer latency.
pub const DEFAULT_TARGET_BUFFERING: Duration = Duration::from_millis(50);
/// Default hard cap on jitter-buffer latency.
pub const DEFAULT_MAX_BUFFERING: Duration = Duration::from_millis(500);
/// Do not let a timestamp gap insert more than this much silence at once.
const MAX_GAP_FILL: Duration = Duration::from_millis(200);
/// Gaps smaller than this are considered normal scheduling jitter.
const GAP_THRESHOLD: Duration = Duration::from_millis(40);

/// Errors raised while decoding or playing audio.
#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    /// Protocol/transport error from `scrcpy-engine`.
    #[error(transparent)]
    Protocol(#[from] scrcpy_engine::Error),

    /// Local I/O error while reading the audio stream.
    #[error(transparent)]
    Io(#[from] io::Error),

    /// The stream uses a codec this module cannot decode.
    #[error("unsupported audio codec: {0}")]
    UnsupportedCodec(AudioCodec),

    /// SDL could not open or configure an audio device.
    #[error("audio device error: {0}")]
    Device(String),

    /// The Opus decoder rejected the stream configuration.
    #[error("audio decode error: {0}")]
    Decode(String),

    /// A background thread could not be spawned.
    #[error("could not spawn the audio thread: {0}")]
    Thread(String),
}

/// Playback configuration.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioPlayerConfig {
    /// Exact SDL playback device name (see [`output_device_names`]).
    /// `None` selects the default device.
    pub device_name: Option<String>,
    /// Linear volume in `0.0..=4.0` (1.0 = unity gain).
    pub volume: f32,
    /// Start muted.
    pub muted: bool,
    /// Target jitter-buffer latency (default 50 ms, like scrcpy).
    pub target_buffering: Duration,
    /// Hard cap on buffered audio (default 500 ms).
    pub max_buffering: Duration,
    /// SDL callback buffer size in sample frames (power of two, 512..=4096).
    pub device_buffer_samples: u16,
    /// Insert silence when the packet PTS jumps (lost packets, encoder hiccup).
    pub conceal_gaps: bool,
}

impl Default for AudioPlayerConfig {
    fn default() -> Self {
        Self {
            device_name: None,
            volume: 1.0,
            muted: false,
            target_buffering: DEFAULT_TARGET_BUFFERING,
            max_buffering: DEFAULT_MAX_BUFFERING,
            device_buffer_samples: 1024,
            conceal_gaps: true,
        }
    }
}

impl AudioPlayerConfig {
    /// Clamp user-provided values into ranges the audio pipeline can handle.
    fn sanitized(&self) -> Self {
        let target = self
            .target_buffering
            .clamp(Duration::from_millis(10), Duration::from_millis(1000));
        let max = self
            .max_buffering
            .clamp(target, Duration::from_millis(2000));

        Self {
            device_name: self.device_name.clone(),
            volume: if self.volume.is_finite() {
                self.volume.clamp(0.0, 4.0)
            } else {
                1.0
            },
            muted: self.muted,
            target_buffering: target,
            max_buffering: max,
            device_buffer_samples: self.device_buffer_samples.clamp(256, 4096),
            conceal_gaps: self.conceal_gaps,
        }
    }
}

/// Snapshot of the audio pipeline state, suitable for a status bar/debug log.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AudioStats {
    /// Media packets received from the device.
    pub packets: u64,
    /// Codec configuration packets received.
    pub config_packets: u64,
    /// Decoded audio frames (per channel).
    pub decoded_frames: u64,
    /// Interleaved samples currently queued for playback.
    pub queued_samples: usize,
    /// Current jitter-buffer latency.
    pub queued_duration: Duration,
    /// Samples actually handed to the audio device.
    pub played_samples: u64,
    /// Samples of silence emitted because the buffer was empty.
    pub underrun_samples: u64,
    /// Samples dropped because the buffer exceeded the latency target.
    pub dropped_samples: u64,
    /// Samples of silence inserted to cover timestamp gaps.
    pub concealment_samples: u64,
    /// Packets the decoder rejected (the stream keeps running).
    pub decode_errors: u64,
    /// The stream ended (EOF or fatal read error).
    pub ended: bool,
    /// Fatal error message, if the decode thread stopped on an error.
    pub last_error: Option<String>,
}

/// A bounded, interleaved-`i16` FIFO with a latency target.
///
/// The buffer keeps at most `trim_threshold` samples of audio; when more than
/// that arrives, the oldest samples are dropped until `target` remains. This
/// bounds end-to-end latency after a burst or a slow renderer. Underruns are
/// filled with silence rather than repeating stale samples.
#[derive(Debug)]
pub struct JitterBuffer {
    samples: VecDeque<i16>,
    target: usize,
    trim_threshold: usize,
    max: usize,
    stats: JitterStats,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct JitterStats {
    pushed: u64,
    played: u64,
    dropped: u64,
    underrun: u64,
}

impl JitterBuffer {
    /// `target` and `max` are expressed in interleaved samples.
    pub fn new(target: usize, max: usize) -> Self {
        assert!(target > 0, "jitter buffer target must be positive");
        let max = max.max(target);
        // Allow 50 ms (or half the target) of drift before trimming, so a
        // healthy stream is not constantly trimmed by scheduling jitter.
        let slack = (target / 2).max(CHANNELS * 2_400);
        let trim_threshold = target.saturating_add(slack).min(max);

        Self {
            samples: VecDeque::with_capacity(target.min(1 << 16)),
            target,
            trim_threshold,
            max,
            stats: JitterStats::default(),
        }
    }

    /// Build a buffer from durations, converting to interleaved samples.
    pub fn with_durations(target: Duration, max: Duration) -> Self {
        Self::new(duration_to_samples(target), duration_to_samples(max))
    }

    pub fn target_samples(&self) -> usize {
        self.target
    }

    /// Change the latency target at runtime (e.g. a "low latency" toggle).
    pub fn set_target(&mut self, target: usize) {
        let target = target.max(CHANNELS);
        self.target = target;
        let slack = (target / 2).max(CHANNELS * 2_400);
        self.trim_threshold = target.saturating_add(slack).min(self.max);
    }

    pub fn depth(&self) -> usize {
        self.samples.len()
    }

    pub fn depth_duration(&self) -> Duration {
        samples_to_duration(self.samples.len())
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    pub fn clear(&mut self) {
        self.samples.clear();
    }

    /// Append decoded audio. Returns the number of samples dropped to keep
    /// latency bounded.
    pub fn push(&mut self, pcm: &[i16]) -> usize {
        if pcm.is_empty() {
            return 0;
        }

        self.samples.extend(pcm.iter().copied());
        self.stats.pushed += pcm.len() as u64;

        if self.samples.len() <= self.trim_threshold {
            return 0;
        }

        // Drop the *oldest* audio (keeps latency low; never drops fresh data).
        let mut excess = self.samples.len() - self.target;
        // Keep the interleaved channels aligned.
        if excess % CHANNELS != 0 {
            excess += CHANNELS - (excess % CHANNELS);
        }
        let excess = excess.min(self.samples.len());
        self.samples.drain(..excess);
        self.stats.dropped += excess as u64;
        excess
    }

    /// Fill `out` with queued audio, zero-filling any missing samples.
    /// Returns how many real (non-silence) samples were copied.
    pub fn pop(&mut self, out: &mut [i16]) -> usize {
        let copied = self.samples.len().min(out.len());

        if copied > 0 {
            for (dst, src) in out[..copied].iter_mut().zip(self.samples.drain(..copied)) {
                *dst = src;
            }
        }
        out[copied..].fill(0);

        self.stats.played += copied as u64;
        self.stats.underrun += (out.len() - copied) as u64;
        copied
    }

    fn stats(&self) -> JitterStats {
        self.stats
    }
}

/// Apply linear gain (and mute) to interleaved samples in place, clipping.
pub fn apply_gain(samples: &mut [i16], volume: f32, muted: bool) {
    if muted {
        samples.fill(0);
        return;
    }

    let gain = if volume.is_finite() {
        volume.clamp(0.0, 4.0)
    } else {
        1.0
    };
    if (gain - 1.0).abs() <= f32::EPSILON {
        return;
    }

    for sample in samples.iter_mut() {
        *sample = scale_sample(*sample, gain);
    }
}

fn scale_sample(sample: i16, gain: f32) -> i16 {
    if (gain - 1.0).abs() <= f32::EPSILON {
        return sample;
    }
    (f32::from(sample) * gain)
        .round()
        .clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16
}

fn duration_to_samples(duration: Duration) -> usize {
    let frames = (duration.as_secs_f64() * f64::from(SAMPLE_RATE)).round() as usize;
    frames.saturating_mul(CHANNELS).max(CHANNELS)
}

fn samples_to_duration(samples: usize) -> Duration {
    let frames = samples / CHANNELS;
    Duration::from_secs_f64(frames as f64 / f64::from(SAMPLE_RATE))
}

/// State shared between the decode thread and the SDL audio callback.
struct Shared {
    buffer: Mutex<JitterBuffer>,
    volume: AtomicU32,
    muted: AtomicBool,
    shutdown: AtomicBool,
    ended: AtomicBool,
    packets: AtomicU64,
    config_packets: AtomicU64,
    decoded_frames: AtomicU64,
    concealment_samples: AtomicU64,
    decode_errors: AtomicU64,
    last_error: Mutex<Option<String>>,
}

impl Shared {
    fn new(config: &AudioPlayerConfig) -> Self {
        Self {
            buffer: Mutex::new(JitterBuffer::with_durations(
                config.target_buffering,
                config.max_buffering,
            )),
            volume: AtomicU32::new(config.volume.to_bits()),
            muted: AtomicBool::new(config.muted),
            shutdown: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            packets: AtomicU64::new(0),
            config_packets: AtomicU64::new(0),
            decoded_frames: AtomicU64::new(0),
            concealment_samples: AtomicU64::new(0),
            decode_errors: AtomicU64::new(0),
            last_error: Mutex::new(None),
        }
    }

    fn volume(&self) -> f32 {
        f32::from_bits(self.volume.load(Ordering::Relaxed))
    }

    fn set_volume(&self, volume: f32) {
        let volume = if volume.is_finite() {
            volume.clamp(0.0, 4.0)
        } else {
            1.0
        };
        self.volume.store(volume.to_bits(), Ordering::Relaxed);
    }

    fn muted(&self) -> bool {
        self.muted.load(Ordering::Relaxed)
    }

    /// Audio-callback side: pull the requested amount and apply volume/mute.
    fn fill(&self, out: &mut [i16]) {
        {
            let mut buffer = lock(&self.buffer);
            buffer.pop(out);
        }
        apply_gain(out, self.volume(), self.muted());
    }

    fn push(&self, pcm: &[i16]) {
        lock(&self.buffer).push(pcm);
    }

    fn stats(&self) -> AudioStats {
        let buffer = lock(&self.buffer);
        let jitter = buffer.stats();
        let queued_samples = buffer.depth();
        let queued_duration = buffer.depth_duration();
        drop(buffer);

        AudioStats {
            packets: self.packets.load(Ordering::Relaxed),
            config_packets: self.config_packets.load(Ordering::Relaxed),
            decoded_frames: self.decoded_frames.load(Ordering::Relaxed),
            queued_samples,
            queued_duration,
            played_samples: jitter.played,
            underrun_samples: jitter.underrun,
            dropped_samples: jitter.dropped,
            concealment_samples: self.concealment_samples.load(Ordering::Relaxed),
            decode_errors: self.decode_errors.load(Ordering::Relaxed),
            ended: self.ended.load(Ordering::Relaxed),
            last_error: lock(&self.last_error).clone(),
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// SDL audio callback. Kept tiny: a single mutex-protected FIFO drain.
struct OutputCallback {
    shared: Arc<Shared>,
}

impl AudioCallback for OutputCallback {
    type Channel = i16;

    fn callback(&mut self, out: &mut [i16]) {
        self.shared.fill(out);
    }
}

/// Native libopus decoder, statically linked on Linux (bundled by
/// `audiopus_sys`). Other platforms fall back to the pure-Rust decoder.
#[cfg(target_os = "linux")]
#[derive(Debug)]
struct NativeOpusDecoder(audiopus::coder::Decoder);

#[cfg(target_os = "linux")]
impl NativeOpusDecoder {
    fn new(channels: usize) -> Option<Self> {
        let channels = if channels == 1 {
            audiopus::Channels::Mono
        } else {
            audiopus::Channels::Stereo
        };
        audiopus::coder::Decoder::new(audiopus::SampleRate::Hz48000, channels)
            .ok()
            .map(Self)
    }

    fn decode(&mut self, data: Option<&[u8]>, out: &mut [i16]) -> Result<usize, String> {
        self.0
            .decode(data, out, false)
            .map_err(|error| error.to_string())
    }
}

#[cfg(not(target_os = "linux"))]
#[derive(Debug)]
struct NativeOpusDecoder;

#[cfg(not(target_os = "linux"))]
impl NativeOpusDecoder {
    fn new(_channels: usize) -> Option<Self> {
        None
    }

    fn decode(&mut self, _data: Option<&[u8]>, _out: &mut [i16]) -> Result<usize, String> {
        Err("no native libopus on this platform".to_string())
    }
}

/// Decoder state for one audio stream.
///
/// Shared by the playback thread and the headless
/// [`decode_stream_to_pcm`] helper so both paths decode identically.
struct StreamDecoder {
    codec: AudioCodec,
    conceal_gaps: bool,
    /// Linear gain from the OpusHead output gain field.
    gain: f32,
    channels: usize,
    native: Option<NativeOpusDecoder>,
    opus: Option<OpusDecoder>,
    pre_skip_remaining: usize,
    /// Frames per channel produced by the last good packet (for PLC size).
    last_frames: usize,
    scratch: Vec<i16>,
    stereo: Vec<i16>,
    last_end_pts: Option<u64>,
}

impl StreamDecoder {
    fn new(codec: AudioCodec, conceal_gaps: bool) -> Result<Self, AudioError> {
        if !codec.is_decodable_by_bundled_player() {
            return Err(AudioError::UnsupportedCodec(codec));
        }

        Ok(Self {
            codec,
            conceal_gaps,
            gain: 1.0,
            channels: 2,
            native: None,
            opus: None,
            pre_skip_remaining: 0,
            last_frames: 0,
            scratch: vec![0i16; MAX_FRAME_SAMPLES_PER_CHANNEL * CHANNELS],
            stereo: Vec::with_capacity(MAX_FRAME_SAMPLES_PER_CHANNEL * CHANNELS),
            last_end_pts: None,
        })
    }

    /// Decode one packet, appending interleaved 48 kHz stereo samples to `out`.
    fn decode_into(
        &mut self,
        packet: &AudioPacket,
        out: &mut Vec<i16>,
        shared: Option<&Shared>,
    ) -> Result<(), AudioError> {
        if packet.config {
            self.apply_config(packet)?;
            if let Some(shared) = shared {
                shared.config_packets.fetch_add(1, Ordering::Relaxed);
            }
            return Ok(());
        }

        match self.codec {
            AudioCodec::Opus => self.decode_opus(packet, out, shared)?,
            AudioCodec::Raw => self.decode_raw(packet, out),
            codec => return Err(AudioError::UnsupportedCodec(codec)),
        }

        Ok(())
    }

    fn apply_config(&mut self, packet: &AudioPacket) -> Result<(), AudioError> {
        if self.codec != AudioCodec::Opus {
            return Ok(());
        }

        let Some(head) = wire::parse_opus_head(&packet.data) else {
            debug!("audio config packet without a parseable OpusHead");
            return Ok(());
        };

        let channels = usize::from(head.channels);
        if channels == 0 || channels > CHANNELS {
            return Err(AudioError::Decode(format!(
                "unsupported Opus channel count: {channels}"
            )));
        }

        self.channels = channels;
        self.pre_skip_remaining = usize::from(head.pre_skip);
        self.gain = opus_head_gain(&head);
        self.native = NativeOpusDecoder::new(channels);
        self.opus = if self.native.is_some() {
            None
        } else {
            Some(
                OpusDecoder::new(SAMPLE_RATE, channels)
                    .map_err(|error| AudioError::Decode(error.to_string()))?,
            )
        };

        info!(
            channels,
            pre_skip = head.pre_skip,
            input_sample_rate = head.input_sample_rate,
            gain_db = head.output_gain_db(),
            "opus stream configured"
        );
        Ok(())
    }

    fn decode_opus(
        &mut self,
        packet: &AudioPacket,
        out: &mut Vec<i16>,
        shared: Option<&Shared>,
    ) -> Result<(), AudioError> {
        // A config packet should have arrived first; fall back to the packet
        // TOC so audio still starts if the server omits extradata.
        if self.native.is_none() && self.opus.is_none() {
            let channels = opus_packet_channels(&packet.data);
            self.channels = channels;
            self.native = NativeOpusDecoder::new(channels);
            if self.native.is_none() {
                self.opus = Some(
                    OpusDecoder::new(SAMPLE_RATE, channels)
                        .map_err(|error| AudioError::Decode(error.to_string()))?,
                );
            }
        }

        let channels = self.channels;
        let capacity = MAX_FRAME_SAMPLES_PER_CHANNEL * channels;
        let input = (!packet.data.is_empty()).then_some(packet.data.as_slice());
        // libopus fills the whole output buffer on packet-loss concealment, so
        // request the previous frame size instead of the 120 ms maximum.
        let requested = if input.is_none() {
            self.last_frames.max(960) * channels
        } else {
            capacity
        };
        let decoded = if let Some(native) = self.native.as_mut() {
            match native.decode(input, &mut self.scratch[..requested]) {
                Ok(frames) if frames <= MAX_FRAME_SAMPLES_PER_CHANNEL => frames,
                Ok(frames) => {
                    return Err(AudioError::Decode(format!(
                        "decoder returned {frames} samples per channel (max {MAX_FRAME_SAMPLES_PER_CHANNEL})"
                    )))
                }
                Err(error) => {
                    debug!("dropping undecodable opus packet: {error}");
                    if let Some(shared) = shared {
                        shared.decode_errors.fetch_add(1, Ordering::Relaxed);
                    }
                    return Ok(());
                }
            }
        } else {
            let decoder = self.opus.as_mut().expect("created above");
            match decoder.decode(&packet.data, &mut self.scratch[..capacity], false) {
                Ok(frames) if frames <= MAX_FRAME_SAMPLES_PER_CHANNEL => frames,
                Ok(frames) => {
                    return Err(AudioError::Decode(format!(
                        "decoder returned {frames} samples per channel (max {MAX_FRAME_SAMPLES_PER_CHANNEL})"
                    )))
                }
                Err(error) => {
                    // A single corrupt packet must not kill the stream.
                    debug!("dropping undecodable opus packet: {error}");
                    if let Some(shared) = shared {
                        shared.decode_errors.fetch_add(1, Ordering::Relaxed);
                    }
                    return Ok(());
                }
            }
        };

        if decoded > 0 {
            self.last_frames = decoded;
        }
        let duration = samples_to_duration(decoded * channels);

        // Insert silence for lost/queued audio before this packet.
        if self.conceal_gaps {
            self.conceal_gap(packet.pts, out, shared);
        }

        // Drop the Opus pre-skip (encoder delay) once, at the stream start.
        let mut start = 0usize;
        if self.pre_skip_remaining > 0 {
            let skip = self.pre_skip_remaining.min(decoded);
            start = skip;
            self.pre_skip_remaining -= skip;
        }
        let frames = decoded - start;
        if frames == 0 {
            return Ok(());
        }

        // Convert mono to the stereo layout used by SDL.
        let pcm: &[i16] = if channels == 1 {
            self.stereo.clear();
            self.stereo.reserve(frames * CHANNELS);
            for &sample in &self.scratch[start..start + frames] {
                self.stereo.push(sample);
                self.stereo.push(sample);
            }
            &self.stereo
        } else {
            &self.scratch[start * CHANNELS..(start + frames) * CHANNELS]
        };

        append_pcm(out, pcm, self.gain);

        if let Some(shared) = shared {
            shared
                .decoded_frames
                .fetch_add(frames as u64, Ordering::Relaxed);
        }

        // Track the expected end of this packet so the next gap is measurable.
        self.last_end_pts = Some(packet.pts.saturating_add(duration.as_micros() as u64));
        Ok(())
    }

    fn conceal_gap(&mut self, pts: u64, out: &mut Vec<i16>, shared: Option<&Shared>) {
        let Some(expected) = self.last_end_pts else {
            return;
        };

        if pts <= expected {
            return;
        }

        let gap = Duration::from_micros(pts - expected);
        if gap < GAP_THRESHOLD {
            return;
        }

        let gap = gap.min(MAX_GAP_FILL);
        let frames = duration_to_samples(gap) / CHANNELS;
        if frames == 0 {
            return;
        }

        out.extend(std::iter::repeat_n(0i16, frames * CHANNELS));
        if let Some(shared) = shared {
            shared
                .concealment_samples
                .fetch_add((frames * CHANNELS) as u64, Ordering::Relaxed);
        }
        // Do not count the silence as decoded frames, but keep timing stable.
        debug!(gap_ms = gap.as_millis(), "concealed audio gap");
    }

    fn decode_raw(&mut self, packet: &AudioPacket, out: &mut Vec<i16>) {
        // Android `audio/raw` output is 16-bit little-endian PCM, 48 kHz stereo.
        let start = out.len();
        out.reserve(packet.data.len() / 2);
        for chunk in packet.data.chunks_exact(2) {
            out.push(i16::from_le_bytes([chunk[0], chunk[1]]));
        }
        if self.gain != 1.0 {
            let end = out.len();
            for sample in &mut out[start..end] {
                *sample = scale_sample(*sample, self.gain);
            }
        }
    }
}

fn append_pcm(out: &mut Vec<i16>, pcm: &[i16], gain: f32) {
    let start = out.len();
    out.extend_from_slice(pcm);
    if (gain - 1.0).abs() > f32::EPSILON {
        for sample in &mut out[start..] {
            *sample = scale_sample(*sample, gain);
        }
    }
}

/// Linear gain from the OpusHead `output_gain` field (Q7.8 dB).
fn opus_head_gain(head: &wire::OpusHead) -> f32 {
    10f32.powf(head.output_gain_db() / 20.0).clamp(0.0625, 16.0)
}

/// Derive the channel count from an Opus TOC byte when no OpusHead is seen.
fn opus_packet_channels(packet: &[u8]) -> usize {
    match packet.first() {
        // TOC bit 2 is the "stereo" flag for a single-stream packet.
        Some(toc) if toc & 0x04 != 0 => 2,
        Some(_) => 1,
        // An empty packet is packet loss concealment; keep the previous layout.
        None => 2,
    }
}

/// Playback handle for a live scrcpy audio stream.
///
/// Holds the SDL audio device (which must stay alive) and the decode thread.
/// Dropping the player stops playback; call [`AudioPlayer::shutdown`] after
/// closing the audio socket to join the decode thread.
pub struct AudioPlayer {
    device: AudioDevice<OutputCallback>,
    shared: Arc<Shared>,
    decode: Option<JoinHandle<()>>,
    /// Socket clone used to unblock the decode thread on shutdown.
    stream_shutdown: Option<TcpStream>,
    // Keep the SDL context (or the caller-provided subsystem) alive.
    _sdl: Option<sdl2::Sdl>,
}

impl AudioPlayer {
    /// Start decoding and playing an scrcpy audio stream.
    ///
    /// This blocks until the 4-byte codec id arrives (the server sends it
    /// immediately after the socket is accepted) and opens the default audio
    /// device. Call it on the thread that owns the SDL context.
    pub fn start(reader: impl Read + Send + 'static) -> Result<Self, AudioError> {
        Self::with_config(reader, AudioPlayerConfig::default())
    }

    /// Like [`AudioPlayer::start`], with explicit configuration.
    pub fn with_config(
        reader: impl Read + Send + 'static,
        config: AudioPlayerConfig,
    ) -> Result<Self, AudioError> {
        let sdl = sdl2::init().map_err(AudioError::Device)?;
        let audio = sdl.audio().map_err(AudioError::Device)?;

        Self::open(reader, &audio, config, Some(sdl), None)
    }

    /// Start playback from the scrcpy audio `TcpStream`.
    ///
    /// Keeps a socket clone so [`AudioPlayer::stop`] can unblock and shut down
    /// the decode thread even while it is blocked in `read()`.
    pub fn start_tcp(stream: TcpStream) -> Result<Self, AudioError> {
        Self::with_config_tcp(stream, AudioPlayerConfig::default())
    }

    /// Like [`AudioPlayer::start_tcp`], with explicit configuration.
    pub fn with_config_tcp(
        stream: TcpStream,
        config: AudioPlayerConfig,
    ) -> Result<Self, AudioError> {
        let shutdown_handle = stream.try_clone().ok();
        let sdl = sdl2::init().map_err(AudioError::Device)?;
        let audio = sdl.audio().map_err(AudioError::Device)?;

        Self::open(stream, &audio, config, Some(sdl), shutdown_handle)
    }

    /// Start using an existing SDL audio subsystem (no SDL re-initialisation).
    pub fn start_with_subsystem(
        reader: impl Read + Send + 'static,
        audio: &AudioSubsystem,
        config: AudioPlayerConfig,
    ) -> Result<Self, AudioError> {
        Self::open(reader, audio, config, None, None)
    }

    /// Start from the audio `TcpStream` using an existing SDL subsystem.
    ///
    /// This is the recommended constructor when the application already owns
    /// an SDL context (the player does): it avoids initialising SDL twice and
    /// keeps [`AudioPlayer::stop`] able to unblock the decode thread.
    pub fn start_tcp_with_subsystem(
        stream: TcpStream,
        audio: &AudioSubsystem,
        config: AudioPlayerConfig,
    ) -> Result<Self, AudioError> {
        let shutdown_handle = stream.try_clone().ok();
        Self::open(stream, audio, config, None, shutdown_handle)
    }

    fn open(
        mut reader: impl Read + Send + 'static,
        audio: &AudioSubsystem,
        config: AudioPlayerConfig,
        sdl: Option<sdl2::Sdl>,
        stream_shutdown: Option<TcpStream>,
    ) -> Result<Self, AudioError> {
        let config = config.sanitized();

        // Read and validate the codec id before touching the audio device, so
        // unsupported streams fail fast and synchronously.
        let codec = wire::read_audio_codec(&mut reader)?;
        if !codec.is_decodable_by_bundled_player() {
            return Err(AudioError::UnsupportedCodec(codec));
        }

        let shared = Arc::new(Shared::new(&config));
        let desired = AudioSpecDesired {
            freq: Some(SAMPLE_RATE as i32),
            channels: Some(CHANNELS as u8),
            samples: Some(config.device_buffer_samples),
        };

        let device = audio
            .open_playback(config.device_name.as_deref(), &desired, |spec| {
                info!(
                    freq = spec.freq,
                    channels = spec.channels,
                    samples = spec.samples,
                    "SDL audio device opened"
                );
                OutputCallback {
                    shared: shared.clone(),
                }
            })
            .map_err(|error| {
                AudioError::Device(format!(
                    "could not open audio device {:?}: {error}",
                    config.device_name.as_deref().unwrap_or("<default>")
                ))
            })?;

        // SDL 0.39's `resume()` is infallible (it unpauses the device).
        device.resume();

        let thread_shared = shared.clone();
        let conceal_gaps = config.conceal_gaps;
        let decode = thread::Builder::new()
            .name("scrcpy-audio".to_string())
            .spawn(move || {
                decode_loop(reader, codec, conceal_gaps, &thread_shared);
                thread_shared.ended.store(true, Ordering::Relaxed);
            })
            .map_err(|error| AudioError::Thread(error.to_string()))?;

        info!(codec = %codec, "audio playback started");

        Ok(Self {
            device,
            shared,
            decode: Some(decode),
            stream_shutdown,
            _sdl: sdl,
        })
    }

    /// The layout SDL actually opened (SDL converts to the device format).
    pub fn spec(&self) -> &AudioSpec {
        self.device.spec()
    }

    pub fn output_device_names(&self) -> Vec<String> {
        output_device_names(self.device.subsystem())
    }

    pub fn volume(&self) -> f32 {
        self.shared.volume()
    }

    pub fn set_volume(&self, volume: f32) {
        self.shared.set_volume(volume);
    }

    pub fn is_muted(&self) -> bool {
        self.shared.muted()
    }

    pub fn set_muted(&self, muted: bool) {
        self.shared.muted.store(muted, Ordering::Relaxed);
    }

    /// Toggle mute and return the new state.
    pub fn toggle_mute(&self) -> bool {
        let muted = !self.shared.muted();
        self.shared.muted.store(muted, Ordering::Relaxed);
        muted
    }

    pub fn stats(&self) -> AudioStats {
        self.shared.stats()
    }

    pub fn is_streaming(&self) -> bool {
        !self.shared.ended.load(Ordering::Relaxed)
    }

    /// Stop playback without waiting for the decode thread.
    ///
    /// Unblocks the decode thread (when the player was started with
    /// [`AudioPlayer::start_tcp`]) and pauses the SDL device. Use this from UI
    /// code, then call [`AudioPlayer::shutdown`] to join the thread.
    pub fn stop(&mut self) {
        self.shared.shutdown.store(true, Ordering::Relaxed);
        if let Some(stream) = &self.stream_shutdown {
            let _ = stream.shutdown(Shutdown::Both);
        }
        // `pause()` is infallible in sdl2 0.39.
        self.device.pause();
    }

    /// Stop playback and join the decode thread.
    ///
    /// With a TCP stream this returns promptly because [`AudioPlayer::stop`]
    /// shuts the socket down. With an arbitrary [`Read`] the join waits for
    /// the reader to return EOF/error.
    pub fn shutdown(mut self) -> thread::Result<()> {
        self.stop();
        match self.decode.take() {
            Some(handle) => handle.join(),
            None => Ok(()),
        }
    }
}

impl Drop for AudioPlayer {
    fn drop(&mut self) {
        // Never join here: with an arbitrary reader the decode thread may be
        // blocked on a read owned by the session. `stop()` unblocks TCP
        // streams; otherwise the thread exits on EOF.
        self.stop();
        self.decode.take();
    }
}

/// Decode a scrcpy audio stream to interleaved 48 kHz stereo PCM.
///
/// Reads the codec id, then decodes until EOF or until `max_frames` sample
/// frames are produced (`0` = unlimited). This is the headless path used by
/// tests and diagnostics; it does not open an audio device.
pub fn decode_stream_to_pcm<R: Read>(
    mut reader: R,
    max_frames: usize,
) -> Result<Vec<i16>, AudioError> {
    let codec = wire::read_audio_codec(&mut reader)?;
    let mut decoder = StreamDecoder::new(codec, true)?;
    let mut pcm = Vec::new();

    loop {
        let packet = match wire::read_audio_packet(&mut reader) {
            Ok(packet) => packet,
            Err(scrcpy_engine::Error::Io(error))
                if error.kind() == io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(error) => return Err(error.into()),
        };

        decoder.decode_into(&packet, &mut pcm, None)?;

        if max_frames > 0 && pcm.len() / CHANNELS >= max_frames {
            break;
        }
    }

    Ok(pcm)
}

/// List SDL playback device names.
pub fn output_device_names(audio: &AudioSubsystem) -> Vec<String> {
    let Some(count) = audio.num_audio_playback_devices() else {
        return Vec::new();
    };

    (0..count)
        .filter_map(|index| audio.audio_playback_device_name(index).ok())
        .collect()
}

/// Decode loop used by the playback thread.
fn decode_loop<R: Read>(mut reader: R, codec: AudioCodec, conceal_gaps: bool, shared: &Shared) {
    let mut decoder = match StreamDecoder::new(codec, conceal_gaps) {
        Ok(decoder) => decoder,
        Err(error) => {
            warn!("audio decoder setup failed: {error}");
            *lock(&shared.last_error) = Some(error.to_string());
            return;
        }
    };

    let mut pcm = Vec::with_capacity(MAX_FRAME_SAMPLES_PER_CHANNEL * CHANNELS);

    // `ANDROID_DESKTOP_AUDIO_DEBUG=1` logs the stream rate once per second; it
    // is off by default and never contains audio content.
    let debug = std::env::var_os("ANDROID_DESKTOP_AUDIO_DEBUG").is_some();
    let mut debug_packets = 0u64;
    let mut debug_bytes = 0usize;
    let mut debug_timeouts = 0u64;
    let mut debug_decode = 0u128;
    let mut debug_push = 0u128;
    let mut debug_at = Instant::now();

    loop {
        if shared.shutdown.load(Ordering::Relaxed) {
            break;
        }

        let packet = match wire::read_audio_packet(&mut reader) {
            Ok(packet) => packet,
            // Timeouts are normal on an idle stream (the session sets a read
            // timeout on the socket); keep waiting.
            Err(scrcpy_engine::Error::Io(error))
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                debug_timeouts += 1;
                if debug && debug_at.elapsed() >= Duration::from_secs(1) {
                    info!(
                        packets = debug_packets,
                        bytes = debug_bytes,
                        timeouts = debug_timeouts,
                        "audio stream 1s window"
                    );
                    debug_packets = 0;
                    debug_bytes = 0;
                    debug_timeouts = 0;
                    debug_at = Instant::now();
                }
                continue;
            }
            Err(scrcpy_engine::Error::Io(error))
                if error.kind() == io::ErrorKind::UnexpectedEof =>
            {
                debug!("audio stream ended (EOF)");
                break;
            }
            Err(error) => {
                warn!("audio stream read failed: {error}");
                *lock(&shared.last_error) = Some(error.to_string());
                break;
            }
        };

        let decode_started = Instant::now();
        shared.packets.fetch_add(1, Ordering::Relaxed);
        debug_packets += 1;
        debug_bytes += packet.data.len();
        if debug && debug_at.elapsed() >= Duration::from_secs(1) {
            info!(
                packets = debug_packets,
                bytes = debug_bytes,
                timeouts = debug_timeouts,
                queued = shared
                    .buffer
                    .lock()
                    .map(|buffer| buffer.depth())
                    .unwrap_or(0),
                decode_ms = debug_decode / 1_000_000,
                push_ms = debug_push / 1_000_000,
                underrun = shared.stats().underrun_samples,
                dropped = shared.stats().dropped_samples,
                "audio stream 1s window"
            );
            debug_packets = 0;
            debug_bytes = 0;
            debug_timeouts = 0;
            debug_decode = 0;
            debug_push = 0;
            debug_at = Instant::now();
        }

        pcm.clear();
        if let Err(error) = decoder.decode_into(&packet, &mut pcm, Some(shared)) {
            warn!("audio decode failed: {error}");
            *lock(&shared.last_error) = Some(error.to_string());
            break;
        }

        debug_decode += decode_started.elapsed().as_nanos();
        let push_started = Instant::now();
        if !pcm.is_empty() {
            shared.push(&pcm);
        }
        debug_push += push_started.elapsed().as_nanos();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scrcpy_engine::audio::OpusHead;
    use std::io::Cursor;

    // Real 20 ms/48 kHz Opus packets produced with `ffmpeg -c:a libopus`
    // (stereo, 32 kbit/s CBR, `-application audio`). Kept as fixtures so the
    // decoder tests are hermetic and need no encoder at test time.
    const OPUS_STEREO_PACKET_1: &str = "7c87fca9201e793019e0c6c00f4feace05bc2fa19645fd00e48f48150db2df902a6326a27a27d07537fc9db4c33c281689099f4a8fd938f502d525ada75fc3eb0073df8a13c78762d234eadae89f6909";
    const OPUS_STEREO_PACKET_2: &str = "7c87ff4d1e9f31f206c2b05552fd0341c6c207371f43d3a129da04b78fceced4c2d2677548544e046e2c7a717e36098f1fe17b94fb87a52c21b835c3b0f75f164b76e2a325d72f330a219f062160025b";
    const OPUS_MONO_PACKET_1: &str = "7881d3e66670d1ac48034932d673f073525d668929dbbd9d7cabd04cd15150a5f0e6f310fae45f829fa9e0946a943e90357b4b9af1f6a172ce0f5d4f";

    fn hex(text: &str) -> Vec<u8> {
        assert_eq!(text.len() % 2, 0);
        (0..text.len())
            .step_by(2)
            .map(|index| u8::from_str_radix(&text[index..index + 2], 16).expect("hex"))
            .collect()
    }

    fn opus_head(channels: u8, pre_skip: u16) -> Vec<u8> {
        let mut head = Vec::with_capacity(19);
        head.extend_from_slice(b"OpusHead");
        head.push(1);
        head.push(channels);
        head.extend_from_slice(&pre_skip.to_le_bytes());
        head.extend_from_slice(&48_000u32.to_le_bytes());
        head.extend_from_slice(&0i16.to_le_bytes());
        head.push(0);
        head
    }

    fn android_csd(head: &[u8]) -> Vec<u8> {
        let mut csd = Vec::with_capacity(head.len() + 16);
        csd.extend_from_slice(b"AOPUSHDR");
        csd.extend_from_slice(&(head.len() as u64).to_ne_bytes());
        csd.extend_from_slice(head);
        csd
    }

    fn frame(pts: u64, config: bool, payload: &[u8]) -> Vec<u8> {
        let mut flags = pts;
        if config {
            flags |= 1u64 << 62;
        }
        let mut bytes = Vec::with_capacity(12 + payload.len());
        bytes.extend_from_slice(&flags.to_be_bytes());
        bytes.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        bytes.extend_from_slice(payload);
        bytes
    }

    fn stream(codec: &[u8], packets: &[(u64, bool, Vec<u8>)]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(codec);
        for (pts, config, payload) in packets {
            bytes.extend_from_slice(&frame(*pts, *config, payload));
        }
        bytes
    }

    #[test]
    fn jitter_buffer_roundtrip_and_underrun() {
        let mut buffer =
            JitterBuffer::with_durations(Duration::from_millis(50), Duration::from_millis(500));

        assert_eq!(buffer.pop(&mut [0i16; 8]), 0);

        let pcm: Vec<i16> = (1..=100).collect();
        assert_eq!(buffer.push(&pcm), 0);
        assert_eq!(buffer.depth(), 100);

        let mut out = [0i16; 40];
        assert_eq!(buffer.pop(&mut out), 40);
        assert_eq!(&out[..4], &[1, 2, 3, 4]);
        assert_eq!(buffer.depth(), 60);

        let mut tail = [7i16; 100];
        let copied = buffer.pop(&mut tail);
        assert_eq!(copied, 60);
        assert_eq!(tail[59], 100);
        assert!(tail[60..].iter().all(|sample| *sample == 0));

        let stats = buffer.stats();
        assert_eq!(stats.pushed, 100);
        assert_eq!(stats.played, 100);
        // 8 samples (the initial empty pop) + 40 (the short tail) were silence.
        assert_eq!(stats.underrun, 48);
        assert_eq!(stats.dropped, 0);
    }

    #[test]
    fn jitter_buffer_bounds_latency_by_dropping_oldest_audio() {
        let mut buffer = JitterBuffer::new(4_800, 48_000); // 50 ms target
        let pcm: Vec<i16> = (0..24_000).map(|value| value as i16).collect();

        let dropped = buffer.push(&pcm);
        assert_eq!(dropped, 19_200);
        assert_eq!(buffer.depth(), 4_800);
        assert_eq!(buffer.depth_duration(), Duration::from_millis(50));

        let mut out = [0i16; 2];
        buffer.pop(&mut out);
        // The oldest 19_200 samples were dropped, so playback resumes at 19_200.
        assert_eq!(out, [19_200i16, 19_201]);

        let stats = buffer.stats();
        assert_eq!(stats.dropped, 19_200);
    }

    #[test]
    fn jitter_buffer_keeps_channels_aligned() {
        let mut buffer = JitterBuffer::new(200, 400);
        // trim_threshold is capped at `max` (400): 402 samples is over budget.
        let dropped = buffer.push(&vec![0i16; 402]);
        assert_eq!(dropped, 202);
        assert_eq!(dropped % CHANNELS, 0);
        assert_eq!(buffer.depth(), 200);
        assert_eq!(buffer.depth() % CHANNELS, 0);
    }

    #[test]
    fn jitter_buffer_target_can_change() {
        let mut buffer = JitterBuffer::new(4_800, 48_000);
        buffer.set_target(2_400);
        assert_eq!(buffer.target_samples(), 2_400);

        buffer.push(&vec![1i16; 10_000]);
        assert_eq!(buffer.depth(), 2_400);
    }

    #[test]
    fn gain_is_linear_and_mute_is_silent() {
        let mut samples = [1_000i16, -1_000, 0, 32_767];
        apply_gain(&mut samples, 0.5, false);
        assert_eq!(samples, [500, -500, 0, 16_384]);

        let mut samples = [1_000i16, -1_000, 0, 32_767];
        apply_gain(&mut samples, 1.0, true);
        assert_eq!(samples, [0, 0, 0, 0]);
    }

    #[test]
    fn gain_clips_and_handles_volume_above_unity() {
        let mut samples = [20_000i16, -20_000, 1];
        apply_gain(&mut samples, 3.0, false);
        assert_eq!(samples, [32_767, -32_768, 3]);
    }

    #[test]
    fn opus_head_gain_is_applied() {
        let head = OpusHead {
            channels: 2,
            pre_skip: 0,
            input_sample_rate: 48_000,
            output_gain_q8: 0,
            mapping_family: 0,
        };
        assert!((opus_head_gain(&head) - 1.0).abs() < 1e-6);

        let head = OpusHead {
            output_gain_q8: 256 * 6, // +6.02 dB
            ..head
        };
        assert!((opus_head_gain(&head) - 2.0).abs() < 0.01);
    }

    #[test]
    fn decodes_real_opus_stream_to_stereo_pcm() {
        let packets = vec![
            (0u64, true, android_csd(&opus_head(2, 0))),
            (20_000, false, hex(OPUS_STEREO_PACKET_1)),
            (40_000, false, hex(OPUS_STEREO_PACKET_2)),
        ];
        let bytes = stream(b"opus", &packets);

        let pcm = decode_stream_to_pcm(Cursor::new(bytes), 0).expect("decode");
        assert_eq!(pcm.len(), 2 * 960 * CHANNELS);
        assert!(pcm.iter().any(|sample| *sample != 0));
    }

    #[test]
    fn decodes_mono_opus_as_stereo() {
        let packets = vec![
            (0u64, true, android_csd(&opus_head(1, 0))),
            (20_000, false, hex(OPUS_MONO_PACKET_1)),
        ];
        let bytes = stream(b"opus", &packets);

        let pcm = decode_stream_to_pcm(Cursor::new(bytes), 0).expect("decode");
        assert_eq!(pcm.len(), 960 * CHANNELS);
        for pair in pcm.chunks_exact(CHANNELS) {
            assert_eq!(pair[0], pair[1], "mono must be duplicated to both channels");
        }
        assert!(pcm.iter().any(|sample| *sample != 0));
    }

    #[test]
    fn applies_opus_pre_skip() {
        // pre_skip 312 samples: the first packet yields 960 - 312 = 648 frames.
        let packets = vec![
            (0u64, true, android_csd(&opus_head(2, 312))),
            (20_000, false, hex(OPUS_STEREO_PACKET_1)),
        ];
        let bytes = stream(b"opus", &packets);

        let pcm = decode_stream_to_pcm(Cursor::new(bytes), 0).expect("decode");
        assert_eq!(pcm.len(), 648 * CHANNELS);
    }

    #[test]
    fn conceals_timestamp_gaps_with_silence() {
        // Packet 1 covers 0..20 ms. The next packet is stamped at 100 ms, so
        // 80 ms of audio is missing and must be replaced by silence.
        let packets = vec![
            (0u64, true, android_csd(&opus_head(2, 0))),
            (0, false, hex(OPUS_STEREO_PACKET_1)),
            (100_000, false, hex(OPUS_STEREO_PACKET_2)),
        ];
        let bytes = stream(b"opus", &packets);

        let pcm = decode_stream_to_pcm(Cursor::new(bytes), 0).expect("decode");
        let gap_frames = 3_840; // 80 ms at 48 kHz
        assert_eq!(pcm.len(), (960 + gap_frames + 960) * CHANNELS);

        let gap_start = 960 * CHANNELS;
        let gap_end = gap_start + gap_frames * CHANNELS;
        assert!(pcm[gap_start..gap_end].iter().all(|sample| *sample == 0));
        assert!(pcm[..gap_start].iter().any(|sample| *sample != 0));
        assert!(pcm[gap_end..].iter().any(|sample| *sample != 0));
    }

    #[test]
    fn empty_packet_runs_packet_loss_concealment() {
        let packets = vec![
            (0u64, true, android_csd(&opus_head(2, 0))),
            (20_000, false, hex(OPUS_STEREO_PACKET_1)),
            (40_000, false, Vec::new()),
        ];
        let bytes = stream(b"opus", &packets);

        let pcm = decode_stream_to_pcm(Cursor::new(bytes), 0).expect("decode");
        assert_eq!(pcm.len(), 2 * 960 * CHANNELS);
    }

    #[test]
    fn decodes_raw_pcm_passthrough() {
        let raw: Vec<i16> = vec![1, 2, 3, 4, 5, 6, 7, 8];
        let payload: Vec<u8> = raw.iter().flat_map(|s| s.to_le_bytes()).collect();
        let bytes = stream(&[0, b'r', b'a', b'w'], &[(0u64, false, payload)]);

        let pcm = decode_stream_to_pcm(Cursor::new(bytes), 0).expect("decode");
        assert_eq!(pcm, raw);
    }

    #[test]
    fn rejects_unsupported_codec() {
        let bytes = stream(&[0, b'a', b'a', b'c'], &[]);
        match decode_stream_to_pcm(Cursor::new(bytes), 0) {
            Err(AudioError::UnsupportedCodec(AudioCodec::Aac)) => {}
            other => panic!("expected UnsupportedCodec, got {other:?}"),
        }
    }

    #[test]
    fn decodes_only_the_requested_number_of_frames() {
        let packets = vec![
            (0u64, true, android_csd(&opus_head(2, 0))),
            (20_000, false, hex(OPUS_STEREO_PACKET_1)),
            (40_000, false, hex(OPUS_STEREO_PACKET_2)),
        ];
        let bytes = stream(b"opus", &packets);

        let pcm = decode_stream_to_pcm(Cursor::new(bytes), 960).expect("decode");
        assert_eq!(pcm.len(), 960 * CHANNELS);
    }

    #[test]
    fn derives_channels_from_toc_without_opus_head() {
        let stereo = hex(OPUS_STEREO_PACKET_1);
        let mono = hex(OPUS_MONO_PACKET_1);
        assert_eq!(opus_packet_channels(&stereo), 2);
        assert_eq!(opus_packet_channels(&mono), 1);
        assert_eq!(opus_packet_channels(&[]), 2);
    }

    #[test]
    fn sanitizes_config_bounds() {
        let config = AudioPlayerConfig {
            volume: f32::NAN,
            target_buffering: Duration::from_millis(0),
            max_buffering: Duration::from_millis(0),
            device_buffer_samples: 1,
            ..AudioPlayerConfig::default()
        }
        .sanitized();

        assert_eq!(config.volume, 1.0);
        assert!(config.target_buffering >= Duration::from_millis(10));
        assert!(config.max_buffering >= config.target_buffering);
        assert_eq!(config.device_buffer_samples, 256);
    }

    #[test]
    fn stats_snapshot_starts_empty() {
        let config = AudioPlayerConfig::default().sanitized();
        let shared = Shared::new(&config);
        let stats = shared.stats();

        assert_eq!(stats.packets, 0);
        assert!(!stats.ended);
        assert_eq!(stats.queued_duration, Duration::ZERO);
        assert_eq!(stats.last_error, None);

        shared.push(&[1, 2, 3, 4]);
        shared.set_volume(0.25);
        assert_eq!(shared.stats().queued_samples, 4);
        assert_eq!(shared.volume(), 0.25);
    }
}
