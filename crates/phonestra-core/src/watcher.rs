//! Plug-in detection (Phase 4, D-022): one long-lived `adb track-devices -l`, adb's own push
//! notification, so nothing polls.
//!
//! What adb prints (measured with adb 37.0.3; the host service `host:track-devices-l` dumped
//! as is by the client): a stream of blocks, each **4 lowercase hex digits giving the payload
//! length, then the payload**. The payload is the full device list in `adb devices -l`'s line
//! format, without the "List of devices attached" header; an empty list is `0000`. A block
//! comes at once on connect and again after every change of any transport (plugged, unplugged,
//! authorised, offline, …).
//!
//! [`DeviceWatcher`] turns each block into the same [`Device`] list as [`crate::device::discover`]
//! (endpoints grouped by `ro.serialno`). It reports the list once at start and then on every
//! change, from its own thread. If the adb process ends (adb server killed or restarted, `adb
//! kill-server`), it reports an empty list and restarts with a backoff (0.5 s, doubling up to
//! 8 s). Starting `adb track-devices` starts the adb server too, as any adb command does.

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read};

use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::adb::{Adb, TiedChild};
use crate::device::{Device, group_endpoints_with, parse_devices_l};
use crate::Result;

/// First wait before restarting a failed `adb track-devices`; doubles up to [`MAX_BACKOFF`].
const MIN_BACKOFF: Duration = Duration::from_millis(500);
const MAX_BACKOFF: Duration = Duration::from_secs(8);
/// A run that lasted this long resets the backoff.
const HEALTHY_RUN: Duration = Duration::from_secs(10);

/// Receives the full phone list: once at start, then after every change. Called on the
/// watcher's thread, in order; return quickly. Calling [`DeviceWatcher::stop`] from inside is
/// allowed (it does not wait for itself).
pub trait DeviceListener: Send + Sync {
    fn on_devices(&self, devices: Vec<Device>);
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// One block of `adb track-devices` output: `Ok(None)` at a clean end of stream before it.
/// The length prefix must be 4 hex digits; anything else is an `InvalidData` error.
pub fn read_track_block<R: Read>(r: &mut R) -> io::Result<Option<String>> {
    let mut len = [0u8; 4];
    let mut got = 0;
    while got < len.len() {
        match r.read(&mut len[got..]) {
            Ok(0) if got == 0 => return Ok(None),
            Ok(0) => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "adb track-devices: cut off inside a length")),
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    let text = std::str::from_utf8(&len).ok().filter(|t| t.bytes().all(|b| b.is_ascii_hexdigit()));
    let Some(n) = text.and_then(|t| usize::from_str_radix(t, 16).ok()) else {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("adb track-devices: bad length prefix {:?}", String::from_utf8_lossy(&len))));
    };
    let mut payload = vec![0u8; n];
    r.read_exact(&mut payload)?;
    Ok(Some(String::from_utf8_lossy(&payload).into_owned()))
}

/// `ro.serialno` and `ro.product.model` of a ready serial, in one shell round trip.
fn query_identity(adb: &Adb, serial: &str) -> (Option<String>, Option<String>) {
    match adb.shell(serial, "getprop ro.serialno; getprop ro.product.model") {
        Ok(out) => {
            let mut lines = out.stdout.lines().map(str::trim);
            let id = lines.next().filter(|s| !s.is_empty()).map(str::to_string);
            let model = lines.next().filter(|s| !s.is_empty()).map(str::to_string);
            (id, model)
        }
        Err(e) => {
            crate::debug!("device watcher: getprop on {serial}: {e}");
            (None, None)
        }
    }
}

/// Turns blocks into phone lists. The identity of a serial is learnt when it is ready and kept
/// while adb keeps listing that serial (in any state), so a change elsewhere doesn't query every
/// phone again, and an endpoint going offline stays with its phone. A serial that disappears is
/// forgotten (it could come back as another phone, e.g. `ip:5555`).
struct Grouper {
    /// serial → (`ro.serialno`, `ro.product.model`), only for answered queries.
    identities: HashMap<String, (String, Option<String>)>,
}

impl Grouper {
    fn new() -> Self {
        Grouper { identities: HashMap::new() }
    }

    fn devices(&mut self, block: &str, mut query: impl FnMut(&str) -> (Option<String>, Option<String>)) -> Vec<Device> {
        let entries = parse_devices_l(block);
        self.identities.retain(|serial, _| entries.iter().any(|(e, _)| &e.serial == serial));
        let known = self.identities.clone();
        let identities = &mut self.identities;
        group_endpoints_with(
            entries,
            |serial| {
                if let Some((id, model)) = identities.get(serial) {
                    return (Some(id.clone()), model.clone());
                }
                let (id, model) = query(serial);
                if let Some(id) = &id {
                    identities.insert(serial.to_string(), (id.clone(), model.clone()));
                }
                (id, model)
            },
            |serial| known.get(serial).cloned(),
        )
    }
}

struct Shared {
    adb: Adb,
    listener: Arc<dyn DeviceListener>,
    /// The running `adb track-devices` (tied to this process, FINDINGS §18); `None` once
    /// stopping (no new one is started then).
    child: Mutex<Option<TiedChild>>,
    stopping: Mutex<bool>,
    wake: Condvar,
    /// Set when [`run`] has returned.
    finished: Mutex<bool>,
    done: Condvar,
}

impl Shared {
    fn stopping(&self) -> bool {
        *lock(&self.stopping)
    }

    fn report(&self, devices: Vec<Device>) {
        if !self.stopping() {
            self.listener.on_devices(devices);
        }
    }
}

/// A running watcher; [`DeviceWatcher::stop`] (or drop) ends it.
pub struct DeviceWatcher {
    shared: Arc<Shared>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl DeviceWatcher {
    /// Start watching. Returns at once; the first list follows from the watcher's thread as soon
    /// as adb answers (typically within 50 ms, or ~1 s if the adb server has to start first).
    pub fn start(adb: &Adb, listener: Arc<dyn DeviceListener>) -> Result<DeviceWatcher> {
        let shared = Arc::new(Shared {
            adb: adb.clone(),
            listener,
            child: Mutex::new(None),
            stopping: Mutex::new(false),
            wake: Condvar::new(),
            finished: Mutex::new(false),
            done: Condvar::new(),
        });
        let thread = thread::Builder::new().name("phonestra-devices".into()).spawn({
            let shared = shared.clone();
            move || {
                run(&shared);
                *lock(&shared.finished) = true;
                shared.done.notify_all();
            }
        })?;
        Ok(DeviceWatcher { shared, thread: Mutex::new(Some(thread)) })
    }

    /// Stop: kill `adb track-devices` and end the thread. No `on_devices` call starts after this
    /// returns (unless called from inside one). Idempotent.
    pub fn stop(&self) {
        *lock(&self.shared.stopping) = true;
        self.shared.wake.notify_all();
        if let Some(child) = lock(&self.shared.child).as_mut() {
            // adb exits, its output ends, and the thread below waits for it.
            child.release();
        }
        let handle = lock(&self.thread).take();
        if let Some(h) = handle.filter(|h| h.thread().id() != thread::current().id()) {
            // Normally ~10 ms. Never hang the caller (the app's quit) on an adb that won't die:
            // after STOP_WAIT the thread is left to finish on its own.
            let finished = lock(&self.shared.finished);
            let (finished, _) = self.shared.done.wait_timeout_while(finished, STOP_WAIT, |f| !*f).unwrap_or_else(|p| p.into_inner());
            if *finished {
                drop(finished);
                let _ = h.join();
            } else {
                crate::warn!("device watcher: adb track-devices didn't end within {} s; not waiting for it", STOP_WAIT.as_secs());
            }
        }
    }
}

/// How long [`DeviceWatcher::stop`] waits for the watcher's thread.
const STOP_WAIT: Duration = Duration::from_secs(3);

impl Drop for DeviceWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run(shared: &Shared) {
    let mut grouper = Grouper::new();
    let mut backoff = MIN_BACKOFF;
    // The last block seen (a restart that finds the same list reports nothing), and the last
    // list reported (blocks that differ only in transport ids give the same list).
    let mut last: Option<String> = None;
    let mut last_reported: Option<String> = None;
    loop {
        let started = Instant::now();
        let stdout = {
            let mut slot = lock(&shared.child);
            if shared.stopping() {
                break;
            }
            match shared.adb.spawn_tied(&["track-devices", "-l"]) {
                Ok(mut child) => {
                    if let Some(err) = child.child.stderr.take() {
                        let _ = thread::Builder::new().name("phonestra-devices-stderr".into()).spawn(move || {
                            for line in BufReader::new(err).lines().map_while(io::Result::ok) {
                                crate::debug!("adb track-devices: {line}");
                            }
                        });
                    }
                    let stdout = child.child.stdout.take();
                    *slot = Some(child);
                    stdout
                }
                Err(e) => {
                    crate::warn!("could not start adb track-devices: {e}");
                    None
                }
            }
        };
        let mut blocks = 0u32;
        let ended = match stdout {
            Some(mut out) => loop {
                match read_track_block(&mut out) {
                    Ok(Some(block)) => {
                        blocks += 1;
                        if last.as_deref() != Some(block.as_str()) {
                            let devices = grouper.devices(&block, |serial| query_identity(&shared.adb, serial));
                            last = Some(block);
                            let summary = format!("{devices:?}");
                            if last_reported.as_deref() != Some(summary.as_str()) {
                                crate::debug!("device list changed: {} phone(s)", devices.len());
                                last_reported = Some(summary);
                                shared.report(devices);
                            }
                        }
                    }
                    Ok(None) => break "end of output".to_string(),
                    Err(e) => break e.to_string(),
                }
            },
            None => "not started".to_string(),
        };
        let status = lock(&shared.child).take().map(|mut c| c.end().map(|s| s.to_string()).unwrap_or_default());
        if shared.stopping() {
            break;
        }
        if blocks > 0 && started.elapsed() >= HEALTHY_RUN {
            backoff = MIN_BACKOFF;
        }
        crate::warn!(
            "adb track-devices ended ({ended}{}); restarting in {:.1} s",
            status.map(|s| format!(", {s}")).unwrap_or_default(),
            backoff.as_secs_f32()
        );
        // Without the adb server nothing is reachable: say so (once) until it is back. Every
        // serial has left, so identities are learnt again.
        grouper = Grouper::new();
        if last.as_deref().is_some_and(|l| !l.is_empty()) {
            last = Some(String::new());
            last_reported = Some(format!("{:?}", Vec::<Device>::new()));
            shared.report(Vec::new());
        }
        let guard = lock(&shared.stopping);
        let (guard, _) = shared.wake.wait_timeout_while(guard, backoff, |stopping| !*stopping).unwrap_or_else(|p| p.into_inner());
        if *guard {
            break;
        }
        drop(guard);
        backoff = (backoff * 2).min(MAX_BACKOFF);
    }
    crate::debug!("device watcher stopped");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::{EndpointState, Transport};

    /// Captured from `adb track-devices -l` (adb 37.0.3, macOS) with the serial replaced (same
    /// length once padded, so the length prefix is the real one; adb pads serials to 22 columns):
    /// the S24 Ultra over USB.
    const CAPTURED: &[u8] = b"0065R5CX00TEST01           device usb:35651584X product:e3qxeea model:SM_S928B device:e3q transport_id:3\n";

    #[test]
    fn reads_captured_framing() {
        let mut r = CAPTURED;
        let block = read_track_block(&mut r).unwrap().unwrap();
        assert_eq!(block.len(), 0x65);
        assert!(block.starts_with("R5CX00TEST01 ") && block.ends_with("transport_id:3\n"));
        assert_eq!(read_track_block(&mut r).unwrap(), None, "clean end");
        let entries = parse_devices_l(&block);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].0.serial, "R5CX00TEST01");
        assert_eq!(entries[0].0.transport, Transport::Usb);
        assert_eq!(entries[0].0.state, EndpointState::Ready);
    }

    #[test]
    fn reads_a_stream_of_blocks_including_empty_ones() {
        let body = "R5CX00TEST01\tunauthorized usb:1-1 transport_id:4\n";
        let mut stream = format!("0000{:04x}{body}", body.len()).into_bytes();
        stream.extend_from_slice(CAPTURED);
        stream.extend_from_slice(b"0000");
        let mut r = &stream[..];
        assert_eq!(read_track_block(&mut r).unwrap().as_deref(), Some(""));
        assert_eq!(read_track_block(&mut r).unwrap().as_deref(), Some(body));
        assert!(read_track_block(&mut r).unwrap().unwrap().contains("device usb:"));
        assert_eq!(read_track_block(&mut r).unwrap().as_deref(), Some(""));
        assert_eq!(read_track_block(&mut r).unwrap(), None);
        // Upper-case hex is accepted (adb prints lower case).
        assert_eq!(read_track_block(&mut &b"000Aabcdefghij"[..]).unwrap().as_deref(), Some("abcdefghij"));
    }

    #[test]
    fn rejects_bad_framing() {
        // adb's daemon banner would be a protocol error here (it goes to stderr, measured).
        let e = read_track_block(&mut &b"* daemon not running"[..]).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidData);
        assert_eq!(read_track_block(&mut &b"00"[..]).unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
        assert_eq!(read_track_block(&mut &b"0010short"[..]).unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
        assert_eq!(read_track_block(&mut &b"+0010123456789abcdef"[..]).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn groups_and_caches_identities_of_ready_serials() {
        let mut g = Grouper::new();
        let queries = std::cell::RefCell::new(Vec::new());
        let usb = "R5CX00TEST01 device usb:1-1 product:e3qxeea model:SM_S928B device:e3q transport_id:3\n";
        let wifi = "adb-R5CX00TEST01-gQ7xYz._adb-tls-connect._tcp device product:e3qxeea model:SM_S928B device:e3q transport_id:5\n";
        let q = |s: &str| {
            queries.borrow_mut().push(s.to_string());
            (Some("R5CX00TEST01".to_string()), Some("SM-S928B".to_string()))
        };
        let d = g.devices(usb, q);
        assert_eq!((d.len(), d[0].id.as_str(), d[0].model.as_str()), (1, "R5CX00TEST01", "SM-S928B"));
        // Wi-Fi joins: one phone, two endpoints; only the new serial is queried.
        let d = g.devices(&format!("{usb}{wifi}"), q);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].endpoints.len(), 2);
        assert_eq!(queries.borrow().len(), 2);
        // Wi-Fi goes offline: it stays with its phone (known identity), nothing is queried.
        let wifi_offline = wifi.replace(" device product", " offline product");
        let d = g.devices(&format!("{usb}{wifi_offline}"), q);
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].endpoints.len(), 2);
        assert_eq!(d[0].preferred_endpoint().unwrap().serial, "R5CX00TEST01");
        g.devices(&format!("{usb}{wifi}"), q);
        assert_eq!(queries.borrow().len(), 2);
        // USB disappears and comes back: queried again (a serial that left may come back as
        // another phone).
        g.devices(wifi, q);
        g.devices(&format!("{usb}{wifi}"), q);
        assert_eq!(queries.borrow().len(), 3);
        // A serial first seen offline is its own entry (nothing is known about it).
        let d = g.devices("10.0.0.9:5555 offline transport_id:9\n", q);
        assert_eq!(d[0].id, "10.0.0.9:5555");
        assert!(g.devices("", q).is_empty());
        assert!(g.identities.is_empty());
    }

    #[test]
    fn failed_queries_are_not_cached() {
        let mut g = Grouper::new();
        let usb = "R5CX00TEST01 device usb:1-1 transport_id:3\n";
        let mut calls = 0;
        let d = g.devices(usb, |_| {
            calls += 1;
            (None, None)
        });
        assert_eq!(d[0].id, "R5CX00TEST01", "falls back to the serial");
        g.devices(usb, |_| {
            calls += 1;
            (Some("R5CX00TEST01".into()), None)
        });
        assert_eq!(calls, 2);
    }

    #[cfg(unix)]
    #[test]
    fn restarts_after_the_process_ends_and_stops_cleanly() {
        // A fake adb: prints one list and exits, like `adb track-devices` when the server dies.
        let dir = std::env::temp_dir().join(format!("phonestra-test-watch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("adb");
        let block = "R5CX00TEST01\tunauthorized usb:1-1 transport_id:4\n";
        let escaped = block.replace('\t', "\\t").replace('\n', "\\n");
        std::fs::write(&fake, format!("#!/bin/sh\nprintf '{:04x}{escaped}'\n", block.len())).unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        struct Collect(Mutex<Vec<usize>>, Condvar);
        impl DeviceListener for Collect {
            fn on_devices(&self, devices: Vec<Device>) {
                lock(&self.0).push(devices.len());
                self.1.notify_all();
            }
        }
        let collect = Arc::new(Collect(Mutex::new(Vec::new()), Condvar::new()));
        let watcher = DeviceWatcher::start(&Adb::new(fake), collect.clone()).unwrap();
        // List, then empty when the process ends, then the list again after the 0.5 s backoff.
        let got = collect.1.wait_timeout_while(lock(&collect.0), Duration::from_secs(5), |v| v.len() < 3).unwrap().0.clone();
        assert_eq!(got[..3], [1, 0, 1]);
        let t = Instant::now();
        watcher.stop();
        assert!(t.elapsed() < Duration::from_secs(2), "stop interrupts the backoff");
        let n = lock(&collect.0).len();
        thread::sleep(Duration::from_millis(700));
        assert_eq!(lock(&collect.0).len(), n, "nothing after stop");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
