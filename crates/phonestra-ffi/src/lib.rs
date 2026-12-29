//! Swift bindings for phonestra-core, generated with UniFFI (plan, Architecture 3; D-019).
//!
//! This file *is* the Swift API. UniFFI turns it into `phonestra_ffi.swift` + a C header +
//! module map. Names are Rust-style here and come out camel-cased in Swift
//! (`start_session` → `startSession`, `FfiPreset` → `FfiPreset`).
//!
//! Threading contract for the Swift side:
//! - `PhonestraCore.devices()` and `PhonestraCore.start_session()` block (adb round trips);
//!   call them off the main thread. So do `FfiSession.windows()`, `activate_window()` and
//!   `push_file()` (Phase 4), and the Phase 4b Wi-Fi calls (`wifi_status`, pairing, tcpip,
//!   `FfiSession.restore_windows`, `stop_keeping_windows`).
//! - `DeviceListener.on_devices` (Phase 4, `PhonestraCore.watch_devices`) is called on a core
//!   thread, once at start and after every change.
//! - `SessionListener` methods are called on a core thread, in order. Video callbacks must hand
//!   the data to the decoder and return; no UI work inside them.
//! - Video frames cross the boundary as `Vec<u8>` → `Data` (UniFFI's `bytes` type: one copy).
//!   Phase 1 measures this (D-019); a zero-copy C callback is added only if the numbers say so.

use std::path::PathBuf;
use std::sync::Arc;

use phonestra_core::adb::Adb;
use phonestra_core::device::{self, Device, EndpointState, Transport, TransportPreference};
use phonestra_core::input::{self, KeyEvent, KeyboardConfig, KeyboardShape, ModifierMap, Modifiers, MouseButton, PhoneLayout, PhoneModifier, Platform};
use phonestra_core::log::{self, Level, LogSink};
use phonestra_core::preset::Preset;
use phonestra_core::reach;
use phonestra_core::resources::{self, ResourceLocator, Resources};
use phonestra_core::session::{self, EndReason, ScreenMode, Session, SessionEvent, SessionOptions, StopMode, TransportProfile, WindowInfo};
use phonestra_core::server::TunnelMode;
use phonestra_core::tasks::RestoreReport;
use phonestra_core::wifi::{self, WifiPhone, WifiState};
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

impl From<Transport> for FfiTransport {
    fn from(t: Transport) -> Self {
        match t {
            Transport::Usb => FfiTransport::Usb,
            Transport::Wifi => FfiTransport::Wifi,
        }
    }
}

impl From<FfiTransport> for Transport {
    fn from(t: FfiTransport) -> Self {
        match t {
            FfiTransport::Usb => Transport::Usb,
            FfiTransport::Wifi => Transport::Wifi,
        }
    }
}

/// Phase 4b (D-023): which transport `start_session` uses. `FfiSessionOptions.transport` is
/// optional; `nil` means `auto`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiTransportPreference {
    /// USB if ready, else Wi-Fi.
    Auto,
    Usb,
    /// Wireless debugging (TLS) first, then an `adb tcpip` endpoint.
    Wifi,
}

impl From<FfiTransportPreference> for TransportPreference {
    fn from(p: FfiTransportPreference) -> Self {
        match p {
            FfiTransportPreference::Auto => TransportPreference::Auto,
            FfiTransportPreference::Usb => TransportPreference::Usb,
            FfiTransportPreference::Wifi => TransportPreference::Wifi,
        }
    }
}

/// Phase 4b: per-transport defaults (`transport_profile`), for the app's settings and subtitle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct FfiTransportProfile {
    pub jitter_buffer_ms: u32,
    pub bit_rate: u32,
    /// Presets with more pixels become this one on this transport (`nil`: no cap).
    pub max_preset: Option<FfiPreset>,
}

/// Phase 4b: what a window restore did (`FfiSession.restore_windows` / `last_restore`).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiRestoreReport {
    pub requested: Vec<i32>,
    /// Already back without a command: DeX takes untouched windows back by itself.
    pub restored_by_dex: Vec<i32>,
    /// Moved into the new desk by the core, with their old bounds.
    pub moved: Vec<i32>,
    /// Closed on the phone meanwhile.
    pub gone: Vec<i32>,
    pub failed: Vec<i32>,
    pub desk_ms: u64,
    pub total_ms: u64,
}

impl From<RestoreReport> for FfiRestoreReport {
    fn from(r: RestoreReport) -> Self {
        FfiRestoreReport { requested: r.requested, restored_by_dex: r.restored_by_dex, moved: r.moved, gone: r.gone, failed: r.failed, desk_ms: r.desk_ms, total_ms: r.total_ms }
    }
}

/// Phase 4b: a phone's Wi-Fi situation (`PhonestraCore.wifi_status`), for the app's message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiWifiState {
    /// A Wi-Fi endpoint is ready (`serial`).
    Connected,
    /// adb lists its Wireless debugging endpoint, not ready yet (`serial`).
    Connecting,
    /// Paired and advertising (`host_port`); adb's mDNS connects it within ~2 s.
    Advertised,
    /// Paired with this Mac, but not visible: "On the phone: Settings › Developer options ›
    /// Wireless debugging: On (same Wi-Fi as this Mac)".
    PairedNotReachable,
    /// Never paired with this Mac: offer pairing (`advertised`: its Wireless debugging is visible).
    NotPaired,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiWifiStatus {
    pub state: FfiWifiState,
    pub serial: Option<String>,
    pub host_port: Option<String>,
    /// This Mac has paired with the phone (adb's known hosts).
    pub paired: bool,
    /// The phone advertises Wireless debugging right now (only known for `not_paired`, else
    /// implied by the state).
    pub advertised: bool,
}

/// Phase 4b: a QR pairing offer (`PhonestraCore.qr_pairing_payload`). Show `qr_text` as a QR code
/// (CoreImage `CIQRCodeGenerator`).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiQrPairing {
    pub service_name: String,
    pub password: String,
    pub qr_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiPairResult {
    pub paired_to: String,
    /// `adb-<serial>-<suffix>`: adb connects this phone by itself from now on.
    pub guid: Option<String>,
}

/// D-024: the pinned Android SDK Platform-Tools download (`platform_tools_offer`), for the app's
/// "Download adb from Google" button when no adb is installed.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiPlatformToolsOffer {
    pub version: String,
    pub url: String,
    pub size_bytes: u64,
    /// Google's Android SDK License Agreement (link it next to the button).
    pub terms_url: String,
}

/// D-024: a phone on this network with Wireless debugging on (`PhonestraCore.scan_wifi_phones`).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiWifiPhone {
    /// `ro.serialno`: pass to `connect_wifi_phone`, and as `FfiDevice.id` it matches the watcher.
    pub device_id: String,
    pub host_port: String,
    pub paired: bool,
    pub connected: bool,
    /// adb's `model:` (`SM_S928B`) when adb lists the phone.
    pub model: Option<String>,
    /// Its "Pair device with pairing code" dialog is open: the address for `pair_with_code`.
    pub pairing_host_port: Option<String>,
    /// adb's mDNS heard its announcement this time. A paired phone that is neither announced nor
    /// connected may be on a network that drops mDNS: offer `connect_address` / `find_by_scanning`.
    pub announced: bool,
    /// Where Phonestra last reached it (`ip:port`, or `ip`), D-026.
    pub last_address: Option<String>,
}

impl From<WifiPhone> for FfiWifiPhone {
    fn from(p: WifiPhone) -> Self {
        FfiWifiPhone {
            device_id: p.device_id,
            host_port: p.host_port,
            paired: p.paired,
            connected: p.connected,
            model: p.model,
            pairing_host_port: p.pairing_host_port,
            announced: p.announced,
            last_address: p.last_address,
        }
    }
}

/// D-026: where Phonestra last reached a paired phone over Wi-Fi (`remembered_address`).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiKnownAddress {
    pub device_id: String,
    pub ip: String,
    /// The Wireless debugging port then; 0 when unknown.
    pub port: u16,
    pub model: Option<String>,
    /// Unix seconds.
    pub seen: u64,
}

impl From<reach::KnownAddress> for FfiKnownAddress {
    fn from(a: reach::KnownAddress) -> Self {
        FfiKnownAddress { device_id: a.device_id, ip: a.ip.to_string(), port: a.port, model: a.model, seen: a.seen }
    }
}

/// D-026: a phone connected by address (`connect_address`, `connect_over_cable`, …).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiReached {
    /// `ro.serialno` (= `FfiDevice.id`).
    pub device_id: String,
    /// adb's serial for it (`ip:port`).
    pub serial: String,
    pub model: Option<String>,
}

impl From<reach::Reached> for FfiReached {
    fn from(r: reach::Reached) -> Self {
        FfiReached { device_id: r.device_id, serial: r.serial, model: r.model }
    }
}

/// D-026: how `find_by_scanning` ended (`found` set: connected).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiScanResult {
    pub found: Option<FfiReached>,
    pub cancelled: bool,
}

/// Implemented in Swift: a port scan's progress (D-026). Both are called on the scanning thread,
/// ~10 times a second; return quickly.
#[uniffi::export(with_foreign)]
pub trait ScanListener: Send + Sync {
    fn on_progress(&self, tried: u32, total: u32);
    /// True to stop the scan.
    fn is_cancelled(&self) -> bool;
}

/// D-024: the adb download for this OS; `nil` where none is pinned (Linux until Phase 5).
#[uniffi::export]
pub fn platform_tools_offer() -> Option<FfiPlatformToolsOffer> {
    resources::platform_tools_offer().map(|o| FfiPlatformToolsOffer { version: o.version.into(), url: o.url.into(), size_bytes: o.size, terms_url: o.terms_url.into() })
}

/// D-024: check the zip the app downloaded from `platform_tools_offer().url` and install its adb
/// into `state_dir` (where `PhonestraCore::new` then finds it). Returns adb's path. Blocks ~1 s.
#[uniffi::export]
pub fn install_platform_tools(zip_path: String, state_dir: String) -> Result<String, FfiError> {
    let path = resources::install_platform_tools(&PathBuf::from(zip_path), &PathBuf::from(state_dir))?;
    Ok(path.display().to_string())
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
                transport: e.transport.into(),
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
    /// Phase 4 (D-022): turn the phone's own screen off once the first frame arrives (and back
    /// on when the session ends). `FfiSession.set_screen_off` changes it later. Default false.
    #[uniffi(default = false)]
    pub screen_off: bool,
    /// Phase 4: start the phone helper for app labels and icons (`FfiSession.windows`), even
    /// when `image_clipboard` is off. Default true (the visual app switcher needs it).
    #[uniffi(default = true)]
    pub app_info: bool,
    /// Phase 4b (D-023): `nil` = auto (USB if ready, else Wi-Fi).
    #[uniffi(default = None)]
    pub transport: Option<FfiTransportPreference>,
    /// Phase 4b: the bit rate when the session runs on Wi-Fi (`bit_rate` is for USB). `nil`:
    /// 8 Mbit/s (`transport_profile(.wifi)`).
    #[uniffi(default = None)]
    pub wifi_bit_rate: Option<u32>,
    /// Phase 4b: the jitter buffer on Wi-Fi (`jitter_buffer_ms` is for USB). `nil`: 50 ms.
    #[uniffi(default = None)]
    pub wifi_jitter_buffer_ms: Option<u32>,
    /// Phase 4b: a lost display moves its windows to the phone's own screen instead of closing
    /// them, so a reconnect can bring them back. `stop()` still closes them. Default true.
    #[uniffi(default = true)]
    pub keep_windows_on_loss: bool,
    /// Phase 4b: windows of the previous session to bring back once DeX is up (from
    /// `FfiSession.window_tasks()` after a drop, or `stop_keeping_windows()`). In the background;
    /// see `FfiSession.last_restore()`.
    #[uniffi(default = [])]
    pub restore_tasks: Vec<i32>,
    /// Phase 4d: the phone's sound (Opus 48 kHz stereo) through `on_audio_config` and
    /// `on_audio_packet`; the phone's own speaker is silent meanwhile. Default false.
    #[uniffi(default = false)]
    pub audio: bool,
    /// D-027: the DeX desktop (`nil` or `.desktop`, at `preset`) or the phone's own screen (any
    /// Android phone; `preset`, `app_info` and `restore_tasks` don't apply).
    #[uniffi(default = None)]
    pub screen: Option<FfiScreenMode>,
}

/// D-027: what a session shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiScreenMode {
    /// A DeX desktop on its own display (Samsung).
    Desktop,
    /// The phone's own screen, at its resolution; rotates with the phone.
    Phone,
}

impl From<FfiScreenMode> for ScreenMode {
    fn from(m: FfiScreenMode) -> Self {
        match m {
            FfiScreenMode::Desktop => ScreenMode::Desktop,
            FfiScreenMode::Phone => ScreenMode::Phone,
        }
    }
}

impl From<ScreenMode> for FfiScreenMode {
    fn from(m: ScreenMode) -> Self {
        match m {
            ScreenMode::Desktop => FfiScreenMode::Desktop,
            ScreenMode::Phone => FfiScreenMode::Phone,
        }
    }
}

/// One app window on the session's display (Phase 4 visual app switcher), front first in
/// `FfiSession.windows()`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiWindowInfo {
    pub task_id: i32,
    pub package: String,
    /// `package/class` of the task's activity.
    pub component: String,
    /// The app's name; the package name while unknown (helper not up yet).
    pub label: String,
    /// 96×96 PNG (`app_icon_px()`), transparent around the icon's shape; empty while unknown.
    pub icon_png: Vec<u8>,
}

impl From<WindowInfo> for FfiWindowInfo {
    fn from(w: WindowInfo) -> Self {
        FfiWindowInfo { task_id: w.task_id, package: w.package, component: w.component, label: w.label, icon_png: w.icon_png }
    }
}

impl From<FfiWindowInfo> for WindowInfo {
    fn from(w: FfiWindowInfo) -> Self {
        WindowInfo { task_id: w.task_id, package: w.package, component: w.component, label: w.label, icon_png: w.icon_png }
    }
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

/// Side of the app icons in `FfiWindowInfo.icon_png`, in pixels (96: 48 pt at 2×).
#[uniffi::export]
pub fn app_icon_px() -> u16 {
    session::APP_ICON_PX
}

/// The phone folder `FfiSession.push_file` copies into ("/sdcard/Download", shown as "Download"
/// in My Files), for the app's progress text.
#[uniffi::export]
pub fn phone_push_folder() -> String {
    session::PUSH_DIR.to_string()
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
    /// Phase 4d: the audio decoder's setup, before any packet. `codec` is "opus" (also "aac",
    /// "flac", "raw"); `config` the codec's config (Opus: the 19-byte `OpusHead`). 48 kHz stereo.
    /// Audio calls come on their own thread, concurrently with video calls.
    fn on_audio_config(&self, codec: String, sample_rate: u32, channels: u32, config: Vec<u8>);
    /// About 20 ms of sound; `pts_us` is on the same phone clock as video frames. None arrive
    /// while the phone is silent.
    fn on_audio_packet(&self, data: Vec<u8>, pts_us: u64);
    /// No sound this session (the video goes on); `reason` is for the log.
    fn on_audio_unavailable(&self, reason: String);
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
            SessionEvent::AudioConfig(c) => self.0.on_audio_config(c.codec.server_arg().to_string(), c.sample_rate, c.channels, c.config),
            SessionEvent::AudioPacket(p) => self.0.on_audio_packet(p.data, p.pts_us),
            SessionEvent::AudioUnavailable(reason) => self.0.on_audio_unavailable(reason),
            SessionEvent::Ended(reason) => self.0.on_ended(match reason {
                EndReason::Stopped => "stopped".to_string(),
                EndReason::Disconnected => "disconnected".to_string(),
                EndReason::Error(text) => text,
            }),
        }
    }
}

/// Implemented in Swift (Phase 4, plug-in detection): the full phone list, once when the watcher
/// starts and again after every change (plugged, unplugged, authorised, adb restarted: an empty
/// list while adb is down). On a core thread; return quickly.
#[uniffi::export(with_foreign)]
pub trait DeviceListener: Send + Sync {
    fn on_devices(&self, devices: Vec<FfiDevice>);
}

struct DeviceListenerAdapter(Arc<dyn DeviceListener>);

impl phonestra_core::watcher::DeviceListener for DeviceListenerAdapter {
    fn on_devices(&self, devices: Vec<Device>) {
        self.0.on_devices(devices.into_iter().map(ffi_device).collect());
    }
}

/// A running device watcher (`PhonestraCore.watch_devices`). `stop()` (or releasing the last
/// reference) ends it.
#[derive(uniffi::Object)]
pub struct FfiDeviceWatcher {
    watcher: phonestra_core::watcher::DeviceWatcher,
}

#[uniffi::export]
impl FfiDeviceWatcher {
    /// Stop watching (kills `adb track-devices`). No `on_devices` call starts after this
    /// returns. Idempotent; quick (≤ the current callback).
    pub fn stop(&self) {
        self.watcher.stop();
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
        let resources = ResourceLocator::new(bundle_resources_dir.map(PathBuf::from)).with_state_dir(Some(PathBuf::from(&state_dir))).locate()?;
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

    /// Phase 4 (D-022): watch for phones with one long-lived `adb track-devices` (no polling).
    /// Returns at once; `listener` gets the list from a core thread within ~0.1 s (≈1 s if the
    /// adb server has to start), then after every change. If adb's server dies, the listener gets
    /// an empty list and the watcher restarts it (backoff 0.5–8 s).
    pub fn watch_devices(&self, listener: Arc<dyn DeviceListener>) -> Result<Arc<FfiDeviceWatcher>, FfiError> {
        let watcher = phonestra_core::watcher::DeviceWatcher::start(&self.adb, Arc::new(DeviceListenerAdapter(listener)))?;
        Ok(Arc::new(FfiDeviceWatcher { watcher }))
    }

    /// Start on the device's preferred endpoint (USB first). `device_id` is `FfiDevice.id`.
    /// Frames are delivered length-prefixed (VideoToolbox format).
    pub fn start_session(&self, device_id: String, options: FfiSessionOptions, listener: Arc<dyn SessionListener>) -> Result<Arc<FfiSession>, FfiError> {
        let devices = device::discover(&self.adb)?;
        let device = device::find(&devices, &device_id)
            .ok_or_else(|| phonestra_core::Error::DeviceNotFound { wanted: device_id.clone() })?;
        let preference: TransportPreference = options.transport.map_or(TransportPreference::Auto, Into::into);
        let endpoint = device.select_endpoint(preference)?;
        let defaults = SessionOptions::default();
        let core_options = SessionOptions {
            screen: options.screen.map_or(ScreenMode::Desktop, Into::into),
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
            screen_off: options.screen_off,
            app_info: options.app_info,
            transport: preference,
            wifi_bit_rate: options.wifi_bit_rate.filter(|&b| b > 0),
            wifi_jitter_buffer_ms: options.wifi_jitter_buffer_ms,
            keep_windows_on_loss: options.keep_windows_on_loss,
            restore_tasks: options.restore_tasks,
            audio: options.audio,
            ..defaults
        };
        let session = Session::start(&self.adb, &self.resources, endpoint, core_options, Arc::new(ListenerAdapter(listener)))?;
        if endpoint.transport == Transport::Wifi {
            // Where the phone is, for when the network drops its announcements (D-026).
            let (adb, dir, serial, id, model) = (self.adb.clone(), self.state_dir.clone(), endpoint.serial.clone(), device.id.clone(), device.model.clone());
            let _ = std::thread::Builder::new().name("phonestra-remember".into()).spawn(move || {
                reach::remember_wifi_session(&adb, &dir, &serial, &id, Some(&model).filter(|m| !m.is_empty()).map(String::as_str));
            });
        }
        Ok(Arc::new(FfiSession { session }))
    }

    // ---- Phase 4b: Wi-Fi (D-023). All of these block (adb round trips): off the main thread. ----

    /// Is the phone (`FfiDevice.id`, e.g. remembered from an earlier session) reachable over
    /// Wi-Fi, and has this Mac paired with it? For the app's hint when a Wi-Fi connect fails.
    pub fn wifi_status(&self, device_id: String) -> Result<FfiWifiStatus, FfiError> {
        let state = wifi::wifi_status(&self.adb, &device_id)?;
        let prefix = format!("adb-{device_id}-");
        let paired = wifi::known_wifi_guids().iter().any(|g| g.starts_with(&prefix));
        Ok(match state {
            WifiState::Connected { serial } => FfiWifiStatus { state: FfiWifiState::Connected, serial: Some(serial), host_port: None, paired, advertised: true },
            WifiState::Connecting { serial, .. } => FfiWifiStatus { state: FfiWifiState::Connecting, serial: Some(serial), host_port: None, paired, advertised: true },
            WifiState::Advertised { host_port } => FfiWifiStatus { state: FfiWifiState::Advertised, serial: None, host_port: Some(host_port), paired: true, advertised: true },
            WifiState::PairedNotReachable => FfiWifiStatus { state: FfiWifiState::PairedNotReachable, serial: None, host_port: None, paired: true, advertised: false },
            WifiState::NotPaired { advertised } => FfiWifiStatus { state: FfiWifiState::NotPaired, serial: None, host_port: None, paired: false, advertised },
        })
    }

    /// `adb mdns check`: adb's own words ("mdns daemon version [adb discovery …]"), or an error
    /// when its mDNS is off.
    pub fn mdns_check(&self) -> Result<String, FfiError> {
        Ok(wifi::mdns_check(&self.adb)?)
    }

    /// A fresh QR pairing offer (`WIFI:T:ADB;S:phonestra-…;P:…;;`). Cheap.
    pub fn qr_pairing_payload(&self) -> Result<FfiQrPairing, FfiError> {
        let q = wifi::qr_pairing_payload()?;
        Ok(FfiQrPairing { service_name: q.service_name, password: q.password, qr_text: q.qr_text })
    }

    /// The `ip:port` of a pairing service: `name` = the QR offer's `service_name` (the phone
    /// advertises it after scanning); `nil` = the phone's "pair with code" dialog. Poll it every
    /// ~0.5 s while the QR code is shown (one `adb mdns services`, ~20 ms). Never returns an open
    /// `_adb._tcp` service.
    pub fn find_pairing_service(&self, name: Option<String>) -> Result<Option<String>, FfiError> {
        Ok(wifi::find_pairing_service(&self.adb, name.as_deref())?)
    }

    /// `adb pair <host_port> <password>` (retried once on adb's "protocol fault"). Only for a
    /// service from `find_pairing_service`. Blocks up to ~1 min.
    pub fn pair(&self, host_port: String, password: String) -> Result<FfiPairResult, FfiError> {
        let r = wifi::pair(&self.adb, &host_port, &password)?;
        reach::remember_pairing(&self.state_dir, &r.paired_to, r.guid.as_deref());
        Ok(FfiPairResult { paired_to: r.paired_to, guid: r.guid })
    }

    /// The pairing-code flow: `code` = the 6 digits the phone shows.
    pub fn pair_with_code(&self, host_port: String, code: String) -> Result<FfiPairResult, FfiError> {
        let r = wifi::pair_with_code(&self.adb, &host_port, &code)?;
        reach::remember_pairing(&self.state_dir, &r.paired_to, r.guid.as_deref());
        Ok(FfiPairResult { paired_to: r.paired_to, guid: r.guid })
    }

    /// The QR flow in one blocking call: wait up to `timeout_seconds` for the phone to scan the
    /// offer, then pair. (To be able to cancel, poll `find_pairing_service` and call `pair`.)
    pub fn pair_with_qr(&self, service_name: String, password: String, timeout_seconds: u32) -> Result<FfiPairResult, FfiError> {
        let qr = wifi::QrPairing { qr_text: wifi::qr_text(&service_name, &password), service_name, password };
        let r = wifi::pair_with_qr(&self.adb, &qr, std::time::Duration::from_secs(timeout_seconds.into()), &|| false)?;
        reach::remember_pairing(&self.state_dir, &r.paired_to, r.guid.as_deref());
        Ok(FfiPairResult { paired_to: r.paired_to, guid: r.guid })
    }

    /// D-024 scanner: phones on this network with Wireless debugging on (never an open
    /// `_adb._tcp` port). One mDNS listing; poll it every ~2 s while the list is shown.
    pub fn scan_wifi_phones(&self) -> Result<Vec<FfiWifiPhone>, FfiError> {
        Ok(wifi::scan_wifi_phones(&self.adb, Some(&self.state_dir))?.into_iter().map(Into::into).collect())
    }

    /// `adb connect` to a paired phone from `scan_wifi_phones` (refuses unpaired ones). adb's
    /// mDNS usually connects paired phones by itself; this is the button for when it hasn't.
    /// A phone that isn't announced is tried at its remembered address (D-026, no scan).
    pub fn connect_wifi_phone(&self, device_id: String) -> Result<String, FfiError> {
        match wifi::connect_wifi_phone(&self.adb, &device_id) {
            Ok(host_port) => Ok(host_port),
            Err(e) => match reach::reconnect_remembered(&self.adb, &self.state_dir, Some(&device_id)) {
                Ok(Some(r)) => Ok(r.serial),
                _ => Err(e.into()),
            },
        }
    }

    // ---- D-026: Wi-Fi when the network drops mDNS. All block: off the main thread. ----

    /// Where Phonestra last reached the paired phone `device_id` (any phone when `nil`).
    pub fn remembered_address(&self, device_id: Option<String>) -> Option<FfiKnownAddress> {
        reach::remembered(&self.state_dir, device_id.as_deref()).map(Into::into)
    }

    /// `adb connect` to the "IP address & Port" the phone shows, after checking that it is
    /// Wireless debugging (never an unencrypted adb port), and (with `expect_device_id`) that
    /// phone. Blocks up to ~11 s.
    pub fn connect_address(&self, host_port: String, expect_device_id: Option<String>) -> Result<FfiReached, FfiError> {
        Ok(reach::connect_address(&self.adb, &host_port, expect_device_id.as_deref(), Some(&self.state_dir))?.into())
    }

    /// Through the phone's cable (any ready non-Wi-Fi endpoint, else any ready one): connect its
    /// Wireless debugging by address, with the port the phone reports (no scan), unless adb has
    /// it over Wi-Fi already. `nil`: Wireless debugging is off. Blocks ~0.1 s (up to ~11 s while
    /// connecting).
    pub fn connect_over_cable(&self, device_id: String) -> Result<Option<FfiReached>, FfiError> {
        let devices = device::discover(&self.adb)?;
        let device = device::find(&devices, &device_id).ok_or_else(|| phonestra_core::Error::DeviceNotFound { wanted: device_id.clone() })?;
        let endpoint = device.endpoint_for(TransportPreference::Usb).or_else(|| device.preferred_endpoint()).ok_or_else(|| device.not_ready_error())?;
        Ok(reach::connect_over_cable(&self.adb, &endpoint.serial, Some(&self.state_dir))?.map(Into::into))
    }

    /// The paired phone's remembered `ip:port` (every remembered phone when `nil`), if it still
    /// answers there: connected. One short probe each, never a scan. `nil`: none answered.
    pub fn reconnect_remembered(&self, device_id: Option<String>) -> Result<Option<FfiReached>, FfiError> {
        Ok(reach::reconnect_remembered(&self.adb, &self.state_dir, device_id.as_deref())?.map(Into::into))
    }

    /// **A port scan** of the paired phone's remembered address, for its Wireless debugging port,
    /// then connect. Only after the user agreed: managed networks may flag port scans (D-026).
    /// Refuses when the device at that address isn't the phone any more. Blocks up to ~35 s, with
    /// up to 256 sockets open (raise the open-file limit; the core waits rather than skip ports).
    pub fn find_by_scanning(&self, device_id: String, listener: Arc<dyn ScanListener>) -> Result<FfiScanResult, FfiError> {
        let progress = |tried: u32, total: u32| listener.on_progress(tried, total);
        let cancelled = || listener.is_cancelled();
        let outcome = reach::find_by_scanning(&self.adb, &self.state_dir, &device_id, reach::ScanSettings::default(), &progress, &cancelled)?;
        Ok(match outcome {
            reach::ScanOutcome::Found(r) => FfiScanResult { found: Some(r.into()), cancelled: false },
            reach::ScanOutcome::NotFound => FfiScanResult { found: None, cancelled: false },
            reach::ScanOutcome::Cancelled => FfiScanResult { found: None, cancelled: true },
        })
    }

    /// **Unencrypted** "Wi-Fi through USB" (warned fallback): `adb tcpip 5555` through `serial`
    /// (the USB endpoint) and `adb connect`; returns the new endpoint `ip:5555`. Close it with
    /// `disable_tcpip`. Blocks a few seconds.
    pub fn enable_tcpip(&self, serial: String) -> Result<String, FfiError> {
        Ok(wifi::enable_tcpip(&self.adb, &serial)?)
    }

    /// Close the tcpip port (`adb usb`, disconnect, check `service.adb.tcp.port`). True when the
    /// phone confirms it is closed.
    pub fn disable_tcpip(&self, device_id: String) -> Result<bool, FfiError> {
        Ok(wifi::disable_tcpip(&self.adb, &device_id)?.closed() == Some(true))
    }
}

/// Phase 4b: the core's defaults for a transport (D-023): USB 0 ms / 8 Mbit/s / no cap; Wi-Fi
/// 50 ms / 8 Mbit/s / 1920×1200 cap.
#[uniffi::export]
pub fn transport_profile(transport: FfiTransport) -> FfiTransportProfile {
    let p = TransportProfile::for_transport(transport.into());
    FfiTransportProfile { jitter_buffer_ms: p.jitter_buffer_ms, bit_rate: p.bit_rate, max_preset: p.max_preset.map(Into::into) }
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

    // ---- Phase 4b (D-023). Cheap unless noted. ----

    /// The transport this session runs on.
    pub fn transport(&self) -> FfiTransport {
        self.session.transport().into()
    }
    /// The adb serial (USB serial, `adb-…._adb-tls-connect._tcp`, or `ip:5555`).
    pub fn serial(&self) -> String {
        self.session.serial().to_string()
    }
    /// "reverse" or "forward".
    pub fn tunnel(&self) -> String {
        match self.session.tunnel() {
            TunnelMode::Forward => "forward".into(),
            _ => "reverse".into(),
        }
    }
    /// The preset in use (on Wi-Fi a 4K preset becomes 1920×1200). Meaningless for a
    /// phone-screen session (`screen_mode()`).
    pub fn preset(&self) -> FfiPreset {
        self.session.preset().into()
    }
    /// D-027: the DeX desktop or the phone's own screen.
    pub fn screen_mode(&self) -> FfiScreenMode {
        self.session.screen_mode().into()
    }
    /// Bits per second in use.
    pub fn bit_rate(&self) -> u32 {
        self.session.bit_rate()
    }
    pub fn jitter_buffer_ms(&self) -> u32 {
        self.session.jitter_buffer_ms()
    }
    /// The app windows on the display as last seen (task ids, bottom first; refreshed every 3 s
    /// and after clicks). Still answers after `on_ended`: after "disconnected", pass them to the
    /// next session's `FfiSessionOptions.restore_tasks`.
    pub fn window_tasks(&self) -> Vec<i32> {
        self.session.window_tasks().into_iter().map(|t| t.task_id).collect()
    }
    /// Stop without closing the windows (transport switch); returns their task ids for the next
    /// session's `restore_tasks`. Blocks like `stop()`.
    pub fn stop_keeping_windows(&self) -> Vec<i32> {
        match self.session.stop_with(StopMode::KeepWindows) {
            Ok(r) => r.kept_window_tasks,
            Err(e) => {
                phonestra_core::warn!("stop: {e}");
                Vec::new()
            }
        }
    }
    /// Bring an earlier session's windows onto this display now. **Blocks** ~1–3 s.
    pub fn restore_windows(&self, task_ids: Vec<i32>) -> Result<FfiRestoreReport, FfiError> {
        Ok(self.session.restore_windows(&task_ids)?.into())
    }
    /// The background restore asked for with `FfiSessionOptions.restore_tasks`, once finished.
    pub fn last_restore(&self) -> Option<FfiRestoreReport> {
        self.session.last_restore().map(Into::into)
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

    // ---- Phase 4 (D-022) ----

    /// The app windows on the session's display, front first, one per app, with labels and
    /// 96×96 PNG icons (cached for the session). **Blocks**: ~130–160 ms, ~+100 ms the first time
    /// an app is seen (measured over USB). Labels are package names and icons empty until the
    /// phone helper is up (~1 s after the session starts) or if `app_info` is off.
    pub fn windows(&self) -> Result<Vec<FfiWindowInfo>, FfiError> {
        Ok(self.session.windows()?.into_iter().map(FfiWindowInfo::from).collect())
    }
    /// Bring a window from `windows()` to the front. **Blocks** ~130–150 ms (one adb round trip).
    pub fn activate_window(&self, window: FfiWindowInfo) -> Result<(), FfiError> {
        Ok(self.session.activate_window(&window.into())?)
    }
    /// Turn the phone's own screen off (`true`) or back on (`false`) while connected. Cheap.
    pub fn set_screen_off(&self, off: bool) -> Result<(), FfiError> {
        Ok(self.session.set_screen_off(off)?)
    }
    /// Copy a local file (absolute path) to the phone's Download folder and index it for Gallery
    /// and My Files. Returns the name it got there ("photo (2).png" when "photo.png" exists:
    /// nothing is overwritten). **Blocks** for the transfer (~0.25 s for a small file, ~110 MB/s
    /// over USB); folders are refused.
    pub fn push_file(&self, path: String) -> Result<String, FfiError> {
        Ok(self.session.push_file(std::path::Path::new(&path))?)
    }
    /// The app handled the ⌘ now held itself (e.g. ⌘Tab in its own switcher, the Tab never
    /// forwarded): don't send the lone-⌘ Meta tap (app drawer) on its key-up. Cheap, sends nothing.
    pub fn cancel_command_tap(&self) {
        self.session.cancel_command_tap();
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
        fn on_audio_config(&self, codec: String, sample_rate: u32, channels: u32, config: Vec<u8>) {
            self.0.lock().unwrap().push(format!("audio config {codec} {sample_rate} {channels} {}", config.len()));
        }
        fn on_audio_packet(&self, data: Vec<u8>, pts_us: u64) {
            self.0.lock().unwrap().push(format!("audio {} {pts_us}", data.len()));
        }
        fn on_audio_unavailable(&self, reason: String) {
            self.0.lock().unwrap().push(format!("no audio {reason}"));
        }
        fn on_ended(&self, reason: String) {
            self.0.lock().unwrap().push(format!("ended {reason}"));
        }
    }

    #[test]
    fn phase4_types_map() {
        let w = WindowInfo { task_id: 7, package: "com.a".into(), component: "com.a/.Main".into(), label: "A".into(), icon_png: vec![1, 2] };
        let f: FfiWindowInfo = w.clone().into();
        assert_eq!((f.task_id, f.label.as_str(), f.icon_png.len()), (7, "A", 2));
        assert_eq!(WindowInfo::from(f), w);
        assert_eq!(app_icon_px(), 96);
        assert_eq!(phone_push_folder(), "/sdcard/Download");

        struct Lists(std::sync::Mutex<Vec<Vec<FfiDevice>>>);
        impl DeviceListener for Lists {
            fn on_devices(&self, devices: Vec<FfiDevice>) {
                self.0.lock().unwrap().push(devices);
            }
        }
        use phonestra_core::watcher::DeviceListener as _;
        let lists = Arc::new(Lists(Default::default()));
        let adapter = DeviceListenerAdapter(lists.clone());
        adapter.on_devices(vec![Device {
            id: "R5CX00TEST01".into(),
            model: "SM-S928B".into(),
            endpoints: vec![phonestra_core::device::Endpoint { serial: "R5CX00TEST01".into(), transport: Transport::Usb, state: EndpointState::Unauthorized }],
        }]);
        adapter.on_devices(vec![]);
        let got = lists.0.lock().unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0][0].endpoints[0].state, "unauthorized");
        assert_eq!(got[0][0].endpoints[0].transport, FfiTransport::Usb);
        assert!(got[1].is_empty());
    }

    #[test]
    fn phase4b_types_map() {
        let wifi = transport_profile(FfiTransport::Wifi);
        assert_eq!((wifi.jitter_buffer_ms, wifi.bit_rate, wifi.max_preset), (50, 8_000_000, Some(default_preset())));
        let usb = transport_profile(FfiTransport::Usb);
        assert_eq!((usb.jitter_buffer_ms, usb.max_preset), (0, None));
        assert_eq!(TransportPreference::from(FfiTransportPreference::Wifi), TransportPreference::Wifi);
        assert_eq!(TransportPreference::from(FfiTransportPreference::Auto), TransportPreference::Auto);
        assert_eq!(Transport::from(FfiTransport::Usb), Transport::Usb);
        assert_eq!(FfiTransport::from(Transport::Wifi), FfiTransport::Wifi);
        let r: FfiRestoreReport =
            RestoreReport { requested: vec![1, 2, 3], restored_by_dex: vec![1, 2], moved: vec![3], gone: vec![], failed: vec![], desk_ms: 400, total_ms: 900 }.into();
        assert_eq!((r.restored_by_dex, r.moved, r.desk_ms, r.total_ms), (vec![1, 2], vec![3], 400, 900));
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
        adapter.on_event(SessionEvent::AudioConfig(phonestra_core::audio::AudioConfig {
            codec: phonestra_core::audio::AudioCodec::Opus,
            sample_rate: 48_000,
            channels: 2,
            config: b"OpusHead...........".to_vec(),
        }));
        adapter.on_event(SessionEvent::AudioPacket(phonestra_core::audio::AudioPacket { data: vec![0xfc, 1, 2], pts_us: 9, received_us: 0 }));
        adapter.on_event(SessionEvent::AudioUnavailable("capture failed".into()));
        adapter.on_event(SessionEvent::Ended(EndReason::Disconnected));
        assert_eq!(
            *collect.0.lock().unwrap(),
            vec![
                "connected SM-S928B 6",
                "config H265 1920x1200 [32, 33, 34]",
                "frame 5 7 true",
                "image image/png 4",
                "audio config opus 48000 2 19",
                "audio 3 9",
                "no audio capture failed",
                "ended disconnected"
            ]
        );
        assert_eq!(max_clipboard_image_bytes(), 20 * 1024 * 1024);
    }
}
