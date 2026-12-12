//! phonestra-cli: headless test client for phonestra-core (plan, Architecture 3).
//!
//! ```text
//! phonestra-cli [-v] info                  # resources found (adb, server), versions
//! phonestra-cli [-v] devices               # one line per phone: id, model, endpoints
//! phonestra-cli [-v] stream [options]      # start a session, write the video, print stats
//!     --device <id|serial>                 # default: the only phone attached
//!     --preset <w>x<h>/<dpi>               # default 1920x1200/200
//!     --codec h265|h264                    # default h265
//!     --bit-rate <bps>                     # default 8000000
//!     --max-fps <n>                        # default: no cap
//!     --tunnel auto|reverse|forward        # default auto
//!     --tunnel-host <host>                 # forward tunnel target (container use, D-014)
//!     --jitter-ms <n>                      # default 0
//!     --seconds <n>                        # default 10
//!     --out <file.h265|file.h264>          # Annex-B elementary stream (ffprobe/ffmpeg read it)
//!     --switch <sec>:<w>x<h>/<dpi>         # live preset switch at <sec>; repeatable
//!     --no-desktop-mode --no-wake          # skip the mirror setting / the wake-up
//!     --keyboard uk|us                     # create "Phonestra Keyboard" (phone layout English UK/US)
//!     --clipboard-sync                     # server clipboard autosync; prints phone clipboard events
//!   Phase 2 test helpers (repeatable; <sec> counts from the start of streaming):
//!     --type-at <sec>:<text>               # type <text> as a Mac (U.S. input source) would send it
//!     --key-at <sec>:<combo>               # e.g. cmd+v, ctrl+a, return, shift+left
//!     --click-at <sec>:<x>,<y>             # left click, position normalised to the video (0..1)
//!     --clipboard-at <sec>:<text>          # set the phone's clipboard (SET_CLIPBOARD)
//!   Phase 3 (D-021):
//!     --image-clipboard                    # companion APK + phone helper; prints phone clipboard images
//!     --save-images <dir>                  # also write them to <dir>/phone-<n>.<ext>
//!     --set-image-at <sec>:<file>          # send <file> as the computer's clipboard image (repeatable)
//!     --keyboard-at <sec>:uk|us            # change the phone layout mid-session (set_keyboard_config)
//!   Phase 4 (D-022):
//!     --screen-off                         # turn the phone's screen off after the first frame
//!     --screen-off-at <sec>:on|off         # set_screen_off mid-session (repeatable)
//!     --push-at <sec>:<file>               # copy <file> to the phone's Download folder (repeatable)
//!     --app-info                           # start the phone helper for app labels/icons
//!     --windows-at <sec>                   # print the display's windows (labels, packages, icons; timed)
//!     --activate-at <sec>:<n>              # bring window n of the list (0 = front) to the front
//!     --show-startup-mirror                # don't hide the first capture (measurements)
//!   --save-images <dir> also receives the window icons (icon-<n>-<package>.png).
//! phonestra-cli [-v] watch [--seconds <n>] # print the phone list on every change (adb track-devices)
//! phonestra-cli [-v] repair                # restore settings left by a crashed session
//! ```
//! `stream` prints one line per second (`t=3s fps=60 kbps=4210 size=1920x1200`), each config
//! change, and at the end a summary plus the stop report (display removed, settings restored).
//! Exit code 0 only if the session connected, streamed, and stopped cleanly.
//!
//! `-v` logs at debug level (server output included). The settings journal lives in the same
//! folder as the Mac app's (`~/Library/Application Support/Phonestra`; on Linux
//! `$XDG_STATE_HOME/phonestra`), or `$PHONESTRA_STATE_DIR`. Hidden test options for `stream`:
//! `--launch <package/activity>` starts that activity on the virtual display once connected;
//! `--frame-log <n>` prints the arrival time, size and PTS of the first n delivered frames and when
//! DeX's launcher and desk appear on the display (no picture content; first-frame investigation).

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use phonestra_core::adb::Adb;
use phonestra_core::input::{self, KeyboardConfig, MouseButton, PhoneLayout, Platform};
use phonestra_core::device::{self, Device, Endpoint};
use phonestra_core::log::{self, Level, LogSink};
use phonestra_core::preset::Preset;
use phonestra_core::resources::{self, ResourceLocator, Resources};
use phonestra_core::server::TunnelMode;
use phonestra_core::session::{self, EndReason, Session, SessionEvent, SessionListener, SessionOptions, StopReport};
use phonestra_core::video::{NalFormat, VideoCodec, nal_type};
use phonestra_core::{Error, Result};

const USAGE: &str = "usage: phonestra-cli [-v] <info|devices|watch|stream|repair> [options]
  watch options:  --seconds <n> (default: until interrupted)
  stream options: --device <id|serial> --preset <w>x<h>/<dpi> --codec h265|h264
                  --bit-rate <bps> --max-fps <n> --tunnel auto|reverse|forward
                  --tunnel-host <host> --jitter-ms <n> --seconds <n> --out <file>
                  --switch <sec>:<w>x<h>/<dpi> (repeatable) --no-desktop-mode --no-wake
                  --keyboard uk|us --clipboard-sync
                  --type-at <sec>:<text> --key-at <sec>:<combo> --click-at <sec>:<x>,<y>
                  --clipboard-at <sec>:<text> (all repeatable)
                  --image-clipboard --save-images <dir> --set-image-at <sec>:<file> (repeatable)
                  --keyboard-at <sec>:uk|us (repeatable)
                  --screen-off --screen-off-at <sec>:on|off --push-at <sec>:<file>
                  --app-info --windows-at <sec> --activate-at <sec>:<n> --show-startup-mirror";

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut verbose = false;
    args.retain(|a| {
        let v = a == "-v" || a == "--verbose";
        verbose |= v;
        !v
    });
    log::set_sink(Box::new(StderrSink));
    log::set_level(if verbose { Level::Debug } else { Level::Info });

    let Some(command) = args.first().cloned() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let rest = &args[1..];
    let result = match command.as_str() {
        "info" => no_options(rest).and_then(|()| info()),
        "devices" => no_options(rest).and_then(|()| devices()),
        "watch" => watch(rest),
        "stream" => StreamArgs::parse(rest).and_then(stream),
        "repair" => no_options(rest).and_then(|()| repair()),
        "-h" | "--help" | "help" => {
            println!("{USAGE}");
            Ok(true)
        }
        other => Err(Error::InvalidArgument(format!("unknown command \"{other}\"\n{USAGE}"))),
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn start_time() -> Instant {
    static START: OnceLock<Instant> = OnceLock::new();
    *START.get_or_init(Instant::now)
}

struct StderrSink;

impl LogSink for StderrSink {
    fn log(&self, level: Level, message: &str) {
        eprintln!("[{:7.3}] {}: {message}", start_time().elapsed().as_secs_f64(), level.as_str());
    }
}

fn no_options(rest: &[String]) -> Result<()> {
    match rest.first() {
        None => Ok(()),
        Some(a) => Err(Error::InvalidArgument(format!("unexpected argument \"{a}\""))),
    }
}

fn state_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("PHONESTRA_STATE_DIR").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    let home = std::env::var_os("HOME").filter(|v| !v.is_empty()).map(PathBuf::from);
    if cfg!(target_os = "macos") {
        return home.map(|h| h.join("Library/Application Support/Phonestra"));
    }
    match std::env::var_os("XDG_STATE_HOME").filter(|v| !v.is_empty()) {
        Some(x) => Some(PathBuf::from(x).join("phonestra")),
        None => home.map(|h| h.join(".local/state/phonestra")),
    }
}

fn locate() -> Result<(Resources, Adb)> {
    let res = ResourceLocator::default().locate()?;
    let adb = Adb::new(res.adb.clone());
    Ok((res, adb))
}

// ---- info / devices / repair ------------------------------------------------------------------

fn info() -> Result<bool> {
    println!("phonestra-core {}  (scrcpy-server {} + PR #7055)", phonestra_core::VERSION, resources::SERVER_VERSION);
    let locator = ResourceLocator::default();
    let adb_path = locator.locate_adb()?;
    let version = Adb::new(adb_path.clone())
        .run(&["version"], Duration::from_secs(10))
        .map(|o| o.stdout.lines().take(2).collect::<Vec<_>>().join(", "))
        .unwrap_or_else(|e| format!("version unknown: {e}"));
    println!("adb:     {} ({version})", adb_path.display());
    let res = locator.locate()?;
    println!("server:  {} (sha256 {}, verified)", res.server.display(), resources::SERVER_SHA256);
    println!("device:  {}", resources::DEVICE_SERVER_PATH);
    match &res.helper {
        Some(p) => println!("helper:  {} (version {}, sha256 {}, verified)", p.display(), resources::HELPER_VERSION, resources::HELPER_SHA256),
        None => println!("helper:  not found (no image clipboard)"),
    }
    match &res.apk {
        Some(p) => println!("apk:     {} ({} versionCode {}, sha256 {}, verified)", p.display(), resources::APK_PACKAGE, resources::APK_VERSION_CODE, resources::APK_SHA256),
        None => println!("apk:     not found (no image clipboard)"),
    }
    match state_dir() {
        Some(dir) => {
            let pending = session::pending_repairs(&dir)?;
            println!("state:   {} ({} setting(s) waiting for repair)", dir.display(), pending.len());
        }
        None => println!("state:   (no home folder)"),
    }
    Ok(true)
}

fn endpoints_text(d: &Device) -> String {
    d.endpoints
        .iter()
        .map(|e| format!("{} {} ({})", e.transport.as_str(), e.serial, e.state.as_str()))
        .collect::<Vec<_>>()
        .join(", ")
}

fn devices() -> Result<bool> {
    let adb = Adb::new(ResourceLocator::default().locate_adb()?);
    let devices = device::discover(&adb)?;
    if devices.is_empty() {
        println!("no phones attached");
    }
    for d in &devices {
        let model = if d.model.is_empty() { "?" } else { &d.model };
        println!("{}  {}  {}", d.id, model, endpoints_text(d));
    }
    Ok(true)
}

/// Prints the phone list on every change until `--seconds` pass (or forever).
fn watch(rest: &[String]) -> Result<bool> {
    let seconds = match rest {
        [] => None,
        [flag, v] if flag == "--seconds" => Some(number::<f64>(flag, v)?),
        _ => return Err(Error::InvalidArgument(format!("watch takes only --seconds <n>\n{USAGE}"))),
    };
    struct Print(Instant);
    impl phonestra_core::watcher::DeviceListener for Print {
        fn on_devices(&self, devices: Vec<Device>) {
            let t = self.0.elapsed().as_secs_f64();
            if devices.is_empty() {
                println!("t={t:.3}s: no phones");
            }
            for d in &devices {
                let model = if d.model.is_empty() { "?" } else { &d.model };
                println!("t={t:.3}s: {}  {}  {}", d.id, model, endpoints_text(d));
            }
        }
    }
    let adb = Adb::new(ResourceLocator::default().locate_adb()?);
    let watcher = phonestra_core::watcher::DeviceWatcher::start(&adb, Arc::new(Print(Instant::now())))?;
    match seconds {
        Some(s) => std::thread::sleep(Duration::from_secs_f64(s)),
        None => loop {
            std::thread::park();
        },
    }
    watcher.stop();
    Ok(true)
}

fn repair() -> Result<bool> {
    let adb = Adb::new(ResourceLocator::default().locate_adb()?);
    let dir = state_dir().ok_or_else(|| Error::InvalidArgument("no state folder (HOME unset)".into()))?;
    let pending = session::pending_repairs(&dir)?;
    if pending.is_empty() {
        println!("nothing to repair ({})", dir.join(session::JOURNAL_FILE).display());
        return Ok(true);
    }
    for e in &pending {
        println!("pending: {} {} {} -> {}", e.device, e.namespace, e.key, e.previous.as_deref().unwrap_or("null (delete)"));
    }
    let n = session::repair_settings(&adb, &dir)?;
    println!("restored {n} setting(s)");
    let left = session::pending_repairs(&dir)?;
    for e in &left {
        println!("still pending (phone not connected?): {} {} {}", e.device, e.namespace, e.key);
    }
    Ok(left.is_empty())
}

// ---- stream -------------------------------------------------------------------------------------

/// Something `stream` does at a given time.
#[derive(Debug, Clone, PartialEq)]
enum Action {
    Switch(Preset),
    Type(String),
    Key(String),
    Click(f32, f32),
    Clipboard(String),
    /// Send this file as the computer's clipboard image.
    SetImage(PathBuf),
    /// `set_keyboard_config` with this phone layout.
    Layout(PhoneLayout),
    /// `set_screen_off`.
    ScreenOff(bool),
    /// `push_file`.
    Push(PathBuf),
    /// `windows`, printed (and timed).
    Windows,
    /// `activate_window` with entry n of a fresh `windows` list.
    Activate(usize),
}

struct StreamArgs {
    device: Option<String>,
    options: SessionOptions,
    seconds: f64,
    out: Option<PathBuf>,
    /// Sorted by time (stable: same-time actions keep their command-line order).
    actions: Vec<(f64, Action)>,
    launch: Option<String>,
    /// Write received phone clipboard images here.
    save_images: Option<PathBuf>,
    /// Hidden `--frame-log <n>`: print the arrival time, size and type of the first n frames, and
    /// when DeX's launcher and desk appear on a virtual display (first-frame investigation).
    frame_log: u64,
}

/// `<sec>:<rest>`; the rest may contain ':'.
fn timed<'a>(flag: &str, v: &'a str, expected: &str) -> Result<(f64, &'a str)> {
    let (at, rest) = v.split_once(':').ok_or_else(|| Error::InvalidArgument(format!("{flag} {v}: expected <sec>:{expected}")))?;
    Ok((number(flag, at)?, rest))
}

impl StreamArgs {
    fn parse(args: &[String]) -> Result<StreamArgs> {
        let mut a = StreamArgs { device: None, options: SessionOptions::default(), seconds: 10.0, out: None, actions: Vec::new(), launch: None, save_images: None, frame_log: 0 };
        let mut it = args.iter();
        while let Some(flag) = it.next() {
            let mut value = || it.next().cloned().ok_or_else(|| Error::InvalidArgument(format!("{flag} needs a value")));
            match flag.as_str() {
                "--device" => a.device = Some(value()?),
                "--preset" => a.options.preset = Preset::parse(&value()?)?,
                "--codec" => {
                    a.options.codec = match value()?.as_str() {
                        "h265" | "hevc" => VideoCodec::H265,
                        "h264" | "avc" => VideoCodec::H264,
                        other => return Err(Error::InvalidArgument(format!("unknown codec \"{other}\" (h265 or h264)"))),
                    }
                }
                "--bit-rate" => a.options.bit_rate = number(flag, &value()?)?,
                "--max-fps" => {
                    let fps: f32 = number(flag, &value()?)?;
                    a.options.max_fps = (fps > 0.0).then_some(fps);
                }
                "--tunnel" => {
                    a.options.tunnel = match value()?.as_str() {
                        "auto" => TunnelMode::Auto,
                        "reverse" => TunnelMode::Reverse,
                        "forward" => TunnelMode::Forward,
                        other => return Err(Error::InvalidArgument(format!("unknown tunnel \"{other}\" (auto, reverse, forward)"))),
                    }
                }
                "--tunnel-host" => a.options.tunnel_host = Some(value()?),
                "--jitter-ms" => a.options.jitter_buffer_ms = number(flag, &value()?)?,
                "--seconds" => a.seconds = number(flag, &value()?)?,
                "--out" => a.out = Some(PathBuf::from(value()?)),
                "--switch" => {
                    let v = value()?;
                    let (at, preset) = timed(flag, &v, "<w>x<h>/<dpi>")?;
                    a.actions.push((at, Action::Switch(Preset::parse(preset)?)));
                }
                "--keyboard" => {
                    let phone_layout = phone_layout(&value()?)?;
                    a.options.keyboard = Some(KeyboardConfig { phone_layout, ..KeyboardConfig::default_for(Platform::MacOs) });
                }
                "--keyboard-at" => {
                    let v = value()?;
                    let (at, layout) = timed(flag, &v, "uk|us")?;
                    a.actions.push((at, Action::Layout(phone_layout(layout)?)));
                }
                "--clipboard-sync" => a.options.clipboard_sync = true,
                "--type-at" => {
                    let v = value()?;
                    let (at, text) = timed(flag, &v, "<text>")?;
                    if let Some(c) = text.chars().find(|&c| input::synth::mac_us_char_events(c).is_none()) {
                        return Err(Error::InvalidArgument(format!("--type-at: {c:?} can't be typed on a Mac U.S. layout")));
                    }
                    a.actions.push((at, Action::Type(text.to_string())));
                }
                "--key-at" => {
                    let v = value()?;
                    let (at, combo) = timed(flag, &v, "<combo>")?;
                    if input::synth::mac_shortcut_events(combo).is_none() {
                        return Err(Error::InvalidArgument(format!("--key-at: unknown key combination \"{combo}\"")));
                    }
                    a.actions.push((at, Action::Key(combo.to_string())));
                }
                "--click-at" => {
                    let v = value()?;
                    let (at, pos) = timed(flag, &v, "<x>,<y>")?;
                    let (x, y) = pos.split_once(',').ok_or_else(|| Error::InvalidArgument(format!("--click-at {v}: expected <sec>:<x>,<y>")))?;
                    a.actions.push((at, Action::Click(number(flag, x)?, number(flag, y)?)));
                }
                "--clipboard-at" => {
                    let v = value()?;
                    let (at, text) = timed(flag, &v, "<text>")?;
                    a.actions.push((at, Action::Clipboard(text.to_string())));
                }
                "--image-clipboard" => a.options.image_clipboard = true,
                "--save-images" => a.save_images = Some(PathBuf::from(value()?)),
                "--set-image-at" => {
                    let v = value()?;
                    let (at, file) = timed(flag, &v, "<file>")?;
                    a.actions.push((at, Action::SetImage(PathBuf::from(file))));
                }
                "--screen-off" => a.options.screen_off = true,
                "--screen-off-at" => {
                    let v = value()?;
                    let (at, state) = timed(flag, &v, "on|off")?;
                    let off = match state {
                        "off" => true,
                        "on" => false,
                        other => return Err(Error::InvalidArgument(format!("--screen-off-at: \"{other}\" is not on or off"))),
                    };
                    a.actions.push((at, Action::ScreenOff(off)));
                }
                "--push-at" => {
                    let v = value()?;
                    let (at, file) = timed(flag, &v, "<file>")?;
                    a.actions.push((at, Action::Push(PathBuf::from(file))));
                }
                "--app-info" => a.options.app_info = true,
                "--windows-at" => {
                    let at = number(flag, &value()?)?;
                    a.actions.push((at, Action::Windows));
                }
                "--activate-at" => {
                    let v = value()?;
                    let (at, n) = timed(flag, &v, "<n>")?;
                    a.actions.push((at, Action::Activate(number(flag, n)?)));
                }
                "--show-startup-mirror" => a.options.hide_startup_mirror = false,
                "--launch" => a.launch = Some(value()?),
                "--frame-log" => a.frame_log = number(flag, &value()?)?,
                "--no-desktop-mode" => a.options.desktop_mode = false,
                "--no-wake" => a.options.wake = false,
                other => return Err(Error::InvalidArgument(format!("unknown option \"{other}\"\n{USAGE}"))),
            }
        }
        a.actions.sort_by(|x, y| x.0.total_cmp(&y.0));
        if a.actions.iter().any(|(_, act)| matches!(act, Action::Type(_) | Action::Key(_) | Action::Layout(_))) && a.options.keyboard.is_none() {
            return Err(Error::InvalidArgument("--type-at, --key-at and --keyboard-at need --keyboard uk|us".into()));
        }
        if a.actions.iter().any(|(_, act)| matches!(act, Action::SetImage(_))) && !a.options.image_clipboard {
            return Err(Error::InvalidArgument("--set-image-at needs --image-clipboard".into()));
        }
        if a.save_images.is_some() && !a.options.image_clipboard && !a.actions.iter().any(|(_, act)| matches!(act, Action::Windows)) {
            return Err(Error::InvalidArgument("--save-images needs --image-clipboard or --windows-at".into()));
        }
        a.options.nal_format = NalFormat::AnnexB;
        a.options.state_dir = state_dir();
        Ok(a)
    }
}

fn phone_layout(v: &str) -> Result<PhoneLayout> {
    match v {
        "uk" => Ok(PhoneLayout::EnglishUk),
        "us" => Ok(PhoneLayout::EnglishUs),
        other => Err(Error::InvalidArgument(format!("unknown phone layout \"{other}\" (uk or us)"))),
    }
}

fn number<T: std::str::FromStr>(flag: &str, v: &str) -> Result<T> {
    v.parse().map_err(|_| Error::InvalidArgument(format!("{flag}: \"{v}\" is not a valid number")))
}

/// Pick the endpoint: `--device` may name the phone (`ro.serialno`) or one specific adb serial.
fn choose_endpoint(devices: &[Device], wanted: Option<&str>) -> Result<Endpoint> {
    let device = match wanted {
        Some(w) => device::find(devices, w).ok_or_else(|| Error::DeviceNotFound { wanted: w.to_string() })?,
        None => match devices {
            [] => return Err(Error::DeviceNotFound { wanted: String::new() }),
            [only] => only,
            several => {
                let list = several.iter().map(|d| format!("{} ({})", d.id, d.model)).collect::<Vec<_>>().join(", ");
                return Err(Error::InvalidArgument(format!("several phones attached: {list}; choose one with --device")));
            }
        },
    };
    if let Some(e) = wanted.and_then(|w| device.endpoints.iter().find(|e| e.serial == w && e.serial != device.id)) {
        return Ok(e.clone());
    }
    device.preferred_endpoint().cloned().ok_or_else(|| device.not_ready_error())
}

#[derive(Default)]
struct Stats {
    second_frames: u64,
    second_bytes: u64,
    total_frames: u64,
    total_bytes: u64,
    configs: u32,
    size: Option<(u32, u32)>,
    connected: bool,
    ended: Option<EndReason>,
    write_error: Option<String>,
    written: u64,
    images: u32,
}

struct Printer {
    stats: Mutex<Stats>,
    wake: Condvar,
    out: Mutex<Option<BufWriter<File>>>,
    started: Instant,
    save_images: Option<PathBuf>,
    frame_log: u64,
}

impl Printer {
    fn write(&self, data: &[u8], stats: &mut Stats) {
        let mut out = self.out.lock().unwrap();
        if let Some(w) = out.as_mut() {
            match w.write_all(data) {
                Ok(()) => stats.written += data.len() as u64,
                Err(e) => {
                    stats.write_error.get_or_insert_with(|| e.to_string());
                }
            }
        }
    }
}

impl SessionListener for Printer {
    fn on_event(&self, event: SessionEvent) {
        let mut stats = self.stats.lock().unwrap();
        match event {
            SessionEvent::Connected { device_name, display_id } => {
                stats.connected = true;
                println!("connected: {device_name}, display {display_id}");
            }
            SessionEvent::VideoConfig(c) => {
                stats.configs += 1;
                stats.size = Some((c.width, c.height));
                let names: Vec<String> = c
                    .parameter_sets
                    .iter()
                    .map(|p| {
                        let t = nal_type(c.codec, p).unwrap_or(255);
                        let name = match (c.codec, t) {
                            (VideoCodec::H265, 32) => "VPS".to_string(),
                            (VideoCodec::H265, 33) | (VideoCodec::H264, 7) => "SPS".to_string(),
                            (VideoCodec::H265, 34) | (VideoCodec::H264, 8) => "PPS".to_string(),
                            (_, t) => format!("type{t}"),
                        };
                        format!("{name} {} B", p.len())
                    })
                    .collect();
                println!(
                    "config #{}: t={:.1}s {:?} {}x{} [{}]",
                    stats.configs,
                    self.started.elapsed().as_secs_f64(),
                    c.codec,
                    c.width,
                    c.height,
                    names.join(", ")
                );
                // Each config's raw parameter sets go into the file, so it decodes from any of them.
                self.write(&c.raw, &mut stats);
            }
            SessionEvent::VideoFrame(f) => {
                stats.second_frames += 1;
                stats.second_bytes += f.data.len() as u64;
                stats.total_frames += 1;
                stats.total_bytes += f.data.len() as u64;
                if stats.total_frames <= self.frame_log {
                    println!(
                        "frame #{}: t={} ms, {} B, {}, pts={} us",
                        stats.total_frames,
                        self.started.elapsed().as_millis(),
                        f.data.len(),
                        if f.key_frame { "key" } else { "delta" },
                        f.pts_us
                    );
                }
                self.write(&f.data, &mut stats);
            }
            SessionEvent::ClipboardImage { mime, data } => {
                stats.images += 1;
                let t = self.started.elapsed().as_secs_f64();
                match &self.save_images {
                    Some(dir) => {
                        let path = dir.join(format!("phone-{}.{}", stats.images, image_extension(&mime)));
                        match std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&path, &data)) {
                            Ok(()) => println!("phone clipboard image at t={t:.1}s: {mime}, {} bytes -> {}", data.len(), path.display()),
                            Err(e) => eprintln!("warning: could not save the phone clipboard image to {}: {e}", path.display()),
                        }
                    }
                    None => println!("phone clipboard image at t={t:.1}s: {mime}, {} bytes", data.len()),
                }
            }
            SessionEvent::Clipboard(text) => {
                // A test client: the text is shown (shortened) so phone tests can check it.
                let shown: String = text.chars().take(80).collect();
                println!("phone clipboard: {} chars {shown:?}", text.chars().count());
            }
            SessionEvent::Ended(reason) => {
                println!("ended: {reason:?}");
                stats.ended = Some(reason);
                self.wake.notify_all();
            }
        }
    }
}

fn stream(args: StreamArgs) -> Result<bool> {
    let (res, adb) = locate()?;
    let devices = device::discover(&adb)?;
    let endpoint = choose_endpoint(&devices, args.device.as_deref())?;
    let out = match &args.out {
        Some(path) => {
            if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                std::fs::create_dir_all(parent)?;
            }
            Some(BufWriter::with_capacity(1 << 20, File::create(path)?))
        }
        None => None,
    };
    let printer = Arc::new(Printer {
        stats: Mutex::new(Stats::default()),
        wake: Condvar::new(),
        out: Mutex::new(out),
        started: Instant::now(),
        save_images: args.save_images.clone(),
        frame_log: args.frame_log,
    });
    let desk_poll = (args.frame_log > 0).then(|| DeskPoll::start(adb.clone(), endpoint.serial.clone(), printer.started));
    println!(
        "starting on {} via {} {} (preset {}, {:?}, {} bps)",
        endpoint.serial,
        endpoint.transport.as_str(),
        match args.options.tunnel {
            TunnelMode::Auto => "auto tunnel",
            TunnelMode::Reverse => "reverse tunnel",
            TunnelMode::Forward => "forward tunnel",
        },
        args.options.preset,
        args.options.codec,
        args.options.bit_rate
    );
    let t0 = Instant::now();
    let session = Session::start(&adb, &res, &endpoint, args.options.clone(), printer.clone())?;
    println!("session up in {} ms: display {}, {:?} tunnel", t0.elapsed().as_millis(), session.display_id(), session.tunnel());

    if let Some(component) = &args.launch {
        // DeX sets up a "Desk" on a new display ~1-3 s after it appears and minimizes tasks
        // started before that, so wait for it.
        let t = Instant::now();
        if wait_for_desk(&adb, session.serial(), session.display_id(), Duration::from_secs(8)) {
            println!("DeX desk ready on display {} after {} ms", session.display_id(), t.elapsed().as_millis());
        } else {
            eprintln!("warning: no DeX desk on display {} after 8 s; launching anyway", session.display_id());
        }
        let cmd = format!("am start --display {} -n {}", session.display_id(), phonestra_core::adb::shell_quote(component));
        match adb.shell(session.serial(), &cmd) {
            Ok(_) => println!("launched {component} on display {}", session.display_id()),
            Err(e) => eprintln!("warning: could not launch {component}: {e}"),
        }
    }

    let begin = Instant::now();
    {
        let mut stats = printer.stats.lock().unwrap();
        stats.second_frames = 0;
        stats.second_bytes = 0;
    }
    let mut actions = args.actions.iter().peekable();
    let mut tick = 1u64;
    loop {
        let next_tick = begin + Duration::from_secs(tick);
        let next_action = actions.peek().map(|(at, _)| begin + Duration::from_secs_f64(*at));
        let end_at = begin + Duration::from_secs_f64(args.seconds);
        let wake_at = [Some(next_tick), next_action, Some(end_at)].into_iter().flatten().min().expect("non-empty");
        {
            let mut stats = printer.stats.lock().unwrap();
            while stats.ended.is_none() {
                let now = Instant::now();
                if now >= wake_at {
                    break;
                }
                stats = printer.wake.wait_timeout(stats, wake_at - now).unwrap().0;
            }
            if stats.ended.is_some() {
                break;
            }
            let now = Instant::now();
            if now >= next_tick {
                let size = stats.size.map_or("-".to_string(), |(w, h)| format!("{w}x{h}"));
                println!("t={tick}s fps={} kbps={} size={size}", stats.second_frames, stats.second_bytes * 8 / 1000);
                stats.second_frames = 0;
                stats.second_bytes = 0;
                tick += 1;
            }
        }
        while let Some((_, action)) = actions.peek().filter(|(at, _)| Instant::now() >= begin + Duration::from_secs_f64(*at)) {
            let has_video = printer.stats.lock().unwrap().size.is_some();
            run_action(&session, action, begin, has_video, args.save_images.as_deref());
            actions.next();
        }
        if Instant::now() >= end_at {
            break;
        }
    }

    let elapsed = begin.elapsed().as_secs_f64();
    drop(desk_poll);
    let report = session.stop()?;
    drop(session);
    if let Some(Err(e)) = printer.out.lock().unwrap().as_mut().map(|w| w.flush()) {
        printer.stats.lock().unwrap().write_error.get_or_insert_with(|| e.to_string());
    }
    let stats = printer.stats.lock().unwrap();
    println!(
        "summary: {elapsed:.1} s, {} frames ({:.1} fps avg), {} kbps avg, {} config(s){}",
        stats.total_frames,
        stats.total_frames as f64 / elapsed.max(0.001),
        (stats.total_bytes as f64 * 8.0 / 1000.0 / elapsed.max(0.001)) as u64,
        stats.configs,
        match &args.out {
            Some(p) => format!(", wrote {} bytes to {}", stats.written, p.display()),
            None => String::new(),
        }
    );
    print_report(&report);
    if let Some(e) = &stats.write_error {
        eprintln!("error: writing the output file failed: {e}");
    }
    let clean = stats.connected
        && stats.total_frames > 0
        && stats.ended == Some(EndReason::Stopped)
        && stats.write_error.is_none()
        && report.settings_restored
        && report.display_removed == Some(true)
        && report.helper_exited_cleanly != Some(false);
    Ok(clean)
}

/// One timeline action. Failures are warnings: the stream goes on.
fn run_action(session: &Session, action: &Action, begin: Instant, has_video: bool, save_images: Option<&std::path::Path>) {
    let t = begin.elapsed().as_secs_f64();
    // Pause between synthetic key events, like a fast typist; keeps reports distinct on the phone.
    const KEY_GAP: Duration = Duration::from_millis(12);
    let keys = |events: Vec<input::KeyEvent>| -> Result<()> {
        for e in &events {
            session.key(e)?;
            std::thread::sleep(KEY_GAP);
        }
        Ok(())
    };
    let result = match action {
        Action::Switch(preset) => {
            println!("switch at t={t:.1}s to {preset}");
            session.set_preset(*preset)
        }
        Action::Type(text) => {
            println!("type at t={t:.1}s: {} chars", text.chars().count());
            text.chars().try_for_each(|c| keys(input::synth::mac_us_char_events(c).expect("checked when parsing")))
        }
        Action::Key(combo) => {
            println!("key at t={t:.1}s: {combo}");
            keys(input::synth::mac_shortcut_events(combo).expect("checked when parsing"))
        }
        Action::Click(x, y) => {
            println!("click at t={t:.1}s: {x},{y}");
            if !has_video {
                eprintln!("warning: no video config yet; the click is ignored");
            }
            (|| {
                session.mouse_move(*x, *y)?;
                std::thread::sleep(Duration::from_millis(30));
                session.mouse_button(MouseButton::Left, true, *x, *y)?;
                std::thread::sleep(Duration::from_millis(60));
                session.mouse_button(MouseButton::Left, false, *x, *y)
            })()
        }
        Action::Clipboard(text) => {
            println!("set clipboard at t={t:.1}s: {} chars", text.chars().count());
            session.set_clipboard(text)
        }
        Action::SetImage(path) => std::fs::read(path).map_err(Error::from).and_then(|data| {
            let mime = image_mime(&data, path);
            let started = Instant::now();
            session.set_clipboard_image(mime, &data)?;
            println!("set clipboard image at t={t:.1}s: {mime}, {} bytes from {} (on the phone after {} ms)", data.len(), path.display(), started.elapsed().as_millis());
            Ok(())
        }),
        Action::Layout(layout) => {
            println!("keyboard layout at t={t:.1}s: {layout:?}");
            session.set_keyboard_config(KeyboardConfig { phone_layout: *layout, ..KeyboardConfig::default_for(Platform::MacOs) })
        }
        Action::ScreenOff(off) => {
            println!("screen {} at t={t:.1}s", if *off { "off" } else { "on" });
            session.set_screen_off(*off)
        }
        Action::Push(path) => {
            let started = Instant::now();
            session.push_file(path).map(|name| {
                let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
                println!("pushed at t={t:.1}s: {} ({size} bytes) -> {}/{name} in {} ms", path.display(), session::PUSH_DIR, started.elapsed().as_millis());
            })
        }
        Action::Windows => print_windows(session, t, save_images),
        Action::Activate(n) => (|| {
            let windows = session.windows()?;
            let w = windows.get(*n).ok_or_else(|| Error::InvalidArgument(format!("no window #{n} ({} windows)", windows.len())))?;
            let started = Instant::now();
            session.activate_window(w)?;
            println!("activated window #{n} at t={t:.1}s: {} ({}) in {} ms", w.label, w.package, started.elapsed().as_millis());
            Ok(())
        })(),
    };
    if let Err(e) = result {
        eprintln!("warning: {action:?} failed: {e}");
    }
}

/// `--frame-log`: polls the activity manager and prints when DeX's home activity
/// (`SecondaryLauncher`) and its `Desk` first appear on a display other than 0. Times share the
/// frame log's origin (the Mac clock); resolution is one `dumpsys` round trip.
struct DeskPoll {
    stop: Arc<std::sync::atomic::AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl DeskPoll {
    fn start(adb: Adb, serial: String, origin: Instant) -> DeskPoll {
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = stop.clone();
        let thread = std::thread::spawn(move || {
            let mut seen: Vec<(String, &str)> = Vec::new();
            let mut polls = 0u32;
            while !flag.load(std::sync::atomic::Ordering::SeqCst) {
                let t = origin.elapsed().as_millis();
                let Ok(out) = adb.shell(&serial, "dumpsys activity activities | grep -E '^Display #|SecondaryLauncher|name=Desk'") else { continue };
                polls += 1;
                let mut display = String::new();
                for line in out.stdout.lines() {
                    if let Some(rest) = line.strip_prefix("Display #") {
                        display = rest.split_whitespace().next().unwrap_or("").to_string();
                        continue;
                    }
                    if display == "0" {
                        continue;
                    }
                    for kind in ["SecondaryLauncher", "name=Desk"] {
                        if line.contains(kind) && !seen.iter().any(|(d, k)| *d == display && *k == kind) {
                            println!("desk poll #{polls}: t={t}..{} ms: {kind} on display {display}", origin.elapsed().as_millis());
                            seen.push((display.clone(), kind));
                        }
                    }
                }
            }
        });
        DeskPoll { stop, thread: Some(thread) }
    }
}

impl Drop for DeskPoll {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// `--windows-at`: list the windows twice (the first call may fetch icons, the second uses the
/// session's cache), print both timings and the list; write the icons to `save_images`.
fn print_windows(session: &Session, t: f64, save_images: Option<&std::path::Path>) -> Result<()> {
    let started = Instant::now();
    let windows = session.windows()?;
    let first_ms = started.elapsed().as_millis();
    let started = Instant::now();
    let again = session.windows()?;
    let second_ms = started.elapsed().as_millis();
    println!("windows at t={t:.1}s: {} (first call {first_ms} ms, second call {second_ms} ms)", windows.len());
    if again.len() != windows.len() {
        println!("  (the list changed between the two calls: {} windows)", again.len());
    }
    for (i, w) in windows.iter().enumerate() {
        let dims = png_size(&w.icon_png).map_or("no icon".to_string(), |(x, y)| format!("{x}x{y} PNG"));
        let mut line = format!("  #{i}: task {} {:?} {} ({}, {} bytes)", w.task_id, w.label, w.package, dims, w.icon_png.len());
        if let Some(dir) = save_images.filter(|_| !w.icon_png.is_empty()) {
            let path = dir.join(format!("icon-{i}-{}.png", w.package));
            match std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&path, &w.icon_png)) {
                Ok(()) => line.push_str(&format!(" -> {}", path.display())),
                Err(e) => eprintln!("warning: could not save {}: {e}", path.display()),
            }
        }
        println!("{line}");
    }
    Ok(())
}

/// Width and height from a PNG's IHDR chunk.
fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    if png.len() < 24 || !png.starts_with(b"\x89PNG\r\n\x1a\n") || &png[12..16] != b"IHDR" {
        return None;
    }
    Some((u32::from_be_bytes(png[16..20].try_into().ok()?), u32::from_be_bytes(png[20..24].try_into().ok()?)))
}

/// Poll the activity manager until display `id` has a DeX desk task (`name=Desk`).
fn wait_for_desk(adb: &Adb, serial: &str, id: u32, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    let header = format!("Display #{id} ");
    while Instant::now() < deadline {
        if let Ok(out) = adb.shell(serial, "dumpsys activity activities | grep -E '^Display #|name=Desk'")
            && has_desk(&out.stdout, &header) {
                return true;
            }
        std::thread::sleep(Duration::from_millis(200));
    }
    false
}

fn has_desk(dump: &str, header: &str) -> bool {
    let mut in_display = false;
    for line in dump.lines() {
        if line.starts_with("Display #") {
            in_display = line.starts_with(header);
        } else if in_display && line.contains("name=Desk ") {
            return true;
        }
    }
    false
}

fn print_report(r: &StopReport) {
    println!(
        "stop report: server_exited_cleanly={} display_removed={:?} settings_restored={} helper_exited_cleanly={:?}",
        r.server_exited_cleanly, r.display_removed, r.settings_restored, r.helper_exited_cleanly
    );
}

/// The image type from the file's first bytes, else its extension (default PNG).
fn image_mime(data: &[u8], path: &std::path::Path) -> &'static str {
    let sniffed = if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if data.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if data.starts_with(b"GIF8") {
        Some("image/gif")
    } else if data.len() >= 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        Some("image/webp")
    } else if data.starts_with(b"BM") {
        Some("image/bmp")
    } else if data.starts_with(b"II*\0") || data.starts_with(b"MM\0*") {
        Some("image/tiff")
    } else {
        None
    };
    sniffed.unwrap_or_else(|| match path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("heic") => "image/heic",
        Some("heif") => "image/heif",
        Some("avif") => "image/avif",
        _ => "image/png",
    })
}

/// File extension for a received image type.
fn image_extension(mime: &str) -> &str {
    match mime {
        "image/jpeg" | "image/jpg" => "jpg",
        "image/svg+xml" => "svg",
        m => m.strip_prefix("image/").filter(|e| !e.is_empty() && e.bytes().all(|b| b.is_ascii_alphanumeric())).unwrap_or("bin"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use phonestra_core::device::{EndpointState, Transport};

    fn args(list: &[&str]) -> Result<StreamArgs> {
        StreamArgs::parse(&list.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn parses_stream_options() {
        let a = args(&[
            "--device", "R5CX00TEST01", "--preset", "1280x720/160", "--codec", "h264", "--bit-rate", "4000000", "--max-fps", "60",
            "--tunnel", "forward", "--tunnel-host", "host.lima.internal", "--jitter-ms", "30", "--seconds", "14", "--out",
            "build/p1/x.h264", "--switch", "10:1920x1200/200", "--switch", "5:1920x1080/200", "--no-desktop-mode", "--no-wake",
            "--launch", "phonestra.spike/.AnimActivity",
        ])
        .unwrap();
        assert_eq!(a.device.as_deref(), Some("R5CX00TEST01"));
        assert_eq!(a.options.preset, Preset { width: 1280, height: 720, dpi: 160 });
        assert_eq!(a.options.codec, VideoCodec::H264);
        assert_eq!(a.options.bit_rate, 4_000_000);
        assert_eq!(a.options.max_fps, Some(60.0));
        assert_eq!(a.options.tunnel, TunnelMode::Forward);
        assert_eq!(a.options.tunnel_host.as_deref(), Some("host.lima.internal"));
        assert_eq!(a.options.jitter_buffer_ms, 30);
        assert_eq!(a.seconds, 14.0);
        assert_eq!(a.out, Some(PathBuf::from("build/p1/x.h264")));
        assert_eq!(a.actions, vec![(5.0, Action::Switch(Preset::parse("1920x1080/200").unwrap())), (10.0, Action::Switch(Preset::DEFAULT))]);
        assert!(!a.options.desktop_mode && !a.options.wake);
        assert_eq!(a.launch.as_deref(), Some("phonestra.spike/.AnimActivity"));
        assert_eq!(a.options.nal_format, NalFormat::AnnexB);
        assert!(a.options.keyboard.is_none() && !a.options.clipboard_sync);
    }

    #[test]
    fn parses_phase2_test_options() {
        let a = args(&[
            "--keyboard", "uk", "--clipboard-sync", "--type-at", "3:a: b £", "--click-at", "1.5:0.5,0.25", "--clipboard-at", "2:x:y",
            "--key-at", "4:cmd+v",
        ])
        .unwrap();
        assert_eq!(a.options.keyboard.map(|k| k.phone_layout), Some(PhoneLayout::EnglishUk));
        assert_eq!(a.options.keyboard.map(|k| k.platform), Some(Platform::MacOs));
        assert!(a.options.clipboard_sync);
        assert_eq!(
            a.actions,
            vec![
                (1.5, Action::Click(0.5, 0.25)),
                (2.0, Action::Clipboard("x:y".into())),
                (3.0, Action::Type("a: b £".into())),
                (4.0, Action::Key("cmd+v".into())),
            ]
        );
        assert_eq!(args(&["--keyboard", "us"]).unwrap().options.keyboard.map(|k| k.phone_layout), Some(PhoneLayout::EnglishUs));
        assert!(args(&["--keyboard", "fr"]).is_err());
        assert!(args(&["--type-at", "1:x"]).is_err(), "typing needs --keyboard");
        assert!(args(&["--keyboard", "uk", "--type-at", "1:∞"]).is_err(), "not on a Mac U.S. layout");
        assert!(args(&["--keyboard", "uk", "--key-at", "1:hyper+x"]).is_err());
        assert!(args(&["--click-at", "1:0.5"]).is_err());
    }

    #[test]
    fn parses_phase3_options() {
        let a = args(&["--image-clipboard", "--save-images", "build/p3/in", "--set-image-at", "3:build/p3/a:b.png", "--set-image-at", "1:x.jpg"]).unwrap();
        assert!(a.options.image_clipboard);
        assert_eq!(a.save_images, Some(PathBuf::from("build/p3/in")));
        assert_eq!(a.actions, vec![(1.0, Action::SetImage("x.jpg".into())), (3.0, Action::SetImage("build/p3/a:b.png".into()))]);
        assert!(args(&["--set-image-at", "1:x.png"]).is_err(), "needs --image-clipboard");
        assert!(args(&["--save-images", "d"]).is_err(), "needs --image-clipboard (or --windows-at)");
        assert!(!args(&[]).unwrap().options.image_clipboard);
        let a = args(&["--keyboard", "uk", "--keyboard-at", "4:us"]).unwrap();
        assert_eq!(a.actions, vec![(4.0, Action::Layout(PhoneLayout::EnglishUs))]);
        assert!(args(&["--keyboard-at", "4:us"]).is_err(), "needs --keyboard");
        assert!(args(&["--keyboard", "uk", "--keyboard-at", "4:fr"]).is_err());
    }

    #[test]
    fn parses_phase4_options() {
        let a = args(&[
            "--screen-off", "--screen-off-at", "5:on", "--screen-off-at", "6:off", "--push-at", "2:build/p4/a b:c.png", "--app-info",
            "--windows-at", "3", "--activate-at", "4:1", "--show-startup-mirror", "--save-images", "build/p4/icons",
        ])
        .unwrap();
        assert!(a.options.screen_off && a.options.app_info && !a.options.hide_startup_mirror);
        assert_eq!(
            a.actions,
            vec![
                (2.0, Action::Push("build/p4/a b:c.png".into())),
                (3.0, Action::Windows),
                (4.0, Action::Activate(1)),
                (5.0, Action::ScreenOff(false)),
                (6.0, Action::ScreenOff(true)),
            ]
        );
        let d = args(&[]).unwrap();
        assert!(!d.options.screen_off && !d.options.app_info && d.options.hide_startup_mirror);
        assert!(args(&["--screen-off-at", "1:dim"]).is_err());
        assert!(args(&["--activate-at", "1:x"]).is_err());
        assert!(args(&["--save-images", "d", "--windows-at", "1"]).is_ok(), "icons go to --save-images");
        assert!(args(&["--save-images", "d"]).is_err());
        assert_eq!(png_size(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x60\0\0\0\x60\x08\x06"), Some((96, 96)));
        assert_eq!(png_size(b"nope"), None);
    }

    #[test]
    fn image_types() {
        let p = std::path::Path::new;
        assert_eq!(image_mime(b"\x89PNG\r\n\x1a\nrest", p("a.jpg")), "image/png", "content wins over the name");
        assert_eq!(image_mime(&[0xff, 0xd8, 0xff, 0xe0], p("a")), "image/jpeg");
        assert_eq!(image_mime(b"RIFF\0\0\0\0WEBPVP8 ", p("a")), "image/webp");
        assert_eq!(image_mime(b"????", p("a.HEIC")), "image/heic");
        assert_eq!(image_mime(b"????", p("a")), "image/png");
        assert_eq!(image_extension("image/jpeg"), "jpg");
        assert_eq!(image_extension("image/png"), "png");
        assert_eq!(image_extension("image/../x"), "bin");
    }

    #[test]
    fn rejects_bad_stream_options() {
        assert!(args(&["--codec", "av1"]).is_err());
        assert!(args(&["--seconds"]).is_err());
        assert!(args(&["--switch", "5"]).is_err());
        assert!(args(&["--switch", "x:1920x1080/200"]).is_err());
        assert!(args(&["--bogus"]).is_err());
        let d = args(&[]).unwrap();
        assert_eq!((d.seconds, d.options.preset, d.options.tunnel), (10.0, Preset::DEFAULT, TunnelMode::Auto));
    }

    #[test]
    fn finds_desk_of_one_display() {
        let dump = "Display #14 (activities from top to bottom):\n  * Task{95f5341 #836 name=Desk type=undefined U=0}\nDisplay #7 (activities from top to bottom):\n  * Task{813fa8c #796 name=Desk type=undefined}\nDisplay #0 (activities from top to bottom):\n";
        assert!(has_desk(dump, "Display #14 "));
        assert!(has_desk(dump, "Display #7 "));
        assert!(!has_desk(dump, "Display #0 "));
        assert!(!has_desk(dump, "Display #1 "));
    }

    #[test]
    fn chooses_endpoint() {
        let ep = |s: &str, t, st| Endpoint { serial: s.into(), transport: t, state: st };
        let phone = Device {
            id: "R5CX00TEST01".into(),
            model: "SM-S928B".into(),
            endpoints: vec![ep("R5CX00TEST01", Transport::Usb, EndpointState::Ready), ep("10.0.0.2:5555", Transport::Wifi, EndpointState::Ready)],
        };
        let devices = vec![phone.clone()];
        assert_eq!(choose_endpoint(&devices, None).unwrap().serial, "R5CX00TEST01");
        assert_eq!(choose_endpoint(&devices, Some("R5CX00TEST01")).unwrap().serial, "R5CX00TEST01");
        assert_eq!(choose_endpoint(&devices, Some("10.0.0.2:5555")).unwrap().serial, "10.0.0.2:5555");
        assert!(matches!(choose_endpoint(&devices, Some("nope")), Err(Error::DeviceNotFound { .. })));
        assert!(matches!(choose_endpoint(&[], None), Err(Error::DeviceNotFound { .. })));
        let two = vec![phone.clone(), Device { id: "B".into(), ..phone }];
        assert!(matches!(choose_endpoint(&two, None), Err(Error::InvalidArgument(_))));
    }
}
