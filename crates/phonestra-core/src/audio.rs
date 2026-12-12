//! Audio stream: the demuxer for the audio socket (PROTOCOL.md §9).
//!
//! Like the video demuxer, a pure function of the bytes it reads, unit-tested on synthetic
//! streams. Decoding and playback are the host's (the Mac app decodes Opus with AudioToolbox).

use std::io::Read;
use std::time::Instant;

use crate::video::{CODEC_ID_DISABLED, CODEC_ID_ERROR, PACKET_FLAG_CONFIG, PACKET_FLAG_SESSION, PACKET_HEADER_SIZE, PACKET_PTS_MASK, read_full};
use crate::{Error, Result};

/// Sample rate and channels are fixed (`S/audio/AudioConfig.java:6-8`; the client assumes the
/// same, `C/demuxer.c:261-264`).
pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: u32 = 2;
/// The server's default and Phonestra's (`S/Options.java:37`).
pub const DEFAULT_BIT_RATE: u32 = 128_000;
/// Sanity limit for one audio packet (ours): an Opus packet is at most a few KB; raw PCM blocks
/// are 4 KB (`S/audio/AudioConfig.java:16`).
const MAX_AUDIO_PACKET_SIZE: u32 = 1 << 20;

/// `S/audio/AudioCodec.java:8-11`, `C/demuxer.c:26-29`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioCodec {
    Opus,
    Aac,
    Flac,
    Raw,
}

impl AudioCodec {
    pub fn wire_id(self) -> u32 {
        match self {
            AudioCodec::Opus => 0x6f70_7573, // "opus"
            AudioCodec::Aac => 0x0061_6163,  // "aac"
            AudioCodec::Flac => 0x666c_6163, // "flac"
            AudioCodec::Raw => 0x0072_6177,  // "raw"
        }
    }

    /// The server's `audio_codec=` value (`S/audio/AudioCodec.java:8-11`).
    pub fn server_arg(self) -> &'static str {
        match self {
            AudioCodec::Opus => "opus",
            AudioCodec::Aac => "aac",
            AudioCodec::Flac => "flac",
            AudioCodec::Raw => "raw",
        }
    }

    fn from_wire(id: u32) -> Option<AudioCodec> {
        [AudioCodec::Opus, AudioCodec::Aac, AudioCodec::Flac, AudioCodec::Raw].into_iter().find(|c| c.wire_id() == id)
    }
}

/// The decoder's setup: always first, before any packet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioConfig {
    pub codec: AudioCodec,
    pub sample_rate: u32,
    pub channels: u32,
    /// The config packet as the server sends it: for Opus the 19-byte `OpusHead`
    /// (`S/device/Streamer.java:126-167`); empty for raw PCM, which has none.
    pub config: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioPacket {
    pub data: Vec<u8>,
    /// The phone's CLOCK_MONOTONIC in µs, the same clock as video pts (PROTOCOL.md §9.2).
    pub pts_us: u64,
    /// When the demuxer finished reading it, µs since the session's epoch.
    pub received_us: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioEvent {
    Config(AudioConfig),
    Packet(AudioPacket),
}

/// Reads the audio socket.
pub struct AudioDemuxer<R: Read> {
    reader: R,
    codec: AudioCodec,
    configured: bool,
    epoch: Instant,
}

impl<R: Read> AudioDemuxer<R> {
    /// Reads the 4-byte codec id. `Ok(None)`: the phone turned audio off for this session
    /// (codec id 0, e.g. the capture failed; video goes on, PROTOCOL.md §9.2). Errors: codec id
    /// 1 (configuration error), an unknown id, a closed socket.
    pub fn new(mut reader: R, epoch: Instant) -> Result<Option<Self>> {
        let mut id = [0u8; 4];
        match read_full(&mut reader, &mut id)? {
            4 => {}
            0 => return Err(Error::Protocol("the audio socket closed before the codec id".into())),
            _ => return Err(Error::Protocol("the audio socket closed inside the codec id".into())),
        }
        let codec = match u32::from_be_bytes(id) {
            CODEC_ID_DISABLED => return Ok(None),
            CODEC_ID_ERROR => return Err(Error::Protocol("the phone reported an audio configuration error (codec id 1)".into())),
            other => AudioCodec::from_wire(other).ok_or_else(|| Error::Protocol(format!("unsupported audio codec id 0x{other:08x}")))?,
        };
        // Raw PCM has no config packet: its setup is known (S/audio/AudioRawRecorder.java:46-55).
        Ok(Some(AudioDemuxer { reader, codec, configured: false, epoch }))
    }

    pub fn codec(&self) -> AudioCodec {
        self.codec
    }

    /// Next config or packet. `Ok(None)` on a clean end of stream. The first event is always a
    /// [`AudioEvent::Config`]: the stream's config packet, or for raw PCM one made up before the
    /// first packet.
    #[allow(clippy::should_implement_trait)] // fallible, so not an Iterator
    pub fn next(&mut self) -> Result<Option<AudioEvent>> {
        let config = |codec, config| AudioConfig { codec, sample_rate: SAMPLE_RATE, channels: CHANNELS, config };
        if !self.configured && self.codec == AudioCodec::Raw {
            self.configured = true;
            return Ok(Some(AudioEvent::Config(config(self.codec, Vec::new()))));
        }
        let mut header = [0u8; PACKET_HEADER_SIZE];
        match read_full(&mut self.reader, &mut header)? {
            0 => return Ok(None),
            PACKET_HEADER_SIZE => {}
            n => return Err(Error::Protocol(format!("audio stream ended inside a packet header ({n} of 12 bytes)"))),
        }
        let pts_flags = u64::from_be_bytes(header[0..8].try_into().expect("8 bytes"));
        if pts_flags & PACKET_FLAG_SESSION != 0 {
            // Only video has session packets (C/demuxer.c:236-259).
            return Err(Error::Protocol("session packet on the audio stream".into()));
        }
        let len = u32::from_be_bytes(header[8..12].try_into().expect("4 bytes"));
        if len == 0 || len > MAX_AUDIO_PACKET_SIZE {
            return Err(Error::Protocol(format!("audio packet of {len} bytes")));
        }
        let mut data = vec![0u8; len as usize];
        let got = read_full(&mut self.reader, &mut data)?;
        if got != data.len() {
            return Err(Error::Protocol(format!("audio stream ended inside a packet ({got} of {len} bytes)")));
        }
        let received_us = self.epoch.elapsed().as_micros() as u64;
        if pts_flags & PACKET_FLAG_CONFIG != 0 {
            self.configured = true;
            return Ok(Some(AudioEvent::Config(config(self.codec, data))));
        }
        if !self.configured {
            return Err(Error::Protocol("audio packet before the codec config".into()));
        }
        Ok(Some(AudioEvent::Packet(AudioPacket { data, pts_us: pts_flags & PACKET_PTS_MASK, received_us })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn packet(pts_flags: u64, data: &[u8]) -> Vec<u8> {
        let mut v = pts_flags.to_be_bytes().to_vec();
        v.extend_from_slice(&(data.len() as u32).to_be_bytes());
        v.extend_from_slice(data);
        v
    }

    const OPUS_HEAD: &[u8] = b"OpusHead\x01\x02\x38\x01\x80\xbb\x00\x00\x00\x00\x00";

    #[test]
    fn reads_opus_config_then_packets() {
        let mut stream = 0x6f70_7573u32.to_be_bytes().to_vec();
        stream.extend(packet(PACKET_FLAG_CONFIG, OPUS_HEAD));
        stream.extend(packet(1_000_000, &[0xfc, 1, 2]));
        stream.extend(packet(1_020_000 | (1 << 61), &[0xfc, 3]));
        let mut d = AudioDemuxer::new(Cursor::new(stream), Instant::now()).unwrap().expect("audio on");
        assert_eq!(d.codec(), AudioCodec::Opus);
        match d.next().unwrap() {
            Some(AudioEvent::Config(c)) => {
                assert_eq!((c.codec, c.sample_rate, c.channels), (AudioCodec::Opus, 48_000, 2));
                assert_eq!(c.config, OPUS_HEAD);
            }
            other => panic!("{other:?}"),
        }
        match d.next().unwrap() {
            Some(AudioEvent::Packet(p)) => assert_eq!((p.pts_us, p.data.as_slice()), (1_000_000, &[0xfc, 1, 2][..])),
            other => panic!("{other:?}"),
        }
        match d.next().unwrap() {
            Some(AudioEvent::Packet(p)) => assert_eq!(p.pts_us, 1_020_000, "flag bits are masked off"),
            other => panic!("{other:?}"),
        }
        assert_eq!(d.next().unwrap(), None, "clean end");
    }

    #[test]
    fn disabled_error_and_malformed_streams() {
        // Codec id 0: no audio this session, not an error (PROTOCOL.md §9.2).
        assert!(AudioDemuxer::new(Cursor::new(vec![0, 0, 0, 0]), Instant::now()).unwrap().is_none());
        assert!(AudioDemuxer::new(Cursor::new(vec![0, 0, 0, 1]), Instant::now()).is_err(), "configuration error");
        assert!(AudioDemuxer::new(Cursor::new(b"h265".to_vec()), Instant::now()).is_err(), "not an audio codec");
        assert!(AudioDemuxer::new(Cursor::new(vec![0, 0]), Instant::now()).is_err());
        let opus = 0x6f70_7573u32.to_be_bytes().to_vec();
        let mut before_config = opus.clone();
        before_config.extend(packet(5, &[1]));
        assert!(AudioDemuxer::new(Cursor::new(before_config), Instant::now()).unwrap().unwrap().next().is_err());
        let mut session = opus.clone();
        session.extend(packet(PACKET_FLAG_SESSION, &[]));
        assert!(AudioDemuxer::new(Cursor::new(session), Instant::now()).unwrap().unwrap().next().is_err());
        let mut cut = opus;
        cut.extend(&packet(PACKET_FLAG_CONFIG, OPUS_HEAD)[..20]);
        assert!(AudioDemuxer::new(Cursor::new(cut), Instant::now()).unwrap().unwrap().next().is_err());
    }

    #[test]
    fn raw_pcm_gets_a_config_first() {
        let mut stream = 0x0072_6177u32.to_be_bytes().to_vec();
        stream.extend(packet(7, &[0; 8]));
        let mut d = AudioDemuxer::new(Cursor::new(stream), Instant::now()).unwrap().unwrap();
        assert!(matches!(d.next().unwrap(), Some(AudioEvent::Config(AudioConfig { codec: AudioCodec::Raw, ref config, .. })) if config.is_empty()));
        assert!(matches!(d.next().unwrap(), Some(AudioEvent::Packet(AudioPacket { pts_us: 7, .. }))));
    }

    #[test]
    fn wire_ids_match_scrcpy() {
        // S/audio/AudioCodec.java:8-11 (4-byte ASCII names).
        assert_eq!(AudioCodec::Opus.wire_id().to_be_bytes(), *b"opus");
        assert_eq!(AudioCodec::Aac.wire_id().to_be_bytes(), *b"\0aac");
        assert_eq!(AudioCodec::Flac.wire_id().to_be_bytes(), *b"flac");
        assert_eq!(AudioCodec::Raw.wire_id().to_be_bytes(), *b"\0raw");
    }
}
