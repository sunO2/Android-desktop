use std::io::Read;

use crate::error::{Error, Result};

/// Video codecs supported by the scrcpy server protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    H264,
    H265,
    Av1,
    Vp8,
    Vp9,
    Unknown(u32),
}

impl Codec {
    pub fn from_id(id: u32) -> Self {
        if id == u32::from_be_bytes(*b"h264") {
            Self::H264
        } else if id == u32::from_be_bytes(*b"h265") {
            Self::H265
        } else if id == u32::from_be_bytes([0, b'a', b'v', b'1']) {
            Self::Av1
        } else if id == u32::from_be_bytes([0, b'v', b'p', b'8']) {
            Self::Vp8
        } else if id == u32::from_be_bytes([0, b'v', b'p', b'9']) {
            Self::Vp9
        } else {
            Self::Unknown(id)
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::H264 => "h264",
            Self::H265 => "h265",
            Self::Av1 => "av1",
            Self::Vp8 => "vp8",
            Self::Vp9 => "vp9",
            Self::Unknown(_) => "unknown",
        }
    }
}

/// Metadata sent by the server at the start of each capture session.
#[derive(Debug, Clone, Copy)]
pub struct VideoSession {
    pub width: u32,
    pub height: u32,
    pub client_resized: bool,
}

/// One encoded media packet.
#[derive(Debug, Clone)]
pub struct MediaPacket {
    /// Presentation timestamp in microseconds (lower 61 bits).
    pub pts: u64,
    /// Codec configuration packet (SPS/PPS, etc.).
    pub config: bool,
    /// Key frame.
    pub key_frame: bool,
    pub data: Vec<u8>,
}

const MAX_PACKET_SIZE: usize = 64 * 1024 * 1024;
const PTS_MASK: u64 = (1u64 << 61) - 1;
const FLAG_CONFIG: u64 = 1u64 << 62;
const FLAG_KEY_FRAME: u64 = 1u64 << 61;

pub fn read_u32<R: Read>(reader: &mut R) -> Result<u32> {
    let mut buf = [0u8; 4];
    reader.read_exact(&mut buf)?;
    Ok(u32::from_be_bytes(buf))
}

/// Read the 4-byte codec id at the beginning of a video/audio stream.
pub fn read_codec<R: Read>(reader: &mut R) -> Result<Codec> {
    let id = read_u32(reader)?;
    match id {
        0 => Err(Error::Protocol(
            "server disabled the stream (codec id 0)".into(),
        )),
        1 => Err(Error::Protocol(
            "server reported a configuration error (codec id 1)".into(),
        )),
        id => Ok(Codec::from_id(id)),
    }
}

/// Read a 12-byte capture-session packet.
pub fn read_session<R: Read>(reader: &mut R) -> Result<VideoSession> {
    let mut hdr = [0u8; 12];
    reader.read_exact(&mut hdr)?;

    if hdr[0] & 0x80 == 0 {
        return Err(Error::Protocol(format!(
            "expected a session packet, got header {:02x?}",
            hdr
        )));
    }

    let width = u32::from_be_bytes(hdr[4..8].try_into().expect("4 bytes"));
    let height = u32::from_be_bytes(hdr[8..12].try_into().expect("4 bytes"));
    let client_resized = hdr[3] & 1 != 0;

    Ok(VideoSession {
        width,
        height,
        client_resized,
    })
}

/// Parse a media packet whose 12-byte header has already been read.
///
/// The scrcpy server can emit a new session packet mid-stream (for example
/// after the virtual display is resized); callers that own the stream should
/// intercept session packets before calling this.
pub fn read_media_packet<R: Read>(hdr: [u8; 12], reader: &mut R) -> Result<MediaPacket> {
    let pts_and_flags = u64::from_be_bytes(hdr[0..8].try_into().expect("8 bytes"));
    let size = u32::from_be_bytes(hdr[8..12].try_into().expect("4 bytes")) as usize;

    if size > MAX_PACKET_SIZE {
        return Err(Error::Protocol(format!(
            "packet size {size} exceeds the {MAX_PACKET_SIZE} byte safety limit"
        )));
    }

    let mut data = vec![0u8; size];
    reader.read_exact(&mut data)?;

    Ok(MediaPacket {
        pts: pts_and_flags & PTS_MASK,
        config: pts_and_flags & FLAG_CONFIG != 0,
        key_frame: pts_and_flags & FLAG_KEY_FRAME != 0,
        data,
    })
}

/// Read one media packet (12-byte header + payload).
pub fn read_packet<R: Read>(reader: &mut R) -> Result<MediaPacket> {
    let mut hdr = [0u8; 12];
    reader.read_exact(&mut hdr)?;

    if hdr[0] & 0x80 != 0 {
        return Err(Error::Protocol(
            "unexpected session packet in media stream".into(),
        ));
    }

    read_media_packet(hdr, reader)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn parses_codec() {
        let mut cursor = Cursor::new(b"h264");
        assert_eq!(read_codec(&mut cursor).unwrap(), Codec::H264);
    }

    #[test]
    fn parses_session_packet() {
        let mut packet = Vec::new();
        packet.extend_from_slice(&0x8000_0000u32.to_be_bytes());
        packet.extend_from_slice(&1280u32.to_be_bytes());
        packet.extend_from_slice(&800u32.to_be_bytes());

        let session = read_session(&mut Cursor::new(packet)).unwrap();
        assert_eq!(session.width, 1280);
        assert_eq!(session.height, 800);
        assert!(!session.client_resized);
    }

    #[test]
    fn parses_media_packet() {
        let payload = b"hello";
        let mut packet = Vec::new();
        let pts_and_flags = 1234u64 | FLAG_KEY_FRAME;
        packet.extend_from_slice(&pts_and_flags.to_be_bytes());
        packet.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        packet.extend_from_slice(payload);

        let media = read_packet(&mut Cursor::new(packet)).unwrap();
        assert_eq!(media.pts, 1234);
        assert!(media.key_frame);
        assert!(!media.config);
        assert_eq!(media.data, payload);
    }
}
