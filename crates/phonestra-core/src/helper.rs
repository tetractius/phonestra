//! Phonestra's phone helper and companion APK (Phase 3, D-021; protocol in PROTOCOL.md §8).
//!
//! [`Helper::start`] (called by the session on a background thread once the server is up):
//! 1. install or update the companion APK `io.filtri.phonestra.clipboard` when the phone's copy
//!    is missing or differs from the bundled one (versionCode and the installed `base.apk`'s
//!    SHA-256); on a signature mismatch or a downgrade, uninstall and install (it holds no data);
//! 2. push the helper jar to a cache named after its SHA-256 (only when missing), copy it to
//!    [`DEVICE_HELPER_PATH`] (as for the server, PROTOCOL.md §2.1);
//! 3. start `adb shell CLASSPATH=… app_process / io.filtri.phonestra.helper.Main <version> <socket>
//!    [--no-clipboard]` (the flag when the session wants app info but not the image clipboard; the
//!    APK is then not installed either);
//! 4. `adb forward tcp:0 localabstract:phonestra_helper_<scid>`, connect, read HELLO (retrying for
//!    up to 5 s: adb accepts a forward connection even before the helper listens), then remove the
//!    forward; the connection survives that, as scrcpy's do (`C/server.c:716-718`).
//!
//! [`Link`] is the connection itself: a reader thread for the helper's frames and blocking
//! requests. It works on any `TcpStream`, which is how the unit tests drive it.

use std::collections::VecDeque;
use std::hash::Hasher;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::path::Path;
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle, ThreadId};
use std::time::{Duration, Instant};

use crate::adb::{Adb, shell_quote};
use crate::resources::{APK_PACKAGE, APK_SHA256, APK_VERSION_CODE, DEVICE_HELPER_PATH, HELPER_SHA256, HELPER_VERSION};
use crate::{Error, Result};

/// PROTOCOL.md §8, carried in HELLO. Must equal the helper's `Main.PROTOCOL_VERSION`
/// (manifest.toml `[phone_helper] protocol_version`; unit-tested). 2 = Phase 4: APP_INFO and the
/// `--no-clipboard` argument.
pub const PROTOCOL_VERSION: u32 = 2;
/// Largest image either way (D-021). The helper skips bigger phone clips with a RESULT error.
pub const MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;
/// How long [`crate::session::Session::set_clipboard_image`] waits for the helper's RESULT once
/// the image is written: the paste key travels on scrcpy's socket, so it must not overtake the
/// image on ours.
pub const SET_CLIP_IMAGE_TIMEOUT: Duration = Duration::from_secs(2);
/// How long [`Link::app_info`] waits for the helper's answer (cold icon loads take ~0.1–0.5 s).
pub const APP_INFO_TIMEOUT: Duration = Duration::from_secs(5);
/// Most packages in one APP_INFO request (u16 count on the wire; far more than any display holds).
pub const APP_INFO_MAX_PACKAGES: usize = 256;

// Frame types (PROTOCOL.md §8).
pub(crate) const HELLO: u8 = 1;
pub(crate) const CLIP_IMAGE: u8 = 2;
pub(crate) const SET_CLIP_IMAGE: u8 = 3;
pub(crate) const SET_KEYBOARD_LAYOUT: u8 = 4;
pub(crate) const RESULT: u8 = 5;
pub(crate) const APP_INFO: u8 = 6;
pub(crate) const APP_INFO_REPLY: u8 = 7;

/// An image plus its mime header; larger frames are a protocol error.
const MAX_FRAME: usize = MAX_IMAGE_BYTES + 1 + 255;
const HELPER_CLASS: &str = "io.filtri.phonestra.helper.Main";
/// Third helper argument: don't watch the phone's clipboard (PROTOCOL.md §8, protocol 2).
const NO_CLIPBOARD_ARG: &str = "--no-clipboard";
/// Connect + HELLO, retried (PROTOCOL.md §8).
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const CONNECT_RETRY_DELAY: Duration = Duration::from_millis(100);
/// `adb install` of a ~15 kB APK; generous for Play Protect's scan and Wi-Fi.
const INSTALL_TIMEOUT: Duration = Duration::from_secs(120);
/// After its socket closes, the helper gets this long to exit before it is killed.
const EXIT_WAIT: Duration = Duration::from_secs(1);
/// A request write that blocks this long means the helper stopped reading.
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
const LOG_TAIL_LINES: usize = 20;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// `phonestra_helper_<scid as %08x>` (PROTOCOL.md §8).
pub fn socket_name(scid: u32) -> String {
    format!("phonestra_helper_{scid:08x}")
}

/// The argument vector after `adb` that starts the helper (PROTOCOL.md §8). Without `clipboard`
/// the helper doesn't watch the phone's clipboard (it then only answers requests).
pub fn adb_args(serial: &str, socket_name: &str, clipboard: bool) -> Vec<String> {
    let mut args: Vec<String> = [
        "-s",
        serial,
        "shell",
        &format!("CLASSPATH={DEVICE_HELPER_PATH}"),
        "app_process",
        "/",
        HELPER_CLASS,
        HELPER_VERSION,
        socket_name,
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    if !clipboard {
        args.push(NO_CLIPBOARD_ARG.into());
    }
    args
}

/// One app's label and icon, from APP_INFO (PROTOCOL.md §8). `label` is empty and `icon_png`
/// empty for a package the phone doesn't know (or whose icon failed to draw).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AppInfo {
    pub package: String,
    pub label: String,
    /// PNG, square, the requested size, transparent outside the icon's shape.
    pub icon_png: Vec<u8>,
}

/// APP_INFO's payload: `u16 icon size, u16 count, count × (u8 length, package)`.
pub(crate) fn encode_app_info_request(packages: &[String], icon_px: u16) -> Result<Vec<u8>> {
    if packages.len() > APP_INFO_MAX_PACKAGES {
        return Err(Error::InvalidArgument(format!("{} packages in one APP_INFO request (at most {APP_INFO_MAX_PACKAGES})", packages.len())));
    }
    let mut out = Vec::with_capacity(4 + packages.iter().map(|p| 1 + p.len()).sum::<usize>());
    out.extend_from_slice(&icon_px.to_be_bytes());
    out.extend_from_slice(&(packages.len() as u16).to_be_bytes());
    for p in packages {
        if p.is_empty() || p.len() > 255 {
            return Err(Error::InvalidArgument(format!("package name {p:?} is empty or too long")));
        }
        out.push(p.len() as u8);
        out.extend_from_slice(p.as_bytes());
    }
    Ok(out)
}

/// APP_INFO reply payload: `u16 count, count × (u8 package length, package, u16 label length,
/// label, u32 icon length, PNG)`.
pub(crate) fn parse_app_info_reply(payload: &[u8]) -> Result<Vec<AppInfo>> {
    let bad = |what: &str| Error::Protocol(format!("helper APP_INFO reply: {what}"));
    let mut at = 0usize;
    let mut take = |n: usize| -> Result<&[u8]> {
        let end = at.checked_add(n).filter(|&e| e <= payload.len()).ok_or_else(|| bad("cut off"))?;
        let part = &payload[at..end];
        at = end;
        Ok(part)
    };
    let count = u16::from_be_bytes(take(2)?.try_into().expect("2 bytes")) as usize;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let n = take(1)?[0] as usize;
        let package = String::from_utf8_lossy(take(n)?).into_owned();
        let n = u16::from_be_bytes(take(2)?.try_into().expect("2 bytes")) as usize;
        let label = String::from_utf8_lossy(take(n)?).into_owned();
        let n = u32::from_be_bytes(take(4)?.try_into().expect("4 bytes")) as usize;
        let icon_png = take(n)?.to_vec();
        out.push(AppInfo { package, label, icon_png });
    }
    if at != payload.len() {
        return Err(bad("trailing bytes"));
    }
    Ok(out)
}

/// A cheap fingerprint for echo suppression: length + SipHash with fixed keys (stable within the
/// process). Not a security boundary.
pub(crate) fn image_fingerprint(data: &[u8]) -> (usize, u64) {
    let mut h = std::hash::DefaultHasher::new();
    h.write(data);
    (data.len(), h.finish())
}

/// What may go into SET_CLIP_IMAGE: an `image/…` type of at most 255 bytes, 1 byte to 20 MB.
pub fn check_image(mime: &str, data: &[u8]) -> Result<()> {
    if !mime.starts_with("image/") || mime.len() > 255 || !mime.is_ascii() {
        return Err(Error::InvalidArgument(format!("\"{mime}\" is not an image type")));
    }
    if data.is_empty() {
        return Err(Error::InvalidArgument("the image is empty".into()));
    }
    if data.len() > MAX_IMAGE_BYTES {
        return Err(Error::InvalidArgument(format!("the image has {} bytes; at most {MAX_IMAGE_BYTES} go to the phone", data.len())));
    }
    Ok(())
}

// ---- frames ------------------------------------------------------------------------------------

/// A frame from the helper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Frame {
    Hello { protocol: u32, version: String },
    ClipImage { mime: String, data: Vec<u8> },
    /// `request` is the type it answers (SET_CLIP_IMAGE, SET_KEYBOARD_LAYOUT, APP_INFO when the
    /// whole request failed, or CLIP_IMAGE for a phone image that was skipped).
    Result { request: u8, ok: bool, message: String },
    /// The answer to APP_INFO, in the request's order.
    AppInfo(Vec<AppInfo>),
    /// A type this core doesn't know: its payload was skipped (PROTOCOL.md §8).
    Unknown(u8),
}

/// `u8 type, u32 length, parts…` (big-endian). Tests only: [`Link`] writes the parts directly.
#[cfg(test)]
pub(crate) fn encode_frame(kind: u8, parts: &[&[u8]]) -> Vec<u8> {
    let len: usize = parts.iter().map(|p| p.len()).sum();
    let mut out = Vec::with_capacity(5 + len);
    out.push(kind);
    out.extend_from_slice(&(len as u32).to_be_bytes());
    for p in parts {
        out.extend_from_slice(p);
    }
    out
}

/// One frame, or `None` on a clean end of stream before it.
pub(crate) fn read_frame<R: Read>(r: &mut R) -> Result<Option<Frame>> {
    let mut kind = [0u8; 1];
    loop {
        match r.read(&mut kind) {
            Ok(0) => return Ok(None),
            Ok(_) => break,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e.into()),
        }
    }
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_FRAME {
        return Err(Error::Protocol(format!("helper frame of type {} is {len} bytes long", kind[0])));
    }
    let short = |what: &str| Error::Protocol(format!("helper {what} frame too short ({len} bytes)"));
    match kind[0] {
        CLIP_IMAGE => {
            // Read the header, then the image straight into its own buffer (up to 20 MB).
            if len < 1 {
                return Err(short("CLIP_IMAGE"));
            }
            let mut mime_len = [0u8; 1];
            r.read_exact(&mut mime_len)?;
            let mime_len = usize::from(mime_len[0]);
            if 1 + mime_len > len {
                return Err(short("CLIP_IMAGE"));
            }
            let mut mime = vec![0u8; mime_len];
            r.read_exact(&mut mime)?;
            let mut data = vec![0u8; len - 1 - mime_len];
            r.read_exact(&mut data)?;
            Ok(Some(Frame::ClipImage { mime: String::from_utf8_lossy(&mime).into_owned(), data }))
        }
        APP_INFO_REPLY => {
            let mut payload = vec![0u8; len];
            r.read_exact(&mut payload)?;
            Ok(Some(Frame::AppInfo(parse_app_info_reply(&payload)?)))
        }
        HELLO | RESULT => {
            let mut payload = vec![0u8; len];
            r.read_exact(&mut payload)?;
            if kind[0] == HELLO {
                if len < 4 {
                    return Err(short("HELLO"));
                }
                let protocol = u32::from_be_bytes(payload[..4].try_into().expect("4 bytes"));
                Ok(Some(Frame::Hello { protocol, version: String::from_utf8_lossy(&payload[4..]).into_owned() }))
            } else {
                if len < 2 {
                    return Err(short("RESULT"));
                }
                Ok(Some(Frame::Result { request: payload[0], ok: payload[1] != 0, message: String::from_utf8_lossy(&payload[2..]).into_owned() }))
            }
        }
        other => {
            io::copy(&mut r.take(len as u64), &mut io::sink())?;
            Ok(Some(Frame::Unknown(other)))
        }
    }
}

// ---- the connection ----------------------------------------------------------------------------

/// Receives the phone's clipboard images (on the link's reader thread).
pub(crate) type ImageSink = Box<dyn Fn(String, Vec<u8>) + Send + 'static>;

#[derive(Default)]
struct Shared {
    results: Mutex<Results>,
    changed: Condvar,
    /// We closed the connection ([`Link::shutdown`]); otherwise its end is worth a warning.
    closing: AtomicBool,
}

#[derive(Default)]
struct Results {
    /// RESULTs received for SET_CLIP_IMAGE so far, and the latest one.
    image_answers: u64,
    image_answer: Option<(bool, String)>,
    /// Answers to APP_INFO so far (a reply, or a failed RESULT), and the latest one.
    app_answers: u64,
    app_answer: Option<std::result::Result<Vec<AppInfo>, String>>,
    /// The reader has stopped: nothing more will be answered.
    closed: bool,
}

/// The core's end of a helper connection (after HELLO).
pub(crate) struct Link {
    stream: TcpStream,
    writer: Mutex<TcpStream>,
    /// One SET_CLIP_IMAGE in flight: the next SET_CLIP_IMAGE RESULT is its answer (the helper
    /// handles them in order).
    image_request: Mutex<()>,
    /// One APP_INFO in flight, likewise.
    app_request: Mutex<()>,
    shared: Arc<Shared>,
    reader: Mutex<Option<JoinHandle<()>>>,
    reader_id: ThreadId,
}

impl Link {
    pub(crate) fn start(stream: TcpStream, on_image: ImageSink) -> Result<Link> {
        let writer = stream.try_clone()?;
        writer.set_write_timeout(Some(WRITE_TIMEOUT))?;
        let reader_stream = stream.try_clone()?;
        let shared = Arc::new(Shared::default());
        let handle = thread::Builder::new().name("phonestra-helper".into()).spawn({
            let shared = shared.clone();
            move || reader_thread(reader_stream, shared, on_image)
        })?;
        let reader_id = handle.thread().id();
        Ok(Link { stream, writer: Mutex::new(writer), image_request: Mutex::new(()), app_request: Mutex::new(()), shared, reader: Mutex::new(Some(handle)), reader_id })
    }

    /// The thread that calls the [`ImageSink`].
    pub(crate) fn reader_thread_id(&self) -> ThreadId {
        self.reader_id
    }

    /// SET_CLIP_IMAGE, then wait up to `timeout` (from the end of the write) for its RESULT.
    pub(crate) fn set_clip_image(&self, mime: &str, data: &[u8], timeout: Duration) -> Result<()> {
        check_image(mime, data)?;
        let _one = lock(&self.image_request);
        let before = {
            let r = lock(&self.shared.results);
            if r.closed {
                return Err(Error::Helper("the connection to the phone helper is closed".into()));
            }
            r.image_answers
        };
        self.write(SET_CLIP_IMAGE, &[&[mime.len() as u8], mime.as_bytes(), data])?;
        let deadline = Instant::now() + timeout;
        let mut r = lock(&self.shared.results);
        loop {
            if r.image_answers > before {
                return match r.image_answer.clone() {
                    Some((true, _)) => Ok(()),
                    Some((false, message)) => Err(Error::Helper(format!("the phone did not take the image: {message}"))),
                    None => unreachable!("an answer was counted"),
                };
            }
            if r.closed {
                return Err(Error::Helper("the phone helper closed the connection before answering".into()));
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Error::Timeout("the phone to take the clipboard image"));
            }
            r = self.shared.changed.wait_timeout(r, left).unwrap_or_else(|p| p.into_inner()).0;
        }
    }

    /// APP_INFO for `packages` (icons `icon_px` square), then wait up to `timeout` for the reply.
    /// The helper answers every package, with an empty label and icon for unknown ones.
    pub(crate) fn app_info(&self, packages: &[String], icon_px: u16, timeout: Duration) -> Result<Vec<AppInfo>> {
        let payload = encode_app_info_request(packages, icon_px)?;
        let _one = lock(&self.app_request);
        let before = {
            let r = lock(&self.shared.results);
            if r.closed {
                return Err(Error::Helper("the connection to the phone helper is closed".into()));
            }
            r.app_answers
        };
        self.write(APP_INFO, &[&payload])?;
        let deadline = Instant::now() + timeout;
        let mut r = lock(&self.shared.results);
        loop {
            if r.app_answers > before {
                return match r.app_answer.take() {
                    Some(Ok(apps)) => Ok(apps),
                    Some(Err(message)) => Err(Error::Helper(format!("the phone could not list app info: {message}"))),
                    None => unreachable!("an answer was counted"),
                };
            }
            if r.closed {
                return Err(Error::Helper("the phone helper closed the connection before answering".into()));
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Error::Timeout("the phone to send app labels and icons"));
            }
            r = self.shared.changed.wait_timeout(r, left).unwrap_or_else(|p| p.into_inner()).0;
        }
    }

    /// SET_KEYBOARD_LAYOUT. The helper waits up to 3 s for the device; its RESULT is only logged.
    pub(crate) fn set_keyboard_layout(&self, device_name: &str, descriptor: &str) -> Result<()> {
        if device_name.len() > 255 {
            return Err(Error::InvalidArgument(format!("device name \"{device_name}\" is too long")));
        }
        self.write(SET_KEYBOARD_LAYOUT, &[&[device_name.len() as u8], device_name.as_bytes(), descriptor.as_bytes()])
    }

    fn write(&self, kind: u8, parts: &[&[u8]]) -> Result<()> {
        let len: usize = parts.iter().map(|p| p.len()).sum();
        let mut w = lock(&self.writer);
        let mut header = [0u8; 5];
        header[0] = kind;
        header[1..].copy_from_slice(&(len as u32).to_be_bytes());
        w.write_all(&header)?;
        for p in parts {
            w.write_all(p)?;
        }
        w.flush()?;
        Ok(())
    }

    /// Close the socket: the helper exits, the reader thread ends, waiting requests fail.
    pub(crate) fn shutdown(&self) {
        self.shared.closing.store(true, Ordering::SeqCst);
        let _ = self.stream.shutdown(Shutdown::Both);
    }

    /// Join the reader thread (not from itself).
    pub(crate) fn join(&self) {
        let handle = lock(&self.reader).take();
        if let Some(h) = handle.filter(|h| h.thread().id() != thread::current().id()) {
            let _ = h.join();
        }
    }
}

fn reader_thread(stream: TcpStream, shared: Arc<Shared>, on_image: ImageSink) {
    // Ends once the link is closing, also on Windows, where the shutdown doesn't wake it
    // (FINDINGS §20).
    let stream = {
        let shared = shared.clone();
        crate::stoppable::StoppableReader::new(stream, move || shared.closing.load(Ordering::SeqCst))
    };
    let mut reader = BufReader::with_capacity(64 * 1024, stream);
    loop {
        match read_frame(&mut reader) {
            Ok(Some(Frame::ClipImage { mime, data })) => {
                // Never log clipboard contents.
                crate::debug!("phone clipboard image: {mime}, {} bytes", data.len());
                on_image(mime, data);
            }
            Ok(Some(Frame::Result { request: SET_CLIP_IMAGE, ok, message })) => {
                crate::debug!("helper: SET_CLIP_IMAGE {}: {message}", if ok { "done" } else { "failed" });
                let mut r = lock(&shared.results);
                r.image_answers += 1;
                r.image_answer = Some((ok, message));
                shared.changed.notify_all();
            }
            Ok(Some(Frame::AppInfo(apps))) => {
                crate::debug!("helper: APP_INFO reply, {} app(s)", apps.len());
                let mut r = lock(&shared.results);
                r.app_answers += 1;
                r.app_answer = Some(Ok(apps));
                shared.changed.notify_all();
            }
            Ok(Some(Frame::Result { request: APP_INFO, message, .. })) => {
                crate::debug!("helper: APP_INFO failed: {message}");
                let mut r = lock(&shared.results);
                r.app_answers += 1;
                r.app_answer = Some(Err(message));
                shared.changed.notify_all();
            }
            Ok(Some(Frame::Result { request: SET_KEYBOARD_LAYOUT, ok, message })) => {
                if ok {
                    crate::info!("phone: {message}");
                } else {
                    crate::warn!("the phone helper could not set the keyboard layout: {message}");
                }
            }
            Ok(Some(Frame::Result { request, ok, message })) => {
                if ok {
                    crate::debug!("helper: request {request}: {message}");
                } else {
                    crate::warn!("phone helper: {message}");
                }
            }
            Ok(Some(Frame::Hello { .. })) => crate::debug!("helper: unexpected second HELLO"),
            Ok(Some(Frame::Unknown(kind))) => crate::debug!("helper: skipped a frame of unknown type {kind}"),
            Ok(None) => {
                if !shared.closing.load(Ordering::SeqCst) {
                    crate::warn!("the phone helper closed its connection; no image clipboard for the rest of the session");
                }
                break;
            }
            Err(e) => {
                if shared.closing.load(Ordering::SeqCst) {
                    crate::debug!("helper connection: {e}");
                } else {
                    crate::warn!("the connection to the phone helper failed ({e}); no image clipboard for the rest of the session");
                }
                break;
            }
        }
    }
    lock(&shared.results).closed = true;
    shared.changed.notify_all();
}

// ---- the process ---------------------------------------------------------------------------------

/// A running helper: its connection and its `adb shell` process.
pub(crate) struct Helper {
    link: Link,
    process: Mutex<Option<Child>>,
    tail: Arc<Mutex<VecDeque<String>>>,
}

/// Undoes a half-done [`Helper::start`].
struct StartGuard<'a> {
    adb: &'a Adb,
    serial: &'a str,
    child: Option<Child>,
    port: Option<u16>,
}

impl StartGuard<'_> {
    fn remove_forward(&mut self) {
        if let Some(port) = self.port.take()
            && let Err(e) = self.adb.forward_remove(self.serial, port)
        {
            crate::warn!("could not remove the helper's forward tunnel: {e}");
        }
    }
}

impl Drop for StartGuard<'_> {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.remove_forward();
    }
}

impl Helper {
    /// See the module docs. `cancelled` is checked between steps (the session is stopping).
    /// `apk`: install/update the companion APK and let the helper watch the clipboard (the image
    /// clipboard); `None`: neither (app info only).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn start(
        adb: &Adb,
        serial: &str,
        jar: &Path,
        apk: Option<&Path>,
        scid: u32,
        tunnel_host: Option<&str>,
        cancelled: &dyn Fn() -> bool,
        on_image: ImageSink,
    ) -> Result<Helper> {
        let t0 = Instant::now();
        let check = || if cancelled() { Err(Error::Helper("cancelled: the session is stopping".into())) } else { Ok(()) };
        if let Some(apk) = apk {
            ensure_apk(adb, serial, apk)?;
            check()?;
        }
        let cache = crate::resources::device_helper_cache_path();
        adb.push_if_changed(serial, jar, HELPER_SHA256, &cache)?;
        adb.shell(serial, &format!("cp {} {}", shell_quote(&cache), shell_quote(DEVICE_HELPER_PATH)))?;
        check()?;

        let socket = socket_name(scid);
        let args = adb_args(serial, &socket, apk.is_some());
        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let mut child = adb.spawn(&arg_refs)?;
        let tail = Arc::new(Mutex::new(VecDeque::new()));
        for pipe in [child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>), child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>)]
            .into_iter()
            .flatten()
        {
            let tail = tail.clone();
            let _ = thread::Builder::new().name("phonestra-helper-output".into()).spawn(move || log_lines(pipe, &tail));
        }
        let mut guard = StartGuard { adb, serial, child: Some(child), port: None };
        let port = adb.forward_any_port(serial, &socket)?;
        guard.port = Some(port);
        let addr = (tunnel_host.unwrap_or("127.0.0.1"), port)
            .to_socket_addrs()?
            .next()
            .ok_or_else(|| Error::InvalidArgument("the tunnel host does not resolve".into()))?;
        let stream = connect(addr, &mut guard, &tail, cancelled)?;
        guard.remove_forward();
        let link = Link::start(stream, on_image)?;
        let child = guard.child.take();
        crate::info!("phone helper {HELPER_VERSION} running on {serial} after {} ms", t0.elapsed().as_millis());
        Ok(Helper { link, process: Mutex::new(child), tail })
    }

    pub(crate) fn reader_thread_id(&self) -> ThreadId {
        self.link.reader_thread_id()
    }

    pub(crate) fn set_clip_image(&self, mime: &str, data: &[u8], timeout: Duration) -> Result<()> {
        self.link.set_clip_image(mime, data, timeout)
    }

    pub(crate) fn set_keyboard_layout(&self, device_name: &str, descriptor: &str) -> Result<()> {
        self.link.set_keyboard_layout(device_name, descriptor)
    }

    pub(crate) fn app_info(&self, packages: &[String], icon_px: u16, timeout: Duration) -> Result<Vec<AppInfo>> {
        self.link.app_info(packages, icon_px, timeout)
    }

    /// Close the connection; the helper exits by itself.
    pub(crate) fn shutdown(&self) {
        self.link.shutdown();
    }

    /// Close the connection, give the helper [`EXIT_WAIT`] to exit, kill it otherwise, and join
    /// the reader. True if it exited by itself (or was already gone). Idempotent.
    pub(crate) fn finish(&self) -> bool {
        self.link.shutdown();
        let clean = match lock(&self.process).take() {
            Some(mut child) => match crate::process::wait_timeout(&mut child, EXIT_WAIT) {
                Ok(Some(status)) => {
                    crate::debug!("phone helper exited: {status}");
                    true
                }
                _ => {
                    let tail = lock(&self.tail).iter().cloned().collect::<Vec<_>>().join("\n");
                    crate::warn!("the phone helper did not exit within 1 s; killing it. Last output:\n{tail}");
                    let _ = child.kill();
                    let _ = child.wait();
                    false
                }
            },
            None => true,
        };
        self.link.join();
        clean
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        self.finish();
    }
}

/// Helper output: every line starts with `[helper] `; problems are warnings.
fn log_lines(pipe: Box<dyn Read + Send>, tail: &Mutex<VecDeque<String>>) {
    let mut reader = BufReader::new(pipe);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let line = String::from_utf8_lossy(&buf).trim_end().to_string();
        if line.is_empty() {
            continue;
        }
        if line.contains("ERROR") || line.contains("WARN") || line.contains("Exception") {
            crate::warn!("{line}");
        } else {
            crate::debug!("{line}");
        }
        let mut t = lock(tail);
        if t.len() == LOG_TAIL_LINES {
            t.pop_front();
        }
        t.push_back(line);
    }
}

/// Connect through the forward tunnel and read HELLO, retrying until [`CONNECT_TIMEOUT`].
fn connect(addr: SocketAddr, guard: &mut StartGuard, tail: &Mutex<VecDeque<String>>, cancelled: &dyn Fn() -> bool) -> Result<TcpStream> {
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    let mut attempt = 0;
    loop {
        attempt += 1;
        if cancelled() {
            return Err(Error::Helper("cancelled: the session is stopping".into()));
        }
        if let Some(child) = guard.child.as_mut()
            && let Ok(Some(status)) = child.try_wait()
        {
            thread::sleep(Duration::from_millis(100)); // let the output threads catch up
            let tail = lock(tail).iter().cloned().collect::<Vec<_>>().join("\n");
            return Err(Error::Helper(format!("the helper exited ({status}) before connecting:\n{tail}")));
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Error::Timeout("the phone helper to start"));
        }
        match TcpStream::connect_timeout(&addr, left.min(Duration::from_secs(1))) {
            Ok(mut stream) => {
                stream.set_read_timeout(Some(left.min(Duration::from_secs(2))))?;
                match read_frame(&mut stream) {
                    Ok(Some(Frame::Hello { protocol, version })) => {
                        if protocol != PROTOCOL_VERSION || version != HELPER_VERSION {
                            return Err(Error::Helper(format!(
                                "the helper speaks protocol {protocol} (version {version}); this core needs protocol {PROTOCOL_VERSION} (version {HELPER_VERSION})"
                            )));
                        }
                        stream.set_read_timeout(None)?;
                        let _ = stream.set_nodelay(true);
                        crate::debug!("helper connected after {attempt} attempt(s)");
                        return Ok(stream);
                    }
                    Ok(Some(other)) => return Err(Error::Protocol(format!("the helper sent {other:?} instead of HELLO"))),
                    // adb closes a forward connection when nothing listens yet.
                    Ok(None) => crate::debug!("helper attempt {attempt}: not listening yet"),
                    Err(e) => crate::debug!("helper attempt {attempt}: {e}"),
                }
            }
            Err(e) => crate::debug!("helper attempt {attempt}: connect: {e}"),
        }
        thread::sleep(CONNECT_RETRY_DELAY.min(deadline.saturating_duration_since(Instant::now())));
    }
}

// ---- the companion APK -------------------------------------------------------------------------

/// What the phone has, compared with the bundled APK.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ApkState {
    Missing,
    UpToDate,
    /// Installed, but not ours: the reason, for the log.
    Different(String),
}

/// One shell round trip: `pm list packages --show-versioncode` and the installed base.apk's
/// SHA-256 (the package manager keeps the APK file as installed, so equal bytes = equal build).
pub(crate) fn apk_query_command() -> String {
    format!(
        "pm list packages --user 0 --show-versioncode {APK_PACKAGE}; \
         p=$(pm path --user 0 {APK_PACKAGE} 2>/dev/null | head -n 1); \
         [ -n \"$p\" ] && sha256sum \"${{p#package:}}\" 2>/dev/null; true"
    )
}

/// Parse [`apk_query_command`]'s output.
pub(crate) fn apk_state(output: &str, version_code: u64, sha256: &str) -> ApkState {
    let wanted = format!("package:{APK_PACKAGE} ");
    let installed = output.lines().find_map(|l| l.trim().strip_prefix(&wanted).map(str::trim));
    let Some(rest) = installed else { return ApkState::Missing };
    let code = rest.strip_prefix("versionCode:").and_then(|v| v.trim().parse::<u64>().ok());
    if code != Some(version_code) {
        return ApkState::Different(format!("versionCode {} on the phone, {version_code} bundled", code.map_or("?".into(), |c| c.to_string())));
    }
    let digest = output.lines().find_map(|l| {
        let word = l.split_whitespace().next()?;
        (word.len() == 64 && word.bytes().all(|b| b.is_ascii_hexdigit())).then(|| word.to_ascii_lowercase())
    });
    match digest {
        Some(d) if d != sha256 => ApkState::Different("another build of the same version (content or signing key)".into()),
        // Unreadable base.apk: the versionCode is all we can compare.
        _ => ApkState::UpToDate,
    }
}

/// `adb install` failures that an uninstall fixes (the APK keeps no data, D-021).
fn needs_uninstall(e: &Error) -> bool {
    let text = e.to_string();
    ["INSTALL_FAILED_UPDATE_INCOMPATIBLE", "INSTALL_FAILED_VERSION_DOWNGRADE", "INSTALL_FAILED_SHARED_USER_INCOMPATIBLE"].iter().any(|s| text.contains(s))
}

/// Install or update the companion APK when needed (D-021).
pub(crate) fn ensure_apk(adb: &Adb, serial: &str, apk: &Path) -> Result<()> {
    let out = adb.shell(serial, &apk_query_command())?;
    let reason = match apk_state(&out.stdout, APK_VERSION_CODE, APK_SHA256) {
        ApkState::UpToDate => {
            crate::debug!("companion APK {APK_PACKAGE} is up to date");
            return Ok(());
        }
        ApkState::Missing => "not installed".to_string(),
        ApkState::Different(why) => why,
    };
    crate::info!("installing the companion APK {APK_PACKAGE} {APK_VERSION_CODE} on {serial} ({reason})");
    let apk = apk.to_string_lossy();
    let install = || -> Result<()> {
        let out = adb.run(&["-s", serial, "install", "-r", "--user", "0", &apk], INSTALL_TIMEOUT)?;
        if out.stdout.contains("Success") {
            Ok(())
        } else {
            Err(Error::Helper(format!("adb install: {}", out.stdout.trim())))
        }
    };
    match install() {
        Ok(()) => {}
        Err(e) if needs_uninstall(&e) => {
            crate::warn!("the phone's {APK_PACKAGE} can't be updated in place ({e}); uninstalling it first (it keeps no data)");
            adb.run(&["-s", serial, "uninstall", APK_PACKAGE], INSTALL_TIMEOUT)?;
            install()?;
        }
        Err(e) => return Err(e),
    }
    crate::info!("companion APK installed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::mpsc;

    #[test]
    fn command_line_and_socket_name() {
        assert_eq!(socket_name(0x1234abcd), "phonestra_helper_1234abcd");
        assert_eq!(socket_name(5), "phonestra_helper_00000005");
        let base = ["-s", "R5CX", "shell", "CLASSPATH=/data/local/tmp/phonestra/helper.jar", "app_process", "/", "io.filtri.phonestra.helper.Main", HELPER_VERSION, "phonestra_helper_00000005"];
        assert_eq!(adb_args("R5CX", "phonestra_helper_00000005", true), base);
        let mut no_clip = base.to_vec();
        no_clip.push("--no-clipboard");
        assert_eq!(adb_args("R5CX", "phonestra_helper_00000005", false), no_clip);
    }

    #[test]
    fn frames_round_trip() {
        let mut bytes = encode_frame(HELLO, &[&1u32.to_be_bytes(), b"1"]);
        bytes.extend(encode_frame(CLIP_IMAGE, &[&[9], b"image/png", &[1, 2, 3]]));
        bytes.extend(encode_frame(99, &[b"future"]));
        bytes.extend(encode_frame(RESULT, &[&[SET_KEYBOARD_LAYOUT, 1], "done ✓".as_bytes()]));
        bytes.extend(encode_frame(CLIP_IMAGE, &[&[0]])); // empty mime, empty image: still a frame
        let mut r = &bytes[..];
        assert_eq!(read_frame(&mut r).unwrap(), Some(Frame::Hello { protocol: 1, version: "1".into() }));
        assert_eq!(read_frame(&mut r).unwrap(), Some(Frame::ClipImage { mime: "image/png".into(), data: vec![1, 2, 3] }));
        assert_eq!(read_frame(&mut r).unwrap(), Some(Frame::Unknown(99)));
        assert_eq!(read_frame(&mut r).unwrap(), Some(Frame::Result { request: SET_KEYBOARD_LAYOUT, ok: true, message: "done ✓".into() }));
        assert_eq!(read_frame(&mut r).unwrap(), Some(Frame::ClipImage { mime: String::new(), data: vec![] }));
        assert_eq!(read_frame(&mut r).unwrap(), None);
    }

    #[test]
    fn malformed_frames_are_errors() {
        // mime longer than the frame
        let bad = encode_frame(CLIP_IMAGE, &[&[200], b"image/png"]);
        assert!(matches!(read_frame(&mut &bad[..]), Err(Error::Protocol(_))));
        // too large
        let mut huge = vec![CLIP_IMAGE];
        huge.extend_from_slice(&((MAX_FRAME + 1) as u32).to_be_bytes());
        assert!(matches!(read_frame(&mut &huge[..]), Err(Error::Protocol(_))));
        // cut off
        let cut = &encode_frame(RESULT, &[&[3, 1], b"ok"])[..6];
        assert!(matches!(read_frame(&mut &cut[..]), Err(Error::Io(_))));
        assert!(matches!(read_frame(&mut &encode_frame(HELLO, &[&[0, 1]])[..]), Err(Error::Protocol(_))));
    }

    fn app_reply(apps: &[(&str, &str, &[u8])]) -> Vec<u8> {
        let mut p = (apps.len() as u16).to_be_bytes().to_vec();
        for (package, label, icon) in apps {
            p.push(package.len() as u8);
            p.extend_from_slice(package.as_bytes());
            p.extend_from_slice(&(label.len() as u16).to_be_bytes());
            p.extend_from_slice(label.as_bytes());
            p.extend_from_slice(&(icon.len() as u32).to_be_bytes());
            p.extend_from_slice(icon);
        }
        p
    }

    #[test]
    fn app_info_framing() {
        let request = encode_app_info_request(&["com.a".into(), "org.b.c".into()], 96).unwrap();
        assert_eq!(request, b"\x00\x60\x00\x02\x05com.a\x07org.b.c");
        assert!(encode_app_info_request(&[String::new()], 96).is_err());
        assert!(encode_app_info_request(&["x".repeat(256)], 96).is_err());
        assert!(encode_app_info_request(&vec!["a".to_string(); APP_INFO_MAX_PACKAGES + 1], 96).is_err());
        assert_eq!(encode_app_info_request(&[], 64).unwrap(), b"\x00\x40\x00\x00");

        let reply = app_reply(&[("com.a", "Notes ✓", b"\x89PNG"), ("gone.app", "", b"")]);
        let frame = encode_frame(APP_INFO_REPLY, &[&reply]);
        assert_eq!(
            read_frame(&mut &frame[..]).unwrap(),
            Some(Frame::AppInfo(vec![
                AppInfo { package: "com.a".into(), label: "Notes ✓".into(), icon_png: b"\x89PNG".to_vec() },
                AppInfo { package: "gone.app".into(), label: String::new(), icon_png: vec![] },
            ]))
        );
        assert_eq!(parse_app_info_reply(&[0, 0]).unwrap(), vec![]);
        assert!(matches!(parse_app_info_reply(&reply[..reply.len() - 1]), Err(Error::Protocol(_))), "cut off");
        let mut long = reply.clone();
        long.push(0);
        assert!(matches!(parse_app_info_reply(&long), Err(Error::Protocol(_))), "trailing bytes");
        assert!(matches!(parse_app_info_reply(&[0, 1, 5, b'a']), Err(Error::Protocol(_))));
    }

    #[test]
    fn app_info_request_waits_for_the_reply_and_reports_failures() {
        let (link, mut fake) = link_pair(no_images());
        let helper = thread::spawn(move || {
            let mut header = [0u8; 5];
            fake.read_exact(&mut header).unwrap();
            let mut payload = vec![0u8; u32::from_be_bytes(header[1..].try_into().unwrap()) as usize];
            fake.read_exact(&mut payload).unwrap();
            assert_eq!(header[0], APP_INFO);
            assert_eq!(payload, encode_app_info_request(&["com.a".into()], 96).unwrap());
            thread::sleep(Duration::from_millis(200));
            // A keyboard RESULT first: not the answer.
            fake.write_all(&encode_frame(RESULT, &[&[SET_KEYBOARD_LAYOUT, 1], b"layout set"])).unwrap();
            fake.write_all(&encode_frame(APP_INFO_REPLY, &[&app_reply(&[("com.a", "A", b"png")])])).unwrap();
            read_frame(&mut fake).unwrap();
            fake.write_all(&encode_frame(RESULT, &[&[APP_INFO, 0], b"no package manager"])).unwrap();
            read_frame(&mut fake).unwrap();
            fake // never answers the third
        });
        let t = Instant::now();
        let apps = link.app_info(&["com.a".into()], 96, Duration::from_secs(2)).unwrap();
        assert!(t.elapsed() >= Duration::from_millis(200));
        assert_eq!(apps, vec![AppInfo { package: "com.a".into(), label: "A".into(), icon_png: b"png".to_vec() }]);
        let r = link.app_info(&["com.b".into()], 96, Duration::from_secs(2));
        assert!(matches!(&r, Err(Error::Helper(m)) if m.contains("no package manager")), "{r:?}");
        let r = link.app_info(&["com.c".into()], 96, Duration::from_millis(300));
        assert!(matches!(r, Err(Error::Timeout(_))), "{r:?}");
        let fake = helper.join().unwrap();
        link.shutdown();
        // The real helper exits when the core closes the socket. On Windows a shutdown doesn't
        // wake the core's blocked reader; the peer's close does (FINDINGS §20).
        drop(fake);
        link.join();
        assert!(matches!(link.app_info(&["com.a".into()], 96, Duration::from_secs(1)), Err(Error::Helper(_))), "closed");
    }

    #[test]
    fn image_checks() {
        assert!(check_image("image/png", &[1]).is_ok());
        assert!(check_image("text/plain", &[1]).is_err());
        assert!(check_image("image/png", &[]).is_err());
        assert!(check_image(&format!("image/{}", "x".repeat(250)), &[1]).is_err());
        assert!(check_image("image/png", &vec![0; MAX_IMAGE_BYTES + 1]).is_err());
        assert_eq!(image_fingerprint(b"abc"), image_fingerprint(b"abc"));
        assert_ne!(image_fingerprint(b"abc"), image_fingerprint(b"abd"));
    }

    #[test]
    fn apk_state_from_package_manager_output() {
        let sha = "2463a540ccdb913bf1b11ea9019033535df126c125bbdf9d233dbfe408c1bdb3";
        let listing = |code: &str, digest: &str| {
            format!("package:io.filtri.phonestra.clipboard versionCode:{code}\n{digest}  /data/app/~~x==/io.filtri.phonestra.clipboard-y==/base.apk\n")
        };
        assert_eq!(apk_state("", 1, sha), ApkState::Missing);
        assert_eq!(apk_state("package:io.filtri.phonestra.clipboardx versionCode:1\n", 1, sha), ApkState::Missing);
        assert_eq!(apk_state(&listing("1", sha), 1, sha), ApkState::UpToDate);
        assert_eq!(apk_state(&listing("1", &sha.to_uppercase()), 1, sha), ApkState::UpToDate);
        assert!(matches!(apk_state(&listing("2", sha), 1, sha), ApkState::Different(why) if why.contains("versionCode 2")));
        assert!(matches!(apk_state(&listing("1", &"0".repeat(64)), 1, sha), ApkState::Different(_)));
        // base.apk unreadable: the versionCode decides.
        assert_eq!(apk_state("package:io.filtri.phonestra.clipboard versionCode:1\n", 1, sha), ApkState::UpToDate);
        assert!(apk_query_command().contains("--user 0"), "other users (Secure Folder) are not readable by the shell");
    }

    #[test]
    fn uninstall_only_for_signature_or_downgrade() {
        let failed = |s: &str| Error::AdbCommand { args: vec!["install".into()], status: Some(1), stderr: s.into() };
        assert!(needs_uninstall(&failed("adb: failed to install x.apk: Failure [INSTALL_FAILED_UPDATE_INCOMPATIBLE: Existing package … signatures do not match]")));
        assert!(needs_uninstall(&failed("Failure [INSTALL_FAILED_VERSION_DOWNGRADE]")));
        assert!(!needs_uninstall(&failed("Failure [INSTALL_FAILED_INSUFFICIENT_STORAGE]")));
    }

    /// A fake helper on a local socket: returns the core's `Link` and the fake's end.
    fn link_pair(on_image: ImageSink) -> (Link, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let core = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (fake, _) = listener.accept().unwrap();
        (Link::start(core, on_image).unwrap(), fake)
    }

    fn no_images() -> ImageSink {
        Box::new(|_, _| panic!("no image expected"))
    }

    #[test]
    fn set_clip_image_waits_for_a_delayed_result() {
        let (link, mut fake) = link_pair(no_images());
        let helper = thread::spawn(move || {
            let frame = read_frame(&mut fake).unwrap().unwrap();
            assert_eq!(frame, Frame::Unknown(SET_CLIP_IMAGE), "the core sends SET_CLIP_IMAGE");
            thread::sleep(Duration::from_millis(300));
            fake.write_all(&encode_frame(RESULT, &[&[SET_CLIP_IMAGE, 1], b"clipboard image set"])).unwrap();
            fake
        });
        let t = Instant::now();
        link.set_clip_image("image/png", &[0x89, b'P', b'N', b'G'], Duration::from_secs(2)).unwrap();
        assert!(t.elapsed() >= Duration::from_millis(300), "returned before the RESULT: {:?}", t.elapsed());
        let _fake = helper.join().unwrap();
    }

    #[test]
    fn set_clip_image_times_out_without_a_result() {
        let (link, mut fake) = link_pair(no_images());
        let helper = thread::spawn(move || {
            // Read the request, never answer.
            let mut header = [0u8; 5];
            fake.read_exact(&mut header).unwrap();
            let len = u32::from_be_bytes(header[1..].try_into().unwrap()) as usize;
            let mut payload = vec![0u8; len];
            fake.read_exact(&mut payload).unwrap();
            assert_eq!(header[0], SET_CLIP_IMAGE);
            assert_eq!(&payload[..10], b"\x09image/png");
            assert_eq!(&payload[10..], &[7; 1000]);
            fake
        });
        let t = Instant::now();
        let r = link.set_clip_image("image/png", &[7; 1000], Duration::from_millis(400));
        assert!(matches!(r, Err(Error::Timeout(_))), "{r:?}");
        assert!(t.elapsed() >= Duration::from_millis(400) && t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
        let _fake = helper.join().unwrap();
        // The real timeout the session uses is the coordinator's ~2 s.
        assert_eq!(SET_CLIP_IMAGE_TIMEOUT, Duration::from_secs(2));
    }

    #[test]
    fn set_clip_image_reports_failure_and_a_closed_connection() {
        let (link, mut fake) = link_pair(no_images());
        let helper = thread::spawn(move || {
            read_frame(&mut fake).unwrap();
            // Other answers first (keyboard), then ours.
            fake.write_all(&encode_frame(RESULT, &[&[SET_KEYBOARD_LAYOUT, 1], b"layout set"])).unwrap();
            fake.write_all(&encode_frame(RESULT, &[&[SET_CLIP_IMAGE, 0], b"setClip: no provider"])).unwrap();
            read_frame(&mut fake).unwrap();
            drop(fake); // the helper dies without answering
        });
        let r = link.set_clip_image("image/jpeg", &[1, 2], Duration::from_secs(2));
        assert!(matches!(&r, Err(Error::Helper(m)) if m.contains("no provider")), "{r:?}");
        let t = Instant::now();
        let r = link.set_clip_image("image/jpeg", &[3], Duration::from_secs(2));
        assert!(matches!(&r, Err(Error::Helper(m)) if m.contains("closed")), "{r:?}");
        assert!(t.elapsed() < Duration::from_secs(1), "a closed connection fails at once");
        helper.join().unwrap();
        assert!(matches!(link.set_clip_image("image/jpeg", &[3], Duration::from_secs(2)), Err(Error::Helper(_))));
        link.join();
    }

    #[test]
    fn link_delivers_phone_images_and_keyboard_requests() {
        let (tx, rx) = mpsc::channel();
        let (link, mut fake) = link_pair(Box::new(move |mime, data| tx.send((mime, data)).unwrap()));
        fake.write_all(&encode_frame(42, &[b"ignored"])).unwrap();
        fake.write_all(&encode_frame(CLIP_IMAGE, &[&[10], b"image/jpeg", &[0xff, 0xd8, 0xff]])).unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), ("image/jpeg".to_string(), vec![0xff, 0xd8, 0xff]));
        link.set_keyboard_layout("Phonestra Keyboard", "x/y/keyboard_layout_english_uk").unwrap();
        let mut header = [0u8; 5];
        fake.read_exact(&mut header).unwrap();
        let mut payload = vec![0u8; u32::from_be_bytes(header[1..].try_into().unwrap()) as usize];
        fake.read_exact(&mut payload).unwrap();
        assert_eq!(header[0], SET_KEYBOARD_LAYOUT);
        assert_eq!(payload, b"\x12Phonestra Keyboardx/y/keyboard_layout_english_uk");
        link.shutdown();
        drop(fake); // as the real helper does (see above)
        link.join();
    }
}
