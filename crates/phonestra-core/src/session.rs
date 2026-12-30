//! A session: one phone showing its desktop on one virtual display, or (D-027,
//! [`ScreenMode::Phone`]) its own screen. This is the API the apps use.
//!
//! Start sequence (PROTOCOL.md §7, FINDINGS §2 and §5):
//! 1. repair settings left over by a crashed earlier session ([`repair_settings`]);
//! 2. wake the phone (`input keyevent KEYCODE_WAKEUP`), if `options.wake`;
//! 3. if `options.desktop_mode`: read `secure mirror_built_in_display`, write it to the journal,
//!    set it to `0` (D-013);
//! 4. launch the server ([`crate::server::launch`]);
//! 5. start the reader threads (video → pacer → listener; control → clipboard, ACKs, LEDs);
//! 6. if `options.keyboard`: UHID_CREATE "Phonestra Keyboard" (D-020);
//! 7. if `options.image_clipboard` or `options.app_info`: on a background thread, so the video
//!    isn't delayed, install or update the companion APK (image clipboard only), start the phone
//!    helper and connect to it (D-021, PROTOCOL.md §8; [`crate::helper`]). Then it sets the
//!    keyboard's layout on the phone. If that fails, the session goes on with the text clipboard
//!    only and without app icons (a warning is logged).
//!
//! Video (Phase 4): with `options.hide_startup_mirror`, the first capture is dropped, because
//! Android mirrors the phone's own screen onto a new display until DeX draws on it (see
//! [`SessionOptions::hide_startup_mirror`]). With `options.screen_off`, the phone's screen goes
//! off once the first frame is delivered (SET_DISPLAY_POWER; scrcpy's CleanUp turns it back on
//! when the server ends).
//!
//! Stop: release held keys and UHID_DESTROY the keyboard, close the sockets (the helper's too),
//! wait up to 1 s for the server process and the helper, kill them if needed (PROTOCOL.md §4),
//! restore the journalled settings, and check that the display is gone.
//!
//! Phase 4b (D-023):
//! - **Transport**: [`Session::start_on_device`] picks the endpoint ([`SessionOptions::transport`]);
//!   [`Session::start`] applies [`TransportProfile`] (Wi-Fi: 50 ms buffer, 8 Mbit/s, 4K capped to
//!   1920×1200, keep-active on). The tunnel stays `Auto` (reverse, then forward) on both: both work
//!   over Wireless debugging; reverse connected faster (median 1.02 s vs 1.18 s, measured).
//! - **Windows survive a lost display**: the server runs with `vd_destroy_content=false`
//!   ([`SessionOptions::keep_windows_on_loss`]). Step 8 starts a tracker that keeps
//!   [`Session::window_tasks`] fresh and restores [`SessionOptions::restore_tasks`] once DeX is
//!   up ([`crate::tasks`]). [`Session::stop`] still closes the windows;
//!   [`Session::stop_keeping_windows`] doesn't.
//! - **Liveness**: the tracker's `adb shell` call is also a probe. A drop that closes the sockets
//!   (`adb disconnect`, adb server killed, cable) ends the session within ~25 ms; a silent one
//!   (Wi-Fi gone, nothing closes) after two failed probes, ~7.5–9 s (measured with the Mac's adb
//!   server frozen). Both end as [`EndReason::Disconnected`]. After such an end, `stop` uses short
//!   time limits and, if the session's endpoint is gone, another endpoint of the same phone (USB)
//!   to restore the settings.
//!
//! D-027, [`ScreenMode::Phone`]: the server mirrors the phone's own screen (display 0) instead of
//! creating a display. Step 3 is skipped (no DeX), the startup gate and window restore don't
//! apply, presets and the window list are refused, and stop never closes windows: they are the
//! phone's own apps.

use std::collections::{HashMap, HashSet};
use std::io::{BufReader, Write};
use std::net::{Shutdown, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, TryLockError};
use std::thread::{self, JoinHandle, ThreadId};
use std::time::{Duration, Instant};

use crate::adb::{Adb, shell_quote};
use crate::control::{ControlMessage, DeviceMessage, SCAN_FILE_PATH_MAX_LENGTH, read_device_message};
use crate::device::{Device, Endpoint, EndpointState, Transport, TransportPreference};
use crate::helper::{AppInfo, Helper, ImageSink, image_fingerprint};
use crate::input::{KEYBOARD_NAME, KEYBOARD_UHID_ID, KeyEvent, Keyboard, KeyboardConfig, Mouse, MouseButton, PhoneLayout};
use crate::jitter::Pacer;
use crate::preset::Preset;
use crate::resources::Resources;
use crate::server::{LogTail, ScreenTarget, ServerParams, TunnelMode};
use crate::stoppable::StoppableReader;
use crate::tasks::{RestoreReport, WindowTask};
use crate::video::{Demuxer, NalFormat, VideoCodec, VideoConfig, VideoEvent, VideoFrame};
use crate::{Error, Result};

/// The setting that gives the patched display real DeX windows (D-013, FINDINGS §2).
const MIRROR_NAMESPACE: &str = "secure";
const MIRROR_KEY: &str = "mirror_built_in_display";
/// uniqueId prefix of scrcpy's virtual display in `dumpsys display` (FINDINGS §2): Android's
/// `virtual:<owner package>,<owner uid>,<name>,…` with the shell as owner and the name "scrcpy"
/// (`S/video/NewDisplayCapture.java:234`).
pub const SCRCPY_DISPLAY_UNIQUE_ID_PREFIX: &str = "virtual:com.android.shell,2000,scrcpy";
/// Journal file in the state folder.
pub const JOURNAL_FILE: &str = "settings-journal.txt";
/// The server gets this long to exit after the sockets close (`WATCHDOG_DELAY`, `C/server.c:1149-1150`).
const SERVER_EXIT_WAIT: Duration = Duration::from_secs(1);
/// How long after the server's end the display may take to disappear (FINDINGS §2: ~1 s).
const DISPLAY_GONE_WAIT: Duration = Duration::from_millis(2500);
/// Time allowed for the codec id after the sockets connect.
const CODEC_ID_TIMEOUT: Duration = Duration::from_secs(5);
/// The largest image [`Session::set_clipboard_image`] sends, and the phone sends (D-021).
pub const MAX_CLIPBOARD_IMAGE_BYTES: usize = crate::helper::MAX_IMAGE_BYTES;
/// Where [`Session::push_file`] puts files: the phone's Download folder, as scrcpy's file pusher
/// (`DEFAULT_PUSH_TARGET`, `C/file_pusher.c:12`).
pub const PUSH_DIR: &str = "/sdcard/Download";
/// The longest name [`Session::push_file`] gives a file: `PUSH_DIR/<name>` must fit SCAN_FILE's
/// 256 bytes (`C/control_msg.h:21`), which is also under ext4's 255-byte name limit.
pub const PUSH_NAME_MAX_BYTES: usize = SCAN_FILE_PATH_MAX_LENGTH - PUSH_DIR.len() - 1;
/// Side of the square app icons [`Session::windows`] returns, in pixels (48 pt at 2×).
pub const APP_ICON_PX: u16 = 96;
/// The startup-mirror gate gives up waiting for DeX's content after this long (and lets the
/// stream through, with a warning).
const STARTUP_GATE_TIMEOUT: Duration = Duration::from_secs(3);
// Startup-mirror gate states (`Inner::gate`).
const GATE_OPEN: u8 = 0;
/// Dropping frames; waiting for our display to have content of its own.
const GATE_WAITING: u8 = 1;
/// RESET_VIDEO sent: dropping frames until the new capture's VideoConfig.
const GATE_RESET_SENT: u8 = 2;
// ---- Phase 4b (D-023): window tracking and liveness -------------------------------------------
/// The tracker refreshes the display's window list this often (one `cmd activity stack list`,
/// ~70 ms over USB, ~80 ms over Wi-Fi, measured). The same call is the liveness probe.
const TRACK_INTERVAL: Duration = Duration::from_secs(3);
/// After a click or a window activation the list is refreshed this soon (windows moved).
const TRACK_POKE_DELAY: Duration = Duration::from_millis(700);
/// One liveness probe may take this long (a working phone answers in 50–130 ms, measured).
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);
/// This many probes in a row failing, with no video in between, end the session as lost. A static
/// desktop sends no frames for up to ~9 s (measured), so silence alone never does.
const PROBES_BEFORE_LOST: u32 = 2;
/// adb commands at stop after the connection was lost (the phone may not answer at all).
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(3);
/// A restore waits this long for DeX's `Desk` on the new display.
const DESK_WAIT: Duration = Duration::from_secs(8);
/// … then this long for DeX to take its old windows back by itself, before moving the rest
/// (it did in early runs, not in later ones; see [`crate::tasks`]). A move of a window DeX has
/// just taken back is harmless (it only comes to the front).
const DEX_READOPT_WAIT: Duration = Duration::from_millis(500);

/// Per-transport defaults (D-023, FINDINGS §8). [`Session::start`] applies the Wi-Fi one to a
/// Wi-Fi endpoint: [`SessionOptions::wifi_bit_rate`] / [`SessionOptions::wifi_jitter_buffer_ms`]
/// override it; a preset larger than `max_preset` is replaced by `max_preset`; `keep_active` is
/// forced on (D-015: the phone isn't kept awake by a cable).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransportProfile {
    pub jitter_buffer_ms: u32,
    pub bit_rate: u32,
    /// Presets with more pixels than this become this one.
    pub max_preset: Option<Preset>,
}

impl TransportProfile {
    /// USB: the session's own values (0 ms buffer: passthrough).
    pub const USB: TransportProfile = TransportProfile { jitter_buffer_ms: 0, bit_rate: 8_000_000, max_preset: None };
    /// Wi-Fi: 30 ms buffer (FINDINGS §8: halves the late frames), HEVC 8 Mbit/s, 4K capped to the
    /// default 1920×1200 (D-023).
    // 50 ms, not 30: FINDINGS §15 (hiccups 0–4 vs 0–12, p99 21–23 vs 19–79 ms, +0–2 ms median latency).
    pub const WIFI: TransportProfile = TransportProfile { jitter_buffer_ms: 50, bit_rate: 8_000_000, max_preset: Some(Preset::DEFAULT) };

    pub fn for_transport(transport: Transport) -> TransportProfile {
        match transport {
            Transport::Usb => TransportProfile::USB,
            Transport::Wifi => TransportProfile::WIFI,
        }
    }

    /// `preset`, or `max_preset` if `preset` has more pixels.
    pub fn cap(&self, preset: Preset) -> Preset {
        match self.max_preset {
            Some(max) if u64::from(preset.width) * u64::from(preset.height) > u64::from(max.width) * u64::from(max.height) => max,
            _ => preset,
        }
    }
}

/// What a session shows (D-027).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScreenMode {
    /// A DeX desktop on a new display at [`SessionOptions::preset`] (D-013; Samsung phones).
    #[default]
    Desktop,
    /// The phone's own screen, as on the phone, at the phone's resolution
    /// ([`SessionOptions::phone_max_size`] caps it). Any Android phone. Rotates with the phone.
    Phone,
}

impl ScreenMode {
    pub fn as_str(self) -> &'static str {
        match self {
            ScreenMode::Desktop => "DeX desktop",
            ScreenMode::Phone => "phone screen",
        }
    }
}

#[derive(Debug, Clone)]
pub struct SessionOptions {
    /// D-027: the DeX desktop (default) or the phone's own screen.
    pub screen: ScreenMode,
    /// The DeX desktop's size and density. Unused for [`ScreenMode::Phone`].
    pub preset: Preset,
    /// [`ScreenMode::Phone`]: the longer side's cap in pixels (server `max_size`); 0 = the phone's
    /// own resolution. Default 0.
    pub phone_max_size: u32,
    /// Default H.265 (hardware encoder on the phone, FINDINGS §3).
    pub codec: VideoCodec,
    /// Bits per second. Default 8 000 000 (scrcpy's default, `S/Options.java:36`).
    pub bit_rate: u32,
    /// `None` = no cap. The stream runs at up to 120 fps while the phone is in use (FINDINGS §2).
    pub max_fps: Option<f32>,
    pub tunnel: TunnelMode,
    /// Connect the forward tunnel here instead of 127.0.0.1 (container use, D-014).
    pub tunnel_host: Option<String>,
    /// 0 = passthrough (USB default). Wi-Fi default 30 (D-015).
    pub jitter_buffer_ms: u32,
    pub nal_format: NalFormat,
    /// Send KEYCODE_WAKEUP before starting (the server doesn't, PROTOCOL.md §2.4). Default true.
    pub wake: bool,
    /// Set `mirror_built_in_display=0` for the session so DeX gets windows (D-013). Default true.
    pub desktop_mode: bool,
    /// Server `keep_active=true`: the phone stays awake while connected (FINDINGS §5). Default true.
    pub keep_active: bool,
    /// Folder for the settings journal (`~/Library/Application Support/Phonestra/` on macOS,
    /// `$XDG_STATE_HOME/phonestra/` on Linux, chosen by the host). `None`: no journal.
    pub state_dir: Option<PathBuf>,
    /// Phase 2 (D-020). `None`: no keyboard is created (view-only, the CLI's default).
    pub keyboard: Option<crate::input::KeyboardConfig>,
    /// Server `clipboard_autosync` (PROTOCOL.md §6.3): the phone's clipboard text arrives as
    /// [`SessionEvent::Clipboard`]. Default false. [`Session::set_clipboard`] works either way.
    pub clipboard_sync: bool,
    /// Phase 3 (D-021): install/update the companion APK, start the helper, sync images both
    /// ways. Needs `Resources::helper` and `Resources::apk`. Default false. The helper also sets
    /// the keyboard's layout on the phone ([`crate::input::PhoneLayout`]).
    pub image_clipboard: bool,
    /// Phase 4 (D-022): turn the phone's own screen off once the first video frame is delivered
    /// (SET_DISPLAY_POWER off; [`Session::set_screen_off`] changes it later). `keep_active` keeps
    /// the phone awake meanwhile (FINDINGS §5). scrcpy's CleanUp turns the screen back on when the
    /// server ends, also when the computer side dies (`S/CleanUp.java:257-266`; measured: back on
    /// within 0.4 s of a `kill -9`). Default false.
    pub screen_off: bool,
    /// Phase 4: start the phone helper for app labels and icons ([`Session::windows`]) even
    /// without `image_clipboard`; it then neither watches the phone's clipboard nor needs the
    /// companion APK. Needs `Resources::helper`. Default false.
    pub app_info: bool,
    /// Phase 4 (privacy): don't deliver the first capture. A new display has no content until DeX
    /// draws on it, and until then Android **mirrors the phone's own screen** onto it (WindowManager
    /// "Content Recording … mirror content from displayId=0"), because PR #7055's display can't
    /// be `OWN_CONTENT_ONLY` (D-013). The first one or two frames showed it (measured). With this
    /// option the session drops frames until `dumpsys display` reports content on our display,
    /// then asks for a fresh capture (RESET_VIDEO, which reuses the display) and delivers from its
    /// VideoConfig. The first picture comes ~0.45–0.75 s later than without (measured: 1.37–1.61 s
    /// after the start instead of 0.85–0.99 s). Only with `desktop_mode` (without it the display
    /// mirrors the phone by design). Default true.
    pub hide_startup_mirror: bool,
    /// Phase 4b (D-023): start the server with `vd_destroy_content=false`
    /// (`S/Options.java:527`, `S/video/NewDisplayCapture.java:218-219`), so when the display goes
    /// away without [`Session::stop`] (Wi-Fi drop, crash, [`Session::stop_keeping_windows`]) its
    /// apps move to the phone's own display instead of being closed, and a later session can move
    /// them back ([`SessionOptions::restore_tasks`]). [`Session::stop`] still closes them first
    /// (FINDINGS §9), so a normal stop leaves nothing behind either way. Default true.
    pub keep_windows_on_loss: bool,
    /// Phase 4b: the transport [`Session::start_on_device`] picks (USB first by default).
    /// [`Session::start`] takes an endpoint and ignores it.
    pub transport: TransportPreference,
    /// Phase 4b: the bit rate on a Wi-Fi endpoint (`bit_rate` is then ignored). `None`: the Wi-Fi
    /// default, [`TransportProfile::WIFI`] (8 Mbit/s).
    pub wifi_bit_rate: Option<u32>,
    /// Phase 4b: the jitter buffer on a Wi-Fi endpoint (`jitter_buffer_ms` is then ignored).
    /// `None`: [`TransportProfile::WIFI`] (50 ms).
    pub wifi_jitter_buffer_ms: Option<u32>,
    /// Phase 4b: app tasks of an earlier session to bring back onto this display once DeX is up
    /// (ids from [`Session::window_tasks`] or [`StopReport::kept_window_tasks`], bottom first).
    /// Runs in the background after `start` returns; [`Session::last_restore`] has the result.
    pub restore_tasks: Vec<i32>,
    /// Phase 4d (PROTOCOL.md §9): the phone's sound, as [`SessionEvent::AudioConfig`] and
    /// [`SessionEvent::AudioPacket`] (Opus, 128 kbit/s, 48 kHz stereo). While it streams, the
    /// phone's own speaker is silent. Default false.
    pub audio: bool,
}

impl SessionOptions {
    /// These options as a session on `transport` uses them ([`TransportProfile`]).
    pub fn for_transport(mut self, transport: Transport) -> SessionOptions {
        if transport == Transport::Wifi {
            let profile = TransportProfile::WIFI;
            self.bit_rate = self.wifi_bit_rate.unwrap_or(profile.bit_rate);
            self.jitter_buffer_ms = self.wifi_jitter_buffer_ms.unwrap_or(profile.jitter_buffer_ms);
            let capped = profile.cap(self.preset);
            if capped != self.preset && self.screen == ScreenMode::Desktop {
                crate::info!("preset {} is too large for Wi-Fi; using {capped}", self.preset);
                self.preset = capped;
            }
            self.keep_active = true;
        }
        self
    }
}

impl Default for SessionOptions {
    fn default() -> Self {
        SessionOptions {
            screen: ScreenMode::Desktop,
            preset: Preset::DEFAULT,
            phone_max_size: 0,
            codec: VideoCodec::H265,
            bit_rate: 8_000_000,
            max_fps: None,
            tunnel: TunnelMode::Auto,
            tunnel_host: None,
            jitter_buffer_ms: 0,
            nal_format: NalFormat::AnnexB,
            wake: true,
            desktop_mode: true,
            keep_active: true,
            state_dir: None,
            keyboard: None,
            clipboard_sync: false,
            image_clipboard: false,
            screen_off: false,
            app_info: false,
            hide_startup_mirror: true,
            keep_windows_on_loss: true,
            transport: TransportPreference::Auto,
            wifi_bit_rate: None,
            wifi_jitter_buffer_ms: None,
            restore_tasks: Vec::new(),
            audio: false,
        }
    }
}

/// One app window on the session's display, for a visual app switcher (Phase 4, D-022): see
/// [`Session::windows`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowInfo {
    /// The window's task id (`am stack list`'s `taskId`, `dumpsys activity`'s `#id`).
    pub task_id: i32,
    pub package: String,
    /// The task's activity, `package/class` (started when the app has no launcher activity).
    pub component: String,
    /// The app's name as the phone shows it; the package name while unknown (no helper).
    pub label: String,
    /// A [`APP_ICON_PX`]-square PNG, transparent around the icon's shape; empty while unknown.
    pub icon_png: Vec<u8>,
}

/// Why a session ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EndReason {
    /// [`Session::stop`] was called.
    Stopped,
    /// The video socket closed: cable pulled, phone rebooted, server killed.
    Disconnected,
    /// A protocol or I/O error; the text is for the log and the UI.
    Error(String),
}

/// Events delivered to the host, in order, from the session's reader thread.
#[derive(Debug, Clone)]
pub enum SessionEvent {
    /// Sockets are up. Always the first event.
    Connected { device_name: String, display_id: u32 },
    /// (Re)initialise the decoder: first, and after every size change (preset switch).
    VideoConfig(VideoConfig),
    VideoFrame(VideoFrame),
    /// The phone's clipboard text changed (server autosync, PROTOCOL.md §6.3). Not sent for the
    /// text last exchanged with the phone: the host's own [`Session::set_clipboard`] coming
    /// back, or a change the phone reports twice. Delivered from the session's
    /// control thread, so it may arrive concurrently with video events; never after `Ended`.
    Clipboard(String),
    /// The phone's clipboard now holds an image (Phase 3, via the helper; PROTOCOL.md §8).
    /// Not sent for images the host itself just set ([`Session::set_clipboard_image`]), nor for
    /// the same image twice in a row. `mime` is e.g. "image/png"; `data` is the file as the phone
    /// has it, at most [`MAX_CLIPBOARD_IMAGE_BYTES`] (location metadata included: stripping it is
    /// the host's call, D-021). Delivered from the helper's thread; never after `Ended`.
    ClipboardImage { mime: String, data: Vec<u8> },
    /// Phase 4d ([`SessionOptions::audio`]): the audio decoder's setup, before any
    /// [`SessionEvent::AudioPacket`]. Delivered from the session's audio thread, so audio events
    /// may arrive concurrently with video events; never after `Ended`.
    AudioConfig(crate::audio::AudioConfig),
    /// About 20 ms of sound. None arrive while the phone is silent (PROTOCOL.md §9.2).
    AudioPacket(crate::audio::AudioPacket),
    /// No sound this session (the phone couldn't capture it, or the audio stream failed); the
    /// video goes on. The text is for the log.
    AudioUnavailable(String),
    /// Always the last event, exactly once.
    Ended(EndReason),
}

pub trait SessionListener: Send + Sync {
    fn on_event(&self, event: SessionEvent);
}

/// What [`Session::stop`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StopReport {
    /// The server process ended by itself within 1 s (otherwise it was killed).
    pub server_exited_cleanly: bool,
    /// No display with uniqueId `virtual:com.android.shell,2000,scrcpy…` is left (checked 2 s after
    /// stop, FINDINGS §2), or `None` if the phone is gone.
    pub display_removed: Option<bool>,
    /// Every journalled setting was put back.
    pub settings_restored: bool,
    /// The phone helper (image clipboard) exited by itself within 1 s of its socket closing
    /// (otherwise it was killed); `None` if it wasn't running.
    pub helper_exited_cleanly: Option<bool>,
    /// Phase 4b: [`Session::stop_keeping_windows`] left these app tasks alive (they move to the
    /// phone's own display; pass them to [`SessionOptions::restore_tasks`]). Bottom first. Empty
    /// after a normal stop, which closes them (FINDINGS §9).
    pub kept_window_tasks: Vec<i32>,
}

/// How [`Session::stop_with`] treats the display's app windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StopMode {
    /// Close them first (`stack remove`, FINDINGS §9): nothing is left on the phone. The default.
    #[default]
    CloseWindows,
    /// Leave them alive: with `keep_windows_on_loss` they move to the phone's own display, and the
    /// next session's [`SessionOptions::restore_tasks`] brings them back (transport switch, D-023).
    KeepWindows,
}

pub struct Session {
    inner: Arc<Inner>,
}

/// A setting this session changed: put `previous` back at stop.
#[derive(Debug, Clone)]
struct Changed {
    namespace: String,
    key: String,
    previous: Option<String>,
}

struct Inner {
    adb: Adb,
    serial: String,
    /// `ro.serialno` (journal key).
    device_id: String,
    device_name: String,
    display_id: u32,
    /// D-029: our display was switched to freeform windowing (Android 16 and older): no DeX Desk
    /// on it, each window is its own root task.
    freeform_display: bool,
    tunnel: TunnelMode,
    state_dir: Option<PathBuf>,
    changed: Vec<Changed>,
    listener: Arc<dyn SessionListener>,
    video: TcpStream,
    control: TcpStream,
    /// Serialises control-message writes (a clone of `control`).
    control_writer: Mutex<TcpStream>,
    process: Mutex<Option<Child>>,
    log_tail: LogTail,
    stopping: AtomicBool,
    /// Set with `stopping` and by [`Inner::declare_lost`]: the sockets' readers
    /// ([`StoppableReader`]) give up. A shutdown alone doesn't wake them on Windows (FINDINGS §20).
    halt: Arc<AtomicBool>,
    /// Phonestra's ⌥Tab app switcher: `Some(n)` while ⌥ is held after n Tab presses. One UI has
    /// no Alt+Tab switcher on this display, and its window overview can't be closed there
    /// (FINDINGS §12), so the session switches windows itself when ⌥ is released.
    switcher: Mutex<Option<isize>>,
    /// DeX's desktop overview (⌃⌥Tab → APP_SWITCH) is showing. One UI never closes it on this
    /// display, so the session does: after the next click, on Esc, or on a second ⌃⌥Tab.
    overview_open: AtomicBool,
    ended: AtomicBool,
    reader: Mutex<Option<JoinHandle<()>>>,
    drain: Mutex<Option<JoinHandle<()>>>,
    thread_ids: OnceLock<[ThreadId; 2]>,
    /// Phase 4d: the audio socket (present with [`SessionOptions::audio`]) and its reader.
    audio: Option<TcpStream>,
    audio_reader: Mutex<Option<JoinHandle<()>>>,
    audio_thread: OnceLock<ThreadId>,
    /// Holds the report once `stop` has run; locked for the whole stop.
    report: Mutex<Option<StopReport>>,
    /// Size of the latest session packet, `width << 32 | height`; 0 until the first one. Set when
    /// the demuxer sees it (before the jitter pacer): that is when the server's size changes.
    video_size: AtomicU64,
    /// Keyboard and mouse state. Also serialises input writes, so reports keep their order.
    input: Mutex<InputState>,
    /// The keyboard's latest LED output report, `0x100 | byte` until the next key applies it (the
    /// control thread never takes `input`: a paste may hold it while waiting for an ACK).
    pending_led: AtomicU16,
    clipboard: ClipboardSync,
    /// Clipboard events are emitted under this lock, so `Ended` never overtakes one.
    event_lock: Mutex<()>,
    // ---- Phase 3: the phone helper (D-021) ----
    /// The server's scid; the helper's socket name derives from it (PROTOCOL.md §8).
    scid: u32,
    tunnel_host: Option<String>,
    image_clipboard: bool,
    /// Set once the helper is connected; taken at stop.
    helper: Mutex<Option<Arc<Helper>>>,
    /// The thread that installs and starts the helper (joined at stop).
    helper_setup: Mutex<Option<JoinHandle<()>>>,
    /// The helper's reader thread, which delivers `ClipboardImage` (a session thread for `stop`).
    helper_thread: OnceLock<ThreadId>,
    /// The phone layout last sent with SET_KEYBOARD_LAYOUT. Its lock also orders those sends.
    layout_sent: Mutex<Option<PhoneLayout>>,
    // ---- Phase 4 (D-022) ----
    /// The phone's screen should be off (SessionOptions::screen_off, Session::set_screen_off).
    screen_off: AtomicBool,
    /// A SET_DISPLAY_POWER off went out (so an "on" is worth sending).
    power_off_sent: AtomicBool,
    /// The first frame was delivered: screen power changes are sent at once from then on.
    first_frame: AtomicBool,
    /// Startup-mirror gate: GATE_OPEN, GATE_WAITING or GATE_RESET_SENT.
    gate: AtomicU8,
    /// D-027: the DeX desktop (our own display) or the phone's own screen (display 0, whose
    /// windows are the phone's own apps: never closed, moved or tracked).
    screen: ScreenMode,
    /// App labels and icons by package, kept for the session (APP_INFO answers).
    apps: Mutex<HashMap<String, AppInfo>>,
    // ---- Phase 4b (D-023) ----
    transport: Transport,
    /// The preset in use (after the transport's cap; updated by `set_preset`).
    preset: Mutex<Preset>,
    bit_rate: u32,
    jitter_buffer_ms: u32,
    /// Started with `vd_destroy_content=false` (SessionOptions::keep_windows_on_loss).
    keep_windows: bool,
    /// The display's app windows as last seen, bottom first. Kept after the session ends.
    window_tasks: Mutex<Vec<WindowTask>>,
    /// The session's clock origin.
    epoch: Instant,
    /// Milliseconds since `epoch`, plus 1, of the latest video event (0: none yet).
    last_video: AtomicU64,
    /// The tracker found the phone unresponsive and closed the sockets (ends as Disconnected).
    lost: AtomicBool,
    /// A requested early refresh of the window list (after a click), for the tracker.
    track_poke: Mutex<Option<Instant>>,
    /// Wakes the tracker for a poke or at stop.
    track_wake: Condvar,
    /// The result of the restore asked for with SessionOptions::restore_tasks.
    restore_report: Mutex<Option<RestoreReport>>,
}

struct InputState {
    keyboard: Option<Keyboard>,
    mouse: Mouse,
}

/// Clipboard bookkeeping (D-020): sequence numbers, the SET_CLIPBOARD awaiting its ACK, echo
/// suppression in both directions.
#[derive(Default)]
struct ClipboardSync {
    state: Mutex<ClipboardState>,
    /// Signalled when the pending SET_CLIPBOARD is acknowledged (or the session ends).
    acked: Condvar,
}

#[derive(Default)]
struct ClipboardState {
    /// Last sequence number used (SET_CLIPBOARD sequences start at 1; 0 asks for no ACK).
    sequence: u64,
    /// The SET_CLIPBOARD waiting for its ACK.
    pending: Option<u64>,
    /// The text last received from or sent to the phone. `set_clipboard` skips it (the host
    /// echoing what the phone sent), and a CLIPBOARD message with it is not forwarded: One UI
    /// echoes our own SET_CLIPBOARD despite the server's guard (`S/control/Controller.java:150-153`)
    /// and reports one change twice (measured, Phase 2).
    last_text: Option<String>,
    /// The same for images (Phase 3): a fingerprint of the image last received from or sent to
    /// the phone. Text and images replace each other on a clipboard, so each clears the other.
    last_image: Option<(usize, u64)>,
}

const LED_PENDING: u16 = 0x100;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Session {
    /// Blocks until connected (typically 1–3 s) or failed. Must not be called on a UI thread.
    ///
    /// On success the listener gets `Connected` first and `Ended` last, exactly once. On failure
    /// it gets nothing, and everything changed so far has been undone.
    pub fn start(adb: &Adb, resources: &Resources, endpoint: &Endpoint, options: SessionOptions, listener: Arc<dyn SessionListener>) -> Result<Session> {
        // Phase 4b: the transport's defaults (Wi-Fi: 50 ms buffer, 8 Mbit/s, 4K capped).
        let options = options.for_transport(endpoint.transport);
        match &endpoint.state {
            EndpointState::Ready => {}
            EndpointState::Unauthorized => return Err(Error::DeviceUnauthorized { serial: endpoint.serial.clone() }),
            EndpointState::Other(state) => return Err(Error::DeviceNotFound { wanted: format!("{} ({state})", endpoint.serial) }),
        }
        options.preset.validate()?;
        let serial = endpoint.serial.clone();
        let device_id = match adb.getprop(&serial, "ro.serialno") {
            Ok(id) if !id.is_empty() => id,
            Ok(_) => serial.clone(),
            Err(e) => return Err(e),
        };

        // 1. Settings left over by a crashed session on this phone.
        if let Some(dir) = &options.state_dir {
            match repair_device(adb, &serial, &device_id, dir) {
                Ok(0) => {}
                Ok(n) => crate::info!("restored {n} setting(s) left by an earlier session on {device_id}"),
                Err(e) => crate::warn!("could not repair settings on {device_id}: {e}"),
            }
        }

        // 2. Wake: the server doesn't for a new display (PROTOCOL.md §2.4, FINDINGS §5).
        if options.wake
            && let Err(e) = adb.shell(&serial, "input keyevent KEYCODE_WAKEUP") {
                crate::warn!("could not wake {device_id}: {e}");
            }

        // 3. Desktop mode: mirror_built_in_display=0, journalled first (D-013, PROTOCOL.md §7).
        let mut changed = Vec::new();
        let desktop = options.screen == ScreenMode::Desktop;
        if options.desktop_mode && desktop {
            let previous = adb.settings_get(&serial, MIRROR_NAMESPACE, MIRROR_KEY)?;
            if previous.as_deref() != Some("0") {
                let entry = JournalEntry {
                    device: device_id.clone(),
                    namespace: MIRROR_NAMESPACE.into(),
                    key: MIRROR_KEY.into(),
                    previous: previous.clone(),
                };
                if let Some(dir) = &options.state_dir {
                    journal_add(dir, &entry)?;
                }
                if let Err(e) = adb.settings_put(&serial, MIRROR_NAMESPACE, MIRROR_KEY, Some("0")) {
                    if let Some(dir) = &options.state_dir {
                        let _ = journal_remove(dir, &entry);
                    }
                    return Err(e);
                }
                crate::debug!("{MIRROR_KEY}: {} -> 0", previous.as_deref().unwrap_or("null"));
                changed.push(Changed { namespace: entry.namespace, key: entry.key, previous });
            }
        }
        let restore_on_error = |e: Error| -> Error {
            restore(adb, &serial, &device_id, options.state_dir.as_deref(), &changed, crate::adb::DEFAULT_TIMEOUT);
            e
        };

        // 4. Server. H.265 falls back to H.264 when the phone has no HEVC encoder (PROTOCOL.md §2.3).
        let mut codec = options.codec;
        // Set by a stop or a lost connection: the readers give up on it (D-028).
        let halt = Arc::new(AtomicBool::new(false));
        let (conn, demuxer) = loop {
            match connect(adb, resources, &serial, &options, codec, &halt) {
                Ok(pair) => break pair,
                Err(Error::ServerExited { log_tail }) if codec == VideoCodec::H265 && no_encoder(&log_tail, "h265") => {
                    crate::warn!("the phone has no usable H.265 encoder; retrying with H.264");
                    codec = VideoCodec::H264;
                }
                Err(e) => return Err(restore_on_error(e)),
            }
        };
        let log_tail = conn.log_tail_handle();
        let crate::server::Connection { scid, video, audio, control, device_name, display_id, process, tunnel, .. } = conn;
        // Step 7's plan: the helper runs for the image clipboard (with the companion APK) and/or
        // for app info (without it).
        // App info feeds the window switcher, which is for DeX windows (D-027).
        let app_info = options.app_info && desktop;
        let helper_plan: Option<(PathBuf, Option<PathBuf>)> = if options.image_clipboard || app_info {
            let apk = match (options.image_clipboard, &resources.apk) {
                (true, Some(apk)) => Some(apk.clone()),
                (true, None) => {
                    crate::warn!("image clipboard unavailable (text only): the companion APK was not found");
                    None
                }
                (false, _) => None,
            };
            match &resources.helper {
                Some(jar) if apk.is_some() || app_info => Some((jar.clone(), apk)),
                Some(_) => None,
                None => {
                    crate::warn!("image clipboard and app icons unavailable: the phone helper jar was not found");
                    None
                }
            }
        } else {
            None
        };
        let image_clipboard = helper_plan.as_ref().is_some_and(|(_, apk)| apk.is_some());
        crate::info!("session on {device_id} ({serial}): {device_name}, {} (display {display_id}), {:?}", options.screen.as_str(), demuxer.codec());
        // 4b. D-029: below Android 17 DeX gives our display no Desk and opens every app full
        //     screen; a freeform display gets DeX's windows. Android 17 is left alone.
        let freeform_display = desktop && make_freeform(adb, &serial, display_id);

        let inner = Arc::new(Inner {
            adb: adb.clone(),
            serial: serial.clone(),
            device_id: device_id.clone(),
            device_name,
            display_id,
            freeform_display,
            tunnel,
            state_dir: options.state_dir.clone(),
            changed: changed.clone(),
            listener,
            control_writer: Mutex::new(control.try_clone()?),
            video,
            control,
            process: Mutex::new(Some(process)),
            log_tail,
            stopping: AtomicBool::new(false),
            halt: halt.clone(),
            switcher: Mutex::new(None),
            overview_open: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            reader: Mutex::new(None),
            drain: Mutex::new(None),
            thread_ids: OnceLock::new(),
            audio,
            audio_reader: Mutex::new(None),
            audio_thread: OnceLock::new(),
            report: Mutex::new(None),
            video_size: AtomicU64::new(0),
            input: Mutex::new(InputState { keyboard: options.keyboard.map(Keyboard::new), mouse: Mouse::new() }),
            pending_led: AtomicU16::new(0),
            clipboard: ClipboardSync::default(),
            event_lock: Mutex::new(()),
            scid,
            tunnel_host: options.tunnel_host.clone(),
            image_clipboard,
            helper: Mutex::new(None),
            helper_setup: Mutex::new(None),
            helper_thread: OnceLock::new(),
            layout_sent: Mutex::new(None),
            screen_off: AtomicBool::new(options.screen_off),
            power_off_sent: AtomicBool::new(false),
            first_frame: AtomicBool::new(false),
            gate: AtomicU8::new(if options.hide_startup_mirror && options.desktop_mode && desktop { GATE_WAITING } else { GATE_OPEN }),
            screen: options.screen,
            apps: Mutex::new(HashMap::new()),
            transport: endpoint.transport,
            preset: Mutex::new(options.preset),
            bit_rate: options.bit_rate,
            jitter_buffer_ms: options.jitter_buffer_ms,
            keep_windows: options.keep_windows_on_loss,
            window_tasks: Mutex::new(Vec::new()),
            epoch: Instant::now(),
            last_video: AtomicU64::new(0),
            lost: AtomicBool::new(false),
            track_poke: Mutex::new(None),
            track_wake: Condvar::new(),
            restore_report: Mutex::new(None),
        });

        // 5. Threads: video -> pacer -> listener; control -> log.
        let spawned = (|| -> Result<()> {
            let control_reader = BufReader::new(stoppable(&inner.control, &inner.halt)?);
            let reader = thread::Builder::new().name("phonestra-video".into()).spawn({
                let inner = inner.clone();
                let jitter = options.jitter_buffer_ms;
                move || video_thread(inner, demuxer, jitter)
            })?;
            let drain = thread::Builder::new().name("phonestra-control".into()).spawn({
                let inner = inner.clone();
                move || control_thread(inner, control_reader)
            })?;
            let _ = inner.thread_ids.set([reader.thread().id(), drain.thread().id()]);
            *lock(&inner.reader) = Some(reader);
            *lock(&inner.drain) = Some(drain);
            if let Some(audio) = &inner.audio {
                let stream = audio.try_clone()?;
                let audio_reader = thread::Builder::new().name("phonestra-audio".into()).spawn({
                    let inner = inner.clone();
                    move || audio_thread(inner, stream)
                })?;
                let _ = inner.audio_thread.set(audio_reader.thread().id());
                *lock(&inner.audio_reader) = Some(audio_reader);
            }
            Ok(())
        })();
        let session = Session { inner };
        if let Err(e) = spawned {
            let _ = session.stop();
            return Err(e);
        }
        // 6. The keyboard (D-020). The server associates it with our display: it waits up to 1 s
        //    for the virtual display (S/control/Controller.java:182-213, UhidManager.java:272-280).
        let create = lock(&session.inner.input).keyboard.as_ref().map(Keyboard::create_message);
        if let Some(create) = create {
            if let Err(e) = session.write_control(&[create]) {
                let _ = session.stop();
                return Err(e);
            }
            crate::info!("keyboard \"{}\" created ({:?} layout expected on the phone)", crate::input::KEYBOARD_NAME, options.keyboard.map(|k| k.phone_layout));
        }
        // 7. The phone helper (D-021), in the background: the video is already flowing.
        if let Some((jar, apk)) = helper_plan {
            let inner = session.inner.clone();
            match thread::Builder::new().name("phonestra-helper-setup".into()).spawn(move || helper_setup(inner, jar, apk)) {
                Ok(handle) => *lock(&session.inner.helper_setup) = Some(handle),
                Err(e) => crate::warn!("image clipboard and app icons unavailable: {e}"),
            }
        }
        // 8. Phase 4b (D-023): the window tracker, which is also the liveness probe, and the
        //    restore of an earlier session's windows (both in the background).
        {
            let inner = session.inner.clone();
            if let Err(e) = thread::Builder::new().name("phonestra-tracker".into()).spawn(move || tracker_thread(inner)) {
                crate::warn!("window tracking and the liveness check are off: {e}");
            }
        }
        if !options.restore_tasks.is_empty() && !desktop {
            crate::info!("{} window(s) of an earlier DeX session stay on the phone (this session shows the phone's screen)", options.restore_tasks.len());
        } else if !options.restore_tasks.is_empty() {
            let inner = session.inner.clone();
            let ids = options.restore_tasks.clone();
            if let Err(e) = thread::Builder::new().name("phonestra-restore".into()).spawn(move || {
                let report = inner.restore_windows(&ids);
                *lock(&inner.restore_report) = Some(report);
            }) {
                crate::warn!("the earlier windows can't be brought back: {e}");
            }
        }
        Ok(session)
    }

    /// [`Session::start`] on `device`'s endpoint for [`SessionOptions::transport`] (USB first by
    /// default; Wi-Fi: Wireless debugging before `adb tcpip`). Errors as
    /// [`Device::select_endpoint`] when that transport has no ready endpoint.
    pub fn start_on_device(adb: &Adb, resources: &Resources, device: &Device, options: SessionOptions, listener: Arc<dyn SessionListener>) -> Result<Session> {
        let endpoint = device.select_endpoint(options.transport)?.clone();
        Session::start(adb, resources, &endpoint, options, listener)
    }

    pub fn device_name(&self) -> &str {
        &self.inner.device_name
    }

    pub fn display_id(&self) -> u32 {
        self.inner.display_id
    }

    /// D-027: the DeX desktop or the phone's own screen.
    pub fn screen_mode(&self) -> ScreenMode {
        self.inner.screen
    }

    /// The tunnel actually used (`Auto` resolves to `Reverse` or `Forward`).
    pub fn tunnel(&self) -> TunnelMode {
        self.inner.tunnel
    }

    /// The adb serial this session runs on.
    pub fn serial(&self) -> &str {
        &self.inner.serial
    }

    /// The server's last output lines (for diagnostics).
    pub fn server_log_tail(&self) -> String {
        self.inner.log_tail.text()
    }

    // ---- Phase 4b (D-023) ----------------------------------------------------------------------

    /// The transport this session runs on.
    pub fn transport(&self) -> Transport {
        self.inner.transport
    }

    /// The preset in use: after the transport's cap ([`TransportProfile`]) and any
    /// [`Session::set_preset`].
    pub fn preset(&self) -> Preset {
        *lock(&self.inner.preset)
    }

    /// The video bit rate in use (bits/s), after the transport's defaults.
    pub fn bit_rate(&self) -> u32 {
        self.inner.bit_rate
    }

    /// The jitter buffer in use (ms), after the transport's defaults.
    pub fn jitter_buffer_ms(&self) -> u32 {
        self.inner.jitter_buffer_ms
    }

    /// The app windows on the display as last seen, **bottom first** (refreshed every 3 s, ~0.7 s
    /// after a click or an activation, and by [`Session::windows`]). Still answers after the
    /// session ended: after a Wi-Fi drop, pass the ids to the next session's
    /// [`SessionOptions::restore_tasks`]. Cheap (no adb).
    pub fn window_tasks(&self) -> Vec<WindowTask> {
        lock(&self.inner.window_tasks).clone()
    }

    /// The restore asked for with [`SessionOptions::restore_tasks`], once it has finished.
    pub fn last_restore(&self) -> Option<RestoreReport> {
        lock(&self.inner.restore_report).clone()
    }

    /// Bring app tasks of an earlier session (`task_ids`, bottom first) onto this display. Waits
    /// for DeX's Desk, gives DeX 0.5 s to take its old windows back by itself (it sometimes does),
    /// then moves the others into the Desk and puts back their last known bounds (see
    /// [`crate::tasks`]). **Blocks**: ~1–2 s (measured over Wi-Fi: Desk found 0.14 s into the
    /// restore, 3 windows moved, done after 2.3 s with the earlier 1.5 s wait).
    pub fn restore_windows(&self, task_ids: &[i32]) -> Result<RestoreReport> {
        self.check_running()?;
        self.check_desktop("bringing windows back")?;
        let report = self.inner.restore_windows(task_ids);
        *lock(&self.inner.restore_report) = Some(report.clone());
        Ok(report)
    }

    /// Switch the running display to `preset` without a restart (D-012):
    /// `wm density DPI -d <id>`, then RESIZE_DISPLAY on the control socket. The server resizes
    /// the flex virtual display, picking up the new density (`S/video/NewDisplayCapture.java:356-373`),
    /// and a new [`SessionEvent::VideoConfig`] follows when the size changed. `wm size` is not
    /// used: it only overrides the logical size, and the stream then shows a cropped, offset
    /// picture (PROTOCOL.md §7). Blocks for one adb command.
    pub fn set_preset(&self, preset: Preset) -> Result<()> {
        preset.validate()?;
        self.check_desktop("presets")?;
        let inner = &self.inner;
        let capped = TransportProfile::for_transport(inner.transport).cap(preset);
        if capped != preset {
            crate::info!("preset {preset} is too large for {}; using {capped}", inner.transport.as_str());
        }
        let preset = capped;
        if inner.stopping.load(Ordering::SeqCst) || inner.ended.load(Ordering::SeqCst) {
            return Err(Error::InvalidArgument("the session has ended".into()));
        }
        let id = inner.display_id;
        inner.adb.shell(&inner.serial, &format!("wm density {} -d {id}", preset.dpi))?;
        let (width, height) = (u16::try_from(preset.width), u16::try_from(preset.height));
        let (Ok(width), Ok(height)) = (width, height) else {
            return Err(Error::InvalidArgument(format!("preset {preset} is too large")));
        };
        self.send_control(ControlMessage::ResizeDisplay { width, height })?;
        *lock(&inner.preset) = preset;
        crate::info!("display {id} switched to {preset}");
        Ok(())
    }

    // ---- Phase 2: input and clipboard (D-020, PROTOCOL.md §6.3) ----------------------------
    //
    // Positions are normalised to the video picture: (0,0) top-left, (1,1) bottom-right. The
    // session scales them by the latest session-packet size. All calls are cheap (one socket
    // write; `key` may wait for a clipboard ACK, see there) and may come from any thread. Mouse
    // calls are ignored (Ok) before the first VideoConfig; keys work from the start.

    /// Change the keyboard configuration (phone layout, modifier map) at runtime. Held keys are
    /// released first. A session started without a keyboard gets one now (UHID_CREATE). A new
    /// phone layout is also set on the phone, if the helper runs (SET_KEYBOARD_LAYOUT, D-021).
    pub fn set_keyboard_config(&self, config: KeyboardConfig) -> Result<()> {
        self.check_running()?;
        let mut input = lock(&self.inner.input);
        let messages = match input.keyboard.as_mut() {
            Some(keyboard) => keyboard.set_config(config),
            None => {
                let keyboard = Keyboard::new(config);
                let create = keyboard.create_message();
                input.keyboard = Some(keyboard);
                vec![create]
            }
        };
        let written = self.write_control(&messages);
        drop(input);
        self.inner.send_keyboard_layout();
        written
    }

    /// One host key event ([`Keyboard::handle`]). Keys don't need the video: they work as soon
    /// as the session is up. Errors if the session has no keyboard ([`SessionOptions::keyboard`]).
    ///
    /// No wait before a paste: the server handles control messages strictly in order, so a
    /// SET_CLIPBOARD written before a Ctrl+V report is applied before the key reaches the app
    /// (scrcpy relies on the same, `C/uhid/keyboard_uhid.c:137-139`; measured on the phone).
    /// D-020's ACK wait only added latency on the caller's thread (up to 420 ms measured).
    pub fn key(&self, event: &KeyEvent) -> Result<()> {
        self.check_running()?;
        let mut input = lock(&self.inner.input);
        let Some(keyboard) = input.keyboard.as_mut() else {
            return Err(Error::InvalidArgument("this session has no keyboard (SessionOptions::keyboard)".into()));
        };
        // Window switching (macOS key codes: kVK_Tab 0x30, kVK_Option 0x3A / kVK_RightOption
        // 0x3D, kVK_Escape 0x35; FINDINGS §12, D-020):
        // - ⌥Tab / ⇧⌥Tab: Phonestra's app switcher. Tab presses while ⌥ is held are counted (⇧
        //   counts backwards), not sent; releasing ⌥ brings that window to the front; Esc cancels.
        // - ⌃⌥Tab: DeX's desktop overview (APP_SWITCH), closed by the session afterwards.
        if keyboard.config().platform == crate::input::Platform::MacOs {
            let m = &event.modifiers;
            let mut switcher = lock(&self.inner.switcher);
            if event.code == 0x30 && m.option && m.control && !m.command {
                drop(switcher);
                if event.down && !event.repeat {
                    if self.inner.overview_open.load(Ordering::SeqCst) {
                        self.close_overview(Duration::ZERO);
                    } else {
                        self.inner.overview_open.store(true, Ordering::SeqCst);
                        let keys: Vec<ControlMessage> = [AKEY_EVENT_ACTION_DOWN, AKEY_EVENT_ACTION_UP]
                            .into_iter()
                            .map(|action| ControlMessage::InjectKeycode { action, keycode: AKEYCODE_APP_SWITCH, repeat: 0, metastate: 0 })
                            .collect();
                        return self.write_control(&keys);
                    }
                }
                return Ok(());
            }
            if event.code == 0x30 && m.option && !m.command && !m.control {
                if event.down && !event.repeat {
                    *switcher = Some(switcher.unwrap_or(0) + if m.shift { -1 } else { 1 });
                }
                return Ok(());
            }
            if event.code == 0x35 && event.down {
                if switcher.take().is_some() {
                    return Ok(());
                }
                drop(switcher);
                self.close_overview(Duration::ZERO);
            } else if !event.down
                && (event.code == 0x3A || event.code == 0x3D)
                && let Some(presses) = switcher.take()
            {
                self.switch_window(presses);
            }
        }
        self.inner.apply_led_report(keyboard);
        let messages = keyboard.handle(event);
        self.write_control(&messages)
    }

    /// Bring the window `presses` places behind the front one to the front (wrapping; negative
    /// = from the back), on a background thread: the "blind" ⌥Tab switcher of the CLI and Linux,
    /// built on [`Session::windows`]' list and [`Session::activate_window`]'s activation (no
    /// labels or icons needed).
    fn switch_window(&self, presses: isize) {
        let inner = self.inner.clone();
        let _ = thread::Builder::new().name("phonestra-switcher".into()).spawn(move || {
            let windows = match inner.list_windows() {
                Ok(w) => w,
                Err(e) => return crate::warn!("switcher: {e}"),
            };
            if windows.len() < 2 {
                return;
            }
            let w = &windows[presses.rem_euclid(windows.len() as isize) as usize];
            match inner.activate(&w.package, &w.component) {
                Ok(()) => crate::debug!("switcher: {} to the front ({presses} press(es), {} windows)", w.package, windows.len()),
                Err(e) => crate::warn!("switcher: {e}"),
            }
        });
    }

    // ---- Phase 4: visual app switcher, screen off, files (D-022) ------------------------------

    /// The app windows on this session's display, **front first**, one per app, with the app's
    /// label and a [`APP_ICON_PX`]-square PNG icon, for a visual app switcher. Blocks (call it
    /// off the UI thread).
    ///
    /// The order comes from the window manager (`dumpsys activity activities`, our display's
    /// section, which is in z-order) and each task's component from `am stack list` (one adb
    /// round trip). DeX desks, the home task and the launcher (its desktop overview included)
    /// are left out. Labels and icons come from the phone helper's APP_INFO (PackageManager as the
    /// shell user) and are kept for the session, so only apps not seen before cost a helper round
    /// trip. Without the helper (not started, see [`SessionOptions::app_info`], or still starting
    /// in the session's first second), labels are the package names and icons are empty; those
    /// aren't kept, so a later call fills them in.
    pub fn windows(&self) -> Result<Vec<WindowInfo>> {
        self.check_running()?;
        self.check_desktop("the window list")?;
        let inner = &self.inner;
        let raw = inner.list_windows()?;
        let missing: Vec<String> = {
            let apps = lock(&inner.apps);
            let mut missing: Vec<String> = raw.iter().map(|w| w.package.clone()).filter(|p| !apps.contains_key(p)).collect();
            missing.dedup();
            missing
        };
        if !missing.is_empty()
            && let Some(helper) = lock(&inner.helper).clone()
        {
            let t = Instant::now();
            match helper.app_info(&missing, APP_ICON_PX, crate::helper::APP_INFO_TIMEOUT) {
                Ok(infos) => {
                    crate::debug!("APP_INFO: {} app(s) in {} ms", infos.len(), t.elapsed().as_millis());
                    let mut apps = lock(&inner.apps);
                    for info in infos {
                        apps.insert(info.package.clone(), info);
                    }
                }
                Err(e) => crate::warn!("no app labels and icons from the phone: {e}"),
            }
        }
        let apps = lock(&inner.apps);
        Ok(raw
            .into_iter()
            .map(|w| {
                let (label, icon_png) = match apps.get(&w.package) {
                    Some(info) if !info.label.is_empty() => (info.label.clone(), info.icon_png.clone()),
                    Some(info) => (w.package.clone(), info.icon_png.clone()),
                    None => (w.package.clone(), Vec::new()),
                };
                WindowInfo { task_id: w.task_id, package: w.package, component: w.component, label, icon_png }
            })
            .collect())
    }

    /// Bring `window` (from [`Session::windows`]) to the front. Blocks for one adb round trip.
    ///
    /// Starting the app's launcher activity brings its existing task to the front ("its current
    /// task has been brought to the front", measured); apps without one get their task's own
    /// activity. `am stack move-task` doesn't reorder DeX windows (measured, FINDINGS §12).
    pub fn activate_window(&self, window: &WindowInfo) -> Result<()> {
        self.check_running()?;
        self.check_desktop("the window list")?;
        let result = self.inner.activate(&window.package, &window.component);
        self.inner.poke_tracker();
        result
    }

    /// Turn the phone's own screen off (`true`) or back on (`false`) while connected
    /// (SET_DISPLAY_POWER, `S/control/Controller.java:857-870`). Before the first frame this only
    /// records the wish ([`SessionOptions::screen_off`]). "On" is sent only after an "off".
    /// Cheap (one control message).
    ///
    /// The server cuts the panel's power below Android's power manager, which still sees the
    /// screen as on: the phone stays awake (`keep_active`) and DeX keeps its frame rate (measured:
    /// 60 fps steady; SurfaceFlinger's `powerMode=OFF`, power manager `Awake`). From the source
    /// (not tried): for a new display the server doesn't re-apply "off" after a power key
    /// (`S/control/Controller.java:863`), so the phone's power button acts as Android's normal
    /// "screen off": the first press puts the phone to sleep (the dark screen stays dark, the
    /// stream stops until it is woken), the next one wakes it with the screen on. The touch screen
    /// presumably stays live while dark (Android still sees the screen as on; not tried).
    pub fn set_screen_off(&self, off: bool) -> Result<()> {
        self.check_running()?;
        self.inner.screen_off.store(off, Ordering::SeqCst);
        if self.inner.first_frame.load(Ordering::SeqCst) {
            self.inner.apply_screen_power()?;
        }
        Ok(())
    }

    /// Copy a local file to the phone's Download folder ([`PUSH_DIR`]) and have the media scanner
    /// index it, so it shows in Gallery and My Files. Returns the name it got on the phone.
    /// **Blocks** for the whole transfer (call it on a background thread). Measured over USB:
    /// ~0.25 s for a small file (three adb round trips), 50 MB in 0.44 s.
    ///
    /// Nothing is overwritten: a name already in the folder (compared without case, as the
    /// phone's storage does) gets " (2)", " (3)", … before its extension. The name is reserved
    /// atomically on the phone first (an exclusive create), so concurrent pushes never collide.
    /// Characters the phone's storage refuses (`" * : < > ? \ |` and control characters) become
    /// `_`, and very long names are shortened so the path fits SCAN_FILE (`C/control_msg.h:21`).
    /// Then `adb push`, then SCAN_FILE (`C/control_msg.c:192-196`): without it the MediaStore row
    /// stays unscanned (no size or dimensions; measured). A failed push removes the reserved name
    /// again. Folders are refused.
    pub fn push_file(&self, local: &Path) -> Result<String> {
        self.check_running()?;
        let inner = &self.inner;
        let meta = std::fs::metadata(local)?;
        if !meta.is_file() {
            return Err(Error::InvalidArgument(format!("{} is not a file (folders can't be sent to the phone)", local.display())));
        }
        let Some(name) = local.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            return Err(Error::InvalidArgument(format!("{} has no file name", local.display())));
        };
        let t = Instant::now();
        let listing = inner.adb.shell(&inner.serial, &format!("mkdir -p {PUSH_DIR} && ls -1A {PUSH_DIR}"))?.stdout;
        let mut taken: HashSet<String> = listing.lines().map(str::to_lowercase).collect();
        let mut reserved = None;
        for _ in 0..8 {
            let candidate = unique_push_name(&name, |c| taken.contains(&c.to_lowercase()));
            let remote = format!("{PUSH_DIR}/{candidate}");
            // `set -C` (noclobber): the redirection fails if the file exists (O_EXCL).
            match inner.adb.shell(&inner.serial, &format!("set -C; : > {}", shell_quote(&remote))) {
                Ok(_) => {
                    reserved = Some((candidate, remote));
                    break;
                }
                Err(e) if e.to_string().contains("File exists") => {
                    crate::debug!("push: a file took that name meanwhile; trying the next one");
                    taken.insert(candidate.to_lowercase());
                }
                Err(e) => return Err(e),
            }
        }
        let Some((remote_name, remote)) = reserved else {
            return Err(Error::InvalidArgument(format!("could not reserve a name in {PUSH_DIR} on the phone")));
        };
        let local_text = local.to_string_lossy();
        if let Err(e) = inner.adb.run(&["-s", &inner.serial, "push", &local_text, &remote], push_timeout(meta.len())) {
            if let Err(rm) = inner.adb.shell(&inner.serial, &format!("rm -f {}", shell_quote(&remote))) {
                crate::warn!("could not remove the unfinished file on the phone: {rm}");
            }
            return Err(e);
        }
        let pushed_ms = t.elapsed().as_millis();
        // The media scanner (ACTION_MEDIA_SCANNER_SCAN_FILE, `S/control/Controller.java:884-892`).
        if let Err(e) = self.send_control(ControlMessage::ScanFile { path: remote.clone() }) {
            crate::warn!("the file is on the phone but could not be indexed for Gallery/My Files: {e}");
        }
        crate::info!("pushed {} bytes to the phone's Download folder in {pushed_ms} ms", meta.len());
        Ok(remote_name)
    }

    /// Forget a pending lone-⌘ tap (see [`Keyboard::cancel_command_tap`]): call it when the host
    /// used the ⌘ now held for something it handles itself, such as ⌘Tab in its own switcher, so
    /// the ⌘ key-up doesn't open the DeX app drawer. Sends nothing; does nothing without a
    /// keyboard.
    pub fn cancel_command_tap(&self) {
        if let Some(k) = lock(&self.inner.input).keyboard.as_mut() {
            k.cancel_command_tap();
        }
    }

    /// Remove the launcher's `RecentsActivity` (the desktop overview) from our display, after
    /// `delay`, on a background thread. `am stack remove` is the only thing that closes it here
    /// (measured: Back, Esc, Home, APP_SWITCH and picking a window don't).
    fn close_overview(&self, delay: Duration) {
        if !self.inner.overview_open.swap(false, Ordering::SeqCst) {
            return;
        }
        let (adb, serial, display) = (self.inner.adb.clone(), self.inner.serial.clone(), self.inner.display_id);
        let _ = thread::Builder::new().name("phonestra-overview".into()).spawn(move || {
            thread::sleep(delay);
            let Ok(list) = adb.shell(&serial, "am stack list") else { return };
            let mut root: Option<String> = None;
            let mut on_display = false;
            for line in list.stdout.lines() {
                if let Some(rest) = line.strip_prefix("RootTask id=") {
                    on_display = line.split_whitespace().any(|w| w == format!("displayId={display}"));
                    root = rest.split_whitespace().next().map(str::to_string);
                } else if on_display
                    && line.contains("com.android.quickstep.RecentsActivity")
                    && let Some(id) = root.take()
                {
                    let _ = adb.shell(&serial, &format!("am stack remove {id}"));
                    crate::debug!("closed the DeX desktop overview (root task {id})");
                    return;
                }
            }
        });
    }

    /// Release every held key and mouse button (window lost focus).
    pub fn release_input(&self) -> Result<()> {
        self.check_running()?;
        let mut input = lock(&self.inner.input);
        let mut messages = input.keyboard.as_mut().map(Keyboard::release_all).unwrap_or_default();
        if let Some(video) = self.inner.video_size() {
            messages.extend(input.mouse.release_all(video));
        }
        self.write_control(&messages)
    }

    pub fn mouse_move(&self, x: f32, y: f32) -> Result<()> {
        self.check_running()?;
        let Some(video) = self.inner.video_size() else { return Ok(()) };
        let mut input = lock(&self.inner.input);
        let message = input.mouse.moved(x, y, video);
        self.write_control(message.as_slice())
    }

    pub fn mouse_button(&self, button: MouseButton, down: bool, x: f32, y: f32) -> Result<()> {
        self.check_running()?;
        let Some(video) = self.inner.video_size() else { return Ok(()) };
        let mut input = lock(&self.inner.input);
        if let Some(keyboard) = input.keyboard.as_mut() {
            keyboard.note_pointer_input();
        }
        let message = input.mouse.button(button, down, x, y, video);
        drop(input);
        self.write_control(&[message])?;
        if !down {
            // A click may have moved, opened or closed a window.
            self.inner.poke_tracker();
            // A click in the desktop overview picks a window (that works); then close the
            // overview, which One UI leaves on top. The delay lets the click land first.
            self.close_overview(Duration::from_millis(300));
        }
        Ok(())
    }

    /// `dx`, `dy` in notches (1.0 = one wheel step; positive `dy` scrolls up, positive `dx` right).
    pub fn scroll(&self, x: f32, y: f32, dx: f32, dy: f32) -> Result<()> {
        self.check_running()?;
        let Some(video) = self.inner.video_size() else { return Ok(()) };
        let mut input = lock(&self.inner.input);
        if let Some(keyboard) = input.keyboard.as_mut() {
            keyboard.note_pointer_input();
        }
        let message = input.mouse.scroll(x, y, dx, dy, video);
        self.write_control(&[message])
    }

    /// The host's clipboard changed: SET_CLIPBOARD with a fresh sequence number. Skipped when
    /// `text` equals what the phone last sent us (echo suppression) or what we last set.
    ///
    /// Measured on One UI 9: the phone takes ~0.4 s to apply it (ACK), during which a ⌘V waits.
    pub fn set_clipboard(&self, text: &str) -> Result<()> {
        self.check_running()?;
        let Some(sequence) = self.inner.clipboard.prepare_set(text) else { return Ok(()) };
        // Never log clipboard contents.
        crate::debug!("SET_CLIPBOARD #{sequence} ({} bytes)", text.len());
        let result = self.write_control(&[ControlMessage::SetClipboard { sequence, paste: false, text: text.to_string() }]);
        if result.is_err() {
            self.inner.clipboard.clear_pending();
        }
        result
    }

    /// The host's clipboard now holds an image (PNG preferred): SET_CLIP_IMAGE to the helper,
    /// which stores it in the companion APK and sets the phone's clip (D-021). Skipped (Ok) when
    /// it equals the image last received from or sent to the phone. Errors if `image_clipboard`
    /// is off, the helper isn't running (yet: it starts ~1 s after the session), the type isn't
    /// `image/…`, or the image is over [`MAX_CLIPBOARD_IMAGE_BYTES`].
    ///
    /// **Blocks** until the phone has the image: the write (a few ms per MB over USB), then up to
    /// 2 s for the helper's RESULT ([`crate::helper::SET_CLIP_IMAGE_TIMEOUT`]), else
    /// [`Error::Timeout`]. Images travel on the helper's socket and the paste key on scrcpy's, so
    /// only this wait guarantees that a ⌘V sent right after it pastes the new image. Call it off
    /// the UI thread, before forwarding the paste key.
    pub fn set_clipboard_image(&self, mime: &str, data: &[u8]) -> Result<()> {
        self.check_running()?;
        let inner = &self.inner;
        if !inner.image_clipboard {
            return Err(Error::InvalidArgument("the image clipboard is off (SessionOptions::image_clipboard)".into()));
        }
        crate::helper::check_image(mime, data)?;
        let Some(helper) = lock(&inner.helper).clone() else {
            return Err(Error::Helper("the phone helper is not running (it starts about a second after the session)".into()));
        };
        let fingerprint = image_fingerprint(data);
        if !inner.clipboard.prepare_image(fingerprint) {
            crate::debug!("clipboard image is the one last exchanged with the phone; not sent");
            return Ok(());
        }
        // Never log clipboard contents.
        let t = Instant::now();
        let result = helper.set_clip_image(mime, data, crate::helper::SET_CLIP_IMAGE_TIMEOUT);
        match &result {
            Ok(()) => crate::debug!("SET_CLIP_IMAGE {mime}, {} bytes: on the phone after {} ms", data.len(), t.elapsed().as_millis()),
            Err(e) => {
                inner.clipboard.forget_image(fingerprint);
                crate::warn!("could not put the {mime} image on the phone's clipboard: {e}");
            }
        }
        result
    }

    /// Ask the server for a fresh key frame (RESET_VIDEO). The capture restarts, so a new
    /// [`SessionEvent::VideoConfig`] and a key frame follow. Use it when the decoder fails.
    pub fn request_key_frame(&self) -> Result<()> {
        self.send_control(ControlMessage::ResetVideo)
    }

    fn send_control(&self, msg: ControlMessage) -> Result<()> {
        self.check_running()?;
        self.inner.write_messages(std::slice::from_ref(&msg))?;
        crate::debug!("control message sent: {msg:?}");
        Ok(())
    }

    fn check_running(&self) -> Result<()> {
        let inner = &self.inner;
        if inner.stopping.load(Ordering::SeqCst) || inner.ended.load(Ordering::SeqCst) {
            return Err(Error::InvalidArgument("the session has ended".into()));
        }
        Ok(())
    }

    /// Input messages: written in one go, not logged (they carry what the user types).
    /// D-027: DeX-only features on a phone-screen session.
    fn check_desktop(&self, what: &str) -> Result<()> {
        match self.inner.screen {
            ScreenMode::Desktop => Ok(()),
            ScreenMode::Phone => Err(Error::InvalidArgument(format!("{what}: only on the DeX desktop, not on the phone's screen"))),
        }
    }

    fn write_control(&self, messages: &[ControlMessage]) -> Result<()> {
        if messages.is_empty() {
            return Ok(());
        }
        self.check_running()?;
        self.inner.write_messages(messages)
    }

    /// Stop and clean up (see the module docs), closing the display's windows first
    /// ([`StopMode::CloseWindows`]). Idempotent; also run on drop.
    pub fn stop(&self) -> Result<StopReport> {
        self.stop_with(StopMode::CloseWindows)
    }

    /// Phase 4b (D-023): stop **without** closing the display's app windows, for a transport
    /// switch or a quick reconnect. With [`SessionOptions::keep_windows_on_loss`] (the default)
    /// they move to the phone's own display; pass the returned ids (bottom first) to the next
    /// session's [`SessionOptions::restore_tasks`]. Without it the server closes them anyway, and
    /// this is a normal [`Session::stop`].
    pub fn stop_keeping_windows(&self) -> Result<Vec<i32>> {
        Ok(self.stop_with(StopMode::KeepWindows)?.kept_window_tasks)
    }

    /// [`Session::stop`] or [`Session::stop_keeping_windows`]. The first call decides; later
    /// calls return its report.
    pub fn stop_with(&self, mode: StopMode) -> Result<StopReport> {
        let inner = &self.inner;
        let me = thread::current().id();
        let on_session_thread = inner.thread_ids.get().is_some_and(|ids| ids.contains(&me)) || inner.helper_thread.get() == Some(&me) || inner.audio_thread.get() == Some(&me);
        // Never block a session thread on a stop running elsewhere: that stop is joining it.
        let mut slot = if on_session_thread {
            match inner.report.try_lock() {
                Ok(g) => g,
                Err(TryLockError::Poisoned(p)) => p.into_inner(),
                Err(TryLockError::WouldBlock) => {
                    return Err(Error::InvalidArgument("Session::stop called from a session callback while stopping".into()));
                }
            }
        } else {
            lock(&inner.report)
        };
        if let Some(report) = slot.as_ref() {
            return Ok(report.clone());
        }
        // The connection ended by itself (cable, Wi-Fi, server): the phone may not answer, so
        // the cleanup's adb commands get short time limits and may use another endpoint.
        let ended_before = inner.ended.load(Ordering::SeqCst) || inner.lost.load(Ordering::SeqCst);
        let mode = if mode == StopMode::KeepWindows && !inner.keep_windows {
            crate::warn!("windows can't be kept: the session was started with keep_windows_on_loss=false; closing them");
            StopMode::CloseWindows
        } else {
            mode
        };
        crate::info!("stopping the session on {}{}", inner.device_id, if mode == StopMode::KeepWindows { ", keeping its windows" } else { "" });
        inner.stopping.store(true, Ordering::SeqCst);
        inner.halt.store(true, Ordering::SeqCst);
        inner.track_wake.notify_all();
        // Release held keys and remove the keyboard while the socket is up. The server would
        // close it anyway when it exits (S/control/Controller.java:286-288).
        if !inner.ended.load(Ordering::SeqCst) {
            let messages = lock(&inner.input).keyboard.as_mut().map(|k| {
                let mut m = k.release_all();
                m.push(k.destroy_message());
                m
            });
            if let Some(messages) = messages
                && let Err(e) = inner.write_messages(&messages)
            {
                crate::debug!("could not remove the keyboard: {e}");
            }
        }
        let mut kept_window_tasks = Vec::new();
        match stop_windows(inner.screen, inner.ended.load(Ordering::SeqCst), mode) {
            // The phone's own screen (D-027): its windows are the phone's apps.
            StopWindows::LeaveAlone => {}
            // Close the display's apps while it still exists. Otherwise a task that existed
            // before the session (Android reuses e.g. the Settings task and moves it onto our
            // display) survives the display's removal inside a DeX "Desk", and the window
            // manager keeps an empty display object until the phone reboots (FINDINGS §9).
            StopWindows::Close => match remove_display_tasks(&inner.adb, &inner.serial, inner.display_id) {
                Ok(0) => {}
                Ok(n) => crate::debug!("removed {n} root task(s) from display {}", inner.display_id),
                Err(e) => crate::warn!("could not close the display's apps before stopping: {e}"),
            },
            // A fresh list: the windows the next session should get back.
            StopWindows::KeepFresh => {
                match inner.adb.shell_timeout(&inner.serial, "cmd activity stack list", CLEANUP_TIMEOUT) {
                    Ok(out) => inner.set_window_tasks(crate::tasks::window_tasks(&out.stdout, inner.display_id)),
                    Err(e) => crate::warn!("could not refresh the window list before stopping (using the last one): {e}"),
                }
                kept_window_tasks = lock(&inner.window_tasks).iter().map(|t| t.task_id).collect();
            }
            // The connection is gone (Wi-Fi drop): nothing closed the windows, so the last list
            // seen is the one to restore.
            StopWindows::KeepLastSeen => kept_window_tasks = lock(&inner.window_tasks).iter().map(|t| t.task_id).collect(),
            // Gone, and nothing to keep: the server's end closes them (vd_destroy_content).
            StopWindows::Nothing => {}
        }
        // The phone helper: let its setup finish (it gives up between steps once `stopping` is
        // set), then close its socket along with the server's; it exits when it closes.
        let setup = lock(&inner.helper_setup).take();
        if let Some(h) = setup.filter(|h| h.thread().id() != me) {
            let _ = h.join();
        }
        let helper = lock(&inner.helper).take();
        if let Some(h) = &helper {
            h.shutdown();
        }
        // Interrupt the sockets (C/server.c:1131-1146).
        let _ = inner.video.shutdown(Shutdown::Both);
        if let Some(audio) = &inner.audio {
            let _ = audio.shutdown(Shutdown::Both);
        }
        let _ = inner.control.shutdown(Shutdown::Both);

        // Give the server 1 s, then kill it (C/server.c:1149-1162).
        let server_exited_cleanly = match lock(&inner.process).as_mut() {
            Some(child) => match crate::process::wait_timeout(child, SERVER_EXIT_WAIT) {
                Ok(Some(status)) => {
                    crate::debug!("server exited: {status}");
                    true
                }
                _ => {
                    crate::warn!("the server did not exit within 1 s; killing it");
                    let _ = child.kill();
                    let _ = child.wait();
                    false
                }
            },
            None => true,
        };
        let server_gone = Instant::now();
        // Usually gone already: it exits as soon as its socket closes.
        let helper_exited_cleanly = helper.map(|h| h.finish());

        for handle in [&inner.reader, &inner.drain, &inner.audio_reader] {
            let handle = lock(handle).take();
            if let Some(h) = handle.filter(|h| h.thread().id() != me) {
                let _ = h.join();
            }
        }
        inner.emit_ended(EndReason::Stopped);

        let timeout = if ended_before { CLEANUP_TIMEOUT } else { crate::adb::DEFAULT_TIMEOUT };
        let mut serial = inner.serial.clone();
        let mut settings_restored = restore(&inner.adb, &serial, &inner.device_id, inner.state_dir.as_deref(), &inner.changed, timeout);
        if !settings_restored && ended_before {
            // E.g. the Wi-Fi endpoint is gone but the phone is still plugged in.
            if let Some(other) = other_endpoint(&inner.adb, &inner.device_id, &inner.serial) {
                crate::info!("restoring the settings through {other}");
                settings_restored = restore(&inner.adb, &other, &inner.device_id, inner.state_dir.as_deref(), &inner.changed, timeout);
                serial = other;
            }
        }
        let display_removed = match inner.screen {
            ScreenMode::Desktop => display_removed(&inner.adb, &serial, server_gone + DISPLAY_GONE_WAIT, timeout),
            ScreenMode::Phone => None, // no display of ours
        };
        let report = StopReport { server_exited_cleanly, display_removed, settings_restored, helper_exited_cleanly, kept_window_tasks };
        crate::info!("session stopped: {report:?}");
        *slot = Some(report.clone());
        Ok(report)
    }
}

/// Launch the server with `codec` and read the codec id from the video socket.
fn connect(adb: &Adb, resources: &Resources, serial: &str, options: &SessionOptions, codec: VideoCodec, halt: &Arc<AtomicBool>) -> Result<(crate::server::Connection, Demuxer<BufReader<StoppableReader>>)> {
    let params = ServerParams {
        scid: crate::server::random_scid(),
        screen: match options.screen {
            ScreenMode::Desktop => ScreenTarget::NewDisplay(options.preset),
            ScreenMode::Phone => ScreenTarget::Phone { max_size: options.phone_max_size },
        },
        codec,
        bit_rate: options.bit_rate,
        max_fps: options.max_fps,
        keep_active: options.keep_active,
        vd_destroy_content: !options.keep_windows_on_loss,
        tunnel_forward: false,
        clipboard_autosync: options.clipboard_sync,
        audio_bit_rate: options.audio.then_some(crate::audio::DEFAULT_BIT_RATE),
    };
    let mut conn = crate::server::launch(adb, resources, serial, &params, options.tunnel, options.tunnel_host.as_deref())?;
    match open_video(&conn.video, options.nal_format, CODEC_ID_TIMEOUT, halt.clone()) {
        Ok(d) => Ok((conn, d)),
        Err(e) => {
            let exited = matches!(conn.process.try_wait(), Ok(Some(_)));
            let _ = conn.video.shutdown(Shutdown::Both);
            if let Some(audio) = &conn.audio {
                let _ = audio.shutdown(Shutdown::Both);
            }
            let _ = conn.control.shutdown(Shutdown::Both);
            if !matches!(crate::process::wait_timeout(&mut conn.process, SERVER_EXIT_WAIT), Ok(Some(_))) {
                let _ = conn.process.kill();
                let _ = conn.process.wait();
            }
            thread::sleep(Duration::from_millis(100)); // let the output threads catch up
            let tail = conn.log_tail();
            Err(match e {
                Error::ServerConfiguration { .. } => Error::ServerConfiguration { log_tail: tail },
                Error::Protocol(_) | Error::Io(_) if exited || tail.contains("ERROR") => Error::ServerExited { log_tail: tail },
                Error::Io(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                    Error::Timeout("the video stream to start")
                }
                e => e,
            })
        }
    }
}

/// The video stream's demuxer, on its own descriptor of `video` ([`StoppableReader`], which
/// `halt` stops), once it has read the codec id: the first thing on the stream after the device
/// name. Reading the id may take up to `limit`. The limit is the reader's own and is lifted on
/// that same reader: on Windows a `try_clone`d socket keeps its own read timeout, so clearing it
/// on `video` once left the reader's limit in place, and the first `limit` without a frame (an
/// idle desktop, 5 s) ended the session with WSAETIMEDOUT, os error 10060 (FINDINGS §20).
fn open_video(video: &TcpStream, nal_format: NalFormat, limit: Duration, halt: Arc<AtomicBool>) -> Result<Demuxer<BufReader<StoppableReader>>> {
    let reader = StoppableReader::new(video.try_clone()?, move || halt.load(Ordering::SeqCst));
    reader.set_deadline(Some(Instant::now() + limit))?;
    let demuxer = Demuxer::with_epoch(BufReader::with_capacity(256 * 1024, reader), nal_format, Instant::now())?;
    demuxer.get_ref().get_ref().set_deadline(None)?;
    Ok(demuxer)
}

/// A reader of `socket` (its own descriptor) that ends once `halt` is set (D-028).
fn stoppable(socket: &TcpStream, halt: &Arc<AtomicBool>) -> Result<StoppableReader> {
    let halt = halt.clone();
    Ok(StoppableReader::new(socket.try_clone()?, move || halt.load(Ordering::SeqCst)))
}

/// The server's "Could not create default video encoder for <codec>" (`S/video/SurfaceEncoder.java:305`).
fn no_encoder(log_tail: &str, codec: &str) -> bool {
    log_tail.contains(&format!("Could not create default video encoder for {codec}"))
}

/// D-029: below Android 17, switch our display to freeform windowing so DeX opens apps as windows
/// ([`crate::tasks::freeform_script`]; one `adb shell`, ~0.2 s measured over USB). True when the display is now
/// freeform. A failure only costs the windows (apps open full screen), so it is a warning.
/// Nothing to undo: the display and its override die together (Android keeps no settings for a
/// virtual display; the next one started full screen, measured).
fn make_freeform(adb: &Adb, serial: &str, display_id: u32) -> bool {
    match adb.shell(serial, &crate::tasks::freeform_script(display_id)) {
        Ok(out) => match crate::tasks::parse_freeform(&out.stdout) {
            (Some(sdk), true) => {
                crate::info!("Android SDK {sdk}: display {display_id} switched to freeform windows (no DeX desk below SDK {})", crate::tasks::DESK_MIN_SDK);
                true
            }
            (Some(sdk), false) if sdk >= crate::tasks::DESK_MIN_SDK => false,
            (sdk, _) => {
                crate::warn!("could not switch display {display_id} to freeform windows (SDK {sdk:?}): apps may open full screen; {}", out.stdout.trim());
                false
            }
        },
        Err(e) => {
            crate::warn!("could not switch display {display_id} to freeform windows: {e}");
            false
        }
    }
}

impl Inner {
    fn emit_ended(&self, reason: EndReason) {
        if self.ended.load(Ordering::SeqCst) {
            return;
        }
        // Don't overtake a clipboard event being delivered. On the threads that deliver them
        // (control: text; helper: images) none can be, and taking the lock there would deadlock
        // if a listener stops the session from inside the event.
        let me = thread::current().id();
        let on_event_thread = self.thread_ids.get().is_some_and(|ids| ids[1] == me) || self.helper_thread.get() == Some(&me) || self.audio_thread.get() == Some(&me);
        let _guard = (!on_event_thread).then(|| lock(&self.event_lock));
        if !self.ended.swap(true, Ordering::SeqCst) {
            self.listener.on_event(SessionEvent::Ended(reason));
        }
    }

    fn write_messages(&self, messages: &[ControlMessage]) -> Result<()> {
        let mut bytes = Vec::new();
        for m in messages {
            bytes.extend_from_slice(&m.serialize());
        }
        let mut w = lock(&self.control_writer);
        w.write_all(&bytes)?;
        w.flush()?;
        Ok(())
    }

    fn video_size(&self) -> Option<(u32, u32)> {
        match self.video_size.load(Ordering::SeqCst) {
            0 => None,
            v => Some(((v >> 32) as u32, v as u32)),
        }
    }

    fn apply_led_report(&self, keyboard: &mut Keyboard) {
        let led = self.pending_led.swap(0, Ordering::SeqCst);
        if led & LED_PENDING != 0 {
            keyboard.on_led_report(&[led as u8]);
        }
    }

    fn on_phone_clipboard(&self, text: String) {
        if !self.clipboard.on_phone_text(&text) {
            crate::debug!("phone clipboard is the text last exchanged (echo or repeat); not forwarded");
            return;
        }
        let _guard = lock(&self.event_lock);
        if !self.ended.load(Ordering::SeqCst) {
            self.listener.on_event(SessionEvent::Clipboard(text));
        }
    }

    /// CLIP_IMAGE from the helper (its reader thread).
    fn on_phone_image(&self, mime: String, data: Vec<u8>) {
        if !self.image_clipboard {
            return; // a helper started for app info only doesn't send any
        }
        if !self.clipboard.on_phone_image(image_fingerprint(&data)) {
            crate::debug!("phone clipboard image is the one last exchanged (echo or repeat); not forwarded");
            return;
        }
        let _guard = lock(&self.event_lock);
        if !self.ended.load(Ordering::SeqCst) {
            self.listener.on_event(SessionEvent::ClipboardImage { mime, data });
        }
    }

    /// The app windows on our display, front first (one `adb shell`; see [`Session::windows`]).
    /// Also refreshes the tracked window list (Phase 4b).
    fn list_windows(&self) -> Result<Vec<RawWindow>> {
        let script = "dumpsys activity activities | grep -E '^Display #|\\* Task\\{'; echo '#####'; cmd activity stack list";
        let out = self.adb.shell(&self.serial, script)?;
        let (tasks, stacks) = out.stdout.split_once("#####").unwrap_or((&out.stdout, ""));
        self.set_window_tasks(crate::tasks::window_tasks(stacks, self.display_id));
        Ok(windows_front_first(tasks, stacks, self.display_id))
    }

    /// Store a fresh window list (and remember the bounds process-wide, for a later restore).
    fn set_window_tasks(&self, tasks: Vec<WindowTask>) {
        crate::tasks::remember(&self.device_id, &tasks);
        let mut slot = lock(&self.window_tasks);
        if *slot != tasks {
            crate::debug!("windows on display {}: {:?}", self.display_id, tasks.iter().map(|t| t.task_id).collect::<Vec<_>>());
            *slot = tasks;
        }
    }

    /// The tracker's verdict: the phone stopped answering. Closing the sockets ends the video
    /// thread, which reports [`EndReason::Disconnected`].
    fn declare_lost(&self, failed_probes: u32) {
        if self.lost.swap(true, Ordering::SeqCst) {
            return;
        }
        self.halt.store(true, Ordering::SeqCst);
        let silent_ms = match self.last_video.load(Ordering::SeqCst) {
            0 => self.epoch.elapsed().as_millis() as u64,
            v => (self.epoch.elapsed().as_millis() as u64).saturating_sub(v - 1),
        };
        crate::warn!("the phone stopped answering ({failed_probes} probes failed, no video for {silent_ms} ms): ending the session as disconnected");
        let _ = self.video.shutdown(Shutdown::Both);
        if let Some(audio) = &self.audio {
            let _ = audio.shutdown(Shutdown::Both);
        }
        let _ = self.control.shutdown(Shutdown::Both);
    }

    /// See [`Session::restore_windows`] and [`crate::tasks`].
    fn restore_windows(&self, ids: &[i32]) -> RestoreReport {
        let t0 = Instant::now();
        let mut report = RestoreReport { requested: ids.to_vec(), ..RestoreReport::default() };
        if ids.is_empty() {
            return report;
        }
        let cancelled = || self.stopping.load(Ordering::SeqCst) || self.ended.load(Ordering::SeqCst);
        let query = "dumpsys activity activities | grep -E '^Display #|\\* Task\\{'";
        let probe = || self.adb.shell(&self.serial, query).map(|o| crate::tasks::task_map(&o.stdout, self.display_id));
        // 1. DeX's Desk on our display (Android 17). A freeform display (D-029) has none to wait
        //    for: the windows go onto the display itself.
        let ready = |m: &crate::tasks::TaskMap| self.freeform_display || m.desk.is_some();
        let mut map = None;
        while t0.elapsed() < DESK_WAIT && !cancelled() {
            match probe() {
                Ok(m) if ready(&m) => {
                    map = Some(m);
                    break;
                }
                Ok(_) => {}
                Err(e) => crate::debug!("restore: {e}"),
            }
            thread::sleep(Duration::from_millis(150));
        }
        let Some(mut map) = map else {
            crate::warn!("no DeX desk on display {} after {} ms: the earlier windows stay where they are", self.display_id, t0.elapsed().as_millis());
            report.failed = ids.to_vec();
            report.total_ms = t0.elapsed().as_millis() as u64;
            return report;
        };
        report.desk_ms = t0.elapsed().as_millis() as u64;
        // 2. DeX takes back the windows nobody touched by itself (measured): give it a moment.
        let settle = Instant::now();
        loop {
            let waiting = ids.iter().any(|id| map.all.contains(id) && !map.on_display.contains(id));
            if !waiting || settle.elapsed() >= DEX_READOPT_WAIT || cancelled() {
                break;
            }
            thread::sleep(Duration::from_millis(200));
            if let Ok(m) = probe()
                && ready(&m)
            {
                map = m;
            }
        }
        let into = match map.desk {
            Some(desk) if !self.freeform_display => crate::tasks::RestoreInto::Desk(desk),
            _ => crate::tasks::RestoreInto::Display(self.display_id),
        };
        let mut to_move = Vec::new();
        for &id in ids {
            if !map.all.contains(&id) {
                report.gone.push(id);
            } else if map.on_display.contains(&id) {
                report.restored_by_dex.push(id);
            } else {
                to_move.push(id);
            }
        }
        // 3. Move the others into the Desk (bottom first: the last ends on top) with their old
        //    bounds.
        if !to_move.is_empty() && !cancelled() {
            let preset = *lock(&self.preset);
            let with_bounds: Vec<(i32, Option<[i32; 4]>)> = to_move.iter().map(|&id| (id, crate::tasks::remembered_bounds(&self.device_id, id))).collect();
            let script = crate::tasks::restore_script(&with_bounds, into, preset.width, preset.height);
            if let Err(e) = self.adb.shell(&self.serial, &script) {
                crate::warn!("restore: moving windows {to_move:?} onto display {}: {e}", self.display_id);
            }
            match probe() {
                Ok(m) => {
                    for id in to_move {
                        if m.on_display.contains(&id) { report.moved.push(id) } else { report.failed.push(id) }
                    }
                }
                Err(e) => {
                    crate::warn!("restore: could not check the moved windows: {e}");
                    report.failed = to_move;
                }
            }
        } else {
            report.failed = to_move;
        }
        report.total_ms = t0.elapsed().as_millis() as u64;
        crate::info!(
            "earlier windows on display {}: {} back by DeX itself, {} moved, {} gone, {} failed (desk after {} ms, done after {} ms)",
            self.display_id,
            report.restored_by_dex.len(),
            report.moved.len(),
            report.gone.len(),
            report.failed.len(),
            report.desk_ms,
            report.total_ms
        );
        self.poke_tracker();
        report
    }

    /// Ask the tracker for a refresh soon (after a click or an activation).
    fn poke_tracker(&self) {
        let mut poke = lock(&self.track_poke);
        if poke.is_none() {
            *poke = Some(Instant::now() + TRACK_POKE_DELAY);
            self.track_wake.notify_all();
        }
    }

    /// Bring `package`'s window to the front on our display (one `adb shell`): start its launcher
    /// activity (which brings the existing task forward), or `component` if it has none.
    fn activate(&self, package: &str, component: &str) -> Result<()> {
        if package.is_empty() || !package.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_') {
            return Err(Error::InvalidArgument(format!("{package:?} is not a package name")));
        }
        let display = self.display_id;
        let script = format!(
            "l=$(cmd package resolve-activity --brief -a android.intent.action.MAIN -c android.intent.category.LAUNCHER {package} 2>/dev/null | tail -n 1); \
             case \"$l\" in {package}/*) am start --display {display} -a android.intent.action.MAIN -c android.intent.category.LAUNCHER -f 0x10200000 -n \"$l\";; \
             *) am start --display {display} -f 0x10200000 -n {};; esac",
            shell_quote(component)
        );
        self.adb.shell(&self.serial, &script)?;
        Ok(())
    }

    /// Send SET_DISPLAY_POWER for the wanted screen state: "off" whenever it is wanted, "on" only
    /// after an "off" went out.
    fn apply_screen_power(&self) -> Result<()> {
        let off = self.screen_off.load(Ordering::SeqCst);
        if !off && !self.power_off_sent.load(Ordering::SeqCst) {
            return Ok(());
        }
        self.write_messages(&[ControlMessage::SetDisplayPower { on: !off }])?;
        self.power_off_sent.store(off, Ordering::SeqCst);
        crate::info!("phone screen turned {}", if off { "off" } else { "on" });
        Ok(())
    }

    /// SET_KEYBOARD_LAYOUT for the keyboard's current phone layout, if the helper runs and that
    /// layout wasn't sent yet. Called when the helper connects and when the config changes;
    /// `layout_sent`'s lock makes the last call send the latest layout.
    fn send_keyboard_layout(&self) {
        let Some(helper) = lock(&self.helper).clone() else { return };
        let mut sent = lock(&self.layout_sent);
        let Some(layout) = lock(&self.input).keyboard.as_ref().map(|k| k.config().phone_layout) else { return };
        if *sent == Some(layout) {
            return;
        }
        match helper.set_keyboard_layout(KEYBOARD_NAME, layout.android_descriptor()) {
            Ok(()) => {
                crate::debug!("SET_KEYBOARD_LAYOUT {layout:?} for \"{KEYBOARD_NAME}\"");
                *sent = Some(layout);
            }
            Err(e) => crate::warn!("could not ask the phone to use the {layout:?} layout: {e}"),
        }
    }
}

/// Session step 7 (background thread): start the helper, then hand it to the session. `apk`:
/// with the image clipboard (companion APK, clipboard watching); `None`: app info only.
fn helper_setup(inner: Arc<Inner>, jar: PathBuf, apk: Option<PathBuf>) {
    let weak = Arc::downgrade(&inner);
    let on_image: ImageSink = Box::new(move |mime, data| {
        if let Some(inner) = weak.upgrade() {
            // The reader thread registers itself before its first event (it may come before
            // `Helper::start` returns), so a stop from inside the event never waits on itself.
            let _ = inner.helper_thread.set(thread::current().id());
            inner.on_phone_image(mime, data);
        }
    });
    let cancelled = || inner.stopping.load(Ordering::SeqCst) || inner.ended.load(Ordering::SeqCst);
    let helper = match Helper::start(&inner.adb, &inner.serial, &jar, apk.as_deref(), inner.scid, inner.tunnel_host.as_deref(), &cancelled, on_image) {
        Ok(h) => Arc::new(h),
        Err(e) => {
            if !cancelled() {
                crate::warn!("phone helper unavailable (no image clipboard, no app icons): {e}");
            }
            return;
        }
    };
    let _ = inner.helper_thread.set(helper.reader_thread_id());
    {
        let mut slot = lock(&inner.helper);
        if cancelled() {
            drop(slot);
            helper.finish();
            return;
        }
        *slot = Some(helper);
    }
    inner.send_keyboard_layout();
}

impl ClipboardSync {
    /// Before a SET_CLIPBOARD of `text`: its sequence number (never 0, `SEQUENCE_INVALID`), now
    /// pending; `None` if `text` is what the phone last sent us or what we last set.
    fn prepare_set(&self, text: &str) -> Option<u64> {
        let mut c = lock(&self.state);
        if c.last_text.as_deref() == Some(text) {
            return None;
        }
        c.sequence = c.sequence.checked_add(1).unwrap_or(1);
        c.pending = Some(c.sequence);
        c.last_text = Some(text.to_string());
        c.last_image = None;
        Some(c.sequence)
    }

    fn on_ack(&self, sequence: u64) {
        let mut c = lock(&self.state);
        // Sequences only grow and the server answers in order: an ACK covers everything before it.
        if c.pending.is_some_and(|p| sequence >= p) {
            c.pending = None;
            self.acked.notify_all();
        }
    }

    /// The phone's clipboard changed to `text`. False if it is the text last exchanged with the
    /// phone (our own SET_CLIPBOARD echoed, or the same change reported twice).
    fn on_phone_text(&self, text: &str) -> bool {
        let mut c = lock(&self.state);
        if c.last_text.as_deref() == Some(text) {
            return false;
        }
        c.last_text = Some(text.to_string());
        c.last_image = None;
        true
    }

    /// Before a SET_CLIP_IMAGE: false if it is the image last exchanged with the phone.
    fn prepare_image(&self, fingerprint: (usize, u64)) -> bool {
        self.note_image(fingerprint)
    }

    /// The phone's clipboard now holds this image: false if it is the image last exchanged
    /// (our own coming back, or a repeat).
    fn on_phone_image(&self, fingerprint: (usize, u64)) -> bool {
        self.note_image(fingerprint)
    }

    fn note_image(&self, fingerprint: (usize, u64)) -> bool {
        let mut c = lock(&self.state);
        if c.last_image == Some(fingerprint) {
            return false;
        }
        c.last_image = Some(fingerprint);
        c.last_text = None;
        true
    }

    /// A SET_CLIP_IMAGE failed: the phone doesn't have that image, so it may be sent again.
    fn forget_image(&self, fingerprint: (usize, u64)) {
        let mut c = lock(&self.state);
        if c.last_image == Some(fingerprint) {
            c.last_image = None;
        }
    }

    fn clear_pending(&self) {
        lock(&self.state).pending = None;
        self.acked.notify_all();
    }
}

fn video_thread(inner: Arc<Inner>, mut demuxer: Demuxer<BufReader<StoppableReader>>, jitter_ms: u32) {
    inner.listener.on_event(SessionEvent::Connected { device_name: inner.device_name.clone(), display_id: inner.display_id });
    let listener = inner.listener.clone();
    let pacer = Pacer::new(
        jitter_ms,
        Box::new(move |event| {
            listener.on_event(match event {
                VideoEvent::Config(c) => SessionEvent::VideoConfig(c),
                VideoEvent::Frame(f) => SessionEvent::VideoFrame(f),
            })
        }),
    );
    let started = Instant::now();
    let mut gate_thread = false;
    let mut dropped = 0u32;
    let reason = loop {
        match demuxer.next() {
            Ok(Some(event)) => {
                inner.last_video.store(inner.epoch.elapsed().as_millis() as u64 + 1, Ordering::SeqCst);
                if let VideoEvent::Config(c) = &event {
                    crate::info!("video config {}x{} ({} parameter sets)", c.width, c.height, c.parameter_sets.len());
                    // Input positions use this size from now on (PROTOCOL.md §6.3).
                    inner.video_size.store(u64::from(c.width) << 32 | u64::from(c.height), Ordering::SeqCst);
                    // The startup-mirror gate (SessionOptions::hide_startup_mirror).
                    match inner.gate.load(Ordering::SeqCst) {
                        GATE_WAITING if !gate_thread => {
                            gate_thread = true;
                            let gate_inner = inner.clone();
                            if let Err(e) = thread::Builder::new().name("phonestra-gate".into()).spawn(move || startup_gate(gate_inner)) {
                                crate::warn!("startup gate: {e}; showing the stream as it comes");
                                inner.gate.store(GATE_OPEN, Ordering::SeqCst);
                            }
                        }
                        GATE_RESET_SENT => {
                            inner.gate.store(GATE_OPEN, Ordering::SeqCst);
                            crate::info!("startup mirror hidden: {dropped} frame(s) dropped; first picture {} ms after the stream started", started.elapsed().as_millis());
                        }
                        _ => {}
                    }
                }
                if inner.gate.load(Ordering::SeqCst) != GATE_OPEN {
                    dropped += u32::from(matches!(event, VideoEvent::Frame(_)));
                    continue;
                }
                if matches!(event, VideoEvent::Frame(_))
                    && !inner.first_frame.swap(true, Ordering::SeqCst)
                    && let Err(e) = inner.apply_screen_power()
                {
                    crate::warn!("could not turn the phone's screen off: {e}");
                }
                pacer.push(event);
            }
            Ok(None) => break EndReason::Disconnected,
            Err(e) => break EndReason::Error(e.to_string()),
        }
    };
    pacer.close();
    let reason = if inner.stopping.load(Ordering::SeqCst) {
        EndReason::Stopped
    } else if inner.lost.load(Ordering::SeqCst) {
        // The tracker closed the sockets: the phone stopped answering (Wi-Fi lost).
        EndReason::Disconnected
    } else {
        reason
    };
    if reason != EndReason::Stopped {
        crate::warn!("session on {} ended: {reason:?}", inner.device_id);
        let tail = inner.log_tail.text();
        if !tail.is_empty() {
            crate::info!("server output before the end:\n{tail}");
        }
    }
    inner.emit_ended(reason);
}

/// Phase 4d: reads the audio socket (PROTOCOL.md §9) and delivers its events under the event
/// lock, so `Ended` never overtakes one. The session's end closes the socket, which ends this
/// thread quietly; an audio failure while the session runs only ends the sound.
fn audio_thread(inner: Arc<Inner>, stream: TcpStream) {
    let quiet = |inner: &Inner| inner.stopping.load(Ordering::SeqCst) || inner.ended.load(Ordering::SeqCst) || inner.lost.load(Ordering::SeqCst);
    let emit = |event: SessionEvent| {
        let _guard = lock(&inner.event_lock);
        if !inner.ended.load(Ordering::SeqCst) {
            inner.listener.on_event(event);
        }
    };
    let unavailable = |why: String| {
        crate::warn!("no sound this session: {why}");
        emit(SessionEvent::AudioUnavailable(why));
    };
    let halt = inner.halt.clone();
    let stream = StoppableReader::new(stream, move || halt.load(Ordering::SeqCst));
    let mut demuxer = match crate::audio::AudioDemuxer::new(BufReader::with_capacity(16 * 1024, stream), inner.epoch) {
        Ok(Some(d)) => d,
        Ok(None) => return unavailable("the phone turned sound off for this session (it could not capture it)".into()),
        Err(e) if quiet(&inner) => return crate::debug!("audio: {e}"),
        Err(e) => return unavailable(e.to_string()),
    };
    let mut packets = 0u64;
    loop {
        match demuxer.next() {
            Ok(Some(crate::audio::AudioEvent::Config(c))) => {
                crate::info!("audio config: {:?}, {} Hz, {} channels, {} config bytes", c.codec, c.sample_rate, c.channels, c.config.len());
                emit(SessionEvent::AudioConfig(c));
            }
            Ok(Some(crate::audio::AudioEvent::Packet(p))) => {
                packets += 1;
                emit(SessionEvent::AudioPacket(p));
            }
            Ok(None) => break,
            Err(e) if quiet(&inner) => {
                crate::debug!("audio: {e}");
                break;
            }
            Err(e) => {
                unavailable(e.to_string());
                break;
            }
        }
    }
    crate::debug!("audio stream ended after {packets} packets");
}

/// Phase 4b (D-023): keeps [`Inner::window_tasks`] fresh (every [`TRACK_INTERVAL`], sooner after
/// a poke) and is the session's liveness check. A dead Wi-Fi link doesn't always close the
/// sockets: the video then just stops, which a static desktop also does (no frames for up to
/// ~9 s, measured). So the session counts as lost only when [`PROBES_BEFORE_LOST`] probes in a row
/// fail (each limited to [`PROBE_TIMEOUT`], 0.5 s apart) with no video in between. It then closes
/// the sockets, and the session ends as [`EndReason::Disconnected`].
fn tracker_thread(inner: Arc<Inner>) {
    let mut failures = 0u32;
    let mut next = Instant::now() + Duration::from_millis(1500);
    loop {
        // Wait for the next refresh, a poke, or the end.
        {
            let mut poke = lock(&inner.track_poke);
            loop {
                if inner.stopping.load(Ordering::SeqCst) || inner.ended.load(Ordering::SeqCst) {
                    return;
                }
                let due = poke.map_or(next, |p| p.min(next));
                let now = Instant::now();
                if now >= due {
                    break;
                }
                poke = inner.track_wake.wait_timeout(poke, due - now).unwrap_or_else(|p| p.into_inner()).0;
            }
            *poke = None;
        }
        let video_before = inner.last_video.load(Ordering::SeqCst);
        let t = Instant::now();
        match inner.adb.shell_timeout(&inner.serial, "cmd activity stack list", PROBE_TIMEOUT) {
            Ok(out) => {
                if failures > 0 {
                    crate::info!("the phone answers again (after {failures} failed probe(s))");
                }
                failures = 0;
                if !inner.stopping.load(Ordering::SeqCst) && inner.screen == ScreenMode::Desktop {
                    inner.set_window_tasks(crate::tasks::window_tasks(&out.stdout, inner.display_id));
                }
                next = Instant::now() + TRACK_INTERVAL;
            }
            Err(e) => {
                if inner.stopping.load(Ordering::SeqCst) || inner.ended.load(Ordering::SeqCst) {
                    return;
                }
                if inner.last_video.load(Ordering::SeqCst) != video_before {
                    crate::debug!("tracker: a probe failed but video is flowing: {e}");
                    failures = 0;
                    next = Instant::now() + TRACK_INTERVAL;
                    continue;
                }
                failures += 1;
                crate::warn!("the phone did not answer within {} ms ({failures}/{PROBES_BEFORE_LOST}): {e}", t.elapsed().as_millis());
                if failures >= PROBES_BEFORE_LOST {
                    inner.declare_lost(failures);
                    return;
                }
                next = Instant::now() + Duration::from_millis(500);
            }
        }
    }
}

/// The startup-mirror gate's thread (SessionOptions::hide_startup_mirror): wait until our
/// display has content of its own, then ask for a fresh capture. The video thread drops
/// everything until that capture's VideoConfig.
fn startup_gate(inner: Arc<Inner>) {
    let t = Instant::now();
    let command = "dumpsys display | grep -E '^  Display [0-9]+:|^    mHasContent='";
    let mut polls = 0;
    loop {
        if inner.stopping.load(Ordering::SeqCst) || inner.ended.load(Ordering::SeqCst) {
            return;
        }
        polls += 1;
        match inner.adb.shell(&inner.serial, command) {
            Ok(out) if display_has_content(&out.stdout, inner.display_id) == Some(true) => break,
            Ok(_) => {}
            Err(e) => crate::debug!("startup gate: {e}"),
        }
        if t.elapsed() >= STARTUP_GATE_TIMEOUT {
            crate::warn!("display {} still has no content after {} s; showing the stream anyway", inner.display_id, STARTUP_GATE_TIMEOUT.as_secs());
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    crate::debug!("startup gate: display {} has content after {} ms ({polls} poll(s)); asking for a fresh capture", inner.display_id, t.elapsed().as_millis());
    inner.gate.store(GATE_RESET_SENT, Ordering::SeqCst);
    if let Err(e) = inner.write_messages(&[ControlMessage::ResetVideo]) {
        crate::debug!("startup gate: RESET_VIDEO: {e}");
        inner.gate.store(GATE_OPEN, Ordering::SeqCst);
    }
}

/// Parse `dumpsys display`'s logical displays (`  Display <id>:` then `    mHasContent=<bool>`):
/// whether `display` has content of its own; `None` if it isn't listed.
fn display_has_content(dump: &str, display: u32) -> Option<bool> {
    let header = format!("  Display {display}:");
    let mut inside = false;
    for line in dump.lines() {
        if line.starts_with("  Display ") {
            inside = line.trim_end() == header;
        } else if inside && let Some(v) = line.trim().strip_prefix("mHasContent=") {
            return Some(v.trim() == "true");
        }
    }
    None
}

/// `adb push` time limit: 30 s plus 1 s per MB (a 1 MB/s floor; USB does ~110 MB/s, measured).
fn push_timeout(bytes: u64) -> Duration {
    Duration::from_secs(30 + bytes / 1_000_000)
}

/// Characters the phone's shared storage refuses in names ("Operation not permitted", measured on
/// One UI 9: Android's FAT rules, `FileUtils.isValidFatFilenameChar`), besides control characters.
const PUSH_NAME_INVALID: &[char] = &['"', '*', '/', ':', '<', '>', '?', '\\', '|'];

/// A file name for the phone's Download folder that `taken` doesn't know: `name` itself, else
/// `stem (2).ext`, `stem (3).ext`, … Characters the phone refuses become `_` (as Android's own
/// `buildValidFatFilename` does); the stem is shortened (on a character boundary) so the name stays
/// within [`PUSH_NAME_MAX_BYTES`].
fn unique_push_name(name: &str, taken: impl Fn(&str) -> bool) -> String {
    let clean: String = name.chars().map(|c| if c.is_control() || PUSH_NAME_INVALID.contains(&c) { '_' } else { c }).collect();
    // Trailing dots go too: MediaProvider records "name." as "name" (measured: the row then
    // outlives the file).
    let clean = match clean.trim().trim_end_matches(['.', ' ']) {
        "" => "file".to_string(),
        t => t.to_string(),
    };
    // The extension: from the last dot, unless the name starts with it (".profile") or it is long.
    let (stem, ext) = match clean.rfind('.') {
        Some(i) if i > 0 && clean.len() - i <= 16 => clean.split_at(i),
        _ => (clean.as_str(), ""),
    };
    let numbered = |n: u32| {
        let suffix = if n < 2 { String::new() } else { format!(" ({n})") };
        let room = PUSH_NAME_MAX_BYTES - suffix.len() - ext.len();
        let mut end = stem.len().min(room);
        while !stem.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}{suffix}{ext}", &stem[..end])
    };
    (1..).map(numbered).find(|c| !taken(c)).expect("some number is free")
}

fn control_thread(inner: Arc<Inner>, mut control: BufReader<StoppableReader>) {
    loop {
        match read_device_message(&mut control) {
            Ok(Some(DeviceMessage::Clipboard(text))) => {
                // Never log clipboard contents.
                crate::debug!("device clipboard changed ({} bytes)", text.len());
                inner.on_phone_clipboard(text);
            }
            Ok(Some(DeviceMessage::AckClipboard(sequence))) => {
                crate::debug!("clipboard ACK #{sequence}");
                inner.clipboard.on_ack(sequence);
            }
            Ok(Some(DeviceMessage::UhidOutput { id, data })) => {
                crate::debug!("UHID output for device {id}: {data:02x?}");
                if id == KEYBOARD_UHID_ID
                    && let Some(&leds) = data.first()
                {
                    inner.pending_led.store(LED_PENDING | u16::from(leds), Ordering::SeqCst);
                }
            }
            Ok(None) => break,
            Err(e) => {
                if !inner.stopping.load(Ordering::SeqCst) {
                    crate::debug!("control socket: {e}");
                }
                break;
            }
        }
    }
    // Nobody will acknowledge anything any more: don't let a paste wait for it.
    inner.clipboard.clear_pending();
}

/// Put back the settings this session changed. True if all of them were restored.
fn restore(adb: &Adb, serial: &str, device_id: &str, state_dir: Option<&Path>, changed: &[Changed], timeout: Duration) -> bool {
    let mut all = true;
    for c in changed {
        match adb.settings_put_timeout(serial, &c.namespace, &c.key, c.previous.as_deref(), timeout) {
            Ok(()) => {
                crate::debug!("restored {} {} = {}", c.namespace, c.key, c.previous.as_deref().unwrap_or("null"));
                if let Some(dir) = state_dir {
                    let entry = JournalEntry { device: device_id.into(), namespace: c.namespace.clone(), key: c.key.clone(), previous: c.previous.clone() };
                    if let Err(e) = journal_remove(dir, &entry) {
                        crate::warn!("could not update the settings journal: {e}");
                    }
                }
            }
            Err(e) => {
                crate::warn!("could not restore {} {}: {e} (kept in the journal for the next launch)", c.namespace, c.key);
                all = false;
            }
        }
    }
    all
}

/// Another ready endpoint of the phone `device_id` than `serial` (after a lost connection: e.g.
/// USB when Wi-Fi went away), checked with `getprop ro.serialno`. Candidates are the serials adb
/// names after the phone: its USB serial (= `ro.serialno` on Samsung phones) and its Wireless
/// debugging serial (`adb-<ro.serialno>-…`, FINDINGS §8 C1). Short time limits throughout.
fn other_endpoint(adb: &Adb, device_id: &str, serial: &str) -> Option<String> {
    let out = adb.run(&["devices", "-l"], CLEANUP_TIMEOUT).ok()?;
    let tls_prefix = format!("adb-{device_id}-");
    crate::device::parse_devices_l(&out.stdout)
        .into_iter()
        .map(|(e, _)| e)
        .filter(|e| e.state == EndpointState::Ready && e.serial != serial && (e.serial == device_id || e.serial.starts_with(&tls_prefix)))
        .find(|e| adb.shell_timeout(&e.serial, "getprop ro.serialno", CLEANUP_TIMEOUT).is_ok_and(|o| o.stdout.trim() == device_id))
        .map(|e| e.serial)
}

/// Poll `dumpsys display` until no scrcpy display is left or `deadline` passes (each check may
/// take up to `timeout`). `None` if the phone can't be asked.
fn display_removed(adb: &Adb, serial: &str, deadline: Instant, timeout: Duration) -> Option<bool> {
    let command = format!("dumpsys display | grep -c '{SCRCPY_DISPLAY_UNIQUE_ID_PREFIX}' || true");
    loop {
        let count: usize = match adb.shell_timeout(serial, &command, timeout) {
            Ok(out) => out.stdout.trim().parse().ok()?,
            Err(e) => {
                crate::debug!("display check: {e}");
                return None;
            }
        };
        if count == 0 {
            return Some(true);
        }
        if Instant::now() >= deadline {
            crate::warn!("a scrcpy virtual display is still listed on {serial}");
            return Some(false);
        }
        thread::sleep(Duration::from_millis(250));
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

// ---- settings journal ------------------------------------------------------------------------
// One line per changed setting: `<device id>\t<namespace>\t<key>\t<previous value or null>`.

/// One journalled setting: what to put back, on which phone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalEntry {
    /// `ro.serialno` of the phone.
    pub device: String,
    pub namespace: String,
    pub key: String,
    /// The value before Phonestra changed it; `None` = the setting did not exist.
    pub previous: Option<String>,
}

impl JournalEntry {
    fn same_setting(&self, other: &JournalEntry) -> bool {
        self.device == other.device && self.namespace == other.namespace && self.key == other.key
    }

    fn to_line(&self) -> String {
        format!("{}\t{}\t{}\t{}", self.device, self.namespace, self.key, self.previous.as_deref().unwrap_or("null"))
    }

    fn parse(line: &str) -> Option<JournalEntry> {
        let mut parts = line.splitn(4, '\t');
        let (device, namespace, key, previous) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
        if device.is_empty() || namespace.is_empty() || key.is_empty() {
            return None;
        }
        Some(JournalEntry {
            device: device.into(),
            namespace: namespace.into(),
            key: key.into(),
            previous: if previous == "null" { None } else { Some(previous.into()) },
        })
    }
}

/// Serialises journal updates within the process.
static JOURNAL_LOCK: Mutex<()> = Mutex::new(());

fn read_journal(dir: &Path) -> Result<Vec<JournalEntry>> {
    let text = match std::fs::read_to_string(dir.join(JOURNAL_FILE)) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    Ok(text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| {
            let entry = JournalEntry::parse(l);
            if entry.is_none() {
                crate::warn!("ignoring a malformed settings journal line: {l:?}");
            }
            entry
        })
        .collect())
}

/// Replace the journal atomically (write + fsync a temporary file, then rename).
fn write_journal(dir: &Path, entries: &[JournalEntry]) -> Result<()> {
    let path = dir.join(JOURNAL_FILE);
    if entries.is_empty() {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        };
    }
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("{JOURNAL_FILE}.tmp"));
    {
        let mut f = std::fs::File::create(&tmp)?;
        for e in entries {
            writeln!(f, "{}", e.to_line())?;
        }
        f.sync_all()?;
    }
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

/// Record a setting before changing it. An existing entry for the same setting wins: it holds
/// the value from before any Phonestra session.
fn journal_add(dir: &Path, entry: &JournalEntry) -> Result<()> {
    let _guard = lock(&JOURNAL_LOCK);
    let mut entries = read_journal(dir)?;
    if !entries.iter().any(|e| e.same_setting(entry)) {
        entries.push(entry.clone());
        write_journal(dir, &entries)?;
    }
    Ok(())
}

fn journal_remove(dir: &Path, entry: &JournalEntry) -> Result<()> {
    let _guard = lock(&JOURNAL_LOCK);
    let mut entries = read_journal(dir)?;
    let before = entries.len();
    entries.retain(|e| !e.same_setting(entry));
    if entries.len() != before {
        write_journal(dir, &entries)?;
    }
    Ok(())
}

/// Restore every journalled setting of `device_id` through `serial`. Returns how many were put back.
fn repair_device(adb: &Adb, serial: &str, device_id: &str, dir: &Path) -> Result<usize> {
    repair_with(dir, |entry| (entry.device == device_id).then(|| adb.settings_put(serial, &entry.namespace, &entry.key, entry.previous.as_deref())))
}

/// Core of the repair: `apply(entry)` is `None` to skip the entry (phone not connected),
/// `Some(result)` after trying to restore it. Restored entries leave the journal.
fn repair_with(dir: &Path, mut apply: impl FnMut(&JournalEntry) -> Option<Result<()>>) -> Result<usize> {
    let _guard = lock(&JOURNAL_LOCK);
    let entries = read_journal(dir)?;
    if entries.is_empty() {
        return Ok(0);
    }
    let mut kept = Vec::new();
    let mut restored = 0;
    for entry in entries {
        match apply(&entry) {
            Some(Ok(())) => {
                crate::info!("restored {} {} = {} on {}", entry.namespace, entry.key, entry.previous.as_deref().unwrap_or("null"), entry.device);
                restored += 1;
            }
            Some(Err(e)) => {
                crate::warn!("could not restore {} {} on {}: {e}", entry.namespace, entry.key, entry.device);
                kept.push(entry);
            }
            None => kept.push(entry),
        }
    }
    if restored > 0 {
        write_journal(dir, &kept)?;
    }
    Ok(restored)
}

/// Restore settings a crashed session left changed, for every device in the journal that is
/// connected now. Hosts call it at launch; [`Session::start`] calls it for its own device.
/// Returns how many settings were restored.
pub fn repair_settings(adb: &Adb, state_dir: &std::path::Path) -> Result<usize> {
    if read_journal(state_dir)?.is_empty() {
        return Ok(0);
    }
    let devices = crate::device::discover(adb)?;
    repair_with(state_dir, |entry| {
        let device = devices.iter().find(|d| d.id == entry.device)?;
        let endpoint = device.preferred_endpoint()?;
        Some(adb.settings_put(&endpoint.serial, &entry.namespace, &entry.key, entry.previous.as_deref()))
    })
}

/// The journalled settings not restored yet (for diagnostics and the CLI's `repair`).
pub fn pending_repairs(state_dir: &Path) -> Result<Vec<JournalEntry>> {
    read_journal(state_dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake server end: accepts one connection, then runs `script` on it.
    fn video_pair(script: impl FnOnce(TcpStream) + Send + 'static) -> (TcpStream, thread::JoinHandle<()>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let peer = thread::spawn(move || script(listener.accept().expect("accept").0));
        (TcpStream::connect(addr).expect("connect"), peer)
    }

    #[test]
    fn open_video_limits_the_wait_for_the_codec_id() {
        // The server says nothing: the codec-id read gives up after the limit.
        let (video, peer) = video_pair(|s| {
            thread::sleep(Duration::from_millis(800));
            drop(s);
        });
        let t = Instant::now();
        let err = open_video(&video, NalFormat::AnnexB, Duration::from_millis(200), Arc::new(AtomicBool::new(false))).err().expect("no codec id: an error");
        assert!(matches!(&err, Error::Io(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut)), "{err}");
        assert!(t.elapsed() < Duration::from_millis(700), "gave up after {:?}", t.elapsed());
        drop(video);
        peer.join().expect("peer");
    }

    /// The Windows bug (FINDINGS §20): the limit stayed on the reader's own descriptor, so a
    /// quiet stream longer than it (an idle desktop) ended the session with WSAETIMEDOUT.
    #[test]
    fn open_video_leaves_no_time_limit_on_the_stream() {
        let (video, peer) = video_pair(|mut s| {
            s.write_all(&VideoCodec::H265.wire_id().to_be_bytes()).expect("codec id");
            thread::sleep(Duration::from_millis(600)); // longer than the limit below
            drop(s); // a clean end between packets
        });
        let mut demuxer = open_video(&video, NalFormat::AnnexB, Duration::from_millis(200), Arc::new(AtomicBool::new(false))).expect("codec id read");
        assert_eq!(demuxer.codec(), VideoCodec::H265);
        assert!(matches!(demuxer.next(), Ok(None)), "the quiet 600 ms must not time out");
        peer.join().expect("peer");
    }

    /// The platform fact behind it: a read timeout set before `try_clone` and cleared on the
    /// original afterwards is still on the clone on Windows; macOS and Linux share it.
    #[test]
    fn a_cloned_socket_keeps_its_own_read_timeout_only_on_windows() {
        use std::io::Read;
        let (video, peer) = video_pair(|mut s| {
            thread::sleep(Duration::from_millis(600));
            let _ = s.write_all(b"x");
            thread::sleep(Duration::from_millis(100));
        });
        video.set_read_timeout(Some(Duration::from_millis(200))).expect("timeout");
        let mut clone = video.try_clone().expect("clone");
        video.set_read_timeout(None).expect("clear");
        let mut byte = [0u8; 1];
        let read = clone.read(&mut byte);
        if cfg!(windows) {
            assert!(matches!(&read, Err(e) if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock)), "{read:?}");
        } else {
            assert_eq!(read.ok(), Some(1), "the clone shares the cleared timeout");
        }
        peer.join().expect("peer");
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("phonestra-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn entry(device: &str, previous: Option<&str>) -> JournalEntry {
        JournalEntry { device: device.into(), namespace: "secure".into(), key: "mirror_built_in_display".into(), previous: previous.map(String::from) }
    }

    #[test]
    fn clipboard_sequences_and_echo_suppression() {
        let c = ClipboardSync::default();
        assert_eq!(c.prepare_set("one"), Some(1));
        assert_eq!(c.prepare_set("one"), None, "what we last set is not sent again");
        // The phone echoes our text: not forwarded. Its own new text is, once (One UI reports a
        // change twice).
        assert!(!c.on_phone_text("one"));
        assert!(c.on_phone_text("from phone"));
        assert!(!c.on_phone_text("from phone"));
        assert_eq!(c.prepare_set("from phone"), None, "the phone's text is not sent back");
        assert_eq!(c.prepare_set("two"), Some(2));
        // After the phone moved on, the same text from the phone again is a real change.
        assert!(c.on_phone_text("x"));
        assert!(c.on_phone_text("two"));
        assert_eq!(c.prepare_set("one"), Some(3));
        assert!(c.on_phone_text("two"), "the host moved on to \"one\": the phone's \"two\" is news");
        // Never sequence 0 (SEQUENCE_INVALID), even after wrapping.
        lock(&c.state).sequence = u64::MAX;
        assert_eq!(c.prepare_set("wrap"), Some(1));
    }

    #[test]
    fn clipboard_image_echo_suppression() {
        let c = ClipboardSync::default();
        let (a, b) = (image_fingerprint(b"image A"), image_fingerprint(b"image B"));
        assert!(c.prepare_image(a));
        assert!(!c.on_phone_image(a), "our own image coming back is not forwarded");
        assert!(!c.prepare_image(a), "nor sent twice");
        assert!(c.on_phone_image(b), "a new phone image is");
        assert!(!c.on_phone_image(b), "once");
        assert!(!c.prepare_image(b), "the phone's image is not sent back");
        // Text in between: the clipboard moved on, so the same image is news again (both ways).
        assert_eq!(c.prepare_set("text"), Some(1));
        assert!(c.prepare_image(b));
        assert!(c.on_phone_text("text"), "an image replaced the text on the phone");
        assert!(c.on_phone_image(b));
        // A failed send may be retried.
        assert!(c.prepare_image(a));
        c.forget_image(a);
        assert!(c.prepare_image(a));
    }

    #[test]
    fn transport_profiles_apply_wifi_defaults_and_overrides() {
        let usb = SessionOptions { jitter_buffer_ms: 7, bit_rate: 6_000_000, keep_active: false, preset: Preset::BUILTIN[3], ..SessionOptions::default() };
        let same = usb.clone().for_transport(Transport::Usb);
        assert_eq!((same.jitter_buffer_ms, same.bit_rate, same.preset, same.keep_active), (7, 6_000_000, Preset::BUILTIN[3], false), "USB: as given");
        let wifi = usb.clone().for_transport(Transport::Wifi);
        assert_eq!((wifi.jitter_buffer_ms, wifi.bit_rate), (50, 8_000_000), "Wi-Fi defaults (D-023)");
        assert_eq!(wifi.preset, Preset::DEFAULT, "4K becomes 1920x1200 on Wi-Fi");
        assert!(wifi.keep_active, "D-015: always on over Wi-Fi");
        let custom = SessionOptions { wifi_bit_rate: Some(12_000_000), wifi_jitter_buffer_ms: Some(0), preset: Preset::BUILTIN[1], ..usb }.for_transport(Transport::Wifi);
        assert_eq!((custom.jitter_buffer_ms, custom.bit_rate, custom.preset), (0, 12_000_000, Preset::BUILTIN[1]), "the app's overrides; 1080p is not capped");
        let cap = TransportProfile::WIFI;
        assert_eq!(cap.cap(Preset { width: 2560, height: 1600, dpi: 280 }), Preset::DEFAULT);
        assert_eq!(cap.cap(Preset::BUILTIN[2]), Preset::BUILTIN[2]);
        assert_eq!(TransportProfile::USB.cap(Preset::BUILTIN[3]), Preset::BUILTIN[3]);
        assert_eq!(TransportProfile::for_transport(Transport::Wifi), TransportProfile::WIFI);
        let d = SessionOptions::default();
        assert!(d.keep_windows_on_loss && d.restore_tasks.is_empty() && d.transport == TransportPreference::Auto);
    }

    #[test]
    fn detects_missing_encoder() {
        let tail = "[server] INFO: Device: x\n[server] ERROR: Could not create default video encoder for h265\nList of video encoders:";
        assert!(no_encoder(tail, "h265"));
        assert!(!no_encoder(tail, "h264"));
        assert!(!no_encoder("[server] ERROR: Capture/encoding error", "h265"));
    }

    #[test]
    fn journal_line_format() {
        let e = entry("R5CX00TEST01", Some("1"));
        assert_eq!(e.to_line(), "R5CX00TEST01\tsecure\tmirror_built_in_display\t1");
        assert_eq!(JournalEntry::parse(&e.to_line()), Some(e));
        let n = entry("X", None);
        assert_eq!(n.to_line(), "X\tsecure\tmirror_built_in_display\tnull");
        assert_eq!(JournalEntry::parse(&n.to_line()), Some(n));
        assert_eq!(JournalEntry::parse("garbage"), None);
    }

    #[test]
    fn journal_add_keeps_first_value_and_repair_restores_connected_only() {
        let dir = temp_dir("journal");
        journal_add(&dir, &entry("A", Some("1"))).unwrap();
        journal_add(&dir, &entry("A", Some("0"))).unwrap(); // a crashed session's 0 must not win
        journal_add(&dir, &entry("B", None)).unwrap();
        let text = std::fs::read_to_string(dir.join(JOURNAL_FILE)).unwrap();
        assert_eq!(text, "A\tsecure\tmirror_built_in_display\t1\nB\tsecure\tmirror_built_in_display\tnull\n");

        // Only A is connected; B stays for later.
        let mut applied = Vec::new();
        let n = repair_with(&dir, |e| {
            (e.device == "A").then(|| {
                applied.push(e.previous.clone());
                Ok(())
            })
        })
        .unwrap();
        assert_eq!(n, 1);
        assert_eq!(applied, vec![Some("1".to_string())]);
        assert_eq!(pending_repairs(&dir).unwrap(), vec![entry("B", None)]);

        // A failed restore keeps the entry.
        let n = repair_with(&dir, |_| Some(Err(Error::Timeout("test")))).unwrap();
        assert_eq!(n, 0);
        assert_eq!(pending_repairs(&dir).unwrap().len(), 1);

        journal_remove(&dir, &entry("B", None)).unwrap();
        assert!(!dir.join(JOURNAL_FILE).exists(), "an empty journal is removed");
        assert_eq!(repair_with(&dir, |_| unreachable!()).unwrap(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// What [`Session::stop_with`] does with the display's windows (unit-tested: on the phone's own
/// screen it must never close anything, D-027).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StopWindows {
    /// The phone's own screen: its windows are the phone's apps.
    LeaveAlone,
    /// `am stack remove` the display's apps (a normal stop).
    Close,
    /// List them now and keep them for the next session.
    KeepFresh,
    /// The connection is gone: keep the last list seen.
    KeepLastSeen,
    /// The connection is gone and nothing is kept.
    Nothing,
}

pub(crate) fn stop_windows(screen: ScreenMode, ended: bool, mode: StopMode) -> StopWindows {
    match (screen, ended, mode) {
        (ScreenMode::Phone, ..) => StopWindows::LeaveAlone,
        (ScreenMode::Desktop, false, StopMode::CloseWindows) => StopWindows::Close,
        (ScreenMode::Desktop, false, StopMode::KeepWindows) => StopWindows::KeepFresh,
        (ScreenMode::Desktop, true, StopMode::KeepWindows) => StopWindows::KeepLastSeen,
        (ScreenMode::Desktop, true, StopMode::CloseWindows) => StopWindows::Nothing,
    }
}

/// `am stack remove` every non-home root task on `display_id` (one `am stack list`, one batched
/// remove). Returns how many were removed.
fn remove_display_tasks(adb: &Adb, serial: &str, display_id: u32) -> Result<usize> {
    let list = adb.shell(serial, "am stack list")?.stdout;
    let ids = root_tasks_on_display(&list, display_id);
    if !ids.is_empty() {
        let cmd = ids.iter().map(|id| format!("am stack remove {id}")).collect::<Vec<_>>().join("; ");
        adb.shell(serial, &cmd)?;
    }
    Ok(ids.len())
}

/// Parse `am stack list`: `RootTask id=<N> … displayId=<D> …`, followed by a ` configuration={…
/// mActivityType=<type> …}` line. Returns the ids on `display_id` whose type is not `home`.
fn root_tasks_on_display(list: &str, display_id: u32) -> Vec<u32> {
    let mut out = Vec::new();
    let mut pending: Option<u32> = None;
    let want = format!("displayId={display_id}");
    for line in list.lines() {
        if let Some(rest) = line.strip_prefix("RootTask id=") {
            if let Some(id) = pending.take() {
                out.push(id); // no configuration line seen: not home as far as we know
            }
            let on_display = line.split_whitespace().any(|w| w == want);
            pending = rest.split_whitespace().next().and_then(|v| v.parse().ok()).filter(|_| on_display);
        } else if line.trim_start().starts_with("configuration=")
            && let Some(id) = pending.take()
            && !line.contains("mActivityType=home")
        {
            out.push(id);
        }
    }
    if let Some(id) = pending {
        out.push(id);
    }
    out
}

#[cfg(test)]
mod display_task_tests {
    use super::root_tasks_on_display;

    #[test]
    fn parses_am_stack_list() {
        let list = "RootTask id=802 bounds=[0,0][1080,2340] displayId=0 userId=0\n configuration={… mActivityType=standard …}\n  taskId=802: a/b\n\n\
RootTask id=918 bounds=[0,0][1920,1200] displayId=31 userId=0\n configuration={… mActivityType=home …}\n  taskId=919: launcher\n\n\
RootTask id=920 bounds=[0,0][1920,1200] displayId=31 userId=0\n configuration={… mWindowingMode=freeform mActivityType=undefined …}\n  taskId=922: phonestra.spike/.AnimActivity\n\n\
RootTask id=921 bounds=[0,0][1920,1200] displayId=31 userId=0\n configuration={… mActivityType=undefined …}\n\n\
RootTask id=931 bounds=[0,0][1920,1200] displayId=310 userId=0\n configuration={… mActivityType=standard …}\n";
        assert_eq!(root_tasks_on_display(list, 31), vec![920, 921]);
        assert_eq!(root_tasks_on_display(list, 0), vec![802]);
        assert!(root_tasks_on_display(list, 5).is_empty());
    }

    /// D-027: on the phone's own screen (display 0, where the list above has the phone's app
    /// 802) a stop never closes, lists or keeps windows, however it ends.
    #[test]
    fn stop_leaves_the_phones_own_windows_alone() {
        use super::{ScreenMode, StopMode, StopWindows, stop_windows};
        for ended in [false, true] {
            for mode in [StopMode::CloseWindows, StopMode::KeepWindows] {
                assert_eq!(stop_windows(ScreenMode::Phone, ended, mode), StopWindows::LeaveAlone, "ended {ended}, {mode:?}");
            }
        }
        assert_eq!(stop_windows(ScreenMode::Desktop, false, StopMode::CloseWindows), StopWindows::Close);
        assert_eq!(stop_windows(ScreenMode::Desktop, false, StopMode::KeepWindows), StopWindows::KeepFresh);
        assert_eq!(stop_windows(ScreenMode::Desktop, true, StopMode::KeepWindows), StopWindows::KeepLastSeen);
        assert_eq!(stop_windows(ScreenMode::Desktop, true, StopMode::CloseWindows), StopWindows::Nothing);
        assert_eq!(ScreenMode::default(), ScreenMode::Desktop, "DeX stays the default");
    }
}

/// `AKEYCODE_APP_SWITCH` (`C/android/keycodes.h:491`): opens DeX's desktop overview (measured).
const AKEYCODE_APP_SWITCH: u32 = 187;
/// `AKEY_EVENT_ACTION_DOWN` / `UP` (`C/android/input.h:97`, `:100`).
const AKEY_EVENT_ACTION_DOWN: u8 = 0;
const AKEY_EVENT_ACTION_UP: u8 = 1;

/// A window from [`windows_front_first`].
#[derive(Debug, Clone, PartialEq, Eq)]
struct RawWindow {
    task_id: i32,
    package: String,
    component: String,
}

/// The windows on `display`, front first, one per app.
/// `tasks`: the `Display #…` and `* Task{…}` lines of `dumpsys activity activities` (z-order,
/// front first). `stacks`: `am stack list`, which maps task ids to components. Skips tasks with
/// no component (DeX desks), home tasks and the launcher (its recents screen included).
fn windows_front_first(tasks: &str, stacks: &str, display: u32) -> Vec<RawWindow> {
    let mut component_of = std::collections::HashMap::new();
    for line in stacks.lines() {
        if let Some(rest) = line.trim_start().strip_prefix("taskId=")
            && let Some((id, more)) = rest.split_once(':')
            && let Some(component) = more.split_whitespace().next()
        {
            component_of.insert(id.trim().to_string(), component.to_string());
        }
    }
    let header = format!("Display #{display} ");
    let mut on_display = false;
    let mut out: Vec<RawWindow> = Vec::new();
    for line in tasks.lines() {
        if line.starts_with("Display #") {
            on_display = line.starts_with(&header);
            continue;
        }
        if !on_display || line.contains("type=home") {
            continue;
        }
        let Some(id) = line.split_whitespace().find_map(|w| w.strip_prefix('#')) else { continue };
        let Some(component) = component_of.get(id) else { continue };
        let Some((package, _)) = component.split_once('/') else { continue };
        let Ok(task_id) = id.parse::<i32>() else { continue };
        if package == "com.sec.android.app.launcher" || out.iter().any(|w| w.package == package) {
            continue;
        }
        out.push(RawWindow { task_id, package: package.to_string(), component: component.clone() });
    }
    out
}

#[cfg(test)]
mod switcher_tests {
    use super::{RawWindow, display_has_content, push_timeout, unique_push_name, windows_front_first, PUSH_NAME_MAX_BYTES};
    use std::time::Duration;

    #[test]
    fn front_first_from_the_window_manager_with_components_from_stack_list() {
        let tasks = "Display #0 (activities from top to bottom):\n  * Task{a #802 type=standard A=1:x}\n\
Display #36 (activities from top to bottom):\n  * Task{b #1079 name=Desk type=undefined U=0}\n    * Task{c #1085 type=standard U=0}\n    * Task{d #1081 type=standard A=10329:com.sec.android.app.sbrowser U=0}\n  * Task{e #1077 type=home U=0}\n    * Task{f #1078 type=home I=com.sec.android.app.launcher/x U=0}\n  * Task{g #1060 type=standard U=0}\n";
        let stacks = "RootTask id=1079 bounds=[0,0][1920,1200] displayId=36 userId=0\n  taskId=1081: com.sec.android.app.sbrowser/.SBrowserMainActivity bounds=[1,2][3,4] userId=0\n  taskId=1085: com.sec.android.app.myfiles/.ui.MainActivity bounds=[1,2][3,4] userId=0\n  taskId=1060: com.sec.android.app.launcher/com.android.quickstep.RecentsActivity userId=0\n  taskId=802: com.other/.Main userId=0\n";
        let w = windows_front_first(tasks, stacks, 36);
        assert_eq!(w, vec![
            RawWindow { task_id: 1085, package: "com.sec.android.app.myfiles".into(), component: "com.sec.android.app.myfiles/.ui.MainActivity".into() },
            RawWindow { task_id: 1081, package: "com.sec.android.app.sbrowser".into(), component: "com.sec.android.app.sbrowser/.SBrowserMainActivity".into() },
        ]);
        assert!(windows_front_first(tasks, stacks, 5).is_empty());
    }

    #[test]
    fn one_entry_per_app_front_most_task_wins() {
        let tasks = "Display #7 (activities from top to bottom):\n  * Task{a #20 type=standard U=0}\n  * Task{b #21 type=standard U=0}\n  * Task{c #22 type=standard U=0}\n";
        let stacks = "  taskId=20: com.a/.Second\n  taskId=21: com.b/.Main\n  taskId=22: com.a/.Main\n";
        let w = windows_front_first(tasks, stacks, 7);
        assert_eq!(w.iter().map(|w| (w.task_id, w.component.as_str())).collect::<Vec<_>>(), vec![(20, "com.a/.Second"), (21, "com.b/.Main")]);
    }

    #[test]
    fn display_content_from_dumpsys_display() {
        // `dumpsys display | grep -E '^  Display [0-9]+:|^    mHasContent='` on One UI 9.
        let dump = "  Display 0:\n    mHasContent=true\n  Display 71:\n    mHasContent=false\n  Display 710:\n    mHasContent=true\n";
        assert_eq!(display_has_content(dump, 0), Some(true));
        assert_eq!(display_has_content(dump, 71), Some(false));
        assert_eq!(display_has_content(dump, 710), Some(true));
        assert_eq!(display_has_content(dump, 7), None);
        assert_eq!(display_has_content("", 71), None);
    }

    #[test]
    fn push_names_never_reuse_a_taken_name() {
        let taken = |list: &'static [&'static str]| move |c: &str| list.iter().any(|t| t.eq_ignore_ascii_case(c));
        assert_eq!(unique_push_name("photo.png", taken(&[])), "photo.png");
        assert_eq!(unique_push_name("photo.png", taken(&["photo.png"])), "photo (2).png");
        assert_eq!(unique_push_name("Photo.PNG", taken(&["photo.png", "photo (2).png"])), "Photo (3).PNG", "case-insensitive, like the phone");
        assert_eq!(unique_push_name("archive.tar.gz", taken(&["archive.tar.gz"])), "archive.tar (2).gz");
        assert_eq!(unique_push_name("README", taken(&["readme"])), "README (2)");
        assert_eq!(unique_push_name(".profile", taken(&[".profile"])), ".profile (2)");
        assert_eq!(unique_push_name("a\tb\n.txt", taken(&[])), "a_b_.txt");
        // Refused by the phone's storage (measured): " * : < > ? \ |
        assert_eq!(unique_push_name("a\"b*c:d<e>f?g\\h|i.txt", taken(&[])), "a_b_c_d_e_f_g_h_i.txt");
        assert_eq!(unique_push_name("#%&'é😀~[+, ok.txt", taken(&[])), "#%&'é😀~[+, ok.txt", "accepted as they are");
        assert_eq!(unique_push_name("  ", taken(&[])), "file");
        assert_eq!(unique_push_name("..", taken(&["file"])), "file (2)");
        assert_eq!(unique_push_name("notes. . ", taken(&[])), "notes");
        assert_eq!(unique_push_name("Screenshot 2026-12-12 at 10.00.00.png", taken(&[])), "Screenshot 2026-12-12 at 10.00.00.png");
        // A long extension-like tail is part of the name.
        assert_eq!(unique_push_name("x.thisisnotanextension", taken(&["x.thisisnotanextension"])), "x.thisisnotanextension (2)");
    }

    #[test]
    fn long_push_names_fit_scan_file() {
        assert_eq!(PUSH_NAME_MAX_BYTES, 239, "256 - \"/sdcard/Download/\"");
        let long = format!("{}.jpg", "é".repeat(200)); // 404 bytes
        let n = unique_push_name(&long, |_| false);
        assert!(n.len() <= PUSH_NAME_MAX_BYTES && n.ends_with(".jpg"), "{} bytes", n.len());
        assert_eq!(n.len(), 238, "235 bytes of room for the stem, cut on a character boundary");
        let first = n.clone();
        let n2 = unique_push_name(&long, |c| c == first);
        assert!(n2.ends_with(" (2).jpg") && n2.len() <= PUSH_NAME_MAX_BYTES, "{n2}");
        assert!(format!("/sdcard/Download/{n2}").len() <= crate::control::SCAN_FILE_PATH_MAX_LENGTH);
    }

    #[test]
    fn push_timeout_scales_with_size() {
        assert_eq!(push_timeout(0), Duration::from_secs(30));
        assert_eq!(push_timeout(2_000_000_000), Duration::from_secs(2030));
    }
}
