//! Launching scrcpy-server and connecting to it (PROTOCOL.md §2-§4). [`crate::session`] uses
//! this; hosts normally don't call it directly.

use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Read};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::process::Child;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::adb::Adb;
use crate::audio::AudioCodec;
use crate::preset::Preset;
use crate::resources::{DEVICE_SERVER_PATH, Resources, SERVER_SHA256, SERVER_VERSION};
use crate::video::VideoCodec;
use crate::{Error, Result};

/// Server main class (`C/server.c:252`).
const SERVER_CLASS: &str = "com.genymobile.scrcpy.Server";
/// Device meta: the device name field is 64 bytes on the first socket
/// (`S/device/DesktopConnection.java:18`, `:155-165`; `C/server.c:595-610`).
const DEVICE_NAME_FIELD_LENGTH: usize = 64;
/// Forward tunnel: 100 connection attempts, 100 ms apart (`C/server.c:663-664`).
const FORWARD_ATTEMPTS: u32 = 100;
const FORWARD_RETRY_DELAY: Duration = Duration::from_millis(100);
/// Time allowed from the server start to both sockets connected and the device name read.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Time allowed for the `New display: … (id=N)` line after connecting.
const DISPLAY_ID_TIMEOUT: Duration = Duration::from_secs(5);
/// Lines of server output kept for error messages.
const LOG_TAIL_LINES: usize = 40;

/// adb tunnel direction (PROTOCOL.md §3; D-006).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TunnelMode {
    /// Reverse, falling back to forward if `adb reverse` fails (scrcpy's behaviour).
    #[default]
    Auto,
    Reverse,
    Forward,
}

/// First local port tried (`app/meson.build:213-214`: 27183–27199).
pub const PORT_RANGE: std::ops::RangeInclusive<u16> = 27183..=27199;

/// The display id of the phone's own screen (`Display.DEFAULT_DISPLAY`; the server's default,
/// `S/Options.java:43`).
pub const PHONE_DISPLAY_ID: u32 = 0;

/// Which screen the server streams (D-027).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenTarget {
    /// A new virtual display at this preset, with DeX on it (D-013): `new_display`,
    /// `flex_display` (PROTOCOL.md §2.3).
    NewDisplay(Preset),
    /// The phone's own screen, display 0: scrcpy's default mirroring (`ScreenCapture`,
    /// `S/Server.java:144-149`). Works on any Android phone, no DeX. `max_size` caps the longer
    /// side in pixels (0: the phone's own size).
    Phone { max_size: u32 },
}

/// Parameters that become `key=value` server arguments (PROTOCOL.md §2.3).
#[derive(Debug, Clone)]
pub struct ServerParams {
    /// Random 31-bit id; the socket name is `scrcpy_%08x` (PROTOCOL.md §3.1).
    pub scid: u32,
    pub screen: ScreenTarget,
    pub codec: VideoCodec,
    pub bit_rate: u32,
    pub max_fps: Option<f32>,
    pub keep_active: bool,
    pub vd_destroy_content: bool,
    pub tunnel_forward: bool,
    /// Server `clipboard_autosync` (PROTOCOL.md §6.3): the phone's clipboard changes arrive as
    /// CLIPBOARD device messages. Always written explicitly (the server's default is `true`).
    pub clipboard_autosync: bool,
    /// Phase 4d (PROTOCOL.md §9): the phone's sound as Opus at this bit rate, on a third socket.
    /// `None`: `audio=false`.
    pub audio_bit_rate: Option<u32>,
}

impl ServerParams {
    /// The full argument vector after `adb`:
    /// `-s <serial> shell CLASSPATH=<DEVICE_SERVER_PATH> app_process / com.genymobile.scrcpy.Server 5.0.1 k=v …`.
    /// Always sets: `scid`, `log_level=info`, `video_codec`, `video_bit_rate`, `audio` (with
    /// `audio_codec`, `audio_source` and `audio_bit_rate` when on), `control=true`,
    /// `keep_active`, `clipboard_autosync`; for a new display `new_display` and `flex_display`
    /// (and `vd_destroy_content=false` when asked), for the phone's screen `display_id=0` (and
    /// `max_size` when capped); and `max_fps`, `tunnel_forward=true` when asked.
    pub fn adb_args(&self, serial: &str) -> Vec<String> {
        // C/server.c:218-253: adb -s SERIAL shell CLASSPATH=… app_process / CLASS VERSION
        let mut args: Vec<String> = vec![
            "-s".into(),
            serial.into(),
            "shell".into(),
            format!("CLASSPATH={DEVICE_SERVER_PATH}"),
            "app_process".into(),
            "/".into(), // unused parent dir (C/server.c:251)
            SERVER_CLASS.into(),
            SERVER_VERSION.into(), // must equal the server's version (S/Options.java:328-331)
        ];
        // Options (S/Options.java:336-574); scid as 8 hex digits (C/server.c:269, parsed base 16
        // at S/Options.java:345-351).
        args.push(format!("scid={:08x}", self.scid & 0x7FFF_FFFF));
        args.push("log_level=info".into()); // S/Options.java:352; INFO prints the display id
        args.push(format!("video_codec={}", self.codec.server_arg())); // :361
        args.push(format!("video_bit_rate={}", self.bit_rate)); // :402-403
        if let Some(fps) = self.max_fps {
            args.push(format!("max_fps={fps}")); // :408-409 (Java parseFloat)
        }
        match self.audio_bit_rate {
            // Written explicitly though they are the server's defaults (PROTOCOL.md §2.3, §9).
            Some(rate) => {
                args.push("audio=true".into()); // :358, default true (:28)
                args.push(format!("audio_codec={}", AudioCodec::Opus.server_arg())); // :368-373, default opus (:32)
                args.push("audio_source=output".into()); // :382-387, default output (:34)
                args.push(format!("audio_bit_rate={rate}")); // :405-406, default 128000 (:37)
            }
            None => args.push("audio=false".into()), // :358, default true (:28)
        }
        args.push("control=true".into()); // :422
        if self.tunnel_forward {
            args.push("tunnel_forward=true".into()); // :414-415, default false
        }
        match self.screen {
            ScreenTarget::NewDisplay(preset) => {
                args.push(format!("new_display={}", preset.server_arg())); // :524-525, format :642-670
                // Flex display: the only way to really resize the virtual display later
                // (RESIZE_DISPLAY, S/video/NewDisplayCapture.java:329-342, :356-373). `wm size`
                // only overrides the logical size and the stream then shows a cropped, offset
                // picture (PROTOCOL.md §7).
                args.push("flex_display=true".into()); // :533-534
            }
            ScreenTarget::Phone { max_size } => {
                // Without new_display the server mirrors display_id (S/Server.java:144-149).
                args.push(format!("display_id={PHONE_DISPLAY_ID}")); // :425-426, default 0 (:43)
                if max_size > 0 {
                    args.push(format!("max_size={max_size}")); // :392-393, default 0 = native
                }
            }
        }
        args.push(format!("keep_active={}", self.keep_active)); // :544-545
        if !self.vd_destroy_content && matches!(self.screen, ScreenTarget::NewDisplay(_)) {
            args.push("vd_destroy_content=false".into()); // :527, default true (:68)
        }
        args.push(format!("clipboard_autosync={}", self.clipboard_autosync)); // :459, default true (:62)
        args
    }

    /// `scrcpy_%08x`.
    pub fn socket_name(&self) -> String {
        format!("scrcpy_{:08x}", self.scid)
    }
}

/// A random 31-bit scid (`& 0x7FFFFFFF`, `C/scrcpy.c:295-299`). std-only: seeded from the
/// per-process random keys of `RandomState`, the time and the pid.
pub fn random_scid() -> u32 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    h.write_u32(std::process::id());
    (h.finish() as u32) & 0x7FFF_FFFF
}

/// A running server with its sockets connected and the 64-byte device name read.
pub struct Connection {
    /// The session id the server runs with (socket names, PROTOCOL.md §3.1; the helper's, §8).
    pub scid: u32,
    pub video: TcpStream,
    /// Phase 4d: present when [`ServerParams::audio_bit_rate`] is set.
    pub audio: Option<TcpStream>,
    pub control: TcpStream,
    /// From the device meta (PROTOCOL.md §3.4), e.g. "SM-S928B".
    pub device_name: String,
    /// From the `New display: … (id=N)` log line (PROTOCOL.md §2.4); [`PHONE_DISPLAY_ID`] when
    /// streaming the phone's own screen.
    pub display_id: u32,
    /// The `adb shell` process running the server (stdout/stderr are being read by a thread that
    /// keeps the last lines for error messages).
    pub process: Child,
    pub tunnel: TunnelMode,
    output: ServerOutput,
}

impl Connection {
    /// The server's last output lines (stdout and stderr), for error messages.
    pub fn log_tail(&self) -> String {
        self.output.tail.text()
    }

    /// A handle on the same tail that can outlive this struct.
    pub fn log_tail_handle(&self) -> LogTail {
        self.output.tail.clone()
    }
}

/// The last lines a server printed. Cheap to clone (shared).
#[derive(Clone, Default)]
pub struct LogTail(Arc<Mutex<VecDeque<String>>>);

impl LogTail {
    fn push(&self, line: String) {
        let mut q = self.0.lock().unwrap_or_else(|p| p.into_inner());
        if q.len() == LOG_TAIL_LINES {
            q.pop_front();
        }
        q.push_back(line);
    }

    /// The kept lines, newline-separated.
    pub fn text(&self) -> String {
        let q = self.0.lock().unwrap_or_else(|p| p.into_inner());
        q.iter().map(String::as_str).collect::<Vec<_>>().join("\n")
    }
}

/// Threads reading the server's stdout and stderr.
struct ServerOutput {
    tail: LogTail,
    /// How many of the two pipes reached end of file.
    closed: Arc<AtomicUsize>,
}

impl ServerOutput {
    fn start(child: &mut Child, display_tx: Sender<u32>) -> ServerOutput {
        let tail = LogTail::default();
        let closed = Arc::new(AtomicUsize::new(0));
        if let Some(out) = child.stdout.take() {
            spawn_reader(out, false, tail.clone(), closed.clone(), Some(display_tx));
        } else {
            closed.fetch_add(1, Ordering::SeqCst);
        }
        if let Some(err) = child.stderr.take() {
            spawn_reader(err, true, tail.clone(), closed.clone(), None);
        } else {
            closed.fetch_add(1, Ordering::SeqCst);
        }
        ServerOutput { tail, closed }
    }

    /// After the process exited: give the readers a moment to collect its last words.
    fn settle(&self) {
        let deadline = Instant::now() + Duration::from_millis(500);
        while self.closed.load(Ordering::SeqCst) < 2 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
    }
}

fn spawn_reader<R: Read + Send + 'static>(pipe: R, is_stderr: bool, tail: LogTail, closed: Arc<AtomicUsize>, display_tx: Option<Sender<u32>>) {
    let name = if is_stderr { "phonestra-server-stderr" } else { "phonestra-server-stdout" };
    let spawned = thread::Builder::new().name(name.into()).spawn({
        let closed = closed.clone();
        move || {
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
                // Server lines are "[server] LEVEL: …"; INFO and below on stdout, WARN and ERROR
                // on stderr (S/util/Ln.java:17, :70, :78, :94).
                if is_stderr && (line.contains("WARN:") || line.contains("ERROR:")) {
                    crate::warn!("{line}");
                } else {
                    crate::debug!("{line}");
                }
                if let (Some(tx), Some((.., id))) = (&display_tx, parse_new_display(&line)) {
                    let _ = tx.send(id);
                }
                tail.push(line);
            }
            closed.fetch_add(1, Ordering::SeqCst);
        }
    });
    if spawned.is_err() {
        closed.fetch_add(1, Ordering::SeqCst);
    }
}

/// Parse `[server] INFO: New display: <w>x<h>/<dpi> (id=<N>)` (`S/video/NewDisplayCapture.java:238`)
/// into `(w, h, dpi, id)`.
pub fn parse_new_display(line: &str) -> Option<(u32, u32, u32, u32)> {
    let rest = &line[line.find("New display: ")? + "New display: ".len()..];
    let (geometry, id_part) = rest.split_once(" (id=")?;
    let id = id_part.split_once(')')?.0.trim().parse().ok()?;
    let (size, dpi) = geometry.trim().split_once('/')?;
    let (w, h) = size.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?, dpi.parse().ok()?, id))
}

/// Everything `launch` has set up so far; undone on drop unless disarmed.
struct Undo<'a> {
    adb: &'a Adb,
    serial: &'a str,
    socket_name: String,
    reverse: bool,
    forward_port: Option<u16>,
    child: Option<Child>,
}

impl Undo<'_> {
    fn remove_tunnel(&mut self) {
        if self.reverse {
            self.reverse = false;
            if let Err(e) = self.adb.reverse_remove(self.serial, &self.socket_name) {
                crate::warn!("could not remove the reverse tunnel: {e}");
            }
        }
        if let Some(port) = self.forward_port.take()
            && let Err(e) = self.adb.forward_remove(self.serial, port) {
                crate::warn!("could not remove the forward tunnel: {e}");
            }
    }
}

impl Drop for Undo<'_> {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.remove_tunnel();
    }
}

/// Push the server (if changed), open the tunnel, start the server, connect video then control,
/// remove the tunnel, read the device name, and wait for the display id. On any failure,
/// everything started so far is undone. `tunnel_host` replaces 127.0.0.1 for the forward tunnel
/// (container use, D-014). Timeouts: 10 s for the connection, 5 s for the display id line.
pub fn launch(adb: &Adb, resources: &Resources, serial: &str, params: &ServerParams, mode: TunnelMode, tunnel_host: Option<&str>) -> Result<Connection> {
    // Push only when the cached copy is missing or stale (Wi-Fi), then copy it into place: the
    // server deletes its own jar at start (see DEVICE_SERVER_PATH).
    let cache = crate::resources::device_server_cache_path();
    adb.push_if_changed(serial, &resources.server, SERVER_SHA256, &cache)?;
    adb.shell(serial, &format!("cp {} {}", crate::adb::shell_quote(&cache), crate::adb::shell_quote(DEVICE_SERVER_PATH)))?;

    let socket_name = params.socket_name();
    let mut undo = Undo { adb, serial, socket_name: socket_name.clone(), reverse: false, forward_port: None, child: None };

    // Tunnel first, then the server (C/server.c:1083, :1091).
    let mut listener = None;
    if mode != TunnelMode::Forward {
        match open_reverse(adb, serial, &socket_name) {
            Ok(l) => {
                undo.reverse = true;
                listener = Some(l);
            }
            Err(e) if mode == TunnelMode::Auto => {
                // C/adb/adb_tunnel.c:125-145
                crate::warn!("'adb reverse' failed, falling back to 'adb forward': {e}");
            }
            Err(e) => return Err(e),
        }
    }
    let port = match &listener {
        Some(_) => None,
        None => {
            let port = open_forward(adb, serial, &socket_name)?;
            undo.forward_port = Some(port);
            Some(port)
        }
    };
    let tunnel = if listener.is_some() { TunnelMode::Reverse } else { TunnelMode::Forward };

    let mut params = params.clone();
    params.tunnel_forward = tunnel == TunnelMode::Forward;
    let args = params.adb_args(serial);
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let screen = match params.screen {
        ScreenTarget::NewDisplay(preset) => preset.to_string(),
        ScreenTarget::Phone { max_size: 0 } => "the phone's screen".to_string(),
        ScreenTarget::Phone { max_size } => format!("the phone's screen, at most {max_size} px"),
    };
    crate::info!("starting scrcpy-server {SERVER_VERSION} on {serial} ({} tunnel, {screen})", if params.tunnel_forward { "forward" } else { "reverse" });
    let mut child = adb.spawn(&arg_refs)?;
    let (display_tx, display_rx) = mpsc::channel();
    let output = ServerOutput::start(&mut child, display_tx);
    undo.child = Some(child);

    let deadline = Instant::now() + CONNECT_TIMEOUT;
    let exited = |undo: &mut Undo| -> Option<Error> {
        let child = undo.child.as_mut()?;
        match child.try_wait() {
            Ok(Some(status)) => {
                output.settle();
                crate::warn!("server process exited early ({status})");
                Some(Error::ServerExited { log_tail: output.tail.text() })
            }
            _ => None,
        }
    };

    // Sockets in the order video, audio, control (S/device/DesktopConnection.java:64-100). The
    // forward tunnel's dummy byte comes on the first one only, video (:66-78).
    let with_audio = params.audio_bit_rate.is_some();
    let (mut video, audio, control) = match (&listener, port) {
        (Some(l), _) => {
            let video = accept(l, deadline, &mut undo, &exited)?;
            let audio = if with_audio { Some(accept(l, deadline, &mut undo, &exited)?) } else { None };
            let control = accept(l, deadline, &mut undo, &exited)?;
            (video, audio, control)
        }
        (None, Some(port)) => {
            let addr = resolve(tunnel_host.unwrap_or("127.0.0.1"), port)?;
            let video = connect_forward(addr, deadline, &mut undo, &exited)?;
            let audio = if with_audio { Some(TcpStream::connect_timeout(&addr, remaining(deadline)?)?) } else { None };
            let control = TcpStream::connect_timeout(&addr, remaining(deadline)?)?;
            (video, audio, control)
        }
        (None, None) => unreachable!("a tunnel is open"),
    };
    drop(listener);
    // Nagle off on the control socket (C/server.c:712).
    let _ = control.set_nodelay(true);
    // "we don't need the adb tunnel anymore" (C/server.c:716-718).
    undo.remove_tunnel();

    // Device meta on the first socket: 64 bytes, NUL-padded UTF-8; force the last byte to NUL
    // (C/server.c:595-610).
    video.set_read_timeout(Some(remaining(deadline)?))?;
    let mut meta = [0u8; DEVICE_NAME_FIELD_LENGTH];
    if let Err(e) = video.read_exact(&mut meta) {
        if let Some(err) = exited(&mut undo) {
            return Err(err);
        }
        return Err(match e.kind() {
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => Error::Timeout("the device name from the server"),
            _ => Error::Protocol(format!("could not read the device name: {e}")),
        });
    }
    video.set_read_timeout(None)?;
    meta[DEVICE_NAME_FIELD_LENGTH - 1] = 0;
    let end = meta.iter().position(|&b| b == 0).unwrap_or(meta.len());
    let device_name = String::from_utf8_lossy(&meta[..end]).into_owned();

    // A new display logs its id (PROTOCOL.md §2.4); the phone's own screen is display 0.
    let display_id = match params.screen {
        ScreenTarget::NewDisplay(_) => wait_display_id(&display_rx, &mut undo, &exited)?,
        ScreenTarget::Phone { .. } => PHONE_DISPLAY_ID,
    };
    crate::info!("connected to {device_name}: display {display_id}, {:?} tunnel", tunnel);

    let process = undo.child.take().expect("child is running");
    drop(undo);
    Ok(Connection { scid: params.scid, video, audio, control, device_name, display_id, process, tunnel, output })
}

/// `adb reverse` on the first port of [`PORT_RANGE`] that we can listen on
/// (C/adb/adb_tunnel.c:16-75). An `adb reverse` failure ends the search at once: it would fail
/// on any port.
fn open_reverse(adb: &Adb, serial: &str, socket_name: &str) -> Result<TcpListener> {
    let mut last_err = None;
    for port in PORT_RANGE {
        adb.reverse(serial, socket_name, port)?;
        // Listen on 127.0.0.1 (C/adb/adb_tunnel.c:11-12).
        match TcpListener::bind((Ipv4Addr::LOCALHOST, port)) {
            Ok(l) => {
                l.set_nonblocking(true)?;
                crate::debug!("reverse tunnel localabstract:{socket_name} -> tcp:{port}");
                return Ok(l);
            }
            Err(e) => {
                crate::warn!("could not listen on port {port}: {e}");
                last_err = Some(e);
                if let Err(e) = adb.reverse_remove(serial, socket_name) {
                    crate::warn!("could not remove the reverse tunnel on port {port}: {e}");
                }
            }
        }
    }
    Err(Error::Io(last_err.unwrap_or_else(|| io::Error::other("empty port range"))))
}

/// `adb forward` on the first port of [`PORT_RANGE`] that adb accepts (C/adb/adb_tunnel.c:77-115).
fn open_forward(adb: &Adb, serial: &str, socket_name: &str) -> Result<u16> {
    let mut last_err = None;
    for port in PORT_RANGE {
        match adb.forward(serial, port, socket_name) {
            Ok(()) => {
                crate::debug!("forward tunnel tcp:{port} -> localabstract:{socket_name}");
                return Ok(port);
            }
            Err(e) => {
                crate::warn!("could not forward port {port}: {e}");
                last_err = Some(e);
            }
        }
    }
    Err(last_err.unwrap_or_else(|| Error::InvalidArgument("empty port range".into())))
}

fn remaining(deadline: Instant) -> Result<Duration> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() { Err(Error::Timeout("the server connection")) } else { Ok(left) }
}

fn resolve(host: &str, port: u16) -> Result<SocketAddr> {
    (host, port)
        .to_socket_addrs()?
        .next()
        .ok_or_else(|| Error::InvalidArgument(format!("tunnel host \"{host}\" does not resolve")))
}

type ExitCheck<'f> = dyn Fn(&mut Undo) -> Option<Error> + 'f;

/// Reverse tunnel: accept one connection from the server.
fn accept(listener: &TcpListener, deadline: Instant, undo: &mut Undo, exited: &ExitCheck) -> Result<TcpStream> {
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                // Accepted sockets may inherit the listener's non-blocking mode (BSD/macOS).
                stream.set_nonblocking(false)?;
                return Ok(stream);
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                if let Some(err) = exited(undo) {
                    return Err(err);
                }
                remaining(deadline)?;
                thread::sleep(Duration::from_millis(5));
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e.into()),
        }
    }
}

/// Forward tunnel: connect and read the dummy byte, which proves the server is behind the
/// tunnel (S/device/DesktopConnection.java:68-72); retry 100 x 100 ms (C/server.c:489-538, :663-664).
fn connect_forward(addr: SocketAddr, deadline: Instant, undo: &mut Undo, exited: &ExitCheck) -> Result<TcpStream> {
    for attempt in 1..=FORWARD_ATTEMPTS {
        if let Some(err) = exited(undo) {
            return Err(err);
        }
        let left = remaining(deadline)?;
        match TcpStream::connect_timeout(&addr, left.min(Duration::from_secs(2))) {
            Ok(mut stream) => {
                stream.set_read_timeout(Some(left.min(Duration::from_secs(2))))?;
                let mut byte = [0u8; 1];
                match stream.read(&mut byte) {
                    Ok(1) => {
                        stream.set_read_timeout(None)?;
                        crate::debug!("forward connection ready after {attempt} attempt(s)");
                        return Ok(stream);
                    }
                    Ok(_) => crate::debug!("forward attempt {attempt}: server not listening yet"),
                    Err(e) => crate::debug!("forward attempt {attempt}: {e}"),
                }
            }
            Err(e) => crate::debug!("forward attempt {attempt}: connect: {e}"),
        }
        thread::sleep(FORWARD_RETRY_DELAY.min(deadline.saturating_duration_since(Instant::now())));
    }
    Err(Error::Timeout("the server connection"))
}

fn wait_display_id(rx: &Receiver<u32>, undo: &mut Undo, exited: &ExitCheck) -> Result<u32> {
    let deadline = Instant::now() + DISPLAY_ID_TIMEOUT;
    loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(id) => return Ok(id),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                // stdout closed without the line: the server is gone or never logged it.
                if let Some(err) = exited(undo) {
                    return Err(err);
                }
                thread::sleep(Duration::from_millis(50));
            }
        }
        if let Some(err) = exited(undo) {
            return Err(err);
        }
        if Instant::now() >= deadline {
            return Err(Error::Timeout("the virtual display id (\"New display\" server log line)"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> ServerParams {
        ServerParams {
            scid: 0x1234abcd,
            screen: ScreenTarget::NewDisplay(Preset::DEFAULT),
            codec: VideoCodec::H265,
            bit_rate: 8_000_000,
            max_fps: None,
            keep_active: true,
            vd_destroy_content: true,
            tunnel_forward: false,
            clipboard_autosync: false,
            audio_bit_rate: None,
        }
    }

    #[test]
    fn adb_args_defaults() {
        assert_eq!(
            params().adb_args("R5CX00TEST01"),
            [
                "-s",
                "R5CX00TEST01",
                "shell",
                "CLASSPATH=/data/local/tmp/phonestra/scrcpy-server.jar",
                "app_process",
                "/",
                "com.genymobile.scrcpy.Server",
                "5.0.1",
                "scid=1234abcd",
                "log_level=info",
                "video_codec=h265",
                "video_bit_rate=8000000",
                "audio=false",
                "control=true",
                "new_display=1920x1200/200",
                "flex_display=true",
                "keep_active=true",
                "clipboard_autosync=false",
            ]
        );
    }

    #[test]
    fn adb_args_non_defaults() {
        let p = ServerParams {
            scid: 0x5,
            screen: ScreenTarget::NewDisplay(Preset { width: 1280, height: 720, dpi: 160 }),
            codec: VideoCodec::H264,
            bit_rate: 4_000_000,
            max_fps: Some(60.0),
            keep_active: false,
            vd_destroy_content: false,
            tunnel_forward: true,
            clipboard_autosync: true,
            audio_bit_rate: None,
        };
        let args = p.adb_args("1.2.3.4:5555");
        assert_eq!(
            args[8..],
            [
                "scid=00000005",
                "log_level=info",
                "video_codec=h264",
                "video_bit_rate=4000000",
                "max_fps=60",
                "audio=false",
                "control=true",
                "tunnel_forward=true",
                "new_display=1280x720/160",
                "flex_display=true",
                "keep_active=false",
                "vd_destroy_content=false",
                "clipboard_autosync=true",
            ]
        );
        assert_eq!(ServerParams { max_fps: Some(29.97), ..p.clone() }.adb_args("x")[12], "max_fps=29.97");
        // Phase 4d: sound (PROTOCOL.md §9).
        let args = ServerParams { audio_bit_rate: Some(128_000), ..p }.adb_args("x");
        let at = args.iter().position(|a| a == "audio=true").expect("audio on");
        assert_eq!(args[at..at + 4], ["audio=true", "audio_codec=opus", "audio_source=output", "audio_bit_rate=128000"]);
        assert!(!args.iter().any(|a| a == "audio=false"));
    }

    /// D-027: the phone's own screen. No new display (so no flex_display, and
    /// vd_destroy_content, which only concerns a new display, is never written).
    #[test]
    fn adb_args_phone_screen() {
        let p = ServerParams { screen: ScreenTarget::Phone { max_size: 0 }, vd_destroy_content: false, ..params() };
        let args = p.adb_args("R5CX00TEST01");
        assert_eq!(
            args[8..],
            [
                "scid=1234abcd",
                "log_level=info",
                "video_codec=h265",
                "video_bit_rate=8000000",
                "audio=false",
                "control=true",
                "display_id=0",
                "keep_active=true",
                "clipboard_autosync=false",
            ]
        );
        let capped = ServerParams { screen: ScreenTarget::Phone { max_size: 1920 }, ..params() }.adb_args("x");
        let at = capped.iter().position(|a| a == "display_id=0").unwrap();
        assert_eq!(capped[at + 1], "max_size=1920");
        assert!(!capped.iter().any(|a| a.starts_with("new_display") || a.starts_with("flex_display")));
    }

    #[test]
    fn socket_name_and_scid() {
        assert_eq!(params().socket_name(), "scrcpy_1234abcd");
        for _ in 0..100 {
            assert!(random_scid() <= 0x7FFF_FFFF);
        }
        assert_ne!(random_scid(), random_scid());
    }

    #[test]
    fn parses_new_display_line() {
        assert_eq!(parse_new_display("[server] INFO: New display: 1920x1200/200 (id=6)"), Some((1920, 1200, 200, 6)));
        assert_eq!(parse_new_display("[server] INFO: New display: 3840x2160/400 (id=123)"), Some((3840, 2160, 400, 123)));
        assert_eq!(parse_new_display("[server] INFO: Device: [samsung] SM-S928B"), None);
        assert_eq!(parse_new_display("[server] INFO: New display: 1920x1200/200 (id=x)"), None);
    }

    #[test]
    fn log_tail_is_bounded() {
        let t = LogTail::default();
        for i in 0..100 {
            t.push(format!("line {i}"));
        }
        let text = t.text();
        assert_eq!(text.lines().count(), LOG_TAIL_LINES);
        assert!(text.ends_with("line 99"));
        assert!(text.starts_with(&format!("line {}", 100 - LOG_TAIL_LINES)));
    }
}
