//! Tests against a real phone. Ignored by default; run with
//! `cargo test -p phonestra-core --test device -- --ignored --test-threads=1`
//! with exactly one phone attached and unlocked. `PHONESTRA_TEST_STATE_DIR` overrides the
//! journal folder (default: a temporary folder).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use phonestra_core::adb::Adb;
use phonestra_core::device;
use phonestra_core::preset::Preset;
use phonestra_core::resources::ResourceLocator;
use phonestra_core::session::{EndReason, Session, SessionEvent, SessionListener, SessionOptions};
use phonestra_core::video::{NalFormat, VideoCodec, nal_type};

#[derive(Default)]
struct Recorder(Mutex<Vec<SessionEvent>>);

impl SessionListener for Recorder {
    fn on_event(&self, event: SessionEvent) {
        self.0.lock().unwrap().push(event);
    }
}

/// Every frame must be a sequence of 4-byte big-endian lengths + NAL units covering it exactly.
fn assert_length_prefixed(codec: VideoCodec, data: &[u8]) {
    let mut rest = data;
    assert!(!rest.is_empty());
    while !rest.is_empty() {
        assert!(rest.len() >= 4, "dangling bytes");
        let len = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
        assert!(len > 0 && 4 + len <= rest.len(), "bad NAL length {len} with {} bytes left", rest.len());
        assert!(nal_type(codec, &rest[4..]).is_some());
        rest = &rest[4 + len..];
    }
}

#[test]
#[ignore = "needs a phone"]
fn session_length_prefixed_with_jitter_and_preset_switch() {
    let res = ResourceLocator::default().locate().unwrap();
    let adb = Adb::new(res.adb.clone());
    let devices = device::discover(&adb).unwrap();
    assert_eq!(devices.len(), 1, "attach exactly one phone: {devices:?}");
    let endpoint = devices[0].preferred_endpoint().expect("a ready endpoint").clone();
    let state_dir = std::env::var_os("PHONESTRA_TEST_STATE_DIR")
        .map(Into::into)
        .unwrap_or_else(|| std::env::temp_dir().join(format!("phonestra-device-test-{}", std::process::id())));
    let mirror_before = adb.settings_get(&endpoint.serial, "secure", "mirror_built_in_display").unwrap();

    let recorder = Arc::new(Recorder::default());
    let options = SessionOptions {
        nal_format: NalFormat::LengthPrefixed,
        jitter_buffer_ms: 30,
        state_dir: Some(state_dir.clone()),
        ..SessionOptions::default()
    };
    let session = Session::start(&adb, &res, &endpoint, options, recorder.clone()).unwrap();
    assert_eq!(adb.settings_get(&endpoint.serial, "secure", "mirror_built_in_display").unwrap().as_deref(), Some("0"));
    std::thread::sleep(Duration::from_secs(2));
    session.set_preset(Preset::parse("1280x720/160").unwrap()).unwrap();
    std::thread::sleep(Duration::from_secs(2));
    let report = session.stop().unwrap();
    assert_eq!(session.stop().unwrap(), report, "stop is idempotent");
    drop(session);

    assert!(report.settings_restored, "{report:?}");
    assert_eq!(report.display_removed, Some(true), "{report:?}");
    assert_eq!(adb.settings_get(&endpoint.serial, "secure", "mirror_built_in_display").unwrap(), mirror_before);

    let events = recorder.0.lock().unwrap();
    assert!(matches!(events.first(), Some(SessionEvent::Connected { .. })), "Connected first");
    assert!(matches!(events.last(), Some(SessionEvent::Ended(EndReason::Stopped))), "Ended last");
    assert_eq!(events.iter().filter(|e| matches!(e, SessionEvent::Ended(_))).count(), 1);
    let configs: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::VideoConfig(c) => Some(c),
            _ => None,
        })
        .collect();
    let sizes: Vec<_> = configs.iter().map(|c| (c.width, c.height)).collect();
    assert_eq!(sizes, vec![(1920, 1200), (1280, 720)]);
    for c in &configs {
        let types: Vec<_> = c.parameter_sets.iter().map(|p| nal_type(c.codec, p).unwrap()).collect();
        assert_eq!(types, vec![32, 33, 34], "H.265 VPS, SPS, PPS");
    }
    let mut frames = 0;
    let mut after_config = true;
    for e in events.iter() {
        match e {
            SessionEvent::VideoConfig(_) => after_config = true,
            SessionEvent::VideoFrame(f) => {
                assert_length_prefixed(VideoCodec::H265, &f.data);
                if after_config {
                    assert!(f.key_frame, "the first frame after a config is a key frame");
                    after_config = false;
                }
                frames += 1;
            }
            _ => {}
        }
    }
    assert!(frames > 20, "only {frames} frames");
    let _ = std::fs::remove_dir_all(&state_dir);
}
