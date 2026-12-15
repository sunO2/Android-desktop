//! H.264 Annex-B decoder built on OpenH264.
//!
//! scrcpy sends one codec-config packet (SPS/PPS) followed by media packets. We
//! feed each packet to OpenH264 and convert the decoded YUV frame to RGBA for
//! the window.

use std::path::Path;

use anyhow::{anyhow, Context, Result};
use openh264::decoder::Decoder;
use openh264::formats::YUVSource;

/// A decoded frame ready for a texture upload.
#[derive(Debug, Clone)]
pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

pub struct H264Decoder {
    decoder: Decoder,
    decoded: u64,
}

impl H264Decoder {
    pub fn new() -> Result<Self> {
        let decoder = Decoder::new().map_err(|error| anyhow!("init OpenH264: {error}"))?;
        Ok(Self {
            decoder,
            decoded: 0,
        })
    }

    pub fn decoded_frames(&self) -> u64 {
        self.decoded
    }

    /// Decode one Annex-B packet. Returns `None` while the decoder is waiting
    /// for a complete picture.
    pub fn decode(&mut self, packet: &[u8]) -> Result<Option<Frame>> {
        match self.decoder.decode(packet) {
            Ok(frame) => {
                let frame = convert(frame);
                if frame.is_some() {
                    self.decoded += 1;
                }
                Ok(frame)
            }
            Err(error) => {
                // scrcpy packets can contain several NAL units. If the
                // combined packet is rejected, try each NAL separately.
                let mut last = None;
                for nal in openh264::nal_units(packet) {
                    let Ok(decoded) = self.decoder.decode(nal) else {
                        continue;
                    };
                    let Some(frame) = convert(decoded) else {
                        continue;
                    };
                    self.decoded += 1;
                    last = Some(frame);
                }

                if last.is_some() {
                    Ok(last)
                } else {
                    Err(anyhow!("decode H.264: {error}"))
                }
            }
        }
    }
}

fn convert(frame: Option<openh264::decoder::DecodedYUV<'_>>) -> Option<Frame> {
    let yuv = frame?;
    let (width, height) = yuv.dimensions();
    let mut data = vec![0u8; yuv.rgba8_len()];
    yuv.write_rgba8(&mut data);

    Some(Frame {
        width,
        height,
        data,
    })
}

/// Encode an RGBA frame as a PNG byte vector (used for snapshots).
pub fn encode_png(frame: &Frame) -> Result<Vec<u8>> {
    let mut output = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut output, frame.width as u32, frame.height as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().context("write PNG header")?;
        writer
            .write_image_data(&frame.data)
            .context("write PNG data")?;
    }
    Ok(output)
}

/// Write an RGBA frame as a PNG (used by `--screenshot` and CI smoke tests).
pub fn save_png(frame: &Frame, path: &Path) -> Result<()> {
    let bytes = encode_png(frame)?;
    std::fs::write(path, bytes).with_context(|| format!("write {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;

    #[test]
    fn saves_rgba_frames_with_the_rgba_color_type() {
        // Regression: the decoded buffer is RGBA, so the PNG encoder must not
        // claim RGB (that mismatch garbled saved screenshots).
        let frame = Frame {
            width: 2,
            height: 1,
            data: vec![255, 0, 0, 255, 0, 255, 0, 128],
        };
        let path =
            std::env::temp_dir().join(format!("android-desktop-rgba-{}.png", std::process::id()));
        save_png(&frame, &path).unwrap();

        let file = std::io::BufReader::new(File::open(&path).unwrap());
        let decoder = png::Decoder::new(file);
        let mut reader = decoder.read_info().unwrap();
        assert_eq!(reader.info().color_type, png::ColorType::Rgba);
        assert_eq!(reader.info().width, 2);
        let mut buffer = vec![0u8; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut buffer).unwrap();
        assert_eq!(buffer, frame.data);

        std::fs::remove_file(path).ok();
    }
}
