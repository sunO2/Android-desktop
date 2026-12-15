//! scrcpy **audio** stream protocol helpers.
//!
//! Protocol reference (scrcpy 4.x, `doc/develop.md` + server `Streamer`):
//!
//! * On the audio socket the device first sends a 4-byte codec id, exactly like
//!   the video socket.
//! * Unlike video, there is **no** 12-byte *session packet* on the audio
//!   stream: the codec id is immediately followed by media packets.
//! * Each media packet is a 12-byte header plus payload. The header layout is
//!   identical to video:
//!
//! ```text
//!   byte 0   byte 1   byte 2   byte 3   byte 4   byte 5   byte 6   byte 7
//!  0CK..... ........ ........ ........ ........ ........ ........ ........
//!   ^^^<--------------------------------------------------------------->
//!   |||                          PTS (61 bits)
//!   || `-- key frame flag
//!   | `--- config packet flag
//!    `---- media packet flag (1 = header is a *session* packet, never valid
//!          on the audio stream)
//!
//!   byte 8   byte 9   byte 10  byte 11
//!  <---------------------------------> <---------------- payload
//!              packet size (u32, BE)
//! ```
//!
//! The codec id is the ASCII fourcc of the codec (`"opus"`, `"flac"`, ...).
//! A codec id of `0` means "the device disabled the audio stream" and `1`
//! means "a fatal configuration error occurred", exactly like video.
//!
//! This module is transport agnostic: it only needs [`Read`]. It is used by
//! the player to consume `ScrcpySession::audio` (a `TcpStream`).

use std::fmt;
use std::io::Read;

use crate::error::{Error, Result};

/// Length of the audio codec id at the start of the audio stream.
pub const AUDIO_CODEC_ID_SIZE: usize = 4;
/// Length of a media packet header (identical to the video frame header).
pub const AUDIO_PACKET_HEADER_SIZE: usize = 12;
/// Safety limit for a single audio packet.
///
/// Opus packets are a few hundred bytes, raw PCM chunks at 48 kHz stereo are
/// still far below this. The limit protects the host from a malicious or
/// desynchronised server.
pub const MAX_AUDIO_PACKET_SIZE: usize = 1 << 20; // 1 MiB

const PTS_MASK: u64 = (1u64 << 61) - 1;
const FLAG_CONFIG: u64 = 1u64 << 62;
const FLAG_KEY_FRAME: u64 = 1u64 << 61;
const FLAG_SESSION: u64 = 1u64 << 63;

/// Audio codecs supported by the scrcpy server protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioCodec {
    Opus,
    Aac,
    Flac,
    /// Raw PCM (`--audio-codec=raw`), 16-bit little-endian interleaved.
    Raw,
    Unknown(u32),
}

impl AudioCodec {
    /// Decode a 4-byte fourcc.
    pub fn from_id(id: u32) -> Self {
        match id {
            0x6f70_7573 => Self::Opus, // "opus"
            0x0061_6163 => Self::Aac,  // "\0aac"
            0x666c_6163 => Self::Flac, // "flac"
            0x0072_6177 => Self::Raw,  // "\0raw"
            id => Self::Unknown(id),
        }
    }

    /// The on-the-wire fourcc.
    pub fn id(&self) -> u32 {
        match self {
            Self::Opus => 0x6f70_7573,
            Self::Aac => 0x0061_6163,
            Self::Flac => 0x666c_6163,
            Self::Raw => 0x0072_6177,
            Self::Unknown(id) => *id,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::Opus => "opus",
            Self::Aac => "aac",
            Self::Flac => "flac",
            Self::Raw => "raw",
            Self::Unknown(_) => "unknown",
        }
    }

    /// Whether the bundled pure-Rust player can decode this codec without
    /// additional native dependencies.
    pub fn is_decodable_by_bundled_player(&self) -> bool {
        matches!(self, Self::Opus | Self::Raw)
    }
}

impl fmt::Display for AudioCodec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown(id) => write!(f, "unknown(0x{id:08x})"),
            codec => f.write_str(codec.name()),
        }
    }
}

/// One encoded audio packet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioPacket {
    /// Presentation timestamp in microseconds (lower 61 bits).
    pub pts: u64,
    /// Codec configuration packet (e.g. the Opus `OpusHead` extradata).
    pub config: bool,
    /// Key frame flag (kept for symmetry with video; usually false for audio).
    pub key_frame: bool,
    /// Encoded payload. Empty for an Opus "packet loss" packet.
    pub data: Vec<u8>,
}

impl AudioPacket {
    /// Whether this packet only carries codec configuration data.
    pub fn is_config(&self) -> bool {
        self.config
    }
}

/// Information parsed from an Opus `OpusHead` identification header.
///
/// The scrcpy server sends a bare `OpusHead` as the first *config* packet
/// (it strips the Android `MediaCodec` codec-specific-data box before writing):
///
/// ```text
/// "OpusHead" | version | channels | pre_skip (LE) | input rate (LE) | ...
/// ```
///
/// Some servers/forks forward the raw box instead:
///
/// ```text
/// "AOPUSHDR" | u64 size (native endian) | "OpusHead" | version | channels | ...
/// ```
///
/// [`parse_opus_head`] accepts both forms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpusHead {
    /// Number of channels (1 or 2 for scrcpy).
    pub channels: u8,
    /// Number of samples to discard at the start of the stream.
    pub pre_skip: u16,
    /// Original input sample rate (informational; Opus always decodes at 48 kHz).
    pub input_sample_rate: u32,
    /// Output gain in Q7.8 dB (divide by 256.0).
    pub output_gain_q8: i16,
    /// Channel mapping family (0 = mono/stereo).
    pub mapping_family: u8,
}

impl OpusHead {
    /// Opus always decodes at 48 kHz.
    pub const SAMPLE_RATE: u32 = 48_000;

    /// Output gain in decibels.
    pub fn output_gain_db(&self) -> f32 {
        f32::from(self.output_gain_q8) / 256.0
    }
}

/// Metadata derived from the stream codec id and config packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioMetadata {
    pub codec: AudioCodec,
    pub sample_rate: u32,
    pub channels: u8,
}

/// Read the 4-byte codec id from the beginning of an audio stream.
pub fn read_audio_codec<R: Read>(reader: &mut R) -> Result<AudioCodec> {
    let mut buf = [0u8; AUDIO_CODEC_ID_SIZE];
    reader.read_exact(&mut buf)?;
    let id = u32::from_be_bytes(buf);
    match id {
        0 => Err(Error::Protocol(
            "server disabled the audio stream (codec id 0)".into(),
        )),
        1 => Err(Error::Protocol(
            "server reported an audio configuration error (codec id 1)".into(),
        )),
        id => Ok(AudioCodec::from_id(id)),
    }
}

/// Read one audio media packet (12-byte header + payload).
///
/// The header layout is shared with video, see the module documentation.
/// Session packets are rejected: they never appear on the audio stream.
pub fn read_audio_packet<R: Read>(reader: &mut R) -> Result<AudioPacket> {
    let mut header = [0u8; AUDIO_PACKET_HEADER_SIZE];
    reader.read_exact(&mut header)?;

    let pts_and_flags = u64::from_be_bytes(header[0..8].try_into().expect("8 bytes"));

    if pts_and_flags & FLAG_SESSION != 0 {
        return Err(Error::Protocol(
            "unexpected session packet in the audio stream".into(),
        ));
    }

    let size = u32::from_be_bytes(header[8..12].try_into().expect("4 bytes")) as usize;
    if size > MAX_AUDIO_PACKET_SIZE {
        return Err(Error::Protocol(format!(
            "audio packet size {size} exceeds the {MAX_AUDIO_PACKET_SIZE} byte safety limit"
        )));
    }

    let mut data = vec![0u8; size];
    reader.read_exact(&mut data)?;

    Ok(AudioPacket {
        pts: pts_and_flags & PTS_MASK,
        config: pts_and_flags & FLAG_CONFIG != 0,
        key_frame: pts_and_flags & FLAG_KEY_FRAME != 0,
        data,
    })
}

/// Streaming reader for an scrcpy audio socket.
///
/// Reads the codec id once, then yields [`AudioPacket`]s. Configuration
/// packets are still returned to the caller (a decoder may need them) and
/// remembered in [`AudioStreamReader::config`].
#[derive(Debug)]
pub struct AudioStreamReader<R> {
    reader: R,
    codec: AudioCodec,
    config: Option<Vec<u8>>,
    packets_read: u64,
}

impl<R: Read> AudioStreamReader<R> {
    /// Read the codec id and wrap the reader.
    pub fn new(mut reader: R) -> Result<Self> {
        let codec = read_audio_codec(&mut reader)?;
        Ok(Self {
            reader,
            codec,
            config: None,
            packets_read: 0,
        })
    }

    pub fn codec(&self) -> AudioCodec {
        self.codec
    }

    /// Most recent config packet payload (e.g. the Opus `OpusHead` CSD).
    pub fn config(&self) -> Option<&[u8]> {
        self.config.as_deref()
    }

    pub fn packets_read(&self) -> u64 {
        self.packets_read
    }

    /// Stream metadata derived from the codec id and, when available, the
    /// config packet.
    pub fn metadata(&self) -> AudioMetadata {
        match self.codec {
            AudioCodec::Opus => {
                let channels = self
                    .config
                    .as_deref()
                    .and_then(parse_opus_head)
                    .map(|head| head.channels)
                    .unwrap_or(2);
                AudioMetadata {
                    codec: self.codec,
                    sample_rate: OpusHead::SAMPLE_RATE,
                    channels,
                }
            }
            AudioCodec::Raw => AudioMetadata {
                codec: self.codec,
                sample_rate: OpusHead::SAMPLE_RATE,
                channels: 2,
            },
            codec => AudioMetadata {
                codec,
                sample_rate: OpusHead::SAMPLE_RATE,
                channels: 2,
            },
        }
    }

    /// Read the next packet. Blocks until a full packet is available.
    pub fn read_packet(&mut self) -> Result<AudioPacket> {
        let packet = read_audio_packet(&mut self.reader)?;
        if packet.config {
            self.config = Some(packet.data.clone());
        }
        self.packets_read += 1;
        Ok(packet)
    }

    pub fn into_inner(self) -> R {
        self.reader
    }
}

/// Parse an Opus `OpusHead` from either a bare header or the `AOPUSHDR`
/// wrapped `MediaCodec` codec-specific-data buffer that scrcpy sends.
pub fn parse_opus_head(data: &[u8]) -> Option<OpusHead> {
    const MAGIC: &[u8] = b"OpusHead";

    let payload = if data.starts_with(b"AOPUSHDR") {
        // "AOPUSHDR" + u64 size in *native* byte order (see scrcpy Streamer).
        if data.len() < 16 {
            return None;
        }
        let size = u64::from_ne_bytes(data[8..16].try_into().ok()?);
        let size = usize::try_from(size).ok()?;
        let end = 16usize.checked_add(size)?;
        data.get(16..end)?
    } else {
        data
    };

    let position = find_subslice(payload, MAGIC)?;
    let head = payload.get(position..)?;
    if head.len() < 19 {
        return None;
    }

    let version = head[8];
    // RFC 7845: the major version must be 0; a decoder must reject others.
    if version & 0xf0 != 0 {
        return None;
    }

    let channels = head[9];
    if channels == 0 {
        return None;
    }

    let pre_skip = u16::from_le_bytes([head[10], head[11]]);
    let input_sample_rate = u32::from_le_bytes(head[12..16].try_into().ok()?);
    let output_gain_q8 = i16::from_le_bytes([head[16], head[17]]);
    let mapping_family = head[18];

    Some(OpusHead {
        channels,
        pre_skip,
        input_sample_rate,
        output_gain_q8,
        mapping_family,
    })
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn packet(pts: u64, config: bool, key_frame: bool, payload: &[u8]) -> Vec<u8> {
        let mut flags = pts;
        if config {
            flags |= FLAG_CONFIG;
        }
        if key_frame {
            flags |= FLAG_KEY_FRAME;
        }

        let mut bytes = Vec::new();
        bytes.extend_from_slice(&flags.to_be_bytes());
        bytes.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        bytes.extend_from_slice(payload);
        bytes
    }

    #[test]
    fn parses_audio_codec_ids() {
        let cases = [
            (b"opus".as_slice(), AudioCodec::Opus),
            (&[0, b'a', b'a', b'c'], AudioCodec::Aac),
            (b"flac".as_slice(), AudioCodec::Flac),
            (&[0, b'r', b'a', b'w'], AudioCodec::Raw),
        ];

        for (bytes, expected) in cases {
            let mut cursor = Cursor::new(bytes.to_vec());
            assert_eq!(read_audio_codec(&mut cursor).unwrap(), expected);
            assert_eq!(expected.id().to_be_bytes(), bytes);
            assert_eq!(AudioCodec::from_id(expected.id()), expected);
        }
    }

    #[test]
    fn reports_unknown_codec_id() {
        let mut cursor = Cursor::new(0xdead_beefu32.to_be_bytes().to_vec());
        let codec = read_audio_codec(&mut cursor).unwrap();
        assert_eq!(codec, AudioCodec::Unknown(0xdead_beef));
        assert_eq!(codec.name(), "unknown");
        assert_eq!(codec.to_string(), "unknown(0xdeadbeef)");
    }

    #[test]
    fn rejects_disabled_and_failed_streams() {
        let error = read_audio_codec(&mut Cursor::new(0u32.to_be_bytes().to_vec())).unwrap_err();
        assert!(error.to_string().contains("disabled the audio stream"));

        let error = read_audio_codec(&mut Cursor::new(1u32.to_be_bytes().to_vec())).unwrap_err();
        assert!(error.to_string().contains("audio configuration error"));
    }

    #[test]
    fn parses_media_packet_header() {
        let bytes = packet(1234, false, true, b"opus-frame");
        let packet = read_audio_packet(&mut Cursor::new(bytes)).unwrap();

        assert_eq!(packet.pts, 1234);
        assert!(!packet.config);
        assert!(packet.key_frame);
        assert_eq!(packet.data, b"opus-frame");
    }

    #[test]
    fn parses_config_packet_and_ignores_pts() {
        // The server writes PACKET_FLAG_CONFIG *instead of* the pts.
        let bytes = packet(999_999, true, false, b"config");
        let packet = read_audio_packet(&mut Cursor::new(bytes)).unwrap();

        assert!(packet.config);
        assert!(packet.is_config());
        assert!(!packet.key_frame);
        assert_eq!(packet.pts, PTS_MASK & 999_999);
        assert_eq!(packet.data, b"config");
    }

    #[test]
    fn parses_empty_payload_packet() {
        // An empty Opus packet asks the decoder to run packet loss concealment.
        let bytes = packet(0, false, false, b"");
        let packet = read_audio_packet(&mut Cursor::new(bytes)).unwrap();
        assert!(packet.data.is_empty());
        assert_eq!(packet.pts, 0);
    }

    #[test]
    fn applies_the_61_bit_pts_mask() {
        let bytes = packet(PTS_MASK, false, true, b"x");
        let packet = read_audio_packet(&mut Cursor::new(bytes)).unwrap();
        assert_eq!(packet.pts, PTS_MASK);
        assert!(packet.key_frame);
    }

    #[test]
    fn rejects_session_packets_on_audio_stream() {
        let mut bytes = (1u64 << 63).to_be_bytes().to_vec();
        bytes.extend_from_slice(&0u32.to_be_bytes());

        let error = read_audio_packet(&mut Cursor::new(bytes)).unwrap_err();
        assert!(error.to_string().contains("session packet"));
    }

    #[test]
    fn rejects_oversized_packets_without_allocating() {
        let size = (MAX_AUDIO_PACKET_SIZE + 1) as u32;
        let mut bytes = 0u64.to_be_bytes().to_vec();
        bytes.extend_from_slice(&size.to_be_bytes());

        let error = read_audio_packet(&mut Cursor::new(bytes)).unwrap_err();
        assert!(error.to_string().contains("safety limit"));
    }

    #[test]
    fn rejects_truncated_header_and_payload() {
        let error = read_audio_packet(&mut Cursor::new(vec![0u8; 5])).unwrap_err();
        assert!(matches!(error, Error::Io(_)));

        let mut bytes = 0u64.to_be_bytes().to_vec();
        bytes.extend_from_slice(&16u32.to_be_bytes());
        bytes.extend_from_slice(b"short");

        let error = read_audio_packet(&mut Cursor::new(bytes)).unwrap_err();
        assert!(matches!(error, Error::Io(_)));
    }

    #[test]
    fn stream_reader_reads_codec_config_and_packets() {
        let opus_head = build_opus_head(2, 312, 48_000, 0x0100, 0);
        let mut stream = Vec::new();
        stream.extend_from_slice(b"opus");
        stream.extend_from_slice(&packet(0, true, false, &opus_head));
        stream.extend_from_slice(&packet(20_000, false, false, b"frame-1"));
        stream.extend_from_slice(&packet(40_000, false, false, b"frame-2"));

        let mut reader = AudioStreamReader::new(Cursor::new(stream)).unwrap();
        assert_eq!(reader.codec(), AudioCodec::Opus);
        assert_eq!(reader.config(), None);
        assert_eq!(reader.metadata().channels, 2);

        let config = reader.read_packet().unwrap();
        assert!(config.config);
        assert_eq!(reader.config(), Some(config.data.as_slice()));

        let metadata = reader.metadata();
        assert_eq!(
            metadata,
            AudioMetadata {
                codec: AudioCodec::Opus,
                sample_rate: 48_000,
                channels: 2,
            }
        );

        let first = reader.read_packet().unwrap();
        assert_eq!(first.pts, 20_000);
        assert_eq!(first.data, b"frame-1");

        let second = reader.read_packet().unwrap();
        assert_eq!(second.pts, 40_000);
        assert_eq!(reader.packets_read(), 3);

        assert!(reader.read_packet().is_err());
    }

    #[test]
    fn stream_reader_keeps_raw_codec_metadata() {
        let mut stream = Vec::new();
        stream.extend_from_slice(&[0, b'r', b'a', b'w']);
        let reader = AudioStreamReader::new(Cursor::new(stream)).unwrap();
        assert_eq!(
            reader.metadata(),
            AudioMetadata {
                codec: AudioCodec::Raw,
                sample_rate: 48_000,
                channels: 2,
            }
        );
    }

    #[test]
    fn parses_bare_opus_head() {
        let head = build_opus_head(2, 312, 44_100, 0x0200, 0);
        let parsed = parse_opus_head(&head).expect("valid OpusHead");

        assert_eq!(parsed.channels, 2);
        assert_eq!(parsed.pre_skip, 312);
        assert_eq!(parsed.input_sample_rate, 44_100);
        assert_eq!(parsed.output_gain_q8, 0x0200);
        assert_eq!(parsed.output_gain_db(), 2.0);
        assert_eq!(parsed.mapping_family, 0);
        assert_eq!(OpusHead::SAMPLE_RATE, 48_000);
    }

    #[test]
    fn parses_android_csd_wrapped_opus_head() {
        let head = build_opus_head(1, 120, 48_000, 0, 0);
        let mut csd = Vec::new();
        csd.extend_from_slice(b"AOPUSHDR");
        // The server writes the size in native endianness.
        csd.extend_from_slice(&(head.len() as u64).to_ne_bytes());
        csd.extend_from_slice(&head);
        csd.extend_from_slice(b"AOPUSDLY");
        csd.extend_from_slice(&8u64.to_ne_bytes());
        csd.extend_from_slice(&[0u8; 8]);

        let parsed = parse_opus_head(&csd).expect("wrapped OpusHead");
        assert_eq!(parsed.channels, 1);
        assert_eq!(parsed.pre_skip, 120);
    }

    #[test]
    fn rejects_invalid_opus_heads() {
        assert!(parse_opus_head(b"not opus").is_none());
        assert!(parse_opus_head(b"AOPUSHDR").is_none());
        assert!(parse_opus_head(b"OpusHead").is_none()); // too short

        // Truncated wrapped CSD: size says 64 bytes but nothing follows.
        let mut csd = Vec::new();
        csd.extend_from_slice(b"AOPUSHDR");
        csd.extend_from_slice(&64u64.to_ne_bytes());
        assert!(parse_opus_head(&csd).is_none());

        // Major version 1 is not supported.
        let mut head = build_opus_head(2, 0, 48_000, 0, 0);
        head[8] = 0x10;
        assert!(parse_opus_head(&head).is_none());

        // Zero channels is invalid.
        let mut head = build_opus_head(2, 0, 48_000, 0, 0);
        head[9] = 0;
        assert!(parse_opus_head(&head).is_none());
    }

    fn build_opus_head(
        channels: u8,
        pre_skip: u16,
        input_sample_rate: u32,
        output_gain_q8: i16,
        mapping_family: u8,
    ) -> Vec<u8> {
        let mut head = Vec::with_capacity(19);
        head.extend_from_slice(b"OpusHead");
        head.push(1); // version
        head.push(channels);
        head.extend_from_slice(&pre_skip.to_le_bytes());
        head.extend_from_slice(&input_sample_rate.to_le_bytes());
        head.extend_from_slice(&output_gain_q8.to_le_bytes());
        head.push(mapping_family);
        head
    }
}
