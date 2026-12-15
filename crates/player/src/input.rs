//! scrcpy control-message serialization (client → device).
//!
//! Protocol reference: scrcpy `ControlMessageReader` (server side).

use std::cell::RefCell;
use std::io::{self, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};

pub const ACTION_DOWN: u8 = 0;
pub const ACTION_UP: u8 = 1;
pub const ACTION_MOVE: u8 = 2;
pub const ACTION_HOVER_MOVE: u8 = 7;

pub const BUTTON_PRIMARY: i32 = 1;
pub const BUTTON_SECONDARY: i32 = 2;
pub const BUTTON_TERTIARY: i32 = 4;

pub const POINTER_ID_MOUSE: i64 = -1;

/// A cloneable control-socket writer shared by the input thread and the
/// clipboard worker. Each `write_all` call is serialized, and the control
/// message builders below emit one buffer per message, so two writers cannot
/// interleave bytes inside a message.
#[derive(Clone)]
pub struct SharedWriter {
    inner: Arc<Mutex<TcpStream>>,
}

impl SharedWriter {
    pub fn new(stream: TcpStream) -> Self {
        Self {
            inner: Arc::new(Mutex::new(stream)),
        }
    }
}

impl Write for SharedWriter {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let mut stream = self
            .inner
            .lock()
            .map_err(|_| io::Error::other("control writer poisoned"))?;
        // Serialize the whole message: a partial `write` would let the next
        // control or clipboard message interleave bytes in the stream.
        stream.write_all(buffer)?;
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let mut stream = self
            .inner
            .lock()
            .map_err(|_| io::Error::other("control writer poisoned"))?;
        stream.flush()
    }
}

pub struct ControlChannel<W: Write> {
    stream: RefCell<W>,
}

impl<W: Write> ControlChannel<W> {
    pub fn new(stream: W) -> Self {
        Self {
            stream: RefCell::new(stream),
        }
    }

    #[allow(dead_code)]
    pub fn into_inner(self) -> W {
        self.stream.into_inner()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn inject_touch(
        &self,
        action: u8,
        pointer_id: i64,
        x: i32,
        y: i32,
        screen_width: u16,
        screen_height: u16,
        pressure: f32,
        action_button: i32,
        buttons: i32,
    ) -> io::Result<()> {
        let pressure = (pressure.clamp(0.0, 1.0) * 65535.0) as u16;
        let mut message = Vec::with_capacity(32);
        message.extend_from_slice(&[2, action]);
        message.extend_from_slice(&pointer_id.to_be_bytes());
        message.extend_from_slice(&x.to_be_bytes());
        message.extend_from_slice(&y.to_be_bytes());
        message.extend_from_slice(&screen_width.to_be_bytes());
        message.extend_from_slice(&screen_height.to_be_bytes());
        message.extend_from_slice(&pressure.to_be_bytes());
        message.extend_from_slice(&action_button.to_be_bytes());
        message.extend_from_slice(&buttons.to_be_bytes());
        self.stream.borrow_mut().write_all(&message)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn inject_scroll(
        &self,
        x: i32,
        y: i32,
        screen_width: u16,
        screen_height: u16,
        h_scroll: f32,
        v_scroll: f32,
        buttons: i32,
    ) -> io::Result<()> {
        // The protocol uses i16 fixed point over [-16, 16].
        let h = (h_scroll / 16.0 * 32768.0).clamp(-32768.0, 32767.0) as i16;
        let v = (v_scroll / 16.0 * 32768.0).clamp(-32768.0, 32767.0) as i16;
        let mut message = Vec::with_capacity(21);
        message.push(3);
        message.extend_from_slice(&x.to_be_bytes());
        message.extend_from_slice(&y.to_be_bytes());
        message.extend_from_slice(&screen_width.to_be_bytes());
        message.extend_from_slice(&screen_height.to_be_bytes());
        message.extend_from_slice(&h.to_be_bytes());
        message.extend_from_slice(&v.to_be_bytes());
        message.extend_from_slice(&buttons.to_be_bytes());
        self.stream.borrow_mut().write_all(&message)
    }

    /// Ask the scrcpy server to resize the flexible virtual display.
    ///
    /// Wire format (scrcpy 4.1): type 21, width u16 big-endian, height u16
    /// big-endian. The session must have been started with
    /// `flex_display=true`; otherwise the server rejects the message.
    pub fn resize_display(&self, width: u16, height: u16) -> io::Result<()> {
        let width = width.max(1);
        let height = height.max(1);
        let message = [
            21u8,
            (width >> 8) as u8,
            width as u8,
            (height >> 8) as u8,
            height as u8,
        ];
        self.stream.borrow_mut().write_all(&message)
    }

    pub fn inject_keycode(
        &self,
        action: u8,
        keycode: i32,
        repeat: i32,
        meta_state: i32,
    ) -> io::Result<()> {
        let mut message = Vec::with_capacity(14);
        message.extend_from_slice(&[0, action]);
        message.extend_from_slice(&keycode.to_be_bytes());
        message.extend_from_slice(&repeat.to_be_bytes());
        message.extend_from_slice(&meta_state.to_be_bytes());
        self.stream.borrow_mut().write_all(&message)
    }

    pub fn inject_text(&self, text: &str) -> io::Result<()> {
        let bytes = text.as_bytes();
        let len = u32::try_from(bytes.len()).unwrap_or(u32::MAX);

        let mut message = Vec::with_capacity(5 + bytes.len());
        message.push(1);
        message.extend_from_slice(&len.to_be_bytes());
        message.extend_from_slice(bytes);
        self.stream.borrow_mut().write_all(&message)
    }

    #[allow(dead_code)]
    pub fn back_or_screen_on(&self, action: u8) -> io::Result<()> {
        self.stream.borrow_mut().write_all(&[4, action])
    }

    #[allow(dead_code)]
    pub fn set_display_power(&self, on: bool) -> io::Result<()> {
        self.stream.borrow_mut().write_all(&[10, u8::from(on)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touch_message_layout() {
        let channel = ControlChannel::new(Vec::new());
        channel
            .inject_touch(
                ACTION_DOWN,
                POINTER_ID_MOUSE,
                100,
                200,
                1280,
                800,
                1.0,
                BUTTON_PRIMARY,
                BUTTON_PRIMARY,
            )
            .unwrap();

        let bytes = channel.into_inner();
        assert_eq!(bytes.len(), 32);
        assert_eq!(bytes[0], 2);
        assert_eq!(bytes[1], ACTION_DOWN);
        assert_eq!(i64::from_be_bytes(bytes[2..10].try_into().unwrap()), -1);
        assert_eq!(i32::from_be_bytes(bytes[10..14].try_into().unwrap()), 100);
        assert_eq!(i32::from_be_bytes(bytes[14..18].try_into().unwrap()), 200);
        assert_eq!(u16::from_be_bytes(bytes[18..20].try_into().unwrap()), 1280);
        assert_eq!(u16::from_be_bytes(bytes[20..22].try_into().unwrap()), 800);
        assert_eq!(u16::from_be_bytes(bytes[22..24].try_into().unwrap()), 65535);
        assert_eq!(i32::from_be_bytes(bytes[24..28].try_into().unwrap()), 1);
        assert_eq!(i32::from_be_bytes(bytes[28..32].try_into().unwrap()), 1);
    }

    #[test]
    fn resize_display_message_layout() {
        let channel = ControlChannel::new(Vec::new());
        channel.resize_display(1024, 600).unwrap();
        assert_eq!(channel.into_inner(), vec![21, 0x04, 0x00, 0x02, 0x58]);
    }

    #[test]
    fn keycode_message_layout() {
        let channel = ControlChannel::new(Vec::new());
        channel.inject_keycode(ACTION_DOWN, 66, 0, 0).unwrap();

        let bytes = channel.into_inner();
        assert_eq!(bytes.len(), 14);
        assert_eq!(bytes[0], 0);
        assert_eq!(bytes[1], ACTION_DOWN);
        assert_eq!(i32::from_be_bytes(bytes[2..6].try_into().unwrap()), 66);
    }

    #[test]
    fn scroll_message_layout() {
        let channel = ControlChannel::new(Vec::new());
        channel
            .inject_scroll(10, 20, 1280, 800, 0.0, -1.0, 0)
            .unwrap();

        let bytes = channel.into_inner();
        assert_eq!(bytes.len(), 21);
        assert_eq!(bytes[0], 3);
        assert_eq!(i16::from_be_bytes(bytes[13..15].try_into().unwrap()), 0);
        assert_eq!(i16::from_be_bytes(bytes[15..17].try_into().unwrap()), -2048);
    }

    #[test]
    fn text_message_layout() {
        let channel = ControlChannel::new(Vec::new());
        channel.inject_text("hi").unwrap();

        let bytes = channel.into_inner();
        assert_eq!(bytes[0], 1);
        assert_eq!(u32::from_be_bytes(bytes[1..5].try_into().unwrap()), 2);
        assert_eq!(&bytes[5..], b"hi");
    }
}
