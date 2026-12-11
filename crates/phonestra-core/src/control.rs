//! Control socket (PROTOCOL.md §6). A thread drains device messages (the server must never block
//! on a full socket) and logs them. Phase 1 writes two control messages: RESIZE_DISPLAY (preset
//! switch, D-012) and RESET_VIDEO (ask for a fresh key frame after a decode error). Phase 2 adds
//! input, clipboard and UHID messages.

use std::io::{self, Read};

use crate::{Error, Result};

/// Device message type ids (`S/control/DeviceMessage.java:5-7`).
const TYPE_CLIPBOARD: u8 = 0;
const TYPE_ACK_CLIPBOARD: u8 = 1;
const TYPE_UHID_OUTPUT: u8 = 2;
/// Largest clipboard text the server sends: `MESSAGE_MAX_SIZE - 5` with `MESSAGE_MAX_SIZE = 1 << 18`
/// (`S/control/DeviceMessageWriter.java:13-14`).
pub const CLIPBOARD_TEXT_MAX_LENGTH: usize = (1 << 18) - 5;

/// A device → client message (PROTOCOL.md §6.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceMessage {
    /// Type 0: the phone's clipboard text.
    Clipboard(String),
    /// Type 1: the phone applied our SET_CLIPBOARD with this sequence number.
    AckClipboard(u64),
    /// Type 2: output report for a UHID device we created.
    UhidOutput { id: u16, data: Vec<u8> },
}

/// Read one device message. `Ok(None)` on a clean end of stream. Unknown type → protocol error.
pub fn read_device_message<R: Read>(reader: &mut R) -> Result<Option<DeviceMessage>> {
    let mut kind = [0u8; 1];
    loop {
        match reader.read(&mut kind) {
            Ok(0) => return Ok(None),
            Ok(_) => break,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(Error::Io(e)),
        }
    }
    // Layouts: S/control/DeviceMessageWriter.java:23-40, C/device_msg.c:19-72.
    match kind[0] {
        TYPE_CLIPBOARD => {
            let len = u32::from_be_bytes(read_array(reader)?) as usize;
            if len > CLIPBOARD_TEXT_MAX_LENGTH {
                return Err(Error::Protocol(format!("clipboard message of {len} bytes exceeds the protocol maximum")));
            }
            let text = read_vec(reader, len)?;
            Ok(Some(DeviceMessage::Clipboard(String::from_utf8_lossy(&text).into_owned())))
        }
        TYPE_ACK_CLIPBOARD => Ok(Some(DeviceMessage::AckClipboard(u64::from_be_bytes(read_array(reader)?)))),
        TYPE_UHID_OUTPUT => {
            let id = u16::from_be_bytes(read_array(reader)?);
            let size = u16::from_be_bytes(read_array(reader)?) as usize;
            Ok(Some(DeviceMessage::UhidOutput { id, data: read_vec(reader, size)? }))
        }
        other => Err(Error::Protocol(format!("unknown device message type {other}"))),
    }
}

fn read_array<R: Read, const N: usize>(reader: &mut R) -> Result<[u8; N]> {
    let mut buf = [0u8; N];
    read_exact(reader, &mut buf)?;
    Ok(buf)
}

fn read_vec<R: Read>(reader: &mut R, len: usize) -> Result<Vec<u8>> {
    let mut buf = vec![0u8; len];
    read_exact(reader, &mut buf)?;
    Ok(buf)
}

fn read_exact<R: Read>(reader: &mut R, buf: &mut [u8]) -> Result<()> {
    reader.read_exact(buf).map_err(|e| match e.kind() {
        io::ErrorKind::UnexpectedEof => Error::Protocol("control socket closed inside a device message".into()),
        _ => Error::Io(e),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn read_all(bytes: &[u8]) -> Result<Vec<DeviceMessage>> {
        let mut c = Cursor::new(bytes.to_vec());
        let mut out = Vec::new();
        while let Some(m) = read_device_message(&mut c)? {
            out.push(m);
        }
        Ok(out)
    }

    #[test]
    fn parses_each_type() {
        let mut bytes = vec![0u8, 0, 0, 0, 6];
        bytes.extend_from_slice("héllo".as_bytes());
        bytes.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 1, 2]);
        bytes.extend_from_slice(&[2, 0x00, 0x07, 0x00, 0x02, 0xaa, 0xbb]);
        bytes.extend_from_slice(&[0, 0, 0, 0, 0]); // empty clipboard
        assert_eq!(
            read_all(&bytes).unwrap(),
            vec![
                DeviceMessage::Clipboard("héllo".into()),
                DeviceMessage::AckClipboard(0x102),
                DeviceMessage::UhidOutput { id: 7, data: vec![0xaa, 0xbb] },
                DeviceMessage::Clipboard(String::new()),
            ]
        );
    }

    #[test]
    fn clean_eof_and_errors() {
        assert_eq!(read_all(&[]).unwrap(), vec![]);
        assert!(matches!(read_all(&[9]), Err(Error::Protocol(_))));
        assert!(matches!(read_all(&[1, 0, 0]), Err(Error::Protocol(_)))); // truncated ack
        assert!(matches!(read_all(&[0, 0, 0, 0, 5, b'a']), Err(Error::Protocol(_)))); // truncated text
        assert!(matches!(read_all(&[0, 0, 0x04, 0, 0]), Err(Error::Protocol(_)))); // 1<<18 > max
    }
}

/// Control message type ids (`S/control/ControlMessage.java:27`, `:31`).
const TYPE_RESET_VIDEO: u8 = 17;
const TYPE_RESIZE_DISPLAY: u8 = 21;

/// A client → server message (PROTOCOL.md §6.2). Only what Phonestra sends so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlMessage {
    /// Type 17, no payload (`C/control_msg.c:202-206`). The server resets the capture
    /// (`S/control/Controller.java:337-339`, `:872-877`): a new session packet, config packet and
    /// key frame follow on the video socket.
    ResetVideo,
    /// Type 21: u16 width, u16 height (`C/control_msg.c:188-191`;
    /// `S/control/ControlMessageReader.java:182-184`). Resizes a flex virtual display
    /// (`S/control/Controller.java:413-414`, `:879-882`; `S/video/NewDisplayCapture.java:329-342`).
    ResizeDisplay { width: u16, height: u16 },
}

impl ControlMessage {
    pub fn serialize(&self) -> Vec<u8> {
        match *self {
            ControlMessage::ResetVideo => vec![TYPE_RESET_VIDEO],
            ControlMessage::ResizeDisplay { width, height } => {
                let mut b = vec![TYPE_RESIZE_DISPLAY];
                b.extend_from_slice(&width.to_be_bytes());
                b.extend_from_slice(&height.to_be_bytes());
                b
            }
        }
    }
}

#[cfg(test)]
mod control_message_tests {
    use super::ControlMessage;

    #[test]
    fn serialize_reset_video() {
        assert_eq!(ControlMessage::ResetVideo.serialize(), vec![17]);
    }

    #[test]
    fn serialize_resize_display() {
        assert_eq!(ControlMessage::ResizeDisplay { width: 1920, height: 1080 }.serialize(), vec![21, 0x07, 0x80, 0x04, 0x38]);
    }
}
