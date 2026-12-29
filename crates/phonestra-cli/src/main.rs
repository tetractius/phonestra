//! phonestra-cli: headless test client for phonestra-core (plan, Architecture 3).
//!
//! ```text
//! phonestra-cli [-v] info                  # resources found (adb, server), versions
//! phonestra-cli [-v] devices               # one line per phone: id, model, endpoints
//! phonestra-cli [-v] stream [options]      # start a session, write the video, print stats
//!     --device <id|serial>                 # default: the only phone attached
//!     --preset <w>x<h>/<dpi>               # default 1920x1200/200 (the DeX desktop)
//!     --phone-screen [--max-size <px>]     # D-027: the phone's own screen instead of DeX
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
//!     --audio                              # the phone's sound (Opus); prints a summary with the audio/video timing
//!     --screen-off-at <sec>:on|off         # set_screen_off mid-session (repeatable)
//!     --push-at <sec>:<file>               # copy <file> to the phone's Download folder (repeatable)
//!     --app-info                           # start the phone helper for app labels/icons
//!     --windows-at <sec>                   # print the display's windows (labels, packages, icons; timed)
//!     --activate-at <sec>:<n>              # bring window n of the list (0 = front) to the front
//!     --show-startup-mirror                # don't hide the first capture (measurements)
//!   --save-images <dir> also receives the window icons (icon-<n>-<package>.png).
//!   Phase 4b (D-023):
//!     --transport auto|usb|wifi            # which endpoint (a --device serial wins); Wi-Fi defaults:
//!                                          # 50 ms buffer, 8 Mbit/s, 4K capped (--bit-rate/--jitter-ms override)
//!     --stats [--stats-from <sec>]         # frame timing summary (fps, intervals, lateness vs pts), from <sec> (3)
//!     --latency-at <sec>:<n>               # n input->frame latency probes (hover moves, quiet screen)
//!     --drop-at <sec>:disconnect|kill-server  # break the connection; prints how fast the end is seen
//!     --reconnect                          # after "disconnected": wait for the phone, start again, restore windows
//!     --keep-windows                       # end with stop_keeping_windows (prints the kept task ids)
//!     --restore-tasks <id,…>               # restore an earlier session's windows (SessionOptions::restore_tasks)
//!     --restore-at <sec>:<id,…>            # restore_windows mid-session
//!     --tasks-at <sec>                     # print the tracked windows (ids, bounds; bottom first)
//!     --switch-transport-at <sec>:usb|wifi # as the app: stop_keeping_windows, restart there, restore
//!     --close-windows-on-loss              # vd_destroy_content=true (the pre-4b behaviour)
//! phonestra-cli [-v] watch [--seconds <n>] # print the phone list on every change (adb track-devices)
//! phonestra-cli [-v] repair                # restore settings left by a crashed session
//! phonestra-cli [-v] mdns                  # adb mdns check + services (open `_adb._tcp` ports flagged, never used)
//! phonestra-cli [-v] phones                # phones on this Wi-Fi with Wireless debugging on (D-024 scanner)
//! phonestra-cli [-v] pair --code <123456> [--address <ip:port>]  # pairing-code flow
//! phonestra-cli [-v] pair-qr [--timeout <s>]   # prints the QR text, waits for the phone to scan it, pairs
//! phonestra-cli [-v] wifi-status [--device <id>]  # connected / advertised / paired-not-reachable / not-paired
//! phonestra-cli [-v] tcpip-on [--device <usb serial>]  # UNENCRYPTED adb tcpip 5555 + connect (fallback)
//! phonestra-cli [-v] tcpip-off [--device <id>]  # adb usb, disconnect, verify service.adb.tcp.port
//!   D-026, a network that drops the phone's announcements:
//! phonestra-cli [-v] probe <ip:port>      # what answers there: Wireless debugging, plain adb, other
//! phonestra-cli [-v] connect-address <ip:port> [--expect <id>]  # checked adb connect
//! phonestra-cli [-v] wifi-over-cable [--device <id>]  # Wi-Fi by the port the phone reports
//! phonestra-cli [-v] addresses            # the remembered addresses
//! phonestra-cli [-v] find-phone [--device <id>] [--workers <n>] [--timeout-ms <n>] --yes
//!                                         # PORT SCAN of the phone's remembered address
//! ```
//! `stream` prints one line per second (`t=3s fps=60 kbps=4210 size=1920x1200`), each config
//! change, and at the end a summary plus the stop report (display removed, settings restored).
//! Exit code 0 only if the session connected, streamed, and stopped cleanly.
//!
//! `-v` logs at debug level (server output included). The settings journal lives in the same
//! folder as the Mac app's (`~/Library/Application Support/Phonestra`; on Linux
//! `$XDG_STATE_HOME/phonestra`; on Windows `%LOCALAPPDATA%\Phonestra`), or `$PHONESTRA_STATE_DIR`. Hidden test options for `stream`:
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
use phonestra_core::device::{self, Device, Endpoint, EndpointState, TransportPreference};
use phonestra_core::log::{self, Level, LogSink};
use phonestra_core::preset::Preset;
use phonestra_core::reach;
use phonestra_core::resources::{self, ResourceLocator, Resources};
use phonestra_core::server::TunnelMode;
use phonestra_core::session::{self, EndReason, Session, SessionEvent, SessionListener, SessionOptions, StopMode, StopReport};
use phonestra_core::video::{NalFormat, VideoCodec, nal_type};
use phonestra_core::wifi::{self, MdnsKind};
use phonestra_core::{Error, Result};

const USAGE: &str = "usage: phonestra-cli [-v] <info|devices|watch|stream|repair|mdns|phones|pair|pair-qr|wifi-status|tcpip-on|tcpip-off|probe|connect-address|wifi-over-cable|addresses|find-phone|get-adb> [options]
  watch options:  --seconds <n> (default: until interrupted)
  pair:           --code <6 digits> [--address <ip:port>]    pair-qr: [--timeout <s>]
  get-adb:        [--yes]  download Google's adb into Phonestra's state folder (pinned, checked)
  wifi-status, tcpip-off: [--device <ro.serialno>]          tcpip-on: [--device <usb serial>]
  stream options: --device <id|serial> --preset <w>x<h>/<dpi> --codec h265|h264
                  --bit-rate <bps> --max-fps <n> --tunnel auto|reverse|forward
                  --tunnel-host <host> --jitter-ms <n> --seconds <n> --out <file>
                  --switch <sec>:<w>x<h>/<dpi> (repeatable) --no-desktop-mode --no-wake
                  --keyboard uk|us --clipboard-sync
                  --type-at <sec>:<text> --key-at <sec>:<combo> --click-at <sec>:<x>,<y>
                  --clipboard-at <sec>:<text> (all repeatable)
                  --image-clipboard --save-images <dir> --set-image-at <sec>:<file> (repeatable)
                  --keyboard-at <sec>:uk|us (repeatable)
                  --screen-off --screen-off-at <sec>:on|off --audio --push-at <sec>:<file>
                  --app-info --windows-at <sec> --activate-at <sec>:<n> --show-startup-mirror
                  --transport auto|usb|wifi --reconnect --keep-windows --close-windows-on-loss
                  --restore-tasks <id,…> --restore-at <sec>:<id,…> --tasks-at <sec> --stats --stats-from <sec>
                  --drop-at <sec>:disconnect|kill-server --latency-at <sec>:<n>
                  --switch-transport-at <sec>:usb|wifi";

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
        "mdns" => no_options(rest).and_then(|()| mdns()),
        "phones" => no_options(rest).and_then(|()| phones()),
        "pair" => pair(rest),
        "pair-qr" => pair_qr(rest),
        "wifi-status" => wifi_status(rest),
        "tcpip-on" => tcpip_on(rest),
        "tcpip-off" => tcpip_off(rest),
        "probe" => probe(rest),
        "connect-address" => connect_address(rest),
        "wifi-over-cable" => wifi_over_cable(rest),
        "addresses" => no_options(rest).and_then(|()| addresses()),
        "find-phone" => find_phone(rest),
        "get-adb" => get_adb(rest),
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
    if cfg!(windows) {
        // D-028: %LOCALAPPDATA%\Phonestra (per user, not roamed).
        return std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()).map(|d| PathBuf::from(d).join("Phonestra"));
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

/// Where the CLI finds its files. `scrcpy-server`, the helper jar and the APK are next to
/// `phonestra-cli(.exe)` when they are there (the Windows test zip, D-028); otherwise the
/// repository's copies (development). An adb from `get-adb` is in the state folder.
fn locator() -> ResourceLocator {
    let next_to_exe = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(PathBuf::from))
        .filter(|dir| dir.join("scrcpy-server").is_file());
    ResourceLocator::new(next_to_exe).with_state_dir(state_dir())
}

fn locate() -> Result<(Resources, Adb)> {
    let res = locator().locate()?;
    let adb = Adb::new(res.adb.clone());
    Ok((res, adb))
}

// ---- get-adb (D-028: a Windows test needs nothing installed) -----------------------------------

/// Download the pinned Platform-Tools zip with curl (Windows 10 and later ship `curl.exe`) and
/// install its adb with [`resources::install_platform_tools`], which checks every SHA-256. What
/// the Mac app's download button does (D-024), for the terminal.
fn get_adb(rest: &[String]) -> Result<bool> {
    let mut yes = false;
    for a in rest {
        match a.as_str() {
            "--yes" => yes = true,
            other => return Err(Error::InvalidArgument(format!("unexpected argument \"{other}\""))),
        }
    }
    let offer = resources::platform_tools_offer().ok_or_else(|| Error::InvalidArgument("no adb download is pinned for this system".into()))?;
    let dir = state_dir().ok_or_else(|| Error::InvalidArgument("no folder for Phonestra's state (set PHONESTRA_STATE_DIR)".into()))?;
    println!("Google's Android SDK Platform-Tools {} ({:.1} MB) from {}", offer.version, offer.size as f64 / 1e6, offer.url);
    println!("Its terms: {}", offer.terms_url);
    println!("adb will be at {}", resources::downloaded_adb_path(&dir).display());
    if !yes {
        eprintln!("Run it again with --yes to download it.");
        return Ok(false);
    }
    std::fs::create_dir_all(&dir)?;
    let zip = dir.join("platform-tools-download.zip");
    let curl = curl_path();
    let status = std::process::Command::new(&curl)
        .args(["-fL", "--progress-bar", "-o"])
        .arg(&zip)
        .arg(offer.url)
        .status()
        .map_err(|e| Error::InvalidArgument(format!("could not run {}: {e}", curl.display())))?;
    let downloaded = std::fs::metadata(&zip).map(|m| m.len()).unwrap_or(0);
    let result = if !status.success() {
        Err(Error::InvalidArgument(format!("the download failed ({status})")))
    } else if downloaded != offer.size {
        Err(Error::InvalidArgument(format!("the download has {downloaded} bytes, expected {}; try again", offer.size)))
    } else {
        resources::install_platform_tools(&zip, &dir)
    };
    let _ = std::fs::remove_file(&zip);
    println!("installed {}", result?.display());
    Ok(true)
}

fn curl_path() -> PathBuf {
    if cfg!(windows)
        && let Some(root) = std::env::var_os("SystemRoot")
    {
        return PathBuf::from(root).join("System32").join("curl.exe");
    }
    PathBuf::from("curl")
}

// ---- info / devices / repair ------------------------------------------------------------------

fn info() -> Result<bool> {
    println!("phonestra-core {}  (scrcpy-server {} + PR #7055)", phonestra_core::VERSION, resources::SERVER_VERSION);
    let locator = locator();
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
    let adb = Adb::new(locator().locate_adb()?);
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
    let adb = Adb::new(locator().locate_adb()?);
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
    let adb = Adb::new(locator().locate_adb()?);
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

// ---- Wi-Fi (Phase 4b, D-023) ---------------------------------------------------------------------

/// `--flag value` pairs of a subcommand, only from `allowed`.
fn flags<'a>(rest: &'a [String], allowed: &[&str]) -> Result<Vec<(&'a str, &'a str)>> {
    let mut out = Vec::new();
    let mut it = rest.iter();
    while let Some(flag) = it.next() {
        if !allowed.contains(&flag.as_str()) {
            return Err(Error::InvalidArgument(format!("unexpected argument \"{flag}\"\n{USAGE}")));
        }
        let value = it.next().ok_or_else(|| Error::InvalidArgument(format!("{flag} needs a value")))?;
        out.push((flag.as_str(), value.as_str()));
    }
    Ok(out)
}

fn adb_only() -> Result<Adb> {
    Ok(Adb::new(locator().locate_adb()?))
}

/// `mdns`: adb's mDNS backend and what it sees. Services of type `_adb._tcp` are open,
/// unencrypted adb ports: Phonestra never connects to them.
fn mdns() -> Result<bool> {
    let adb = adb_only()?;
    println!("adb mdns check: {}", wifi::mdns_check(&adb).unwrap_or_else(|e| e.to_string()));
    let services = wifi::mdns_services(&adb)?;
    if services.is_empty() {
        println!("no adb services discovered");
    }
    for s in &services {
        let kind = match &s.kind {
            MdnsKind::TlsConnect => "wireless debugging (paired phones connect by themselves)".to_string(),
            MdnsKind::TlsPairing => "pairing service".to_string(),
            MdnsKind::OpenAdb => "OPEN unencrypted adb port: never used".to_string(),
            MdnsKind::Other(t) => t.clone(),
        };
        println!("{}  {}  {kind}", s.instance, s.host_port);
    }
    Ok(true)
}

/// `phones`: the app's Phones on Wi-Fi list (D-024). Read-only: never connects.
fn phones() -> Result<bool> {
    let adb = adb_only()?;
    let phones = wifi::scan_wifi_phones(&adb, None)?;
    if phones.is_empty() {
        println!("no phones with Wireless debugging on this network");
    }
    for p in &phones {
        let status = if p.connected { "connected" } else if p.paired { "paired" } else { "not paired" };
        let pairing = p.pairing_host_port.as_deref().map_or(String::new(), |h| format!(", pairing code shown at {h}"));
        println!("{}  {}  {}  {status}{pairing}", p.device_id, p.model.as_deref().unwrap_or("-"), p.host_port);
    }
    Ok(true)
}

/// `pair --code <6 digits> [--address <ip:port>]`: the phone's "Pair device with pairing code".
fn pair(rest: &[String]) -> Result<bool> {
    let adb = adb_only()?;
    let mut code = None;
    let mut address = None;
    for (flag, value) in flags(rest, &["--code", "--address"])? {
        match flag {
            "--code" => code = Some(value.to_string()),
            _ => address = Some(value.to_string()),
        }
    }
    let code = code.ok_or_else(|| Error::InvalidArgument("pair needs --code <the 6 digits the phone shows>".into()))?;
    let address = match address {
        Some(a) => a,
        None => wifi::find_pairing_service(&adb, None)?.ok_or_else(|| {
            Error::InvalidArgument("no pairing service found: open Developer options > Wireless debugging > Pair device with pairing code on the phone (or give --address)".into())
        })?,
    };
    println!("pairing with {address}…");
    let r = wifi::pair_with_code(&adb, &address, &code)?;
    println!("paired with {} (guid {})", r.paired_to, r.guid.as_deref().unwrap_or("?"));
    Ok(true)
}

/// `pair-qr [--timeout <s>]`: prints the QR text (show it with e.g. `qrencode -t ansiutf8`), waits
/// for the phone to scan it, pairs.
fn pair_qr(rest: &[String]) -> Result<bool> {
    let adb = adb_only()?;
    let mut timeout = 120.0;
    for (flag, value) in flags(rest, &["--timeout"])? {
        timeout = number(flag, value)?;
    }
    let qr = wifi::qr_pairing_payload()?;
    println!("QR code text: {}", qr.qr_text);
    println!("On the phone: Developer options > Wireless debugging > Pair device with QR code, and scan it. Waiting {timeout:.0} s…");
    let r = wifi::pair_with_qr(&adb, &qr, Duration::from_secs_f64(timeout), &|| false)?;
    println!("paired with {} (guid {})", r.paired_to, r.guid.as_deref().unwrap_or("?"));
    Ok(true)
}

/// `--device <id>` or the only phone adb knows (any state).
fn device_id_arg(adb: &Adb, rest: &[String]) -> Result<String> {
    let mut wanted = None;
    for (_, value) in flags(rest, &["--device"])? {
        wanted = Some(value.to_string());
    }
    if let Some(w) = wanted {
        return Ok(w);
    }
    // An offline `ip:port` endpoint can't be identified, so it lists as a phone of its own: only
    // phones with a ready endpoint count.
    let devices: Vec<Device> = device::discover(adb)?.into_iter().filter(|d| d.endpoints.iter().any(|e| e.state == EndpointState::Ready)).collect();
    match devices.as_slice() {
        [only] => Ok(only.id.clone()),
        [] => Err(Error::DeviceNotFound { wanted: String::new() }),
        _ => Err(Error::InvalidArgument("several phones attached; choose one with --device".into())),
    }
}

/// `wifi-status [--device <ro.serialno>]`.
fn wifi_status(rest: &[String]) -> Result<bool> {
    let adb = adb_only()?;
    let id = device_id_arg(&adb, rest)?;
    let state = wifi::wifi_status(&adb, &id)?;
    println!("{id}: {} ({state:?})", state.as_str());
    Ok(true)
}

// ---- D-026 ----------------------------------------------------------------------------------------

fn need_state_dir() -> Result<PathBuf> {
    state_dir().ok_or_else(|| Error::InvalidArgument("no state folder (HOME unset)".into()))
}

/// `probe <ip:port>`: one adb greeting, one header back (PROTOCOL.md §10.2).
fn probe(rest: &[String]) -> Result<bool> {
    let [target] = rest else { return Err(Error::InvalidArgument(format!("probe needs <ip:port>\n{USAGE}"))) };
    let addr: std::net::SocketAddr = target.parse().map_err(|_| Error::InvalidArgument(format!("\"{target}\" isn't <ip:port>")))?;
    let t = Instant::now();
    let kind = reach::identify_port(addr, Duration::from_secs(3));
    println!("{addr}: {kind:?} ({} ms)", t.elapsed().as_millis());
    Ok(kind == reach::PortKind::WirelessDebugging)
}

/// `connect-address <ip:port> [--expect <id>]`.
fn connect_address(rest: &[String]) -> Result<bool> {
    let Some((target, rest)) = rest.split_first() else { return Err(Error::InvalidArgument(format!("connect-address needs <ip:port>\n{USAGE}"))) };
    let mut expect = None;
    for (_, value) in flags(rest, &["--expect"])? {
        expect = Some(value.to_string());
    }
    let adb = adb_only()?;
    let t = Instant::now();
    let r = reach::connect_address(&adb, target, expect.as_deref(), Some(&need_state_dir()?))?;
    println!("connected to {} ({}) as {} in {} ms", r.device_id, r.model.as_deref().unwrap_or("-"), r.serial, t.elapsed().as_millis());
    Ok(true)
}

/// `wifi-over-cable [--device <id>]`: through the phone's ready non-Wi-Fi endpoint.
fn wifi_over_cable(rest: &[String]) -> Result<bool> {
    let adb = adb_only()?;
    let id = device_id_arg(&adb, rest)?;
    let devices = device::discover(&adb)?;
    let endpoint = choose_endpoint(&devices, Some(&id), TransportPreference::Usb).or_else(|_| choose_endpoint(&devices, Some(&id), TransportPreference::Auto))?;
    let info = reach::phone_wifi(&adb, &endpoint.serial)?;
    println!("through {}: Wireless debugging {}, Wi-Fi {}, adbd ports {:?}", endpoint.serial, if info.wireless_debugging { "on" } else { "off" },
             info.ip.map_or("none".to_string(), |i| i.to_string()), info.ports);
    let t = Instant::now();
    match reach::connect_over_cable(&adb, &endpoint.serial, Some(&need_state_dir()?))? {
        Some(r) => println!("Wi-Fi: {} ({} ms)", r.serial, t.elapsed().as_millis()),
        None => println!("Wi-Fi: not set up (Wireless debugging off or no Wi-Fi)"),
    }
    Ok(true)
}

/// `addresses`: what `wifi-addresses.tsv` holds (paired or not).
fn addresses() -> Result<bool> {
    let list = reach::load_addresses(&need_state_dir()?);
    if list.is_empty() {
        println!("no remembered addresses");
    }
    for a in &list {
        println!("{}  {}  {}:{}  mac {}  seen {}", a.device_id, a.model.as_deref().unwrap_or("-"), a.ip, a.port, a.mac.as_deref().unwrap_or("-"), a.seen);
    }
    Ok(true)
}

/// `find-phone … --yes`: the port scan (only with `--yes`, after the same warning as the app).
fn find_phone(rest: &[String]) -> Result<bool> {
    let mut device = None;
    let mut yes = false;
    let mut settings = reach::ScanSettings::default();
    let mut it = rest.iter();
    while let Some(flag) = it.next() {
        match flag.as_str() {
            "--yes" => yes = true,
            "--device" | "--workers" | "--timeout-ms" => {
                let value = it.next().ok_or_else(|| Error::InvalidArgument(format!("{flag} needs a value")))?;
                match flag.as_str() {
                    "--device" => device = Some(value.clone()),
                    "--workers" => settings.workers = number(flag, value)?,
                    _ => settings.connect_timeout = Duration::from_millis(number(flag, value)?),
                }
            }
            other => return Err(Error::InvalidArgument(format!("unexpected argument \"{other}\"\n{USAGE}"))),
        }
    }
    let dir = need_state_dir()?;
    let Some(target) = reach::remembered(&dir, device.as_deref()) else {
        return Err(Error::Unreachable("no remembered address for a paired phone".into()));
    };
    eprintln!(
        "This is a PORT SCAN of {} (ports {}-{}). On office, school or other managed networks it may be flagged as an attack.",
        target.ip,
        reach::SCAN_PORTS.start(),
        reach::SCAN_PORTS.end()
    );
    if !yes {
        eprintln!("Run it again with --yes on a network you trust.");
        return Ok(false);
    }
    let adb = adb_only()?;
    let last = std::cell::Cell::new(0u32);
    let progress = |tried: u32, total: u32| {
        let pct = tried * 100 / total.max(1);
        if pct / 10 != last.get() / 10 {
            last.set(pct);
            eprintln!("  {pct}% ({tried} of {total})");
        }
    };
    let t = Instant::now();
    let outcome = reach::find_by_scanning(&adb, &dir, &target.device_id, settings, &progress, &|| false)?;
    println!("{outcome:?} after {:.1} s (workers {}, timeout {} ms)", t.elapsed().as_secs_f32(), settings.workers, settings.connect_timeout.as_millis());
    Ok(matches!(outcome, reach::ScanOutcome::Found(_)))
}

/// `tcpip-on [--device <serial>]`: unencrypted adb over Wi-Fi through USB (warned fallback).
fn tcpip_on(rest: &[String]) -> Result<bool> {
    let adb = adb_only()?;
    let mut serial = None;
    for (_, value) in flags(rest, &["--device"])? {
        serial = Some(value.to_string());
    }
    let serial = match serial {
        Some(s) => s,
        None => {
            let devices = device::discover(&adb)?;
            choose_endpoint(&devices, None, TransportPreference::Usb)?.serial
        }
    };
    let t = Instant::now();
    let target = wifi::enable_tcpip(&adb, &serial)?;
    println!("adb tcpip (UNENCRYPTED) on {target} after {} ms; close it with tcpip-off", t.elapsed().as_millis());
    Ok(true)
}

/// `tcpip-off [--device <ro.serialno>]`.
fn tcpip_off(rest: &[String]) -> Result<bool> {
    let adb = adb_only()?;
    let id = device_id_arg(&adb, rest)?;
    let t = Instant::now();
    let closed = wifi::disable_tcpip(&adb, &id)?;
    println!("adb usb through {} after {} ms: service.adb.tcp.port = {:?} ({})", closed.via, t.elapsed().as_millis(), closed.tcp_port_property, match closed.closed() {
        Some(true) => "closed",
        Some(false) => "STILL OPEN",
        None => "could not check",
    });
    Ok(closed.closed() == Some(true))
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
    /// Phase 4b: cause a connection drop (timed until the session notices).
    Drop(DropKind),
    /// Phase 4b: n input→frame latency probes (mouse hover moves on a quiet screen).
    Latency(u32),
    /// Phase 4b: print the tracked window list (`window_tasks`).
    Tasks,
    /// Phase 4b: `restore_windows` with these task ids.
    Restore(Vec<i32>),
    /// Phase 4b: switch transport as the app does: `stop_keeping_windows`, then a new session on
    /// the other transport with `restore_tasks`.
    SwitchTransport(TransportPreference),
}

/// How `--drop-at` breaks the connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DropKind {
    /// `adb disconnect <session serial>` (Wi-Fi: adb's mDNS re-adds it in ~2 s).
    Disconnect,
    /// `adb kill-server` (the next adb command starts it again).
    KillServer,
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
    /// Phase 4b `--reconnect`: after a "disconnected" end, wait for the phone and start again,
    /// restoring the windows (as the app does).
    reconnect: bool,
    /// Phase 4b `--keep-windows`: end with `stop_keeping_windows` and print the kept task ids.
    keep_windows: bool,
    /// Phase 4b `--stats`: frame-timing summary at the end.
    stats: bool,
    /// `--stats-from <sec>`: only frames delivered from then on (after startup) count. Default 3.
    stats_from: f64,
}

/// `<sec>:<rest>`; the rest may contain ':'.
fn timed<'a>(flag: &str, v: &'a str, expected: &str) -> Result<(f64, &'a str)> {
    let (at, rest) = v.split_once(':').ok_or_else(|| Error::InvalidArgument(format!("{flag} {v}: expected <sec>:{expected}")))?;
    Ok((number(flag, at)?, rest))
}

impl StreamArgs {
    fn parse(args: &[String]) -> Result<StreamArgs> {
        let mut a = StreamArgs {
            device: None,
            options: SessionOptions::default(),
            seconds: 10.0,
            out: None,
            actions: Vec::new(),
            launch: None,
            save_images: None,
            frame_log: 0,
            reconnect: false,
            keep_windows: false,
            stats: false,
            stats_from: 3.0,
        };
        let mut it = args.iter();
        while let Some(flag) = it.next() {
            let mut value = || it.next().cloned().ok_or_else(|| Error::InvalidArgument(format!("{flag} needs a value")));
            match flag.as_str() {
                "--device" => a.device = Some(value()?),
                "--preset" => a.options.preset = Preset::parse(&value()?)?,
                "--phone-screen" => a.options.screen = session::ScreenMode::Phone,
                "--max-size" => a.options.phone_max_size = number(flag, &value()?)?,
                "--codec" => {
                    a.options.codec = match value()?.as_str() {
                        "h265" | "hevc" => VideoCodec::H265,
                        "h264" | "avc" => VideoCodec::H264,
                        other => return Err(Error::InvalidArgument(format!("unknown codec \"{other}\" (h265 or h264)"))),
                    }
                }
                "--bit-rate" => {
                    // Explicit: on every transport (D-023's Wi-Fi default is only a default).
                    a.options.bit_rate = number(flag, &value()?)?;
                    a.options.wifi_bit_rate = Some(a.options.bit_rate);
                }
                "--transport" => {
                    a.options.transport = match value()?.as_str() {
                        "auto" => TransportPreference::Auto,
                        "usb" => TransportPreference::Usb,
                        "wifi" => TransportPreference::Wifi,
                        other => return Err(Error::InvalidArgument(format!("unknown transport \"{other}\" (auto, usb, wifi)"))),
                    }
                }
                "--reconnect" => a.reconnect = true,
                "--keep-windows" => a.keep_windows = true,
                "--close-windows-on-loss" => a.options.keep_windows_on_loss = false,
                "--stats" => a.stats = true,
                "--stats-from" => a.stats_from = number(flag, &value()?)?,
                "--restore-tasks" => a.options.restore_tasks = task_ids(&value()?)?,
                "--restore-at" => {
                    let v = value()?;
                    let (at, ids) = timed(flag, &v, "<id,id,…>")?;
                    a.actions.push((at, Action::Restore(task_ids(ids)?)));
                }
                "--switch-transport-at" => {
                    let v = value()?;
                    let (at, t) = timed(flag, &v, "usb|wifi")?;
                    let t = match t {
                        "usb" => TransportPreference::Usb,
                        "wifi" => TransportPreference::Wifi,
                        other => return Err(Error::InvalidArgument(format!("--switch-transport-at: \"{other}\" is not usb or wifi"))),
                    };
                    a.actions.push((at, Action::SwitchTransport(t)));
                }
                "--tasks-at" => {
                    let at = number(flag, &value()?)?;
                    a.actions.push((at, Action::Tasks));
                }
                "--drop-at" => {
                    let v = value()?;
                    let (at, kind) = timed(flag, &v, "disconnect|kill-server")?;
                    let kind = match kind {
                        "disconnect" => DropKind::Disconnect,
                        "kill-server" => DropKind::KillServer,
                        other => return Err(Error::InvalidArgument(format!("--drop-at: \"{other}\" is not disconnect or kill-server"))),
                    };
                    a.actions.push((at, Action::Drop(kind)));
                }
                "--latency-at" => {
                    let v = value()?;
                    let (at, n) = timed(flag, &v, "<n>")?;
                    a.actions.push((at, Action::Latency(number(flag, n)?)));
                }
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
                "--jitter-ms" => {
                    a.options.jitter_buffer_ms = number(flag, &value()?)?;
                    a.options.wifi_jitter_buffer_ms = Some(a.options.jitter_buffer_ms);
                }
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
                "--audio" => a.options.audio = true,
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

/// `12,13,14` → task ids.
fn task_ids(v: &str) -> Result<Vec<i32>> {
    v.split(',').filter(|t| !t.trim().is_empty()).map(|t| number("task id", t.trim())).collect()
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

/// Pick the endpoint: `--device` may name the phone (`ro.serialno`) or one specific adb serial
/// (which then wins over `--transport`).
fn choose_endpoint(devices: &[Device], wanted: Option<&str>, preference: TransportPreference) -> Result<Endpoint> {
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
    device.select_endpoint(preference).cloned()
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
    /// Phase 4b `--stats`: per delivered frame (µs since `Printer::started`, pts µs, the
    /// demuxer's arrival µs on its own clock).
    frames: Vec<(u64, u64, u64)>,
    /// When the latest frame was delivered.
    last_frame: Option<Instant>,
    /// `--drop-at`: when the drop was caused.
    drop_at: Option<Instant>,
    /// Phase 4d `--audio`: per packet (µs since `Printer::started`, pts µs, bytes).
    audio: Vec<(u64, u64, usize)>,
    audio_config: Option<String>,
    audio_unavailable: Option<String>,
    /// When the current session's `Session::start` was called, until its first frame is
    /// delivered (then printed and cleared).
    session_started: Option<Instant>,
}

/// Frames kept for `--stats` (a 2-minute run at 120 fps).
const STATS_MAX_FRAMES: usize = 20_000;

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
                let now = Instant::now();
                stats.second_frames += 1;
                stats.second_bytes += f.data.len() as u64;
                stats.total_frames += 1;
                stats.total_bytes += f.data.len() as u64;
                stats.last_frame = Some(now);
                if let Some(t0) = stats.session_started.take() {
                    println!("first frame {} ms after the session start", now.duration_since(t0).as_millis());
                }
                if stats.frames.len() < STATS_MAX_FRAMES {
                    let delivered = now.duration_since(self.started).as_micros() as u64;
                    stats.frames.push((delivered, f.pts_us, f.received_us));
                }
                self.wake.notify_all();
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
            SessionEvent::AudioConfig(c) => {
                let line = format!("{:?} {} Hz, {} channels, config {} B", c.codec, c.sample_rate, c.channels, c.config.len());
                println!("audio config: t={:.1}s {line}", self.started.elapsed().as_secs_f64());
                stats.audio_config = Some(line);
            }
            SessionEvent::AudioPacket(a) => {
                if stats.audio.len() < STATS_MAX_FRAMES * 2 {
                    let delivered = self.started.elapsed().as_micros() as u64;
                    stats.audio.push((delivered, a.pts_us, a.data.len()));
                }
            }
            SessionEvent::AudioUnavailable(why) => {
                println!("no sound: {why}");
                stats.audio_unavailable = Some(why);
            }
            SessionEvent::Clipboard(text) => {
                // A test client: the text is shown (shortened) so phone tests can check it.
                let shown: String = text.chars().take(80).collect();
                println!("phone clipboard: {} chars {shown:?}", text.chars().count());
            }
            SessionEvent::Ended(reason) => {
                match stats.drop_at {
                    Some(at) => println!("ended: {reason:?}, {} ms after the drop", at.elapsed().as_millis()),
                    None => println!("ended: {reason:?}"),
                }
                stats.ended = Some(reason);
                self.wake.notify_all();
            }
        }
    }
}

fn stream(args: StreamArgs) -> Result<bool> {
    let (res, adb) = locate()?;
    let devices = device::discover(&adb)?;
    let mut endpoint = choose_endpoint(&devices, args.device.as_deref(), args.options.transport)?;
    let device_id = device::find(&devices, &endpoint.serial).map(|d| d.id.clone()).unwrap_or_else(|| endpoint.serial.clone());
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
    let mut actions = args.actions.iter().peekable();
    let mut restore = args.options.restore_tasks.clone();
    let mut fps_samples: Vec<u64> = Vec::new();
    let mut tick = 1u64;
    let mut begin: Option<Instant> = None;
    let mut sessions = 0u32;
    let (report, elapsed) = loop {
        sessions += 1;
        println!(
            "starting on {} via {} {} (preset {}, {:?}){}",
            endpoint.serial,
            endpoint.transport.as_str(),
            match args.options.tunnel {
                TunnelMode::Auto => "auto tunnel",
                TunnelMode::Reverse => "reverse tunnel",
                TunnelMode::Forward => "forward tunnel",
            },
            args.options.preset,
            args.options.codec,
            if restore.is_empty() { String::new() } else { format!(", restoring windows {restore:?}") }
        );
        let options = SessionOptions { restore_tasks: restore.clone(), ..args.options.clone() };
        let t0 = Instant::now();
        printer.stats.lock().unwrap().session_started = Some(t0);
        let session = Session::start(&adb, &res, &endpoint, options, printer.clone())?;
        println!(
            "session up in {} ms: display {}, {:?} tunnel, {} {}, {} kbps, jitter buffer {} ms",
            t0.elapsed().as_millis(),
            session.display_id(),
            session.tunnel(),
            session.transport().as_str(),
            session.preset(),
            session.bit_rate() / 1000,
            session.jitter_buffer_ms()
        );
        if let Some(component) = args.launch.as_ref().filter(|_| sessions == 1) {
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
        let begin = *begin.get_or_insert_with(Instant::now);
        {
            let mut stats = printer.stats.lock().unwrap();
            stats.second_frames = 0;
            stats.second_bytes = 0;
            stats.ended = None;
            stats.connected = true;
        }
        let mut restore_printed = restore.is_empty();
        let mut switch_to: Option<TransportPreference> = None;
        let end_at = begin + Duration::from_secs_f64(args.seconds);
        loop {
            let next_tick = begin + Duration::from_secs(tick);
            let next_action = actions.peek().map(|(at, _)| begin + Duration::from_secs_f64(*at));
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
                    fps_samples.push(stats.second_frames);
                    stats.second_frames = 0;
                    stats.second_bytes = 0;
                    tick += 1;
                }
            }
            if !restore_printed && let Some(r) = session.last_restore() {
                restore_printed = true;
                println!(
                    "restore ({} ms after the session started): {:?} back by DeX itself, {:?} moved, {:?} gone, {:?} failed; desk after {} ms, done after {} ms",
                    t0.elapsed().as_millis(),
                    r.restored_by_dex,
                    r.moved,
                    r.gone,
                    r.failed,
                    r.desk_ms,
                    r.total_ms
                );
            }
            while let Some((_, action)) = actions.peek().filter(|(at, _)| Instant::now() >= begin + Duration::from_secs_f64(*at)) {
                if let Action::SwitchTransport(to) = action {
                    switch_to = Some(*to);
                    actions.next();
                    break;
                }
                let has_video = printer.stats.lock().unwrap().size.is_some();
                run_action(&session, action, begin, has_video, args.save_images.as_deref(), &adb, &printer);
                actions.next();
            }
            if Instant::now() >= end_at || switch_to.is_some() {
                break;
            }
        }
        if let Some(to) = switch_to.take() {
            let t = Instant::now();
            let report = session.stop_with(StopMode::KeepWindows)?;
            println!(
                "switch to {to:?} at t={:.1}s: stopped keeping windows {} in {} ms",
                begin.elapsed().as_secs_f64(),
                ids_text(&report.kept_window_tasks),
                t.elapsed().as_millis()
            );
            drop(session);
            let devices = device::discover(&adb)?;
            let d = device::find(&devices, &device_id).ok_or_else(|| Error::DeviceNotFound { wanted: device_id.clone() })?;
            endpoint = d.select_endpoint(to)?.clone();
            restore = report.kept_window_tasks;
            continue;
        }
        let ended = printer.stats.lock().unwrap().ended.clone();
        let tasks = session.window_tasks();
        if !tasks.is_empty() {
            println!("windows last seen on display {} (bottom first): {}", session.display_id(), tasks_text(&tasks));
        }
        let reconnect_left = end_at.saturating_duration_since(Instant::now());
        if ended == Some(EndReason::Disconnected) && args.reconnect && !reconnect_left.is_zero() {
            let lost_at = printer.stats.lock().unwrap().drop_at.unwrap_or_else(Instant::now);
            let report = session.stop()?;
            print_report(&report);
            drop(session);
            println!("reconnecting (up to {:.0} s)…", reconnect_left.as_secs_f64());
            let Some(next) = wait_for_endpoint(&adb, &device_id, args.device.as_deref(), args.options.transport, reconnect_left) else {
                println!("the phone did not come back within {:.0} s", reconnect_left.as_secs_f64());
                break (report, begin.elapsed().as_secs_f64());
            };
            println!("{} ready again {} ms after the drop", next.serial, lost_at.elapsed().as_millis());
            endpoint = next;
            restore = tasks.iter().map(|t| t.task_id).collect();
            printer.stats.lock().unwrap().drop_at = None;
            continue;
        }
        let elapsed = begin.elapsed().as_secs_f64();
        let t = Instant::now();
        let report = if args.keep_windows { session.stop_with(StopMode::KeepWindows)? } else { session.stop()? };
        if args.keep_windows {
            println!("stopped keeping windows in {} ms: {}", t.elapsed().as_millis(), ids_text(&report.kept_window_tasks));
        }
        drop(session);
        break (report, elapsed);
    };

    drop(desk_poll);
    if let Some(Err(e)) = printer.out.lock().unwrap().as_mut().map(|w| w.flush()) {
        printer.stats.lock().unwrap().write_error.get_or_insert_with(|| e.to_string());
    }
    let stats = printer.stats.lock().unwrap();
    println!(
        "summary: {elapsed:.1} s, {} frames ({:.1} fps avg), {} kbps avg, {} config(s), {sessions} session(s){}",
        stats.total_frames,
        stats.total_frames as f64 / elapsed.max(0.001),
        (stats.total_bytes as f64 * 8.0 / 1000.0 / elapsed.max(0.001)) as u64,
        stats.configs,
        match &args.out {
            Some(p) => format!(", wrote {} bytes to {}", stats.written, p.display()),
            None => String::new(),
        }
    );
    if args.options.audio {
        print_audio_stats(&stats);
    }
    if args.stats {
        // Frame times count from `printer.started`; the timeline from the first session's start.
        let from_us = (begin.map_or(0.0, |b| b.duration_since(printer.started).as_secs_f64()) + args.stats_from) * 1e6;
        let frames: Vec<(u64, u64, u64)> = stats.frames.iter().copied().filter(|f| f.0 as f64 >= from_us).collect();
        let skip = args.stats_from.ceil() as usize;
        print_frame_stats(&frames, fps_samples.get(skip.saturating_sub(1)..).unwrap_or(&[]));
    }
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

/// `--reconnect`: wait until the phone has a ready endpoint for `preference` again (or the serial
/// asked for with `--device`).
fn wait_for_endpoint(adb: &Adb, device_id: &str, wanted: Option<&str>, preference: TransportPreference, timeout: Duration) -> Option<Endpoint> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Ok(devices) = device::discover(adb)
            && let Some(d) = device::find(&devices, device_id)
        {
            let pick = match wanted.filter(|w| *w != device_id) {
                Some(serial) => d.endpoints.iter().find(|e| e.serial == serial && e.state == EndpointState::Ready),
                None => d.endpoint_for(preference),
            };
            if let Some(e) = pick {
                return Some(e.clone());
            }
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    None
}

fn ids_text(ids: &[i32]) -> String {
    if ids.is_empty() { "none".into() } else { ids.iter().map(i32::to_string).collect::<Vec<_>>().join(",") }
}

fn tasks_text(tasks: &[phonestra_core::tasks::WindowTask]) -> String {
    tasks
        .iter()
        .map(|t| match t.bounds {
            Some([l, tp, r, b]) => format!("{} {} [{l},{tp}][{r},{b}]", t.task_id, t.component.split('/').next().unwrap_or("")),
            None => format!("{} {}", t.task_id, t.component.split('/').next().unwrap_or("")),
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// Percentile (0–100) of sorted values.
fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let i = ((p / 100.0) * (sorted.len() - 1) as f64).round() as usize;
    sorted[i.min(sorted.len() - 1)]
}

/// `--stats`: frame rate, how evenly frames were delivered, and how late they were against their
/// capture time (pts). "Lateness" is each frame's (arrival − pts) minus the run's 1st percentile:
/// the delay beyond the steadiest path. A frame more than one 60 Hz period (16.7 ms) behind is
/// "late": on screen it would show as a stutter (the analogue of Phase 0's "skipped" count).
/// Arrival = when the demuxer read it (network + encoder); delivery = after the jitter buffer.
/// Phase 4d `--audio`: packets, bit rate, silences, and how much later than video (for the same
/// pts) audio is delivered. Both pts are the phone's CLOCK_MONOTONIC (PROTOCOL.md §9.2), so
/// `delivered − pts` differs between the streams only by their pipeline latencies.
fn print_audio_stats(stats: &Stats) {
    let a = &stats.audio;
    if a.len() < 2 {
        println!("audio: {} packet(s){}", a.len(), stats.audio_unavailable.as_ref().map(|w| format!(" ({w})")).unwrap_or_default());
        return;
    }
    let span_s = (a[a.len() - 1].0 - a[0].0) as f64 / 1e6;
    let bytes: usize = a.iter().map(|p| p.2).sum();
    let mut steps: Vec<u64> = a.windows(2).map(|w| w[1].1.saturating_sub(w[0].1)).collect();
    let gaps = steps.iter().filter(|&&d| d > 100_000).count();
    steps.sort_unstable();
    let median = |v: &[i64]| -> f64 {
        let mut v = v.to_vec();
        v.sort_unstable();
        v[v.len() / 2] as f64 / 1000.0
    };
    println!(
        "audio: {}; {} packets in {span_s:.1} s, {:.0} kbit/s avg, pts step median {:.1} ms, {gaps} silence gap(s) > 100 ms",
        stats.audio_config.as_deref().unwrap_or("no config"),
        a.len(),
        bytes as f64 * 8.0 / 1000.0 / (a.len() as f64 * steps[steps.len() / 2] as f64 / 1e6).max(0.001),
        steps[steps.len() / 2] as f64 / 1000.0,
    );
    let audio_lag: Vec<i64> = a.iter().map(|p| p.0 as i64 - p.1 as i64).collect();
    let video_lag: Vec<i64> = stats.frames.iter().map(|f| f.0 as i64 - f.1 as i64).collect();
    if video_lag.is_empty() {
        return;
    }
    let (am, vm) = (median(&audio_lag), median(&video_lag));
    let (amin, vmin) = (*audio_lag.iter().min().unwrap() as f64 / 1000.0, *video_lag.iter().min().unwrap() as f64 / 1000.0);
    println!(
        "audio vs video (delivered − pts, same phone clock): audio arrives {:.1} ms later than video (median; min-to-min {:.1} ms); spread: audio p90−p10 {:.1} ms",
        am - vm,
        amin - vmin,
        {
            let mut v = audio_lag.clone();
            v.sort_unstable();
            (v[v.len() * 9 / 10] - v[v.len() / 10]) as f64 / 1000.0
        }
    );
}

fn print_frame_stats(frames: &[(u64, u64, u64)], fps_samples: &[u64]) {
    if frames.len() < 10 {
        println!("stats: too few frames ({})", frames.len());
        return;
    }
    // fps: per-second counts, without the first second (startup) and empty seconds (static screen).
    let mut fps: Vec<f64> = fps_samples.iter().skip(1).filter(|&&f| f > 0).map(|&f| f as f64).collect();
    fps.sort_by(f64::total_cmp);
    let mut intervals: Vec<f64> = frames.windows(2).map(|w| (w[1].0.saturating_sub(w[0].0)) as f64 / 1000.0).collect();
    let mean = intervals.iter().sum::<f64>() / intervals.len() as f64;
    let sd = (intervals.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / intervals.len() as f64).sqrt();
    intervals.sort_by(f64::total_cmp);
    let median = percentile(&intervals, 50.0);
    let hiccups = intervals.iter().filter(|&&v| v > 2.0 * median.max(8.0)).count();
    let stalls = intervals.iter().filter(|&&v| v > 200.0).count();
    let lateness = |pick: fn(&(u64, u64, u64)) -> u64| -> Vec<f64> {
        let offsets: Vec<i64> = frames.iter().map(|f| pick(f) as i64 - f.1 as i64).collect();
        let mut sorted = offsets.clone();
        sorted.sort();
        let base = sorted[sorted.len() / 100];
        let mut late: Vec<f64> = offsets.iter().map(|o| (o - base) as f64 / 1000.0).collect();
        late.sort_by(f64::total_cmp);
        late
    };
    let arrival = lateness(|f| f.2);
    let delivery = lateness(|f| f.0);
    let late = |v: &[f64]| v.iter().filter(|&&x| x > 16.7).count();
    println!(
        "stats: fps median {:.0} (p10 {:.0}, max {:.0}) over {} s with frames; interval median {median:.1} ms, sd {sd:.1} ms, p95 {:.1}, p99 {:.1}, max {:.1}; hiccups (>2x median) {hiccups}, stalls (>200 ms) {stalls}",
        percentile(&fps, 50.0),
        percentile(&fps, 10.0),
        fps.last().copied().unwrap_or(0.0),
        fps.len(),
        percentile(&intervals, 95.0),
        percentile(&intervals, 99.0),
        intervals.last().copied().unwrap_or(0.0)
    );
    println!(
        "stats: lateness vs pts, arrival p50 {:.1} p95 {:.1} p99 {:.1} max {:.1} ms, late {} of {}; delivery p50 {:.1} p95 {:.1} p99 {:.1} max {:.1} ms, late {}",
        percentile(&arrival, 50.0),
        percentile(&arrival, 95.0),
        percentile(&arrival, 99.0),
        arrival.last().copied().unwrap_or(0.0),
        late(&arrival),
        frames.len(),
        percentile(&delivery, 50.0),
        percentile(&delivery, 95.0),
        percentile(&delivery, 99.0),
        delivery.last().copied().unwrap_or(0.0),
        late(&delivery)
    );
}

/// One timeline action. Failures are warnings: the stream goes on.
fn run_action(session: &Session, action: &Action, begin: Instant, has_video: bool, save_images: Option<&std::path::Path>, adb: &Adb, printer: &Printer) {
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
        Action::Tasks => {
            println!("windows at t={t:.1}s (tracked, bottom first): {}", tasks_text(&session.window_tasks()));
            Ok(())
        }
        Action::Restore(ids) => session.restore_windows(ids).map(|r| {
            println!(
                "restore at t={t:.1}s: {:?} back by DeX itself, {:?} moved, {:?} gone, {:?} failed; desk after {} ms, done after {} ms",
                r.restored_by_dex, r.moved, r.gone, r.failed, r.desk_ms, r.total_ms
            );
        }),
        Action::Drop(kind) => {
            printer.stats.lock().unwrap().drop_at = Some(Instant::now());
            let args: Vec<&str> = match kind {
                DropKind::Disconnect => vec!["disconnect", session.serial()],
                DropKind::KillServer => vec!["kill-server"],
            };
            println!("drop at t={t:.1}s: adb {}", args.join(" "));
            adb.run(&args, Duration::from_secs(10)).map(|_| ())
        }
        Action::Latency(n) => latency_probes(session, printer, *n, t),
        // Handled by `stream` (it ends this session).
        Action::SwitchTransport(_) => Ok(()),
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

/// `--latency-at`: `n` input→frame probes; input → phone → encoder → network → jitter buffer (the
/// Mac's decode and display are not included).
/// - With `--keyboard`: types `x`, then Backspace, alternately, into whatever has the focus (use
///   `--launch phonestra.spike/.TypeTestActivity`, a focused text field). The caret blinks every
///   ~0.5 s, which also makes frames, so each key goes out ~40 ms after a frame (just after a
///   blink) and the next frame within 400 ms counts as its answer.
/// - Without: a mouse hover move after 300 ms without frames. DeX's pointer is mostly not in the
///   captured picture (measured: 9 of 10 moves made no frame), so prefer keys.
fn latency_probes(session: &Session, printer: &Printer, n: u32, t: f64) -> Result<()> {
    let keys = session.key(&input::KeyEvent { code: 0x38, down: false, repeat: false, text: String::new(), modifiers: Default::default() }).is_ok();
    let mut got: Vec<f64> = Vec::new();
    let mut missed = 0;
    for i in 0..n {
        let before;
        let sent;
        if keys {
            // Right after a frame (a caret blink), or after 1.5 s without one.
            let start_count = printer.stats.lock().unwrap().total_frames;
            let deadline = Instant::now() + Duration::from_millis(1500);
            {
                let mut stats = printer.stats.lock().unwrap();
                while stats.total_frames == start_count && Instant::now() < deadline {
                    let left = deadline.saturating_duration_since(Instant::now());
                    stats = printer.wake.wait_timeout(stats, left).unwrap().0;
                }
            }
            std::thread::sleep(Duration::from_millis(40));
            let events = if i % 2 == 0 { input::synth::mac_us_char_events('x') } else { input::synth::mac_shortcut_events("backspace") }.unwrap_or_default();
            before = printer.stats.lock().unwrap().total_frames;
            sent = Instant::now();
            for e in &events {
                session.key(e)?;
            }
        } else {
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                let last = printer.stats.lock().unwrap().last_frame;
                let quiet_for = last.map_or(Duration::MAX, |l| l.elapsed());
                if quiet_for >= Duration::from_millis(300) || Instant::now() >= deadline {
                    break;
                }
                std::thread::sleep(Duration::from_millis(300) - quiet_for.min(Duration::from_millis(300)) + Duration::from_millis(5));
            }
            before = printer.stats.lock().unwrap().total_frames;
            sent = Instant::now();
            session.mouse_move(if i % 2 == 0 { 0.30 } else { 0.34 }, 0.55)?;
        }
        let limit = sent + if keys { Duration::from_millis(400) } else { Duration::from_secs(1) };
        let mut stats = printer.stats.lock().unwrap();
        while stats.total_frames == before && stats.ended.is_none() {
            let now = Instant::now();
            if now >= limit {
                break;
            }
            stats = printer.wake.wait_timeout(stats, limit - now).unwrap().0;
        }
        if stats.total_frames > before {
            got.push(stats.last_frame.map_or(0.0, |l| l.duration_since(sent).as_secs_f64() * 1000.0));
        } else {
            missed += 1;
        }
    }
    got.sort_by(f64::total_cmp);
    println!(
        "latency at t={t:.1}s ({}): {} probes, input -> frame delivered: median {:.1} ms, p90 {:.1}, min {:.1}, max {:.1}; {missed} without a frame",
        if keys { "keys" } else { "hover" },
        got.len(),
        percentile(&got, 50.0),
        percentile(&got, 90.0),
        got.first().copied().unwrap_or(0.0),
        got.last().copied().unwrap_or(0.0)
    );
    Ok(())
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
        "stop report: server_exited_cleanly={} display_removed={:?} settings_restored={} helper_exited_cleanly={:?} kept_window_tasks={}",
        r.server_exited_cleanly,
        r.display_removed,
        r.settings_restored,
        r.helper_exited_cleanly,
        ids_text(&r.kept_window_tasks)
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
    fn parses_phase4b_options() {
        let a = args(&[
            "--transport", "wifi", "--reconnect", "--keep-windows", "--stats", "--restore-tasks", "1425,1426, 1427", "--restore-at",
            "9:7,8", "--tasks-at", "3", "--drop-at", "5:disconnect", "--drop-at", "6:kill-server", "--latency-at", "4:20",
            "--bit-rate", "12000000", "--jitter-ms", "50", "--close-windows-on-loss",
        ])
        .unwrap();
        assert_eq!(a.options.transport, TransportPreference::Wifi);
        assert!(a.reconnect && a.keep_windows && a.stats && !a.options.keep_windows_on_loss);
        assert_eq!(a.options.restore_tasks, vec![1425, 1426, 1427]);
        assert_eq!((a.options.bit_rate, a.options.wifi_bit_rate), (12_000_000, Some(12_000_000)), "explicit: every transport");
        assert_eq!((a.options.jitter_buffer_ms, a.options.wifi_jitter_buffer_ms), (50, Some(50)));
        assert_eq!(
            a.actions,
            vec![
                (3.0, Action::Tasks),
                (4.0, Action::Latency(20)),
                (5.0, Action::Drop(DropKind::Disconnect)),
                (6.0, Action::Drop(DropKind::KillServer)),
                (9.0, Action::Restore(vec![7, 8])),
            ]
        );
        let d = args(&[]).unwrap();
        assert_eq!((d.options.transport, d.options.wifi_bit_rate, d.options.wifi_jitter_buffer_ms), (TransportPreference::Auto, None, None));
        assert!(d.options.keep_windows_on_loss && !d.reconnect && !d.keep_windows);
        assert!(args(&["--transport", "bluetooth"]).is_err());
        assert!(args(&["--drop-at", "5:unplug"]).is_err());
        assert!(args(&["--restore-tasks", "1,x"]).is_err());
    }

    #[test]
    fn chooses_endpoint_by_transport() {
        let ep = |s: &str, t, st| Endpoint { serial: s.into(), transport: t, state: st };
        let tls = "adb-R5CX00TEST01-gQ7xYz._adb-tls-connect._tcp";
        let devices = vec![Device {
            id: "R5CX00TEST01".into(),
            model: "SM-S928B".into(),
            endpoints: vec![ep("R5CX00TEST01", Transport::Usb, EndpointState::Ready), ep(tls, Transport::Wifi, EndpointState::Ready)],
        }];
        assert_eq!(choose_endpoint(&devices, None, TransportPreference::Wifi).unwrap().serial, tls);
        assert_eq!(choose_endpoint(&devices, None, TransportPreference::Usb).unwrap().serial, "R5CX00TEST01");
        assert_eq!(choose_endpoint(&devices, Some("R5CX00TEST01"), TransportPreference::Wifi).unwrap().serial, tls, "the phone's id + a transport");
        assert_eq!(choose_endpoint(&devices, Some(tls), TransportPreference::Usb).unwrap().serial, tls, "a serial wins");
        assert_eq!(ids_text(&[1, 2]), "1,2");
        assert_eq!(ids_text(&[]), "none");
        assert_eq!(percentile(&[1.0, 2.0, 3.0, 4.0, 5.0], 50.0), 3.0);
        assert_eq!(percentile(&[], 50.0), 0.0);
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
        assert_eq!(choose_endpoint(&devices, None, TransportPreference::Auto).unwrap().serial, "R5CX00TEST01");
        assert_eq!(choose_endpoint(&devices, Some("R5CX00TEST01"), TransportPreference::Auto).unwrap().serial, "R5CX00TEST01");
        assert_eq!(choose_endpoint(&devices, Some("10.0.0.2:5555"), TransportPreference::Auto).unwrap().serial, "10.0.0.2:5555");
        assert!(matches!(choose_endpoint(&devices, Some("nope"), TransportPreference::Auto), Err(Error::DeviceNotFound { .. })));
        assert!(matches!(choose_endpoint(&[], None, TransportPreference::Auto), Err(Error::DeviceNotFound { .. })));
        let two = vec![phone.clone(), Device { id: "B".into(), ..phone }];
        assert!(matches!(choose_endpoint(&two, None, TransportPreference::Auto), Err(Error::InvalidArgument(_))));
    }
}
