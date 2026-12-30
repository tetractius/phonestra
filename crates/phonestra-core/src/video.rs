//! Video stream: the demuxer for the video socket (PROTOCOL.md §5) and NAL-unit helpers.
//!
//! The demuxer is a pure function of the bytes it reads, so it is unit-tested on synthetic
//! streams (`std::io::Cursor`) without a phone.

use std::io::{self, Read};
use std::time::Instant;

use crate::{Error, Result};

/// Packet header size (`C/demuxer.c:12`, `S/device/Streamer.java:26`).
pub(crate) const PACKET_HEADER_SIZE: usize = 12;
/// Session packet flag: top bit of byte 0 (`S/device/Streamer.java:17`, `C/demuxer.c:121-124`).
pub(crate) const PACKET_FLAG_SESSION: u64 = 1 << 63;
/// `S/device/Streamer.java:18`, `C/demuxer.c:14`.
pub(crate) const PACKET_FLAG_CONFIG: u64 = 1 << 62;
/// `S/device/Streamer.java:19`, `C/demuxer.c:15`.
const PACKET_FLAG_KEY_FRAME: u64 = 1 << 61;
/// `C/demuxer.c:17`.
pub(crate) const PACKET_PTS_MASK: u64 = PACKET_FLAG_KEY_FRAME - 1;
/// Codec id 0: stream explicitly disabled by the device (`S/device/Streamer.java:57-66`, `C/demuxer.c:200-205`).
pub(crate) const CODEC_ID_DISABLED: u32 = 0;
/// Codec id 1: configuration error, the session must stop (`S/device/Streamer.java:57-66`, `C/demuxer.c:208-212`).
pub(crate) const CODEC_ID_ERROR: u32 = 1;
/// Sanity limit for one packet (ours, not scrcpy's): a 4K key frame is a few MB at most, so a
/// larger length means the stream is out of sync.
const MAX_PACKET_SIZE: u32 = 64 << 20;

/// H.264 NAL unit types of parameter sets (ITU-T H.264 Table 7-1).
const H264_NAL_SPS: u8 = 7;
const H264_NAL_PPS: u8 = 8;
/// H.265 NAL unit types of parameter sets (ITU-T H.265 Table 7-1).
const HEVC_NAL_VPS: u8 = 32;
const HEVC_NAL_SPS: u8 = 33;
const HEVC_NAL_PPS: u8 = 34;

/// Codecs Phonestra can display (decoders: VideoToolbox, VA-API). Wire ids: PROTOCOL.md §5.1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoCodec {
    H264,
    H265,
}

impl VideoCodec {
    /// 4-byte codec id on the wire.
    pub fn wire_id(self) -> u32 {
        match self {
            VideoCodec::H264 => 0x6832_3634, // "h264", S/video/VideoCodec.java:9
            VideoCodec::H265 => 0x6832_3635, // "h265", S/video/VideoCodec.java:10
        }
    }
    /// `video_codec=` server argument value.
    pub fn server_arg(self) -> &'static str {
        match self {
            VideoCodec::H264 => "h264",
            VideoCodec::H265 => "h265",
        }
    }
}

/// How frames are framed when handed to the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NalFormat {
    /// As received: Annex-B start codes (`00 00 00 01`). GStreamer (Linux) and ffmpeg take this.
    AnnexB,
    /// Each NAL unit prefixed by its length as a 4-byte big-endian integer (AVCC/HVCC sample
    /// format). VideoToolbox / AVSampleBufferDisplayLayer take this.
    LengthPrefixed,
}

/// Everything a decoder needs to (re)initialise. Sent before the first frame and again after
/// every mid-stream reset (session packet + new config packet, PROTOCOL.md §5.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoConfig {
    pub codec: VideoCodec,
    /// From the session packet. Trust this, not the preset (alignment, PROTOCOL.md §5.3).
    pub width: u32,
    pub height: u32,
    /// Parameter-set NAL units without start codes, in order: H.264 `[SPS, PPS]`,
    /// H.265 `[VPS, SPS, PPS]`. Additional units (SEI, several SPS) are kept in received order.
    pub parameter_sets: Vec<Vec<u8>>,
    /// The config packet exactly as received (Annex-B).
    pub raw: Vec<u8>,
}

/// One encoded frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoFrame {
    /// The frame in the session's [`NalFormat`].
    pub data: Vec<u8>,
    /// Presentation time in µs from the device encoder (PROTOCOL.md §5.2).
    pub pts_us: u64,
    pub key_frame: bool,
    /// Receive time on this computer, µs on a monotonic clock local to the session (for fps,
    /// jitter pacing and latency statistics).
    pub received_us: u64,
}

/// What the demuxer produces, one item per call to [`Demuxer::next`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VideoEvent {
    /// A complete configuration (session packet + following config packet combined).
    Config(VideoConfig),
    Frame(VideoFrame),
}

/// Reads the video socket. Created after the 64-byte device name has been consumed
/// (PROTOCOL.md §3.4).
pub struct Demuxer<R: Read> {
    reader: R,
    nal_format: NalFormat,
    codec: VideoCodec,
    /// Size from a session packet that has not been paired with its config packet yet.
    pending_session: Option<(u32, u32)>,
    /// Size of the current configuration (`None` until the first config packet).
    configured: Option<(u32, u32)>,
    seen_session: bool,
    epoch: Instant,
}

impl<R: Read> Demuxer<R> {
    /// Reads the 4-byte codec id. Errors: codec id 0 (stream disabled), 1 (server configuration
    /// error, [`crate::Error::ServerConfiguration`]), anything other than H.264/H.265.
    pub fn new(reader: R, nal_format: NalFormat) -> Result<Self> {
        Self::with_epoch(reader, nal_format, Instant::now())
    }

    /// The reader it reads from (to change the socket's options on the very descriptor read).
    pub fn get_ref(&self) -> &R {
        &self.reader
    }

    /// Like [`Demuxer::new`], with `received_us` counted from `epoch` (the session's clock).
    pub fn with_epoch(mut reader: R, nal_format: NalFormat, epoch: Instant) -> Result<Self> {
        let mut id = [0u8; 4];
        match read_full(&mut reader, &mut id)? {
            0 => return Err(Error::Protocol("the video socket closed before the codec id".into())),
            4 => {}
            _ => return Err(Error::Protocol("the video socket closed inside the codec id".into())),
        }
        // Big-endian u32 (C/demuxer.c:56-65).
        let codec = match u32::from_be_bytes(id) {
            id if id == VideoCodec::H264.wire_id() => VideoCodec::H264,
            id if id == VideoCodec::H265.wire_id() => VideoCodec::H265,
            CODEC_ID_DISABLED => return Err(Error::Protocol("the device disabled the video stream (codec id 0)".into())),
            CODEC_ID_ERROR => return Err(Error::ServerConfiguration { log_tail: String::new() }),
            other => return Err(Error::Protocol(format!("unsupported video codec id 0x{other:08x}"))),
        };
        Ok(Demuxer { reader, nal_format, codec, pending_session: None, configured: None, seen_session: false, epoch })
    }

    pub fn codec(&self) -> VideoCodec {
        self.codec
    }

    /// Next config or frame. `Ok(None)` on a clean end of stream (socket closed between packets).
    /// Rules (PROTOCOL.md §5.2): the first header must be a session packet; a session packet is
    /// held until the next config packet, then both are returned as one [`VideoEvent::Config`];
    /// a frame before any config is a protocol error; payload length 0 is a protocol error.
    #[allow(clippy::should_implement_trait)] // fallible, so not an Iterator
    pub fn next(&mut self) -> Result<Option<VideoEvent>> {
        loop {
            let mut header = [0u8; PACKET_HEADER_SIZE];
            match read_full(&mut self.reader, &mut header)? {
                0 => return Ok(None),
                PACKET_HEADER_SIZE => {}
                n => return Err(Error::Protocol(format!("stream ended inside a packet header ({n} of 12 bytes)"))),
            }
            let pts_flags = u64::from_be_bytes(header[0..8].try_into().expect("8 bytes"));

            if pts_flags & PACKET_FLAG_SESSION != 0 {
                // Session packet: u32 flags, u32 width, u32 height (C/demuxer.c:76-89, :126-133).
                let width = u32::from_be_bytes(header[4..8].try_into().expect("4 bytes"));
                let height = u32::from_be_bytes(header[8..12].try_into().expect("4 bytes"));
                if width == 0 || height == 0 {
                    // C/demuxer.c:251-255
                    return Err(Error::Protocol(format!("invalid session video size {width}x{height}")));
                }
                crate::debug!("video session {width}x{height} (client_resized={})", header[3] & 1);
                self.seen_session = true;
                self.pending_session = Some((width, height));
                continue;
            }
            if !self.seen_session {
                // C/demuxer.c:237-255
                return Err(Error::Protocol("the first video packet is not a session packet".into()));
            }

            // Media packet: u64 pts_and_flags, u32 length, payload (C/demuxer.c:135-183).
            let len = u32::from_be_bytes(header[8..12].try_into().expect("4 bytes"));
            if len == 0 {
                // C/demuxer.c:141-144
                return Err(Error::Protocol("video packet with length 0".into()));
            }
            if len > MAX_PACKET_SIZE {
                return Err(Error::Protocol(format!("video packet of {len} bytes is implausibly large")));
            }
            let mut payload = vec![0u8; len as usize];
            let got = read_full(&mut self.reader, &mut payload)?;
            if got != payload.len() {
                return Err(Error::Protocol(format!("stream ended inside a video packet ({got} of {len} bytes)")));
            }
            let received_us = self.epoch.elapsed().as_micros() as u64;

            if pts_flags & PACKET_FLAG_CONFIG != 0 {
                let (width, height) = match self.pending_session.take().or(self.configured) {
                    Some(size) => size,
                    None => return Err(Error::Protocol("codec config without a session size".into())),
                };
                self.configured = Some((width, height));
                let parameter_sets = parameter_sets(self.codec, &payload);
                return Ok(Some(VideoEvent::Config(VideoConfig { codec: self.codec, width, height, parameter_sets, raw: payload })));
            }

            if self.configured.is_none() {
                return Err(Error::Protocol("video frame before the codec config".into()));
            }
            if self.pending_session.is_some() {
                // Not expected: MediaCodec emits a config packet first after every (re)start.
                crate::debug!("video frame between a session packet and its config packet");
            }
            let data = match self.nal_format {
                NalFormat::AnnexB => payload,
                NalFormat::LengthPrefixed => annex_b_to_length_prefixed(&payload),
            };
            return Ok(Some(VideoEvent::Frame(VideoFrame {
                data,
                pts_us: pts_flags & PACKET_PTS_MASK,
                key_frame: pts_flags & PACKET_FLAG_KEY_FRAME != 0,
                received_us,
            })));
        }
    }
}

/// Read until `buf` is full or the stream ends; returns the number of bytes read.
pub(crate) fn read_full<R: Read>(reader: &mut R, buf: &mut [u8]) -> Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(Error::Io(e)),
        }
    }
    Ok(filled)
}

/// The NAL unit type of `nal` (first byte of the header) for `codec`.
pub fn nal_type(codec: VideoCodec, nal: &[u8]) -> Option<u8> {
    let first = *nal.first()?;
    Some(match codec {
        VideoCodec::H264 => first & 0x1f,
        VideoCodec::H265 => (first >> 1) & 0x3f,
    })
}

/// Whether `nal` is a parameter set: H.264 SPS/PPS, H.265 VPS/SPS/PPS.
pub fn is_parameter_set(codec: VideoCodec, nal: &[u8]) -> bool {
    matches!(
        (codec, nal_type(codec, nal)),
        (VideoCodec::H264, Some(H264_NAL_SPS | H264_NAL_PPS)) | (VideoCodec::H265, Some(HEVC_NAL_VPS | HEVC_NAL_SPS | HEVC_NAL_PPS))
    )
}

/// The NAL units of a config packet, parameter sets first in decoder order (H.264 SPS, PPS;
/// H.265 VPS, SPS, PPS), every other unit after them; received order within each group.
fn parameter_sets(codec: VideoCodec, config: &[u8]) -> Vec<Vec<u8>> {
    let rank = |nal: &[u8]| match (codec, nal_type(codec, nal)) {
        (VideoCodec::H265, Some(HEVC_NAL_VPS)) => 0,
        (VideoCodec::H264, Some(H264_NAL_SPS)) | (VideoCodec::H265, Some(HEVC_NAL_SPS)) => 1,
        (VideoCodec::H264, Some(H264_NAL_PPS)) | (VideoCodec::H265, Some(HEVC_NAL_PPS)) => 2,
        _ => 3,
    };
    let mut nals = split_annex_b(config);
    nals.sort_by_key(|n| rank(n)); // stable
    nals.into_iter().map(<[u8]>::to_vec).collect()
}

/// Split an Annex-B buffer into NAL units (without start codes). Accepts 3- and 4-byte start codes.
pub fn split_annex_b(data: &[u8]) -> Vec<&[u8]> {
    let mut nals = Vec::new();
    let mut start: Option<usize> = None; // first byte of the current NAL
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            if let Some(s) = start {
                push_nal(&mut nals, &data[s..i]);
            }
            i += 3;
            start = Some(i);
        } else if data[i + 2] > 1 {
            // No start code can begin at i, i+1 or i+2.
            i += 3;
        } else {
            i += 1;
        }
    }
    match start {
        Some(s) => push_nal(&mut nals, &data[s..]),
        // No start code at all: treat the whole buffer as one unit.
        None if !data.is_empty() => nals.push(data),
        None => {}
    }
    nals
}

/// A NAL unit never ends in 0x00, so trailing zeros belong to the next (4-byte) start code or
/// are trailing_zero_8bits.
fn push_nal<'a>(nals: &mut Vec<&'a [u8]>, mut nal: &'a [u8]) {
    while let [rest @ .., 0] = nal {
        nal = rest;
    }
    if !nal.is_empty() {
        nals.push(nal);
    }
}

/// Convert an Annex-B buffer to 4-byte length-prefixed NAL units.
pub fn annex_b_to_length_prefixed(data: &[u8]) -> Vec<u8> {
    let nals = split_annex_b(data);
    let mut out = Vec::with_capacity(data.len() + 4 * nals.len());
    for nal in nals {
        out.extend_from_slice(&(nal.len() as u32).to_be_bytes());
        out.extend_from_slice(nal);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    const VPS: &[u8] = &[0x40, 0x01, 0x0c, 0x01];
    const SPS: &[u8] = &[0x42, 0x01, 0x01, 0x01, 0x60];
    const PPS: &[u8] = &[0x44, 0x01, 0xc1, 0x72];
    const IDR: &[u8] = &[0x26, 0x01, 0xaf, 0x00, 0x00, 0x03, 0x01, 0x80]; // contains an emulation byte
    const TRAIL: &[u8] = &[0x02, 0x01, 0xd0, 0x10];

    fn annex_b(nals: &[&[u8]]) -> Vec<u8> {
        nals.iter().flat_map(|n| [&[0u8, 0, 0, 1][..], n].concat()).collect()
    }

    fn session(w: u32, h: u32) -> Vec<u8> {
        [0x8000_0000u32.to_be_bytes(), w.to_be_bytes(), h.to_be_bytes()].concat()
    }

    fn media(pts_flags: u64, payload: &[u8]) -> Vec<u8> {
        [&pts_flags.to_be_bytes()[..], &(payload.len() as u32).to_be_bytes(), payload].concat()
    }

    fn config(payload: &[u8]) -> Vec<u8> {
        media(PACKET_FLAG_CONFIG, payload)
    }

    fn stream(codec_id: u32, parts: &[Vec<u8>]) -> Cursor<Vec<u8>> {
        let mut v = codec_id.to_be_bytes().to_vec();
        for p in parts {
            v.extend_from_slice(p);
        }
        Cursor::new(v)
    }

    fn hevc_config() -> Vec<u8> {
        annex_b(&[VPS, SPS, PPS])
    }

    #[test]
    fn wire_ids_match_protocol() {
        assert_eq!(VideoCodec::H264.wire_id(), u32::from_be_bytes(*b"h264"));
        assert_eq!(VideoCodec::H265.wire_id(), u32::from_be_bytes(*b"h265"));
    }

    #[test]
    fn codec_ids() {
        let d = Demuxer::new(stream(0x6832_3635, &[]), NalFormat::AnnexB).unwrap();
        assert_eq!(d.codec(), VideoCodec::H265);
        let d = Demuxer::new(stream(0x6832_3634, &[]), NalFormat::AnnexB).unwrap();
        assert_eq!(d.codec(), VideoCodec::H264);
        assert!(matches!(Demuxer::new(stream(0, &[]), NalFormat::AnnexB), Err(Error::Protocol(_))));
        assert!(matches!(Demuxer::new(stream(1, &[]), NalFormat::AnnexB), Err(Error::ServerConfiguration { .. })));
        assert!(matches!(Demuxer::new(stream(0x0061_7631, &[]), NalFormat::AnnexB), Err(Error::Protocol(_)))); // av1
        assert!(matches!(Demuxer::new(Cursor::new(vec![0x68, 0x32]), NalFormat::AnnexB), Err(Error::Protocol(_))));
        assert!(matches!(Demuxer::new(Cursor::new(vec![]), NalFormat::AnnexB), Err(Error::Protocol(_))));
    }

    #[test]
    fn session_config_keyframe_frames() {
        let key = annex_b(&[IDR]);
        let p = annex_b(&[TRAIL]);
        let mut d = Demuxer::new(
            stream(0x6832_3635, &[
                session(1920, 1200),
                config(&hevc_config()),
                media(PACKET_FLAG_KEY_FRAME | 1000, &key),
                media(17_666, &p),
            ]),
            NalFormat::AnnexB,
        )
        .unwrap();
        match d.next().unwrap().unwrap() {
            VideoEvent::Config(c) => {
                assert_eq!((c.codec, c.width, c.height), (VideoCodec::H265, 1920, 1200));
                assert_eq!(c.parameter_sets, vec![VPS.to_vec(), SPS.to_vec(), PPS.to_vec()]);
                assert_eq!(c.raw, hevc_config());
            }
            e => panic!("{e:?}"),
        }
        match d.next().unwrap().unwrap() {
            VideoEvent::Frame(f) => {
                assert_eq!((f.pts_us, f.key_frame), (1000, true));
                assert_eq!(f.data, key);
            }
            e => panic!("{e:?}"),
        }
        match d.next().unwrap().unwrap() {
            VideoEvent::Frame(f) => {
                assert_eq!((f.pts_us, f.key_frame), (17_666, false));
                assert_eq!(f.data, p);
            }
            e => panic!("{e:?}"),
        }
        assert!(d.next().unwrap().is_none());
        assert!(d.next().unwrap().is_none());
    }

    #[test]
    fn mid_stream_size_change_gives_second_config() {
        let cfg2 = annex_b(&[VPS, &[0x42, 0x01, 0x02], PPS]);
        let mut d = Demuxer::new(
            stream(0x6832_3635, &[
                session(1920, 1200),
                config(&hevc_config()),
                media(PACKET_FLAG_KEY_FRAME | 5, &annex_b(&[IDR])),
                media(6, &annex_b(&[TRAIL])),
                session(1920, 1080),
                config(&cfg2),
                media(PACKET_FLAG_KEY_FRAME | 7, &annex_b(&[IDR])),
            ]),
            NalFormat::LengthPrefixed,
        )
        .unwrap();
        let events: Vec<_> = std::iter::from_fn(|| d.next().unwrap()).collect();
        assert_eq!(events.len(), 5);
        let sizes: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                VideoEvent::Config(c) => Some((c.width, c.height, c.raw.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(sizes, vec![(1920, 1200, hevc_config()), (1920, 1080, cfg2)]);
        match &events[4] {
            VideoEvent::Frame(f) => {
                assert!(f.key_frame);
                assert_eq!(f.pts_us, 7);
                // Length-prefixed: 4-byte big-endian length, then the NAL, emulation bytes intact.
                assert_eq!(f.data, [&(IDR.len() as u32).to_be_bytes()[..], IDR].concat());
            }
            e => panic!("{e:?}"),
        }
    }

    #[test]
    fn h264_parameter_sets_in_order() {
        let sps: &[u8] = &[0x67, 0x64, 0x00, 0x28];
        let pps: &[u8] = &[0x68, 0xee, 0x3c, 0x80];
        let sei: &[u8] = &[0x06, 0x05, 0x01];
        let cfg = annex_b(&[sei, pps, sps]);
        let mut d = Demuxer::new(stream(0x6832_3634, &[session(1280, 720), config(&cfg)]), NalFormat::AnnexB).unwrap();
        match d.next().unwrap().unwrap() {
            VideoEvent::Config(c) => {
                assert_eq!(c.codec, VideoCodec::H264);
                assert_eq!(c.parameter_sets, vec![sps.to_vec(), pps.to_vec(), sei.to_vec()]);
                assert!(is_parameter_set(VideoCodec::H264, &c.parameter_sets[0]));
                assert!(!is_parameter_set(VideoCodec::H264, &c.parameter_sets[2]));
            }
            e => panic!("{e:?}"),
        }
    }

    #[test]
    fn protocol_errors() {
        let h265 = 0x6832_3635;
        // Zero-length payload.
        let mut d = Demuxer::new(stream(h265, &[session(8, 8), media(PACKET_FLAG_CONFIG, &[])]), NalFormat::AnnexB).unwrap();
        assert!(matches!(d.next(), Err(Error::Protocol(_))));
        // Frame before any config.
        let mut d = Demuxer::new(stream(h265, &[session(8, 8), media(1, &annex_b(&[TRAIL]))]), NalFormat::AnnexB).unwrap();
        assert!(matches!(d.next(), Err(Error::Protocol(_))));
        // First packet not a session packet.
        let mut d = Demuxer::new(stream(h265, &[config(&hevc_config())]), NalFormat::AnnexB).unwrap();
        assert!(matches!(d.next(), Err(Error::Protocol(_))));
        // Session with a zero size.
        let mut d = Demuxer::new(stream(h265, &[session(0, 8)]), NalFormat::AnnexB).unwrap();
        assert!(matches!(d.next(), Err(Error::Protocol(_))));
    }

    #[test]
    fn clean_eof_vs_truncation() {
        let h265 = 0x6832_3635;
        let base = vec![session(8, 8), config(&hevc_config())];
        // Clean EOF right after a packet.
        let mut d = Demuxer::new(stream(h265, &base), NalFormat::AnnexB).unwrap();
        assert!(matches!(d.next().unwrap(), Some(VideoEvent::Config(_))));
        assert!(d.next().unwrap().is_none());
        // EOF inside a header.
        let mut parts = base.clone();
        parts.push(media(1, &annex_b(&[TRAIL]))[..5].to_vec());
        let mut d = Demuxer::new(stream(h265, &parts), NalFormat::AnnexB).unwrap();
        d.next().unwrap();
        assert!(matches!(d.next(), Err(Error::Protocol(_))));
        // EOF inside a payload.
        let mut parts = base.clone();
        let full = media(1, &annex_b(&[TRAIL]));
        parts.push(full[..full.len() - 2].to_vec());
        let mut d = Demuxer::new(stream(h265, &parts), NalFormat::AnnexB).unwrap();
        d.next().unwrap();
        assert!(matches!(d.next(), Err(Error::Protocol(_))));
        // EOF after a session packet only: clean.
        let mut d = Demuxer::new(stream(h265, &[session(8, 8)]), NalFormat::AnnexB).unwrap();
        assert!(d.next().unwrap().is_none());
    }

    /// A reader that hands out one byte per call, like a slow socket.
    struct Trickle(Cursor<Vec<u8>>);
    impl Read for Trickle {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = buf.len().min(1);
            self.0.read(&mut buf[..n])
        }
    }

    #[test]
    fn short_reads_are_reassembled() {
        let s = stream(0x6832_3635, &[session(64, 32), config(&hevc_config()), media(PACKET_FLAG_KEY_FRAME, &annex_b(&[IDR]))]);
        let mut d = Demuxer::new(Trickle(s), NalFormat::AnnexB).unwrap();
        assert!(matches!(d.next().unwrap(), Some(VideoEvent::Config(c)) if c.width == 64 && c.height == 32));
        assert!(matches!(d.next().unwrap(), Some(VideoEvent::Frame(f)) if f.key_frame));
        assert!(d.next().unwrap().is_none());
    }

    #[test]
    fn split_three_and_four_byte_start_codes() {
        let data = [
            &[0, 0, 0, 1][..], VPS,
            &[0, 0, 1], SPS,
            &[0, 0, 0, 1], PPS,
            &[0, 0, 1], IDR,
        ]
        .concat();
        assert_eq!(split_annex_b(&data), vec![VPS, SPS, PPS, IDR]);
        // Leading zero bytes and trailing_zero_8bits are not part of any unit.
        let padded = [&[0, 0, 0, 0, 1][..], SPS, &[0, 0], &[0, 0, 1], PPS, &[0, 0, 0]].concat();
        assert_eq!(split_annex_b(&padded), vec![SPS, PPS]);
        // Empty units (back-to-back start codes) are skipped.
        assert_eq!(split_annex_b(&[0, 0, 1, 0, 0, 1, 0x26, 0x01]), vec![&[0x26u8, 0x01][..]]);
        assert!(split_annex_b(&[]).is_empty());
        // No start code: the buffer is one unit.
        assert_eq!(split_annex_b(&[0x26, 0x01]), vec![&[0x26u8, 0x01][..]]);
    }

    #[test]
    fn emulation_prevention_bytes_untouched() {
        // 00 00 03 01 inside a unit must not be taken for a start code nor unescaped.
        let nal: &[u8] = &[0x26, 0x01, 0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x03, 0x00, 0x7f];
        let data = annex_b(&[nal, TRAIL]);
        assert_eq!(split_annex_b(&data), vec![nal, TRAIL]);
        let lp = annex_b_to_length_prefixed(&data);
        assert_eq!(lp, [&11u32.to_be_bytes()[..], nal, &4u32.to_be_bytes(), TRAIL].concat());
    }

    #[test]
    fn nal_types() {
        assert_eq!(nal_type(VideoCodec::H265, VPS), Some(32));
        assert_eq!(nal_type(VideoCodec::H265, SPS), Some(33));
        assert_eq!(nal_type(VideoCodec::H265, PPS), Some(34));
        assert_eq!(nal_type(VideoCodec::H265, IDR), Some(19));
        assert_eq!(nal_type(VideoCodec::H264, &[0x67]), Some(7));
        assert_eq!(nal_type(VideoCodec::H264, &[0x68]), Some(8));
        assert_eq!(nal_type(VideoCodec::H264, &[0x65]), Some(5));
        assert_eq!(nal_type(VideoCodec::H264, &[]), None);
    }
}
