//! Swift bindings for phonestra-core, generated with UniFFI (plan, Architecture 3; D-019).
//!
//! This file *is* the Swift API. UniFFI turns it into `phonestra_ffi.swift` + a C header +
//! module map. Names are Rust-style here and come out camel-cased in Swift
//! (`start_session` → `startSession`, `FfiPreset` → `FfiPreset`).
//!
//! Threading contract for the Swift side:
//! - `PhonestraCore.devices()` and `PhonestraCore.start_session()` block (adb round trips);
//!   call them off the main thread.
//! - `SessionListener` methods are called on a core thread, in order. Video callbacks must hand
//!   the data to the decoder and return; no UI work inside them.
//! - Video frames cross the boundary as `Vec<u8>` → `Data` (UniFFI's `bytes` type: one copy).
//!   Phase 1 measures this (D-019); a zero-copy C callback is added only if the numbers say so.

use std::path::PathBuf;
use std::sync::Arc;

use phonestra_core::adb::Adb;
use phonestra_core::device::{self, Device, EndpointState, Transport};
use phonestra_core::log::{self, Level, LogSink};
use phonestra_core::preset::Preset;
use phonestra_core::resources::{ResourceLocator, Resources};
use phonestra_core::session::{self, EndReason, Session, SessionEvent, SessionOptions};
use phonestra_core::video::{NalFormat, VideoCodec, is_parameter_set};

uniffi::setup_scaffolding!();

/// Errors as Swift sees them. `message` is phonestra_core::Error's Display text, ready for an
/// alert. The variant lets the app choose the alert's advice and buttons.
#[derive(Debug, uniffi::Error)]
pub enum FfiError {
    /// adb not found anywhere (offer `brew install --cask android-platform-tools`, D-016).
    AdbNotFound { message: String },
    /// "Allow USB debugging?" is waiting on the phone.
    DeviceUnauthorized { message: String },
    DeviceNotFound { message: String },
    /// Anything else.
    Failed { message: String },
}

impl std::fmt::Display for FfiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FfiError::AdbNotFound { message }
            | FfiError::DeviceUnauthorized { message }
            | FfiError::DeviceNotFound { message }
            | FfiError::Failed { message } => f.write_str(message),
        }
    }
}

impl std::error::Error for FfiError {}

impl From<phonestra_core::Error> for FfiError {
    fn from(e: phonestra_core::Error) -> Self {
        let message = e.to_string();
        match e {
            phonestra_core::Error::AdbNotFound { .. } => FfiError::AdbNotFound { message },
            phonestra_core::Error::DeviceUnauthorized { .. } => FfiError::DeviceUnauthorized { message },
            phonestra_core::Error::DeviceNotFound { .. } => FfiError::DeviceNotFound { message },
            _ => FfiError::Failed { message },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiTransport {
    Usb,
    Wifi,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiEndpoint {
    pub serial: String,
    pub transport: FfiTransport,
    /// "ready", "unauthorized", or adb's own word ("offline", …).
    pub state: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiDevice {
    pub id: String,
    pub model: String,
    pub endpoints: Vec<FfiEndpoint>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct FfiPreset {
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
}

impl From<Preset> for FfiPreset {
    fn from(p: Preset) -> Self {
        FfiPreset { width: p.width, height: p.height, dpi: p.dpi }
    }
}

impl From<FfiPreset> for Preset {
    fn from(p: FfiPreset) -> Self {
        Preset { width: p.width, height: p.height, dpi: p.dpi }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiCodec {
    H264,
    H265,
}

impl From<FfiCodec> for VideoCodec {
    fn from(c: FfiCodec) -> Self {
        match c {
            FfiCodec::H264 => VideoCodec::H264,
            FfiCodec::H265 => VideoCodec::H265,
        }
    }
}

impl From<VideoCodec> for FfiCodec {
    fn from(c: VideoCodec) -> Self {
        match c {
            VideoCodec::H264 => FfiCodec::H264,
            VideoCodec::H265 => FfiCodec::H265,
        }
    }
}

fn ffi_device(d: Device) -> FfiDevice {
    FfiDevice {
        id: d.id,
        model: d.model,
        endpoints: d
            .endpoints
            .into_iter()
            .map(|e| FfiEndpoint {
                state: match &e.state {
                    EndpointState::Ready => "ready".to_string(),
                    EndpointState::Unauthorized => "unauthorized".to_string(),
                    EndpointState::Other(word) => word.clone(),
                },
                serial: e.serial,
                transport: match e.transport {
                    Transport::Usb => FfiTransport::Usb,
                    Transport::Wifi => FfiTransport::Wifi,
                },
            })
            .collect(),
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiSessionOptions {
    pub preset: FfiPreset,
    pub codec: FfiCodec,
    pub bit_rate: u32,
    /// 0 = no cap.
    pub max_fps: u32,
    /// 0 = passthrough.
    pub jitter_buffer_ms: u32,
}

/// Implemented in Swift.
#[uniffi::export(with_foreign)]
pub trait SessionListener: Send + Sync {
    fn on_connected(&self, device_name: String, display_id: u32);
    /// (Re)create the decoder. `parameter_sets`: H.264 [SPS, PPS], H.265 [VPS, SPS, PPS],
    /// without start codes. Frames that follow are length-prefixed (4-byte big-endian).
    fn on_video_config(&self, codec: FfiCodec, width: u32, height: u32, parameter_sets: Vec<Vec<u8>>);
    fn on_video_frame(&self, data: Vec<u8>, pts_us: u64, key_frame: bool);
    /// Last call, exactly once. `reason`: "stopped", "disconnected", or an error text.
    fn on_ended(&self, reason: String);
}

/// Forwards core session events to the Swift listener (frames are length-prefixed already).
struct ListenerAdapter(Arc<dyn SessionListener>);

impl session::SessionListener for ListenerAdapter {
    fn on_event(&self, event: SessionEvent) {
        match event {
            SessionEvent::Connected { device_name, display_id } => self.0.on_connected(device_name, display_id),
            SessionEvent::VideoConfig(c) => {
                // Only the parameter sets: VideoToolbox's format description takes nothing else.
                let sets = c.parameter_sets.into_iter().filter(|p| is_parameter_set(c.codec, p)).collect();
                self.0.on_video_config(c.codec.into(), c.width, c.height, sets)
            }
            SessionEvent::VideoFrame(f) => self.0.on_video_frame(f.data, f.pts_us, f.key_frame),
            SessionEvent::Ended(reason) => self.0.on_ended(match reason {
                EndReason::Stopped => "stopped".to_string(),
                EndReason::Disconnected => "disconnected".to_string(),
                EndReason::Error(text) => text,
            }),
        }
    }
}

/// Implemented in Swift; receives core log lines ("debug", "info", "warn", "error").
#[uniffi::export(with_foreign)]
pub trait LogListener: Send + Sync {
    fn on_log(&self, level: String, message: String);
}

#[uniffi::export]
pub fn core_version() -> String {
    phonestra_core::VERSION.to_string()
}

#[uniffi::export]
pub fn builtin_presets() -> Vec<FfiPreset> {
    Preset::BUILTIN.iter().map(|p| (*p).into()).collect()
}

#[uniffi::export]
pub fn default_preset() -> FfiPreset {
    Preset::DEFAULT.into()
}

#[uniffi::export]
pub fn set_log_listener(listener: Arc<dyn LogListener>) {
    log::set_sink(Box::new(LogAdapter(listener)));
}

struct LogAdapter(Arc<dyn LogListener>);

impl LogSink for LogAdapter {
    fn log(&self, level: Level, message: &str) {
        self.0.on_log(level.as_str().to_string(), message.to_string());
    }
}

/// Entry point: owns the located resources and the state folder.
#[derive(uniffi::Object)]
pub struct PhonestraCore {
    resources: Resources,
    adb: Adb,
    state_dir: PathBuf,
}

#[uniffi::export]
impl PhonestraCore {
    /// `bundle_resources_dir`: `Bundle.main.resourcePath` in the app, `nil` in development.
    /// `state_dir`: `~/Library/Application Support/Phonestra`. Repairs leftover settings
    /// ([`phonestra_core::session::repair_settings`]) for phones connected right now.
    #[uniffi::constructor]
    pub fn new(bundle_resources_dir: Option<String>, state_dir: String) -> Result<Arc<Self>, FfiError> {
        let resources = ResourceLocator::new(bundle_resources_dir.map(PathBuf::from)).locate()?;
        let adb = Adb::new(resources.adb.clone());
        let state_dir = PathBuf::from(state_dir);
        if let Err(e) = std::fs::create_dir_all(&state_dir) {
            phonestra_core::warn!("could not create {}: {e}", state_dir.display());
        }
        match session::repair_settings(&adb, &state_dir) {
            Ok(0) => {}
            Ok(n) => phonestra_core::info!("restored {n} setting(s) left by an earlier session"),
            Err(e) => phonestra_core::warn!("settings repair failed: {e}"),
        }
        Ok(Arc::new(PhonestraCore { resources, adb, state_dir }))
    }

    /// Paths actually used, for the About box and logs: "adb=…; server=…".
    pub fn resources_description(&self) -> String {
        format!("adb={}; server={}", self.resources.adb.display(), self.resources.server.display())
    }

    pub fn devices(&self) -> Result<Vec<FfiDevice>, FfiError> {
        Ok(device::discover(&self.adb)?.into_iter().map(ffi_device).collect())
    }

    /// Start on the device's preferred endpoint (USB first). `device_id` is `FfiDevice.id`.
    /// Frames are delivered length-prefixed (VideoToolbox format).
    pub fn start_session(&self, device_id: String, options: FfiSessionOptions, listener: Arc<dyn SessionListener>) -> Result<Arc<FfiSession>, FfiError> {
        let devices = device::discover(&self.adb)?;
        let device = device::find(&devices, &device_id)
            .ok_or_else(|| phonestra_core::Error::DeviceNotFound { wanted: device_id.clone() })?;
        let endpoint = device.preferred_endpoint().ok_or_else(|| device.not_ready_error())?;
        let defaults = SessionOptions::default();
        let core_options = SessionOptions {
            preset: options.preset.into(),
            codec: options.codec.into(),
            bit_rate: if options.bit_rate == 0 { defaults.bit_rate } else { options.bit_rate },
            max_fps: (options.max_fps > 0).then_some(options.max_fps as f32),
            jitter_buffer_ms: options.jitter_buffer_ms,
            nal_format: NalFormat::LengthPrefixed,
            state_dir: Some(self.state_dir.clone()),
            ..defaults
        };
        let session = Session::start(&self.adb, &self.resources, endpoint, core_options, Arc::new(ListenerAdapter(listener)))?;
        Ok(Arc::new(FfiSession { session }))
    }
}

#[derive(uniffi::Object)]
pub struct FfiSession {
    session: Session,
}

#[uniffi::export]
impl FfiSession {
    pub fn device_name(&self) -> String {
        self.session.device_name().to_string()
    }
    pub fn display_id(&self) -> u32 {
        self.session.display_id()
    }
    /// Live preset switch (D-012); a new `on_video_config` follows.
    pub fn set_preset(&self, preset: FfiPreset) -> Result<(), FfiError> {
        Ok(self.session.set_preset(preset.into())?)
    }
    /// Ask the phone for a fresh key frame after a decode error. A new `on_video_config` and a key
    /// frame follow. Cheap (one byte on the control socket); the app rate-limits it.
    pub fn request_key_frame(&self) -> Result<(), FfiError> {
        Ok(self.session.request_key_frame()?)
    }
    /// Blocks up to ~3 s (server exit, settings restore, display check).
    pub fn stop(&self) {
        // Idempotent: the core caches the report; errors are logged by the core.
        if let Err(e) = self.session.stop() {
            phonestra_core::warn!("stop: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_and_errors_map() {
        assert_eq!(builtin_presets().len(), 4);
        assert_eq!(default_preset(), FfiPreset { width: 1920, height: 1200, dpi: 200 });
        assert_eq!(builtin_presets()[0], default_preset());
        let e: FfiError = phonestra_core::Error::AdbNotFound { searched: vec![] }.into();
        assert!(matches!(e, FfiError::AdbNotFound { ref message } if message.contains("brew install")));
        let e: FfiError = phonestra_core::Error::DeviceUnauthorized { serial: "X".into() }.into();
        assert!(matches!(e, FfiError::DeviceUnauthorized { .. }));
        let e: FfiError = phonestra_core::Error::DeviceNotFound { wanted: "X".into() }.into();
        assert!(matches!(e, FfiError::DeviceNotFound { .. }));
        let e: FfiError = phonestra_core::Error::Timeout("x").into();
        assert!(matches!(e, FfiError::Failed { .. }));
    }

    struct Collect(std::sync::Mutex<Vec<String>>);
    impl SessionListener for Collect {
        fn on_connected(&self, device_name: String, display_id: u32) {
            self.0.lock().unwrap().push(format!("connected {device_name} {display_id}"));
        }
        fn on_video_config(&self, codec: FfiCodec, width: u32, height: u32, parameter_sets: Vec<Vec<u8>>) {
            let types: Vec<u8> = parameter_sets.iter().map(|p| (p[0] >> 1) & 0x3f).collect();
            self.0.lock().unwrap().push(format!("config {codec:?} {width}x{height} {types:?}"));
        }
        fn on_video_frame(&self, data: Vec<u8>, pts_us: u64, key_frame: bool) {
            self.0.lock().unwrap().push(format!("frame {} {pts_us} {key_frame}", data.len()));
        }
        fn on_ended(&self, reason: String) {
            self.0.lock().unwrap().push(format!("ended {reason}"));
        }
    }

    #[test]
    fn listener_adapter_maps_events_and_filters_parameter_sets() {
        use phonestra_core::session::SessionListener as _;
        use phonestra_core::video::{VideoConfig, VideoFrame};
        let collect = Arc::new(Collect(Default::default()));
        let adapter = ListenerAdapter(collect.clone());
        adapter.on_event(SessionEvent::Connected { device_name: "SM-S928B".into(), display_id: 6 });
        adapter.on_event(SessionEvent::VideoConfig(VideoConfig {
            codec: VideoCodec::H265,
            width: 1920,
            height: 1200,
            // VPS, SPS, PPS, prefix SEI (type 39): the SEI is dropped.
            parameter_sets: vec![vec![0x40, 1], vec![0x42, 1], vec![0x44, 1], vec![0x4e, 1]],
            raw: vec![],
        }));
        adapter.on_event(SessionEvent::VideoFrame(VideoFrame { data: vec![0, 0, 0, 1, 0x26], pts_us: 7, key_frame: true, received_us: 0 }));
        adapter.on_event(SessionEvent::Ended(EndReason::Disconnected));
        assert_eq!(
            *collect.0.lock().unwrap(),
            vec!["connected SM-S928B 6", "config H265 1920x1200 [32, 33, 34]", "frame 5 7 true", "ended disconnected"]
        );
    }
}
