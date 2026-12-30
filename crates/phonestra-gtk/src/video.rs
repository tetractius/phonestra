//! The phone's video in a GTK widget, decoded by GStreamer (D-028):
//!
//! `appsrc` (the core's Annex-B frames) → `decodebin` (a parser and the platform's decoder:
//! VideoToolbox on macOS, D3D11 on Windows, VA-API or software on Linux) → `videoconvert` →
//! `gtk4paintablesink`, whose `paintable` a `gtk::Picture` shows.
//!
//! Low latency first: the source is live, and the sink shows each frame as it is decoded
//! (`sync=false`); the core already paces nothing (`jitter_buffer_ms` 0 over USB).

use std::sync::Mutex;

use gst::prelude::*;
use gtk::gdk;

use phonestra_core::video::{VideoCodec, VideoConfig, VideoFrame};

/// The pipeline. Its methods may be called from the core's video thread.
pub struct Video {
    pipeline: gst::Pipeline,
    src: gst_app::AppSrc,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// The codec the source's caps say.
    codec: Option<VideoCodec>,
    /// The last config packet (parameter sets), put in front of the next frame: each buffer is
    /// one access unit (`alignment=au`), and a config packet alone has no picture.
    pending_config: Option<Vec<u8>>,
    /// The first frame's pts, so buffers start near 0.
    first_pts_us: Option<u64>,
}

/// The source's caps for `codec` (Annex-B byte stream, one access unit per buffer).
pub fn caps_for(codec: VideoCodec) -> gst::Caps {
    let media = match codec {
        VideoCodec::H264 => "video/x-h264",
        VideoCodec::H265 => "video/x-h265",
    };
    gst::Caps::builder(media).field("stream-format", "byte-stream").field("alignment", "au").build()
}

impl Video {
    /// Builds the pipeline and starts it. Call on the GTK main thread (the sink makes its
    /// paintable there). Returns the paintable for a `gtk::Picture`.
    pub fn new() -> Result<(Video, gdk::Paintable), String> {
        let make = |factory: &str| gst::ElementFactory::make(factory).build().map_err(|_| format!("the GStreamer element \"{factory}\" is missing"));
        let pipeline = gst::Pipeline::new();
        let src = gst_app::AppSrc::builder()
            .is_live(true)
            .format(gst::Format::Time)
            // A key frame at 1920x1200 can be ~0.5 MB; never block the core's video thread.
            .max_bytes(16 * 1024 * 1024)
            .block(false)
            .build();
        let decode = make("decodebin")?;
        let convert = make("videoconvert")?;
        let sink = make("gtk4paintablesink")?;
        sink.set_property("sync", false);
        let paintable = sink.property::<gdk::Paintable>("paintable");

        pipeline.add_many([src.upcast_ref(), &decode, &convert, &sink]).map_err(|e| e.to_string())?;
        src.link(&decode).map_err(|e| e.to_string())?;
        convert.link(&sink).map_err(|e| e.to_string())?;
        // Which parser and decoder decodebin chose (VideoToolbox, D3D11, VA-API or software).
        // (decodebin keeps them in inner bins: the deep variant of element-added.)
        if let Some(bin) = decode.downcast_ref::<gst::Bin>() {
            bin.connect_deep_element_added(|_, _, element| {
                if let Some(factory) = element.factory()
                    && factory.name() != "typefind"
                    && factory.name() != "capsfilter"
                {
                    phonestra_core::info!("video: decodebin uses {}", factory.name());
                }
            });
        }
        // decodebin's pad appears once it knows the stream.
        let convert_weak = convert.downgrade();
        decode.connect_pad_added(move |_, pad| {
            let Some(convert) = convert_weak.upgrade() else { return };
            let Some(sink_pad) = convert.static_pad("sink") else { return };
            if !sink_pad.is_linked()
                && let Err(e) = pad.link(&sink_pad)
            {
                phonestra_core::warn!("video: could not link the decoder: {e:?}");
            }
        });
        pipeline.set_state(gst::State::Playing).map_err(|e| format!("the video pipeline did not start: {e}"))?;
        Ok((Video { pipeline, src, state: Mutex::new(State::default()) }, paintable))
    }

    pub fn pipeline(&self) -> &gst::Pipeline {
        &self.pipeline
    }

    /// A new stream configuration (first one, or after a preset switch or a rotation).
    pub fn config(&self, config: &VideoConfig) {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.codec != Some(config.codec) {
            self.src.set_caps(Some(&caps_for(config.codec)));
            state.codec = Some(config.codec);
        }
        state.pending_config = Some(config.raw.clone());
    }

    pub fn frame(&self, frame: &VideoFrame) {
        let (data, pts_us) = {
            let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
            if state.codec.is_none() {
                return; // no config yet: nothing could decode it
            }
            let first = *state.first_pts_us.get_or_insert(frame.pts_us);
            let data = match state.pending_config.take() {
                Some(mut config) => {
                    config.extend_from_slice(&frame.data);
                    config
                }
                None => frame.data.clone(),
            };
            (data, frame.pts_us.saturating_sub(first))
        };
        let mut buffer = gst::Buffer::from_mut_slice(data);
        {
            let buffer = buffer.get_mut().expect("a new buffer is writable");
            buffer.set_pts(gst::ClockTime::from_useconds(pts_us));
            if !frame.key_frame {
                buffer.set_flags(gst::BufferFlags::DELTA_UNIT);
            }
        }
        if let Err(e) = self.src.push_buffer(buffer) {
            phonestra_core::debug!("video: push_buffer: {e:?}");
        }
    }

    /// Between sessions: forget the stream, so the next session's config comes first again.
    pub fn reset(&self) {
        *self.state.lock().unwrap_or_else(|p| p.into_inner()) = State::default();
    }

    pub fn shutdown(&self) {
        let _ = self.src.end_of_stream();
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caps_name_the_codec_as_an_annex_b_byte_stream() {
        gst::init().expect("GStreamer");
        let c = caps_for(VideoCodec::H265);
        let s = c.structure(0).expect("one structure");
        assert_eq!(s.name(), "video/x-h265");
        assert_eq!(s.get::<&str>("stream-format").ok(), Some("byte-stream"));
        assert_eq!(s.get::<&str>("alignment").ok(), Some("au"));
        assert_eq!(caps_for(VideoCodec::H264).structure(0).expect("one").name(), "video/x-h264");
    }
}
