//! Phonestra for Windows and Linux (D-028, Phase 5): the phone's DeX desktop in a GTK 4 window.
//!
//! Step 1: find the phone adb sees (USB, or Wi-Fi when adb is already connected), show its DeX
//! desktop, and send it the keyboard and mouse. When a session ends, look for the phone again.
//! Closing the window stops the session first, so the phone's settings are always put back.
//! Sound, clipboard, files, presets and the phone's own screen come in the next steps; the Mac
//! keeps its native Swift app.
//!
//! Threads: GTK's main thread (window, input); `phonestra-connect` (discovery and the session's
//! life); the core's own threads, whose events feed GStreamer directly and the window through a
//! channel polled every 50 ms.

// A packaged Windows app has no console window; it logs to a file (`phonestra-gtk.log`).
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod input;
mod video;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use gst::prelude::*;
use gtk::prelude::*;
use gtk::{gio, glib};

use phonestra_core::adb::Adb;
use phonestra_core::device::{self, TransportPreference};
use phonestra_core::input::KeyboardConfig;
use phonestra_core::log::{self, Level, LogSink};
use phonestra_core::resources::{self, ResourceLocator, Resources};
use phonestra_core::session::{self, EndReason, Session, SessionEvent, SessionListener, SessionOptions};
use phonestra_core::video::VideoCodec;

const APP_ID: &str = "io.filtri.phonestra.gtk";
/// How often to look for a phone while none is ready.
const RETRY: Duration = Duration::from_secs(2);
const NO_PHONE: &str = "Connect your phone with a USB cable.\nUSB debugging must be on (Settings › Developer options).";

/// What the other threads tell the window.
enum Ui {
    Status(String),
    Streaming { device: String },
    VideoSize(u32, u32),
}

/// Shared by the main thread, the connection thread and the core's threads.
#[derive(Default)]
struct Shared {
    session: Mutex<Option<Arc<Session>>>,
    video_size: Mutex<Option<(u32, u32)>>,
    quit: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

struct Target(Arc<Shared>);

impl input::Target for Target {
    fn session(&self) -> Option<Arc<Session>> {
        lock(&self.0.session).clone()
    }
    fn video_size(&self) -> Option<(u32, u32)> {
        *lock(&self.0.video_size)
    }
}

/// The core's events: video straight into GStreamer, the rest to the window or the connection
/// thread.
struct Listener {
    shared: Arc<Shared>,
    video: Arc<video::Video>,
    ui: Mutex<Sender<Ui>>,
    ended: Mutex<Sender<EndReason>>,
}

impl SessionListener for Listener {
    fn on_event(&self, event: SessionEvent) {
        match event {
            SessionEvent::VideoFrame(frame) => self.video.frame(&frame),
            SessionEvent::VideoConfig(config) => {
                *lock(&self.shared.video_size) = Some((config.width, config.height));
                self.video.config(&config);
                let _ = lock(&self.ui).send(Ui::VideoSize(config.width, config.height));
            }
            SessionEvent::Connected { device_name, .. } => {
                let _ = lock(&self.ui).send(Ui::Streaming { device: device_name });
            }
            SessionEvent::Ended(reason) => {
                let _ = lock(&self.ended).send(reason);
            }
            _ => {} // sound, clipboard: next steps
        }
    }
}

/// Log lines to stderr and to `phonestra-gtk.log` in the state folder (restarted when it
/// passes [`LOG_MAX_BYTES`]), as the Mac app keeps `phonestra.log`.
struct Sink {
    start: Instant,
    file: Option<Mutex<std::fs::File>>,
}

const LOG_FILE: &str = "phonestra-gtk.log";
const LOG_MAX_BYTES: u64 = 4 * 1024 * 1024;

impl Sink {
    fn new() -> Sink {
        let file = resources::default_state_dir().and_then(|dir| {
            std::fs::create_dir_all(&dir).ok()?;
            let path = dir.join(LOG_FILE);
            let big = std::fs::metadata(&path).is_ok_and(|m| m.len() > LOG_MAX_BYTES);
            std::fs::OpenOptions::new().create(true).append(!big).write(true).truncate(big).open(path).ok()
        });
        Sink { start: Instant::now(), file: file.map(Mutex::new) }
    }
}

impl LogSink for Sink {
    fn log(&self, level: Level, message: &str) {
        let line = format!("[{:8.3}] {}: {message}", self.start.elapsed().as_secs_f64(), level.as_str());
        eprintln!("{line}");
        if let Some(file) = &self.file {
            use std::io::Write;
            let _ = writeln!(lock(file), "{line}");
        }
    }
}

/// Packaged (Windows): GStreamer sits beside the app as an installation prefix, `bin/` with the
/// app and the DLLs, `lib/gstreamer-1.0/` with the plugins (`scripts/package-windows.sh`).
/// Point GStreamer there, with its plugin registry in Phonestra's state folder,
/// so another GStreamer on the computer is never mixed in. Nothing to do in development, where
/// there's no such folder.
fn use_bundled_gstreamer() {
    let Some(prefix) = std::env::current_exe().ok().and_then(|exe| exe.parent()?.parent().map(PathBuf::from)) else { return };
    let plugins = prefix.join("lib").join("gstreamer-1.0");
    if !plugins.is_dir() {
        return;
    }
    let registry = resources::default_state_dir().map(|d| d.join("gstreamer-registry.bin"));
    // SAFETY: the first thing main does, before any other thread exists.
    unsafe {
        std::env::set_var("GST_PLUGIN_SYSTEM_PATH", &plugins);
        std::env::remove_var("GST_PLUGIN_PATH");
        // The scanner would sit in libexec\, away from the DLLs in bin\: load plugins in-process.
        std::env::set_var("GST_REGISTRY_FORK", "no");
        if let Some(registry) = registry {
            std::env::set_var("GST_REGISTRY", registry);
        }
    }
}

/// `PHONESTRA_SELFTEST=1`: check GStreamer, the elements the app needs, the decoders and the
/// app's files, print what was found, and exit (0 when all is there). For the Windows package's
/// CI run and for trying a new installation.
fn self_test() -> glib::ExitCode {
    let mut ok = true;
    println!("Phonestra (GTK) {}: GTK {}.{}.{}, {}", phonestra_core::VERSION, gtk::major_version(), gtk::minor_version(), gtk::micro_version(), gst::version_string());
    for name in ["appsrc", "decodebin", "videoconvert", "gtk4paintablesink", "h264parse", "h265parse"] {
        let found = gst::ElementFactory::find(name).is_some();
        ok &= found;
        println!("element {name}: {}", if found { "ok" } else { "MISSING" });
    }
    for codec in [VideoCodec::H265, VideoCodec::H264] {
        println!("{codec:?} decoders: {}", video::decoders_for(codec).join(", "));
    }
    let decoder = !video::decoders_for(VideoCodec::H264).is_empty() || !video::decoders_for(VideoCodec::H265).is_empty();
    println!("codec the app would ask for: {:?}", video::best_codec());
    match ResourceLocator::new(bundle_dir()).with_state_dir(resources::default_state_dir()).locate() {
        Ok(r) => println!("files: adb {}, server {}, helper {}", r.adb.display(), r.server.display(), r.helper.as_ref().map_or("none".into(), |p| p.display().to_string())),
        // adb may be missing on a fresh computer (the app can't download it yet): a note, not a failure.
        Err(e) => println!("files: {e}"),
    }
    // No decoder is its own result (exit code 2): a Windows Server without a graphics card or
    // Media Foundation, like GitHub's CI machines, has none, while a Windows 10/11 PC does.
    let (text, code) = match (ok, decoder) {
        (false, _) => ("self-test: FAILED", glib::ExitCode::FAILURE),
        (true, false) => ("self-test: ok, but no H.264/H.265 decoder on this computer (no graphics card, or no Media Foundation)", glib::ExitCode::from(2)),
        (true, true) => ("self-test: ok", glib::ExitCode::SUCCESS),
    };
    println!("{text}");
    code
}

fn main() -> glib::ExitCode {
    use_bundled_gstreamer();
    log::set_sink(Box::new(Sink::new()));
    log::set_level(if std::env::var_os("PHONESTRA_DEBUG").is_some() { Level::Debug } else { Level::Info });
    if let Err(e) = gst::init() {
        phonestra_core::error!("GStreamer did not start: {e}");
        return glib::ExitCode::FAILURE;
    }
    video::avoid_frame_holding_decoders();
    if std::env::var_os("PHONESTRA_SELFTEST").is_some() {
        return self_test();
    }
    phonestra_core::info!("Phonestra (GTK) {}: GTK {}.{}.{}, {}", phonestra_core::VERSION, gtk::major_version(), gtk::minor_version(), gtk::micro_version(), gst::version_string());
    let app = gtk::Application::builder().application_id(APP_ID).flags(gio::ApplicationFlags::NON_UNIQUE).build();
    app.connect_activate(build_window);
    app.run_with_args::<&str>(&[])
}

fn build_window(app: &gtk::Application) {
    let status = gtk::Label::new(Some("Starting…"));
    status.set_wrap(true);
    status.set_justify(gtk::Justification::Center);
    status.set_halign(gtk::Align::Center);
    status.set_valign(gtk::Align::Center);
    status.add_css_class("status");
    let overlay = gtk::Overlay::new();
    let window = gtk::ApplicationWindow::builder().application(app).title("Phonestra").default_width(1280).default_height(800).child(&overlay).build();
    let css = gtk::CssProvider::new();
    css.load_from_string("window, picture { background: black; } .status { color: #ddd; font-size: 15pt; }");
    gtk::style_context_add_provider_for_display(&gtk::prelude::WidgetExt::display(&window), &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);

    let (video, paintable) = match video::Video::new() {
        Ok(v) => v,
        Err(e) => {
            phonestra_core::error!("video: {e}");
            status.set_text(&format!("Phonestra can't show video: {e}.\nInstall GStreamer with its base, good and bad plugins and the GTK 4 plugin."));
            overlay.set_child(Some(&status));
            window.present();
            return;
        }
    };
    let video = Arc::new(video);
    let picture = gtk::Picture::for_paintable(&paintable);
    picture.set_content_fit(gtk::ContentFit::Contain);
    picture.set_can_shrink(true);
    picture.set_focusable(true);
    overlay.set_child(Some(&picture));
    overlay.add_overlay(&status);

    let shared = Arc::new(Shared::default());
    input::attach(&window, &picture, Rc::new(Target(shared.clone())));

    // GStreamer's errors and warnings go to the log.
    let bus_watch = video.pipeline().bus().and_then(|bus| {
        bus.add_watch_local(|_, message| {
            match message.view() {
                gst::MessageView::Error(e) => phonestra_core::error!("video: {} ({:?})", e.error(), e.debug()),
                gst::MessageView::Warning(w) => phonestra_core::warn!("video: {} ({:?})", w.error(), w.debug()),
                _ => {}
            }
            glib::ControlFlow::Continue
        })
        .ok()
    });

    // Messages from the other threads, every 50 ms.
    let (ui_tx, ui_rx) = mpsc::channel::<Ui>();
    // Development: PHONESTRA_SNAPSHOT=<file.png> saves the window's content 3 s after the first
    // picture, or 4 s after the start when no picture comes (no phone, as on CI): the video, or
    // GTK's own drawing, checked without a screenshot of the whole screen.
    let mut snapshot_to = std::env::var_os("PHONESTRA_SNAPSHOT").map(PathBuf::from);
    if let Some(path) = snapshot_to.clone() {
        let overlay = overlay.clone();
        let video_seen = shared.clone();
        glib::timeout_add_local_once(Duration::from_secs(4), move || {
            if lock(&video_seen.video_size).is_none() {
                save_snapshot(&overlay, &path);
            }
        });
    }
    {
        let window = window.clone();
        let status = status.clone();
        let overlay = overlay.clone();
        let mut last_tick = Instant::now();
        glib::timeout_add_local(Duration::from_millis(50), move || {
            // A late tick means the main thread was busy (input waits for it too).
            let late = last_tick.elapsed().saturating_sub(Duration::from_millis(50));
            if late > Duration::from_millis(100) {
                phonestra_core::debug!("ui: the main thread was busy for {} ms", late.as_millis());
            }
            last_tick = Instant::now();
            while let Ok(message) = ui_rx.try_recv() {
                match message {
                    Ui::Status(text) => {
                        status.set_text(&text);
                        status.set_visible(true);
                        window.set_title(Some("Phonestra"));
                    }
                    Ui::Streaming { device } => {
                        status.set_visible(false);
                        window.set_title(Some(&format!("Phonestra — {device}")));
                    }
                    Ui::VideoSize(w, h) => {
                        phonestra_core::debug!("ui: video {w}x{h}");
                        if let Some(path) = snapshot_to.take() {
                            let overlay = overlay.clone();
                            glib::timeout_add_local_once(Duration::from_secs(3), move || save_snapshot(&overlay, &path));
                        }
                    }
                }
            }
            glib::ControlFlow::Continue
        });
    }

    let connection: Rc<RefCell<Option<JoinHandle<()>>>> = Rc::default();
    let codec = video::best_codec();
    match std::thread::Builder::new().name("phonestra-connect".into()).spawn({
        let shared = shared.clone();
        let video = video.clone();
        move || connection_thread(shared, video, ui_tx, codec)
    }) {
        Ok(handle) => *connection.borrow_mut() = Some(handle),
        Err(e) => status.set_text(&format!("Phonestra could not start: {e}")),
    }

    // Development: PHONESTRA_CLOSE_AFTER=<seconds> closes the window as the user would (the
    // session stops properly), for unattended test runs. (A Unix signal handler would need the
    // glib-unix crate; a session killed instead is repaired at the next start.)
    if let Some(secs) = std::env::var("PHONESTRA_CLOSE_AFTER").ok().and_then(|v| v.parse::<u32>().ok()) {
        let window = window.clone();
        glib::timeout_add_local_once(Duration::from_secs(u64::from(secs)), move || {
            phonestra_core::info!("PHONESTRA_CLOSE_AFTER: closing");
            window.close();
        });
    }

    // Closing: the connection thread stops the session (the phone's settings come back), then
    // the video pipeline goes.
    window.connect_close_request(move |_| {
        shared.quit.store(true, Ordering::SeqCst);
        if let Some(handle) = connection.borrow_mut().take() {
            let _ = handle.join();
        }
        video.shutdown();
        let _ = &bus_watch;
        glib::Propagation::Proceed
    });
    window.present();
}

/// Render `widget` as it is on screen into a PNG (PHONESTRA_SNAPSHOT, development).
fn save_snapshot(widget: &impl IsA<gtk::Widget>, path: &std::path::Path) {
    let (w, h) = (widget.width(), widget.height());
    let paintable = gtk::WidgetPaintable::new(Some(widget));
    let snapshot = gtk::Snapshot::new();
    paintable.snapshot(&snapshot, f64::from(w), f64::from(h));
    let (Some(node), Some(native)) = (snapshot.to_node(), widget.native()) else {
        phonestra_core::warn!("snapshot: nothing to render yet");
        return;
    };
    let Some(renderer) = native.renderer() else { return };
    match renderer.render_texture(&node, None).save_to_png(path) {
        Ok(()) => phonestra_core::info!("snapshot: {w}x{h} saved to {}", path.display()),
        Err(e) => phonestra_core::warn!("snapshot: {e}"),
    }
}

/// Where the app's own copies of the server, helper and APK are: next to the executable once
/// packaged; in development the core finds the repository's.
fn bundle_dir() -> Option<PathBuf> {
    std::env::current_exe().ok().and_then(|exe| exe.parent().map(PathBuf::from)).filter(|dir| dir.join("scrcpy-server").is_file())
}

/// Sleep up to `d`, or less if the app is quitting. True when it is.
fn pause(shared: &Shared, d: Duration) -> bool {
    let until = Instant::now() + d;
    while Instant::now() < until {
        if shared.quit.load(Ordering::SeqCst) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    shared.quit.load(Ordering::SeqCst)
}

fn connection_thread(shared: Arc<Shared>, video: Arc<video::Video>, ui: Sender<Ui>, codec: VideoCodec) {
    let status = |text: String| {
        let _ = ui.send(Ui::Status(text));
    };
    let state_dir = resources::default_state_dir();
    let resources: Resources = loop {
        match ResourceLocator::new(bundle_dir()).with_state_dir(state_dir.clone()).locate() {
            Ok(r) => break r,
            Err(e) => {
                status(format!("Phonestra needs adb: {e}"));
                if pause(&shared, Duration::from_secs(5)) {
                    return;
                }
            }
        }
    };
    let adb = Adb::new(resources.adb.clone());
    let (ended_tx, ended_rx) = mpsc::channel();
    let listener: Arc<dyn SessionListener> = Arc::new(Listener { shared: shared.clone(), video: video.clone(), ui: Mutex::new(ui.clone()), ended: Mutex::new(ended_tx) });
    let mut last_status = String::new();
    loop {
        if shared.quit.load(Ordering::SeqCst) {
            return;
        }
        let ready = device::discover(&adb).unwrap_or_default().into_iter().find(|d| d.select_endpoint(TransportPreference::Auto).is_ok());
        let Some(phone) = ready else {
            if last_status != NO_PHONE {
                status(NO_PHONE.to_string());
                last_status = NO_PHONE.to_string();
            }
            if pause(&shared, RETRY) {
                return;
            }
            continue;
        };
        last_status.clear();
        // A session that was killed (not stopped) left a phone setting changed: put it back.
        if let Some(dir) = &state_dir
            && session::pending_repairs(dir).is_ok_and(|p| !p.is_empty())
        {
            match session::repair_settings(&adb, dir) {
                Ok(n) => phonestra_core::info!("repair: {n} setting(s) put back from an earlier session"),
                Err(e) => phonestra_core::warn!("repair: {e}"),
            }
        }
        status(format!("Connecting to {}…", phone.model));
        video.reset();
        while ended_rx.try_recv().is_ok() {} // an earlier session's end
        let options = SessionOptions {
            state_dir: state_dir.clone(),
            keyboard: input::platform().map(KeyboardConfig::default_for),
            // As the Mac app: the phone's own screen off while connected, and the phone helper
            // running, which sets the keyboard's layout on the phone (SET_KEYBOARD_LAYOUT) and
            // later serves the window list.
            screen_off: true,
            app_info: true,
            codec,
            ..SessionOptions::default()
        };
        let session = match Session::start_on_device(&adb, &resources, &phone, options, listener.clone()) {
            Ok(s) => Arc::new(s),
            Err(e) => {
                phonestra_core::warn!("connect: {e}");
                status(format!("Could not connect to {}: {e}", phone.model));
                if pause(&shared, Duration::from_secs(3)) {
                    return;
                }
                continue;
            }
        };
        *lock(&shared.session) = Some(session.clone());
        let reason = loop {
            match ended_rx.recv_timeout(Duration::from_millis(200)) {
                Ok(reason) => break Some(reason),
                Err(RecvTimeoutError::Timeout) if !shared.quit.load(Ordering::SeqCst) => {}
                Err(_) => break None,
            }
        };
        lock(&shared.session).take();
        *lock(&shared.video_size) = None;
        if let Err(e) = session.stop() {
            phonestra_core::warn!("stop: {e}"); // the core logs the stop report itself
        }
        if shared.quit.load(Ordering::SeqCst) {
            return;
        }
        status(match reason {
            Some(EndReason::Stopped) | None => "Disconnected.".to_string(),
            Some(r) => format!("The connection ended ({r:?}). Looking for the phone…"),
        });
        if pause(&shared, RETRY) {
            return;
        }
    }
}
