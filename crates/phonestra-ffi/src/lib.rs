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
use phonestra_core::input::{self, KeyEvent, KeyboardConfig, KeyboardShape, ModifierMap, Modifiers, MouseButton, PhoneLayout, PhoneModifier, Platform};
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
    /// Phase 2 (D-020): create "Phonestra Keyboard" with this configuration.
    pub keyboard: FfiKeyboardConfig,
    /// Server clipboard autosync, both directions (PROTOCOL.md §6.3).
    pub clipboard_sync: bool,
    /// Phase 3 (D-021): images both ways (companion APK + helper, set up in the background about
    /// a second after `start_session` returns). The helper also sets the phone-side layout of
    /// "Phonestra Keyboard" to `keyboard.phone_layout`.
    pub image_clipboard: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiPhoneLayout {
    EnglishUk,
    EnglishUs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiKeyboardShape {
    Ansi,
    Iso,
    Jis,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiPhoneModifier {
    Ctrl,
    Alt,
    Meta,
    None,
}

/// macOS defaults: command → Ctrl, control → Ctrl, option → Alt (D-020).
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct FfiKeyboardConfig {
    pub shape: FfiKeyboardShape,
    pub phone_layout: FfiPhoneLayout,
    pub command: FfiPhoneModifier,
    pub control: FfiPhoneModifier,
    pub option: FfiPhoneModifier,
}

/// One macOS key event: `code` = NSEvent.keyCode, `text` = NSEvent.characters ("" for key-ups,
/// non-printing keys and flagsChanged). Modifier keys arrive as their own events
/// (flagsChanged → down/up of the modifier's key code).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiKeyEvent {
    pub code: u16,
    pub down: bool,
    pub repeat: bool,
    pub text: String,
    pub shift: bool,
    pub control: bool,
    pub option: bool,
    pub command: bool,
    pub caps_lock: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiMouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

impl From<FfiPhoneModifier> for PhoneModifier {
    fn from(m: FfiPhoneModifier) -> Self {
        match m {
            FfiPhoneModifier::Ctrl => PhoneModifier::Ctrl,
            FfiPhoneModifier::Alt => PhoneModifier::Alt,
            FfiPhoneModifier::Meta => PhoneModifier::Meta,
            FfiPhoneModifier::None => PhoneModifier::None,
        }
    }
}

impl From<FfiKeyboardConfig> for KeyboardConfig {
    /// Always [`Platform::MacOs`]: the Swift app passes `NSEvent.keyCode`s.
    fn from(c: FfiKeyboardConfig) -> Self {
        KeyboardConfig {
            platform: Platform::MacOs,
            shape: match c.shape {
                FfiKeyboardShape::Ansi => KeyboardShape::Ansi,
                FfiKeyboardShape::Iso => KeyboardShape::Iso,
                FfiKeyboardShape::Jis => KeyboardShape::Jis,
            },
            phone_layout: match c.phone_layout {
                FfiPhoneLayout::EnglishUk => PhoneLayout::EnglishUk,
                FfiPhoneLayout::EnglishUs => PhoneLayout::EnglishUs,
            },
            modifiers: ModifierMap { command: c.command.into(), control: c.control.into(), option: c.option.into() },
        }
    }
}

impl From<FfiKeyEvent> for KeyEvent {
    fn from(e: FfiKeyEvent) -> Self {
        KeyEvent {
            code: e.code,
            down: e.down,
            repeat: e.repeat,
            text: e.text,
            modifiers: Modifiers { shift: e.shift, control: e.control, option: e.option, command: e.command, caps_lock: e.caps_lock },
        }
    }
}

impl From<FfiMouseButton> for MouseButton {
    fn from(b: FfiMouseButton) -> Self {
        match b {
            FfiMouseButton::Left => MouseButton::Left,
            FfiMouseButton::Right => MouseButton::Right,
            FfiMouseButton::Middle => MouseButton::Middle,
            FfiMouseButton::Back => MouseButton::Back,
            FfiMouseButton::Forward => MouseButton::Forward,
        }
    }
}

/// The macOS defaults (D-020): ANSI, English (UK) on the phone, ⌘ → Ctrl, ⌃ → Ctrl, ⌥ → Alt.
/// The app overrides `shape` from `KBGetLayoutType`.
#[uniffi::export]
pub fn default_keyboard_config() -> FfiKeyboardConfig {
    let d = ModifierMap::default_for(Platform::MacOs);
    let m = |m: PhoneModifier| match m {
        PhoneModifier::Ctrl => FfiPhoneModifier::Ctrl,
        PhoneModifier::Alt => FfiPhoneModifier::Alt,
        PhoneModifier::Meta => FfiPhoneModifier::Meta,
        PhoneModifier::None => FfiPhoneModifier::None,
    };
    FfiKeyboardConfig { shape: FfiKeyboardShape::Ansi, phone_layout: FfiPhoneLayout::EnglishUk, command: m(d.command), control: m(d.control), option: m(d.option) }
}

/// The largest clipboard image that crosses either way (20 MB, D-021). Larger Mac images are
/// refused by `FfiSession.set_clipboard_image`; larger phone images are not sent.
#[uniffi::export]
pub fn max_clipboard_image_bytes() -> u64 {
    session::MAX_CLIPBOARD_IMAGE_BYTES as u64
}

/// The name of the UHID keyboard as the phone lists it ("Phonestra Keyboard"), for the app's
/// "choose English (UK) for …" hint.
#[uniffi::export]
pub fn keyboard_name() -> String {
    input::KEYBOARD_NAME.to_string()
}

/// Implemented in Swift.
#[uniffi::export(with_foreign)]
pub trait SessionListener: Send + Sync {
    fn on_connected(&self, device_name: String, display_id: u32);
    /// (Re)create the decoder. `parameter_sets`: H.264 [SPS, PPS], H.265 [VPS, SPS, PPS],
    /// without start codes. Frames that follow are length-prefixed (4-byte big-endian).
    fn on_video_config(&self, codec: FfiCodec, width: u32, height: u32, parameter_sets: Vec<Vec<u8>>);
    fn on_video_frame(&self, data: Vec<u8>, pts_us: u64, key_frame: bool);
    /// The phone's clipboard text changed (put it on NSPasteboard; don't echo it back).
    fn on_clipboard(&self, text: String);
    /// The phone's clipboard now holds an image (`mime` e.g. "image/jpeg"). Put it on
    /// NSPasteboard (stripping location metadata per the setting); don't echo it back.
    fn on_clipboard_image(&self, mime: String, data: Vec<u8>);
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
            SessionEvent::Clipboard(text) => self.0.on_clipboard(text),
            SessionEvent::ClipboardImage { mime, data } => self.0.on_clipboard_image(mime, data),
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

    /// Paths actually used, for the About box and logs: "adb=…; server=…; helper=…; apk=…"
    /// (helper and apk are "none" when missing: no image clipboard).
    pub fn resources_description(&self) -> String {
        let opt = |p: &Option<PathBuf>| p.as_ref().map_or("none".to_string(), |p| p.display().to_string());
        format!(
            "adb={}; server={}; helper={}; apk={}",
            self.resources.adb.display(),
            self.resources.server.display(),
            opt(&self.resources.helper),
            opt(&self.resources.apk)
        )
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
            keyboard: Some(options.keyboard.into()),
            clipboard_sync: options.clipboard_sync,
            image_clipboard: options.image_clipboard,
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
    // ---- Phase 2 input (D-020). Positions normalised to the video picture (0..1). Cheap; any
    // thread; the app calls them from the main thread as events arrive. Mouse calls before the
    // first `on_video_config` are ignored.

    /// One key event. Doesn't block: a `set_clipboard` written before it is applied first,
    /// because the server handles control messages in order (D-020).
    pub fn key(&self, event: FfiKeyEvent) -> Result<(), FfiError> {
        Ok(self.session.key(&event.into())?)
    }
    /// Release every held key and mouse button (window lost focus).
    pub fn release_input(&self) -> Result<(), FfiError> {
        Ok(self.session.release_input()?)
    }
    pub fn mouse_move(&self, x: f32, y: f32) -> Result<(), FfiError> {
        Ok(self.session.mouse_move(x, y)?)
    }
    pub fn mouse_button(&self, button: FfiMouseButton, down: bool, x: f32, y: f32) -> Result<(), FfiError> {
        Ok(self.session.mouse_button(button.into(), down, x, y)?)
    }
    /// Notches; positive `dy` scrolls up, positive `dx` scrolls right.
    pub fn scroll(&self, x: f32, y: f32, dx: f32, dy: f32) -> Result<(), FfiError> {
        Ok(self.session.scroll(x, y, dx, dy)?)
    }
    /// The Mac pasteboard now holds an image (and no text): PNG bytes preferred (`mime`
    /// "image/png"; jpeg, gif, webp, bmp, heic, heif, tiff and avif also work). **Blocks** until
    /// the phone has it: the transfer, then up to 2 s for the helper's answer (else an error).
    /// Images travel on another socket than keys, so call it on the same serial queue *before*
    /// forwarding ⌘V. Skipped (Ok) when it is the image the phone just sent (`on_clipboard_image`)
    /// or the one last set. Errors when `image_clipboard` is off, the helper isn't up yet, or the
    /// image is over `max_clipboard_image_bytes()`.
    pub fn set_clipboard_image(&self, mime: String, data: Vec<u8>) -> Result<(), FfiError> {
        Ok(self.session.set_clipboard_image(&mime, &data)?)
    }
    /// The Mac pasteboard's text changed. Skipped when it is the text the phone just sent
    /// (`on_clipboard`) or the text last set. Call it before forwarding ⌘V if the pasteboard
    /// changed since the last poll.
    pub fn set_clipboard(&self, text: String) -> Result<(), FfiError> {
        Ok(self.session.set_clipboard(&text)?)
    }
    /// Phone layout / modifier map / shape changed in the settings.
    pub fn set_keyboard_config(&self, config: FfiKeyboardConfig) -> Result<(), FfiError> {
        Ok(self.session.set_keyboard_config(config.into())?)
    }

    /// Ask the phone for a fresh key frame after a decode error. A new `on_video_config` and a key
    /// frame follow. Cheap (one byte on the control socket); the app rate-limits it.
    pub fn request_key_frame(&self) -> Result<(), FfiError> {
        Ok(self.session.request_key_frame()?)
    }
    /// Blocks up to ~3 s (server exit, settings restore, display check); longer only if the
    /// companion APK is being installed at that moment (first session on a phone, ~5 s).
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
        fn on_clipboard(&self, text: String) {
            self.0.lock().unwrap().push(format!("clipboard {text}"));
        }
        fn on_clipboard_image(&self, mime: String, data: Vec<u8>) {
            self.0.lock().unwrap().push(format!("image {mime} {}", data.len()));
        }
        fn on_ended(&self, reason: String) {
            self.0.lock().unwrap().push(format!("ended {reason}"));
        }
    }

    #[test]
    fn keyboard_config_and_events_map() {
        let c: KeyboardConfig = default_keyboard_config().into();
        assert_eq!(c, KeyboardConfig::default_for(Platform::MacOs));
        let c: KeyboardConfig = FfiKeyboardConfig {
            shape: FfiKeyboardShape::Iso,
            phone_layout: FfiPhoneLayout::EnglishUs,
            command: FfiPhoneModifier::Meta,
            control: FfiPhoneModifier::None,
            option: FfiPhoneModifier::Alt,
        }
        .into();
        assert_eq!(c.shape, KeyboardShape::Iso);
        assert_eq!(c.phone_layout, PhoneLayout::EnglishUs);
        assert_eq!(c.modifiers, ModifierMap { command: PhoneModifier::Meta, control: PhoneModifier::None, option: PhoneModifier::Alt });
        let e: KeyEvent =
            FfiKeyEvent { code: 0x13, down: true, repeat: false, text: "@".into(), shift: true, control: false, option: false, command: false, caps_lock: true }.into();
        assert_eq!(e.code, 0x13);
        assert_eq!(e.text, "@");
        assert_eq!(e.modifiers, Modifiers { shift: true, caps_lock: true, ..Modifiers::default() });
        assert_eq!(MouseButton::from(FfiMouseButton::Forward), MouseButton::Forward);
        assert_eq!(keyboard_name(), "Phonestra Keyboard");
        // The whole path: Mac U.S. ⇧2 through the FFI types to a phone UK report.
        let mut k = input::Keyboard::new(default_keyboard_config().into());
        let shift = FfiKeyEvent { code: 0x38, down: true, repeat: false, text: String::new(), shift: true, control: false, option: false, command: false, caps_lock: false };
        k.handle(&shift.into());
        let two = FfiKeyEvent { code: 0x13, down: true, repeat: false, text: "@".into(), shift: true, control: false, option: false, command: false, caps_lock: false };
        assert_eq!(k.handle(&two.into()), vec![phonestra_core::control::ControlMessage::UhidInput { id: 1, data: vec![0x02, 0, 0x34, 0, 0, 0, 0, 0] }]);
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
        adapter.on_event(SessionEvent::ClipboardImage { mime: "image/png".into(), data: vec![0x89, b'P', b'N', b'G'] });
        adapter.on_event(SessionEvent::Ended(EndReason::Disconnected));
        assert_eq!(
            *collect.0.lock().unwrap(),
            vec!["connected SM-S928B 6", "config H265 1920x1200 [32, 33, 34]", "frame 5 7 true", "image image/png 4", "ended disconnected"]
        );
        assert_eq!(max_clipboard_image_bytes(), 20 * 1024 * 1024);
    }
}
