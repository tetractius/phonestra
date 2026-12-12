//! Control socket (PROTOCOL.md §6). A thread drains device messages (the server must never block
//! on a full socket) and logs them. Phase 1 writes two control messages: RESIZE_DISPLAY (preset
//! switch, D-012) and RESET_VIDEO (ask for a fresh key frame after a decode error). Phase 2 adds
//! input, clipboard and UHID messages; Phase 4 SET_DISPLAY_POWER (phone screen off) and SCAN_FILE
//! (files dropped on the window).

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

/// Control message type ids (`S/control/ControlMessage.java:10-31`; client enum
/// `C/control_msg.h:29-53`).
const TYPE_INJECT_KEYCODE: u8 = 0; // ControlMessage.java:10
const TYPE_INJECT_TEXT: u8 = 1; // :11
const TYPE_INJECT_TOUCH_EVENT: u8 = 2; // :12
const TYPE_INJECT_SCROLL_EVENT: u8 = 3; // :13
const TYPE_GET_CLIPBOARD: u8 = 8; // :18
const TYPE_SET_CLIPBOARD: u8 = 9; // :19
const TYPE_SET_DISPLAY_POWER: u8 = 10; // :20
const TYPE_UHID_CREATE: u8 = 12; // :22
const TYPE_UHID_INPUT: u8 = 13; // :23
const TYPE_UHID_DESTROY: u8 = 14; // :24
const TYPE_RESET_VIDEO: u8 = 17; // :27
const TYPE_RESIZE_DISPLAY: u8 = 21; // :31
const TYPE_SCAN_FILE: u8 = 22; // :32

/// Largest control message (`SC_CONTROL_MSG_MAX_SIZE`, `C/control_msg.h:15`).
pub const CONTROL_MSG_MAX_SIZE: usize = 1 << 18;
/// INJECT_TEXT is truncated to this many bytes, on a character boundary
/// (`SC_CONTROL_MSG_INJECT_TEXT_MAX_LENGTH`, `C/control_msg.h:17`; server `S/control/ControlMessageReader.java:17`).
pub const INJECT_TEXT_MAX_LENGTH: usize = 300;
/// SET_CLIPBOARD text limit: type 1 + sequence 8 + paste 1 + length 4 bytes (`C/control_msg.h:18-19`;
/// server `S/control/ControlMessageReader.java:16`).
pub const SET_CLIPBOARD_TEXT_MAX_LENGTH: usize = CONTROL_MSG_MAX_SIZE - 14;
/// SCAN_FILE path limit in bytes (`SC_CONTROL_MSG_SCAN_FILE_PATH_MAX_LENGTH`, `C/control_msg.h:21`).
/// The C client cuts longer paths (`C/control_msg.c:193-194`), which would scan the wrong file,
/// so [`crate::session::Session::push_file`] picks names that keep the whole path within it.
pub const SCAN_FILE_PATH_MAX_LENGTH: usize = 256;
/// UHID_CREATE name limit (`write_string_tiny(…, 127)`, `C/control_msg.c:163`).
pub const UHID_NAME_MAX_LENGTH: usize = 127;
/// Pointer id of the mouse (`SC_POINTER_ID_MOUSE` = -1, `C/control_msg.h:23`; server
/// `S/control/Controller.java:75`).
pub const POINTER_ID_MOUSE: u64 = u64::MAX;
/// SET_CLIPBOARD sequence that asks for no ACK (`SEQUENCE_INVALID`, `S/control/ControlMessage.java:34`).
pub const SEQUENCE_INVALID: u64 = 0;

/// `sc_str_utf8_truncation_index` (`C/util/str.c:174-187`): at most `max` bytes, cut on a
/// character boundary.
fn utf8_truncate(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// `sc_float_to_u16fp` (`C/util/binary.h:70-78`): [0, 1] → u16 fixed point, 1.0 → 0xffff.
/// Decoded by `Binary.u16FixedPointToFloat` (`S/control/ControlMessageReader.java:115`).
/// Out-of-range input (an assert in C) is clamped; NaN becomes 0.
fn float_to_u16fp(f: f32) -> u16 {
    let f = if f.is_nan() { 0.0 } else { f.clamp(0.0, 1.0) };
    let u = (f * 65536.0) as u32; // f * 0x1p16f, truncated like the C conversion
    if u >= 0xffff { 0xffff } else { u as u16 }
}

/// `sc_float_to_i16fp` (`C/util/binary.h:84-93`): [-1, 1] → i16 fixed point, 1.0 → 0x7fff,
/// -1.0 → -0x8000. Out-of-range input is clamped; NaN becomes 0.
fn float_to_i16fp(f: f32) -> i16 {
    let f = if f.is_nan() { 0.0 } else { f.clamp(-1.0, 1.0) };
    let i = (f * 32768.0) as i32; // f * 0x1p15f
    if i >= 0x7fff { 0x7fff } else { i as i16 }
}

/// u32 length + UTF-8, truncated to `max` bytes (`write_string`, `C/control_msg.c:86-92`).
fn write_string(b: &mut Vec<u8>, s: &str, max: usize) {
    let s = utf8_truncate(s, max);
    b.extend_from_slice(&(s.len() as u32).to_be_bytes());
    b.extend_from_slice(s.as_bytes());
}

/// Position: u32 x, u32 y, u16 width, u16 height (`write_position`, `C/control_msg.c:67-73`).
fn write_position(b: &mut Vec<u8>, x: u32, y: u32, width: u16, height: u16) {
    b.extend_from_slice(&x.to_be_bytes());
    b.extend_from_slice(&y.to_be_bytes());
    b.extend_from_slice(&width.to_be_bytes());
    b.extend_from_slice(&height.to_be_bytes());
}

/// A client → server message (PROTOCOL.md §6.2). Only what Phonestra sends so far.
#[derive(Debug, Clone, PartialEq)]
pub enum ControlMessage {
    /// Type 0 (`C/control_msg.c:107-112`). Phase 2 uses it only as a fallback.
    InjectKeycode { action: u8, keycode: u32, repeat: u32, metastate: u32 },
    /// Type 1: u32 length + UTF-8, at most 300 bytes (`C/control_msg.c:113-117`,
    /// `C/control_msg.h:17`). Characters the phone layout can't type (D-020).
    InjectText(String),
    /// Type 2 (`C/control_msg.c:118-127`; semantics PROTOCOL.md §6.3). `x, y` in video pixels;
    /// `width, height` = the video size they refer to. `pressure` in [0, 1].
    InjectTouch { action: u8, pointer_id: u64, x: u32, y: u32, width: u16, height: u16, pressure: f32, action_button: u32, buttons: u32 },
    /// Type 3 (`C/control_msg.c:128-141`). `hscroll`, `vscroll` in [-16, 16] notches.
    InjectScroll { x: u32, y: u32, width: u16, height: u16, hscroll: f32, vscroll: f32, buttons: u32 },
    /// Type 8: u8 copy key (0 none, 1 copy, 2 cut; `S/control/ControlMessage.java:36-38`).
    GetClipboard { copy_key: u8 },
    /// Type 9: u64 sequence (0 = no ACK), u8 paste, u32 length + UTF-8 (`C/control_msg.c:148-153`).
    SetClipboard { sequence: u64, paste: bool, text: String },
    /// Type 10: u8 on (`C/control_msg.c:154-156`; server `S/control/ControlMessageReader.java:147-150`).
    /// The server powers the *physical* panel(s) on or off below the power manager
    /// (`S/control/Controller.java:857-870`, `S/device/Device.java:138-186`). With a new virtual
    /// display (our case, `displayId == DISPLAY_ID_NONE`) it targets the main display and does not
    /// re-apply "off" after a power key (`keepDisplayPowerOff` stays false, `:863`). After an
    /// "off", the server's CleanUp process turns the panel back on when the server ends, even if
    /// it is killed (`S/control/Controller.java:865-868`, `S/CleanUp.java:257-266`), but only if
    /// the phone is still interactive then (`S/CleanUp.java:259`).
    SetDisplayPower { on: bool },
    /// Type 12 (`C/control_msg.c:157-172`): name at most 127 bytes.
    UhidCreate { id: u16, vendor: u16, product: u16, name: String, report_descriptor: Vec<u8> },
    /// Type 13: u16 id, u16 size, data (`C/control_msg.c:173-177`).
    UhidInput { id: u16, data: Vec<u8> },
    /// Type 14: u16 id (`C/control_msg.c:178-180`).
    UhidDestroy { id: u16 },
    /// Type 17, no payload (`C/control_msg.c:202-206`). The server resets the capture
    /// (`S/control/Controller.java:337-339`, `:872-877`): a new session packet, config packet and
    /// key frame follow on the video socket.
    ResetVideo,
    /// Type 21: u16 width, u16 height (`C/control_msg.c:188-191`;
    /// `S/control/ControlMessageReader.java:182-184`). Resizes a flex virtual display
    /// (`S/control/Controller.java:413-414`, `:879-882`; `S/video/NewDisplayCapture.java:329-342`).
    ResizeDisplay { width: u16, height: u16 },
    /// Type 22: u32 length + UTF-8 path, at most [`SCAN_FILE_PATH_MAX_LENGTH`] bytes
    /// (`C/control_msg.c:192-196`; server `S/control/ControlMessageReader.java:188-191`). The
    /// server broadcasts `ACTION_MEDIA_SCANNER_SCAN_FILE` for it (`S/control/Controller.java:884-892`).
    ScanFile { path: String },
}

impl ControlMessage {
    /// The bytes on the wire, exactly as `sc_control_msg_serialize` writes them
    /// (`C/control_msg.c:104-209`). Texts longer than the protocol allows are truncated on a
    /// character boundary, as the C client does.
    pub fn serialize(&self) -> Vec<u8> {
        match self {
            // C/control_msg.c:107-112
            &ControlMessage::InjectKeycode { action, keycode, repeat, metastate } => {
                let mut b = Vec::with_capacity(14);
                b.push(TYPE_INJECT_KEYCODE);
                b.push(action);
                b.extend_from_slice(&keycode.to_be_bytes());
                b.extend_from_slice(&repeat.to_be_bytes());
                b.extend_from_slice(&metastate.to_be_bytes());
                b
            }
            // :113-117
            ControlMessage::InjectText(text) => {
                let mut b = vec![TYPE_INJECT_TEXT];
                write_string(&mut b, text, INJECT_TEXT_MAX_LENGTH);
                b
            }
            // :118-127
            &ControlMessage::InjectTouch { action, pointer_id, x, y, width, height, pressure, action_button, buttons } => {
                let mut b = Vec::with_capacity(32);
                b.push(TYPE_INJECT_TOUCH_EVENT);
                b.push(action);
                b.extend_from_slice(&pointer_id.to_be_bytes());
                write_position(&mut b, x, y, width, height);
                b.extend_from_slice(&float_to_u16fp(pressure).to_be_bytes());
                b.extend_from_slice(&action_button.to_be_bytes());
                b.extend_from_slice(&buttons.to_be_bytes());
                b
            }
            // :128-141: values in [-16, 16] are divided by 16 and clamped to [-1, 1] first.
            &ControlMessage::InjectScroll { x, y, width, height, hscroll, vscroll, buttons } => {
                let mut b = Vec::with_capacity(21);
                b.push(TYPE_INJECT_SCROLL_EVENT);
                write_position(&mut b, x, y, width, height);
                b.extend_from_slice(&float_to_i16fp(hscroll / 16.0).to_be_bytes());
                b.extend_from_slice(&float_to_i16fp(vscroll / 16.0).to_be_bytes());
                b.extend_from_slice(&buttons.to_be_bytes());
                b
            }
            // :145-147
            &ControlMessage::GetClipboard { copy_key } => vec![TYPE_GET_CLIPBOARD, copy_key],
            // :148-153
            ControlMessage::SetClipboard { sequence, paste, text } => {
                let mut b = vec![TYPE_SET_CLIPBOARD];
                b.extend_from_slice(&sequence.to_be_bytes());
                b.push(u8::from(*paste));
                write_string(&mut b, text, SET_CLIPBOARD_TEXT_MAX_LENGTH);
                b
            }
            // :157-172: u8 name length + name (write_string_tiny, :95-101), u16 descriptor size.
            ControlMessage::UhidCreate { id, vendor, product, name, report_descriptor } => {
                let name = utf8_truncate(name, UHID_NAME_MAX_LENGTH);
                let mut b = vec![TYPE_UHID_CREATE];
                b.extend_from_slice(&id.to_be_bytes());
                b.extend_from_slice(&vendor.to_be_bytes());
                b.extend_from_slice(&product.to_be_bytes());
                b.push(name.len() as u8);
                b.extend_from_slice(name.as_bytes());
                b.extend_from_slice(&(report_descriptor.len() as u16).to_be_bytes());
                b.extend_from_slice(report_descriptor);
                b
            }
            // :173-177
            ControlMessage::UhidInput { id, data } => {
                let mut b = vec![TYPE_UHID_INPUT];
                b.extend_from_slice(&id.to_be_bytes());
                b.extend_from_slice(&(data.len() as u16).to_be_bytes());
                b.extend_from_slice(data);
                b
            }
            // :154-156
            &ControlMessage::SetDisplayPower { on } => vec![TYPE_SET_DISPLAY_POWER, u8::from(on)],
            // :178-180
            ControlMessage::UhidDestroy { id } => {
                let mut b = vec![TYPE_UHID_DESTROY];
                b.extend_from_slice(&id.to_be_bytes());
                b
            }
            ControlMessage::ResetVideo => vec![TYPE_RESET_VIDEO],
            &ControlMessage::ResizeDisplay { width, height } => {
                let mut b = vec![TYPE_RESIZE_DISPLAY];
                b.extend_from_slice(&width.to_be_bytes());
                b.extend_from_slice(&height.to_be_bytes());
                b
            }
            // :192-196
            ControlMessage::ScanFile { path } => {
                let mut b = vec![TYPE_SCAN_FILE];
                write_string(&mut b, path, SCAN_FILE_PATH_MAX_LENGTH);
                b
            }
        }
    }
}

#[cfg(test)]
mod control_message_tests {
    use super::*;

    // Expected bytes are scrcpy's own client tests (`app/tests/test_control_msg_serialize.c`,
    // line of each test function given), plus the edge cases they don't cover.

    #[test]
    fn serialize_reset_video() {
        assert_eq!(ControlMessage::ResetVideo.serialize(), vec![17]);
    }

    #[test]
    fn serialize_set_display_power() {
        // test_control_msg_serialize.c:292
        assert_eq!(ControlMessage::SetDisplayPower { on: true }.serialize(), vec![10, 0x01]);
        assert_eq!(ControlMessage::SetDisplayPower { on: false }.serialize(), vec![10, 0x00]);
    }

    #[test]
    fn serialize_scan_file() {
        // test_control_msg_serialize.c:519
        let mut want = vec![22, 0x00, 0x00, 0x00, 0x10];
        want.extend_from_slice(b"/sdcard/Download");
        assert_eq!(ControlMessage::ScanFile { path: "/sdcard/Download".into() }.serialize(), want);
        assert_eq!(want.len(), 21);
        // Cut at 256 bytes, on a character boundary, as the C client does.
        let long = format!("/sdcard/Download/{}é", "a".repeat(238));
        assert_eq!(long.len(), 257);
        let b = ControlMessage::ScanFile { path: long }.serialize();
        assert_eq!(b[1..5], 255u32.to_be_bytes());
        assert_eq!(b.len(), 5 + 255);
    }

    #[test]
    fn serialize_resize_display() {
        assert_eq!(ControlMessage::ResizeDisplay { width: 1920, height: 1080 }.serialize(), vec![21, 0x07, 0x80, 0x04, 0x38]);
    }

    #[test]
    fn serialize_inject_keycode() {
        // test_control_msg_serialize.c:9: ACTION_UP, AKEYCODE_ENTER (66), repeat 5, SHIFT_ON|SHIFT_LEFT_ON.
        let m = ControlMessage::InjectKeycode { action: 1, keycode: 0x42, repeat: 5, metastate: 0x41 };
        assert_eq!(m.serialize(), vec![0, 0x01, 0, 0, 0, 0x42, 0, 0, 0, 0x05, 0, 0, 0, 0x41]);
    }

    #[test]
    fn serialize_inject_text() {
        // :34
        let b = ControlMessage::InjectText("hello, world!".into()).serialize();
        let mut want = vec![1, 0, 0, 0, 0x0d];
        want.extend_from_slice(b"hello, world!");
        assert_eq!(b, want);
        // :54: 300 bytes pass unchanged; one more is cut.
        let b = ControlMessage::InjectText("a".repeat(301)).serialize();
        assert_eq!(b.len(), 5 + 300);
        assert_eq!(b[..5], [1, 0, 0, 0x01, 0x2c]);
        // Never inside a character: 299 'a' + 'é' (2 bytes) = 301 bytes → the 'é' goes.
        let b = ControlMessage::InjectText(format!("{}é", "a".repeat(299))).serialize();
        assert_eq!(b.len(), 5 + 299);
        assert_eq!(b[..5], [1, 0, 0, 0x01, 0x2b]);
        // UTF-8 is sent as is.
        assert_eq!(ControlMessage::InjectText("£".into()).serialize(), vec![1, 0, 0, 0, 2, 0xc2, 0xa3]);
    }

    #[test]
    fn serialize_inject_touch_event() {
        // :77
        let m = ControlMessage::InjectTouch {
            action: 0,
            pointer_id: 0x1234567887654321,
            x: 100,
            y: 200,
            width: 1080,
            height: 1920,
            pressure: 1.0,
            action_button: 1,
            buttons: 1,
        };
        let want = vec![
            2, 0x00, 0x12, 0x34, 0x56, 0x78, 0x87, 0x65, 0x43, 0x21, 0x00, 0x00, 0x00, 0x64, 0x00, 0x00, 0x00, 0xc8, 0x04, 0x38, 0x07, 0x80, 0xff, 0xff,
            0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01,
        ];
        assert_eq!(m.serialize(), want);
        assert_eq!(want.len(), 32);
        // Mouse pointer id -1, hover move (7), pressure 0.5 → 0x8000, 0.0 → 0.
        let m = ControlMessage::InjectTouch { action: 7, pointer_id: POINTER_ID_MOUSE, x: 0, y: 0, width: 1, height: 1, pressure: 0.5, action_button: 0, buttons: 0 };
        let b = m.serialize();
        assert_eq!(b[1], 7);
        assert_eq!(b[2..10], [0xff; 8]);
        assert_eq!(b[22..24], [0x80, 0x00]);
        let m = ControlMessage::InjectTouch { action: 1, pointer_id: POINTER_ID_MOUSE, x: 0, y: 0, width: 1, height: 1, pressure: 0.0, action_button: 2, buttons: 0 };
        assert_eq!(m.serialize()[22..], [0, 0, 0, 0, 0, 2, 0, 0, 0, 0]);
    }

    #[test]
    fn serialize_inject_scroll_event() {
        // :116: hscroll 16 → 0x7fff, vscroll -16 → 0x8000.
        let m = ControlMessage::InjectScroll { x: 260, y: 1026, width: 1080, height: 1920, hscroll: 16.0, vscroll: -16.0, buttons: 1 };
        let want = vec![3, 0x00, 0x00, 0x01, 0x04, 0x00, 0x00, 0x04, 0x02, 0x04, 0x38, 0x07, 0x80, 0x7f, 0xff, 0x80, 0x00, 0x00, 0x00, 0x00, 0x01];
        assert_eq!(m.serialize(), want);
        assert_eq!(want.len(), 21);
        // One notch = 1/16 = 0x0800; -1 notch = 0xf800; out of range is clamped.
        let b = ControlMessage::InjectScroll { x: 0, y: 0, width: 1, height: 1, hscroll: -1.0, vscroll: 1.0, buttons: 0 }.serialize();
        assert_eq!(b[13..17], [0xf8, 0x00, 0x08, 0x00]);
        let b = ControlMessage::InjectScroll { x: 0, y: 0, width: 1, height: 1, hscroll: -100.0, vscroll: 100.0, buttons: 0 }.serialize();
        assert_eq!(b[13..17], [0x80, 0x00, 0x7f, 0xff]);
    }

    #[test]
    fn fixed_point() {
        assert_eq!(float_to_u16fp(1.0), 0xffff);
        assert_eq!(float_to_u16fp(0.0), 0);
        assert_eq!(float_to_u16fp(0.25), 0x4000);
        assert_eq!(float_to_u16fp(2.0), 0xffff);
        assert_eq!(float_to_u16fp(f32::NAN), 0);
        assert_eq!(float_to_i16fp(1.0), 0x7fff);
        assert_eq!(float_to_i16fp(-1.0), -0x8000);
        assert_eq!(float_to_i16fp(0.5), 0x4000);
        assert_eq!(float_to_i16fp(-0.5), -0x4000);
    }

    #[test]
    fn serialize_clipboard() {
        // :215
        assert_eq!(ControlMessage::GetClipboard { copy_key: 1 }.serialize(), vec![8, 1]);
        // :234
        let m = ControlMessage::SetClipboard { sequence: 0x0102030405060708, paste: true, text: "hello, world!".into() };
        let mut want = vec![9, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 1, 0x00, 0x00, 0x00, 0x0d];
        want.extend_from_slice(b"hello, world!");
        assert_eq!(m.serialize(), want);
        assert_eq!(want.len(), 27);
        // :258: the longest text fills a whole message (1 << 18 bytes); longer text is cut.
        let m = ControlMessage::SetClipboard { sequence: 1, paste: false, text: "a".repeat(SET_CLIPBOARD_TEXT_MAX_LENGTH + 10) };
        let b = m.serialize();
        assert_eq!(b.len(), CONTROL_MSG_MAX_SIZE);
        assert_eq!(b[9], 0);
        assert_eq!(b[10..14], (SET_CLIPBOARD_TEXT_MAX_LENGTH as u32).to_be_bytes());
    }

    #[test]
    fn serialize_uhid() {
        // :326
        let m = ControlMessage::UhidCreate { id: 42, vendor: 0x1234, product: 0x5678, name: "ABC".into(), report_descriptor: (1..=11).collect() };
        let want = vec![12, 0, 42, 0x12, 0x34, 0x56, 0x78, 3, 65, 66, 67, 0, 11, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
        assert_eq!(m.serialize(), want);
        // Names are cut at 127 bytes, on a character boundary.
        let m = ControlMessage::UhidCreate { id: 1, vendor: 0, product: 0, name: format!("{}£", "x".repeat(126)), report_descriptor: vec![] };
        let b = m.serialize();
        assert_eq!(b[7], 126);
        assert_eq!(b.len(), 7 + 1 + 126 + 2);
        // :357
        assert_eq!(ControlMessage::UhidInput { id: 42, data: vec![1, 2, 3, 4, 5] }.serialize(), vec![13, 0, 42, 0, 5, 1, 2, 3, 4, 5]);
        // :380
        assert_eq!(ControlMessage::UhidDestroy { id: 42 }.serialize(), vec![14, 0, 42]);
    }
}
