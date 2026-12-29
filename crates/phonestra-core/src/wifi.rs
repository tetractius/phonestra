//! Wi-Fi (Phase 4b, D-023): Wireless debugging discovery and pairing, the "is this phone
//! reachable over Wi-Fi" question, and the unencrypted `adb tcpip` fallback.
//!
//! Everything goes through adb (plan, Architecture 2): adb 37's built-in mDNS ("adb discovery"
//! backend; no Bonjour or avahi needed) finds phones, `adb pair` pairs, and adb connects paired
//! phones by itself.
//!
//! **Security** (FINDINGS §8, D-015):
//! - Nothing here ever connects to an `_adb._tcp` service. Another device on the measured LAN
//!   advertises an open adb port that way; [`MdnsKind::OpenAdb`] exists only so callers can tell
//!   it apart.
//! - [`pair`] is only for a pairing service the user started on their phone (QR code or pairing
//!   code dialog); [`find_pairing_service`] looks only at `_adb-tls-pairing._tcp` services.
//! - [`enable_tcpip`] is the explicit, warned fallback: video and input then cross the LAN **in
//!   the clear** and port 5555 stays open until [`disable_tcpip`] or a reboot.


use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use crate::adb::{Adb, DEFAULT_TIMEOUT};
use crate::device::{self, EndpointState, TLS_SERIAL_SUFFIX, Transport};
use crate::{Error, Result};

/// `adb pair` can take a while: TLS handshake plus SPAKE2 over Wi-Fi.
const PAIR_TIMEOUT: Duration = Duration::from_secs(30);
/// How often [`pair_with_qr`] looks for the phone's pairing service.
const QR_POLL: Duration = Duration::from_millis(500);
/// The port [`enable_tcpip`] opens (adb's and scrcpy's default for `tcpip`).
pub const TCPIP_PORT: u16 = 5555;
/// adbd restarts after `tcpip`/`usb`: time allowed for the phone to come back.
const ADBD_RESTART_WAIT: Duration = Duration::from_secs(15);

// ---- mDNS ----------------------------------------------------------------------------------------

/// The kind of an adb mDNS service (`adb mdns services`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MdnsKind {
    /// `_adb-tls-connect._tcp`: a phone with Wireless debugging on. adb connects it by itself
    /// once paired.
    TlsConnect,
    /// `_adb-tls-pairing._tcp`: a phone showing "Pair device with pairing code", or one that
    /// scanned our QR code (its instance name is then the QR's `S:` name).
    TlsPairing,
    /// `_adb._tcp`: an **open, unencrypted** adb port. Never connected to (FINDINGS §8).
    OpenAdb,
    /// Anything else (kept for the log).
    Other(String),
}

/// One line of `adb mdns services`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MdnsService {
    /// The mDNS instance name: `adb-<ro.serialno>-<suffix>` for a phone's own services, the QR
    /// code's name for a QR pairing service.
    pub instance: String,
    pub kind: MdnsKind,
    /// `<ip>:<port>` as adb prints it.
    pub host_port: String,
}

/// Parse `adb mdns services`: a header line, then `<instance>\t<type>\t<ip>:<port>` per service.
/// Older adb versions print the type with a trailing dot (`_adb-tls-pairing._tcp.`, the form
/// Android Studio's parser expects: `([^\t]+)\t*_adb-tls-pairing._tcp.\t*([^:]+):([0-9]+)`).
pub fn parse_mdns_services(output: &str) -> Vec<MdnsService> {
    let mut out = Vec::new();
    for line in output.lines() {
        let line = line.trim_end();
        if line.trim().is_empty() || line.starts_with("List of discovered mdns services") || line.starts_with('*') {
            continue;
        }
        let fields: Vec<&str> = if line.contains('\t') {
            line.split('\t').map(str::trim).filter(|f| !f.is_empty()).collect()
        } else {
            line.split_whitespace().collect()
        };
        let [instance @ .., kind, host_port] = fields.as_slice() else { continue };
        if instance.is_empty() || !host_port.contains(':') {
            continue;
        }
        let kind = match kind.trim_end_matches('.') {
            "_adb-tls-connect._tcp" => MdnsKind::TlsConnect,
            "_adb-tls-pairing._tcp" => MdnsKind::TlsPairing,
            "_adb._tcp" => MdnsKind::OpenAdb,
            other => MdnsKind::Other(other.to_string()),
        };
        out.push(MdnsService { instance: instance.join(" "), kind, host_port: host_port.to_string() });
    }
    out
}

/// `adb mdns services`.
pub fn mdns_services(adb: &Adb) -> Result<Vec<MdnsService>> {
    Ok(parse_mdns_services(&adb.run(&["mdns", "services"], DEFAULT_TIMEOUT)?.stdout))
}

/// `adb mdns check`: adb's own words, e.g. "mdns daemon version [adb discovery 0.0.0]", or an
/// error when its mDNS is off (`ADB_MDNS=0`, or an adb without it).
pub fn mdns_check(adb: &Adb) -> Result<String> {
    let out = adb.run(&["mdns", "check"], DEFAULT_TIMEOUT)?;
    Ok(format!("{}{}", out.stdout, out.stderr).trim().to_string())
}

// ---- pairing -------------------------------------------------------------------------------------

/// Prefix of the service names [`qr_pairing_payload`] makes (Android Studio's is `studio-`).
pub const QR_SERVICE_PREFIX: &str = "phonestra-";

/// A QR pairing offer: show `qr_text` as a QR code; the phone (Developer options › Wireless
/// debugging › Pair device with QR code) then advertises `service_name` as a
/// `_adb-tls-pairing._tcp` service, and [`pair_with_qr`] pairs with `password`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrPairing {
    pub service_name: String,
    pub password: String,
    /// `WIFI:T:ADB;S:<service_name>;P:<password>;;`
    pub qr_text: String,
}

/// The QR text. Format from Android Studio's `WiFiPairingServiceImplKt.createPairingString`
/// (Android Studio 2026.2, `plugins/android/lib/android.jar`, string template
/// `WIFI:T:ADB;S:\u0001;P:\u0001;;`, checked with `javap`).
pub fn qr_text(service_name: &str, password: &str) -> String {
    format!("WIFI:T:ADB;S:{service_name};P:{password};;")
}

/// A fresh QR pairing offer: `phonestra-` + 10 random `[a-z0-9]`, and a 12-character random
/// `[A-Za-z0-9]` password, from `/dev/urandom`. (Android Studio uses `studio-` + 10 characters and
/// a 12-character password from a larger alphabet; letters and digits avoid the WIFI-QR format's
/// escaping rules for `\ ; , : "`.)
pub fn qr_pairing_payload() -> Result<QrPairing> {
    const NAME: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    const PASSWORD: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let service_name = format!("{QR_SERVICE_PREFIX}{}", random_string(10, NAME)?);
    let password = random_string(12, PASSWORD)?;
    let qr_text = qr_text(&service_name, &password);
    Ok(QrPairing { service_name, password, qr_text })
}

/// `len` characters of `alphabet`, uniformly (rejection sampling on the OS's secure random
/// bytes, [`crate::sys::fill_random`]).
fn random_string(len: usize, alphabet: &[u8]) -> Result<String> {
    let limit = 256 - 256 % alphabet.len();
    let mut out = String::with_capacity(len);
    let mut buf = [0u8; 64];
    while out.len() < len {
        crate::sys::fill_random(&mut buf)?;
        for &b in &buf {
            if (b as usize) < limit && out.len() < len {
                out.push(alphabet[b as usize % alphabet.len()] as char);
            }
        }
    }
    Ok(out)
}

/// The pairing service to use, from [`mdns_services`]'s list: with `name`, the
/// `_adb-tls-pairing._tcp` service of that instance (the QR flow); without, the phone's own
/// pairing-code service (the "Pair device with pairing code" dialog): the only one, or the first
/// that isn't another tool's QR offer (`studio-…`, `phonestra-…`). Never an `_adb._tcp` service.
pub fn choose_pairing_service<'a>(services: &'a [MdnsService], name: Option<&str>) -> Option<&'a MdnsService> {
    let mut pairing = services.iter().filter(|s| s.kind == MdnsKind::TlsPairing);
    match name {
        Some(n) => pairing.find(|s| s.instance == n),
        None => {
            let all: Vec<&MdnsService> = pairing.collect();
            all.iter()
                .find(|s| !s.instance.starts_with("studio-") && !s.instance.starts_with(QR_SERVICE_PREFIX))
                .or(all.first())
                .copied()
        }
    }
}

/// [`choose_pairing_service`] on a fresh `adb mdns services`: its `ip:port`.
pub fn find_pairing_service(adb: &Adb, name: Option<&str>) -> Result<Option<String>> {
    let services = mdns_services(adb)?;
    Ok(choose_pairing_service(&services, name).map(|s| s.host_port.clone()))
}

/// What a successful `adb pair` said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairResult {
    /// The address paired with, `ip:port`.
    pub paired_to: String,
    /// The phone's Wireless debugging id (`adb-<ro.serialno>-<suffix>`), which adb's mDNS then
    /// connects by itself.
    pub guid: Option<String>,
}

/// Parse `adb pair`'s output. Success: `Successfully paired to <ip:port> [guid=<guid>]` (the
/// form Android Studio parses: `Successfully paired to ([^:]*):([0-9]*) \[guid=([^\]]*)\]`).
pub(crate) fn parse_pair_output(text: &str) -> std::result::Result<PairResult, String> {
    for line in text.lines() {
        if let Some(rest) = line.trim().strip_prefix("Successfully paired to ") {
            let (addr, guid) = match rest.split_once(" [guid=") {
                Some((a, g)) => (a.trim(), Some(g.trim_end_matches(']').trim().to_string())),
                None => (rest.trim(), None),
            };
            return Ok(PairResult { paired_to: addr.to_string(), guid: guid.filter(|g| !g.is_empty()) });
        }
    }
    let text = text.trim();
    Err(if text.is_empty() { "adb pair printed nothing".to_string() } else { text.to_string() })
}

/// Reject anything that isn't `<host>:<port>` before it reaches adb's command line.
pub(crate) fn check_host_port(host_port: &str) -> Result<()> {
    let bad = || Error::InvalidArgument(format!("\"{host_port}\" is not <ip>:<port>"));
    let (host, port) = host_port.rsplit_once(':').ok_or_else(bad)?;
    let port_ok = port.parse::<u16>().is_ok_and(|p| p > 0);
    let host_ok = !host.is_empty() && !host.starts_with('-') && host.bytes().all(|b| b.is_ascii_alphanumeric() || b".-:[]%_".contains(&b));
    if port_ok && host_ok { Ok(()) } else { Err(bad()) }
}

/// `adb pair <host_port> <password>`, retried once on adb's "protocol fault" (the first try failed
/// that way in Phase 0, FINDINGS §8). Only for a pairing service the user started on the phone.
/// Blocks up to ~1 minute.
pub fn pair(adb: &Adb, host_port: &str, password: &str) -> Result<PairResult> {
    check_host_port(host_port)?;
    if password.is_empty() || password.starts_with('-') || password.chars().any(char::is_whitespace) {
        return Err(Error::InvalidArgument("the pairing password or code is empty or malformed".into()));
    }
    let attempt = || -> std::result::Result<PairResult, String> {
        match adb.run(&["pair", host_port, password], PAIR_TIMEOUT) {
            Ok(out) => parse_pair_output(&format!("{}\n{}", out.stdout, out.stderr)),
            Err(e) => Err(e.to_string()),
        }
    };
    let first = attempt();
    let result = match first {
        Err(e) if e.contains("protocol fault") => {
            crate::info!("adb pair: {e}; trying once more");
            thread::sleep(Duration::from_millis(500));
            attempt()
        }
        other => other,
    };
    match result {
        Ok(r) => {
            crate::info!("paired with {} ({})", r.paired_to, r.guid.as_deref().unwrap_or("no guid"));
            Ok(r)
        }
        // adb's own words never contain the secret, and Adb::run redacts its command line; this
        // is the last line of defence for the log and the alert.
        Err(e) => Err(Error::Pairing(e.replace(password, "******"))),
    }
}

/// The pairing-code flow: `code` is the 6 digits the phone shows; `host_port` the address it shows
/// under them (or [`find_pairing_service`] with `None`).
pub fn pair_with_code(adb: &Adb, host_port: &str, code: &str) -> Result<PairResult> {
    let code = code.trim();
    if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Error::InvalidArgument("the pairing code is the 6 digits the phone shows".into()));
    }
    pair(adb, host_port, code)
}

/// The QR flow: wait (up to `timeout`) for the phone to advertise `qr.service_name` after it
/// scanned the code, then [`pair`] with `qr.password`. `cancelled` is checked between polls.
pub fn pair_with_qr(adb: &Adb, qr: &QrPairing, timeout: Duration, cancelled: &dyn Fn() -> bool) -> Result<PairResult> {
    let deadline = Instant::now() + timeout;
    loop {
        if cancelled() {
            return Err(Error::Pairing("cancelled".into()));
        }
        match find_pairing_service(adb, Some(&qr.service_name)) {
            Ok(Some(host_port)) => return pair(adb, &host_port, &qr.password),
            Ok(None) => {}
            Err(e) => crate::debug!("adb mdns services: {e}"),
        }
        if Instant::now() >= deadline {
            return Err(Error::Timeout("the phone to scan the pairing QR code"));
        }
        thread::sleep(QR_POLL);
    }
}

// ---- paired or not, reachable or not ------------------------------------------------------------

/// adb's list of paired Wireless debugging phones: `adb_known_hosts.pb` in `$ANDROID_USER_HOME`
/// if set, else `.android` in the home folder (`~/.android` on this Mac, next to `adbkey`;
/// `%USERPROFILE%\.android` on Windows).
pub fn adb_known_hosts_path() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("ANDROID_USER_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(dir).join("adb_known_hosts.pb"));
    }
    // adb's home: the user's profile folder on Windows (SHGetFolderPathW CSIDL_PROFILE, i.e.
    // %USERPROFILE%), $HOME elsewhere (AOSP adb `adb_utils.cpp:275-292`; `.android` under it,
    // `:310-312`).
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(home).filter(|v| !v.is_empty()).map(|h| PathBuf::from(h).join(".android").join("adb_known_hosts.pb"))
}

/// Parse `adb_known_hosts.pb`: a protobuf `AdbKnownHosts { repeated HostInfo host_infos = 1; }`
/// with `HostInfo { string guid = 1; }` (adb's `proto/adb_known_hosts.proto`; the file on this Mac
/// has exactly that shape). Returns the guids, `adb-<ro.serialno>-<suffix>`, deduplicated. Bytes
/// it doesn't understand end the parse (what was read so far is kept).
pub fn parse_known_hosts(bytes: &[u8]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (field, value) in proto_fields(bytes) {
        if field != 1 {
            continue;
        }
        for (inner, guid) in proto_fields(value) {
            if inner == 1
                && let Ok(g) = std::str::from_utf8(guid)
                && !g.is_empty()
                && !out.iter().any(|o| o == g)
            {
                out.push(g.to_string());
            }
        }
    }
    out
}

/// The length-delimited fields of one protobuf message: `(field number, bytes)`. Other wire types
/// are skipped; malformed input stops the iteration.
fn proto_fields(mut b: &[u8]) -> Vec<(u64, &[u8])> {
    fn varint(b: &mut &[u8]) -> Option<u64> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let (&byte, rest) = b.split_first()?;
            *b = rest;
            v |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Some(v);
            }
        }
        None
    }
    let mut out = Vec::new();
    while !b.is_empty() {
        let Some(key) = varint(&mut b) else { break };
        match key & 7 {
            0 => {
                if varint(&mut b).is_none() {
                    break;
                }
            }
            1 if b.len() >= 8 => b = &b[8..],
            5 if b.len() >= 4 => b = &b[4..],
            2 => {
                let Some(len) = varint(&mut b).and_then(|l| usize::try_from(l).ok()).filter(|&l| l <= b.len()) else { break };
                out.push((key >> 3, &b[..len]));
                b = &b[len..];
            }
            _ => break,
        }
    }
    out
}

/// Wireless debugging guids this computer has paired with ([`adb_known_hosts_path`]); empty if
/// the file is missing or unreadable.
pub fn known_wifi_guids() -> Vec<String> {
    adb_known_hosts_path().and_then(|p| std::fs::read(p).ok()).map(|b| parse_known_hosts(&b)).unwrap_or_default()
}

/// Where a phone stands for Wi-Fi, from this computer's point of view ([`wifi_status`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WifiState {
    /// adb has a ready Wi-Fi endpoint (Wireless debugging, or `adb tcpip`).
    Connected { serial: String },
    /// adb lists a Wireless debugging endpoint that isn't ready (e.g. `offline` while it
    /// reconnects).
    Connecting { serial: String, state: String },
    /// Paired, and the phone advertises Wireless debugging, but adb isn't connected (yet: its
    /// mDNS connects within ~2 s).
    Advertised { host_port: String },
    /// This computer has paired with the phone, but it doesn't advertise Wireless debugging: it is
    /// off (One UI turns it off on another network, and after a reboot), the phone is on another
    /// network, or out of range. App message: "On the phone: Settings › Developer options ›
    /// Wireless debugging: On (same Wi-Fi as this Mac)".
    PairedNotReachable,
    /// This computer never paired with the phone. `advertised`: its Wireless debugging is on and
    /// visible right now (so pairing can start). App message: "Pair this Mac first".
    NotPaired { advertised: bool },
}

impl WifiState {
    /// Short name for logs and the FFI: connected, connecting, advertised,
    /// paired-not-reachable, not-paired.
    pub fn as_str(&self) -> &'static str {
        match self {
            WifiState::Connected { .. } => "connected",
            WifiState::Connecting { .. } => "connecting",
            WifiState::Advertised { .. } => "advertised",
            WifiState::PairedNotReachable => "paired-not-reachable",
            WifiState::NotPaired { .. } => "not-paired",
        }
    }
}

/// The decision of [`wifi_status`], from what it gathered (unit-tested). `device_id` is
/// `ro.serialno`; a phone's Wireless debugging guid and mDNS instance are
/// `adb-<ro.serialno>-<suffix>` (FINDINGS §8 C1; the suffix is stable across toggles, as the
/// paired guid on this Mac shows).
pub(crate) fn decide_wifi_state(
    device_id: &str,
    endpoints: &[(String, EndpointState)],
    services: &[MdnsService],
    known_guids: &[String],
) -> WifiState {
    let prefix = format!("adb-{device_id}-");
    if let Some((serial, _)) = endpoints.iter().find(|(_, s)| *s == EndpointState::Ready) {
        return WifiState::Connected { serial: serial.clone() };
    }
    if let Some((serial, state)) = endpoints.iter().find(|(s, _)| s.starts_with(&prefix)) {
        return WifiState::Connecting { serial: serial.clone(), state: state.as_str().to_string() };
    }
    let advertised = services.iter().find(|s| s.kind == MdnsKind::TlsConnect && s.instance.starts_with(&prefix));
    let paired = known_guids.iter().any(|g| g.starts_with(&prefix));
    match (paired, advertised) {
        (true, Some(s)) => WifiState::Advertised { host_port: s.host_port.clone() },
        (true, None) => WifiState::PairedNotReachable,
        (false, a) => WifiState::NotPaired { advertised: a.is_some() },
    }
}

/// Is the phone `device_id` (`ro.serialno`, e.g. remembered by the app) reachable over Wi-Fi, and
/// if not, has this computer ever paired with it? One `adb devices -l`, one `adb mdns services`,
/// adb's known-hosts file, and a `getprop` on any ready `adb tcpip` endpoint (its name doesn't
/// say which phone it is). Never connects to anything.
pub fn wifi_status(adb: &Adb, device_id: &str) -> Result<WifiState> {
    let listed = device::parse_devices_l(&adb.run(&["devices", "-l"], DEFAULT_TIMEOUT)?.stdout);
    let prefix = format!("adb-{device_id}-");
    let mut endpoints = Vec::new();
    for (e, _) in listed {
        if e.transport != Transport::Wifi {
            continue;
        }
        let ours = if e.serial.starts_with(&prefix) && e.serial.ends_with(TLS_SERIAL_SUFFIX) {
            true
        } else {
            e.state == EndpointState::Ready && adb.getprop(&e.serial, "ro.serialno").is_ok_and(|id| id == device_id)
        };
        if ours {
            endpoints.push((e.serial, e.state));
        }
    }
    let services = mdns_services(adb).unwrap_or_else(|e| {
        crate::debug!("adb mdns services: {e}");
        Vec::new()
    });
    Ok(decide_wifi_state(device_id, &endpoints, &services, &known_wifi_guids()))
}

// ---- Phones on this network (D-024 scanner) ------------------------------------------------------

/// A phone on the local network with Wireless debugging on ([`scan_wifi_phones`]). Only
/// `_adb-tls-connect._tcp` services count: an open `_adb._tcp` port is never listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiPhone {
    /// `ro.serialno`, from the mDNS name `adb-<serial>-<suffix>`.
    pub device_id: String,
    /// Its Wireless debugging service, `ip:port`; empty for a connected phone whose mDNS
    /// announcement adb missed this time (a phone with its screen off answers irregularly).
    pub host_port: String,
    /// This computer has paired with it (adb's known hosts).
    pub paired: bool,
    /// adb has a ready Wi-Fi endpoint for it.
    pub connected: bool,
    /// adb's `model:` (e.g. `SM_S928B`) when it lists the phone; `None` for phones never connected.
    pub model: Option<String>,
    /// The phone shows "Pair device with pairing code" right now: its pairing service's `ip:port`.
    pub pairing_host_port: Option<String>,
    /// adb's mDNS heard its announcement in this scan.
    pub announced: bool,
    /// Where Phonestra last reached it (`ip:port`, or `ip` while the port is unknown; D-026). For
    /// a paired phone that isn't announced (the network drops mDNS), it is listed from this alone.
    pub last_address: Option<String>,
}

/// What [`decide_wifi_phones`] knows besides adb and mDNS (D-026): phones adb reaches by
/// `ip:port` (connected by address; their serial doesn't say which phone), and where Phonestra
/// last reached each phone.
#[derive(Debug, Clone, Default)]
pub struct AddressInfo {
    /// `(ip:port serial, ro.serialno)` of ready endpoints that answered as Wireless debugging.
    pub by_address: Vec<(String, String)>,
    pub remembered: Vec<crate::reach::KnownAddress>,
}

fn last_address(info: &AddressInfo, id: &str) -> Option<String> {
    info.remembered.iter().find(|a| a.device_id == id).map(|a| a.host_port().unwrap_or_else(|| a.ip.to_string()))
}

/// `adb-<serial>-<suffix>` → `<serial>`.
pub(crate) fn device_id_from_instance(instance: &str) -> Option<&str> {
    let (id, suffix) = instance.strip_prefix("adb-")?.rsplit_once('-')?;
    (!id.is_empty() && !suffix.is_empty()).then_some(id)
}

/// The decision of [`scan_wifi_phones`] (unit-tested): one entry per advertised phone, plus any
/// phone adb is connected to over Wireless debugging (`adb-<serial>-<suffix>._adb-tls-connect._tcp`)
/// whose announcement this `adb mdns services` missed: during a session the phone's screen is
/// off and its mDNS answers come and go (measured: listed, then not, every few seconds). Sorted
/// paired first, then by id.
pub(crate) fn decide_wifi_phones(
    listed: &[(device::Endpoint, Option<String>)],
    services: &[MdnsService],
    known_guids: &[String],
    info: &AddressInfo,
) -> Vec<WifiPhone> {
    let paired = |id: &str| {
        let prefix = format!("adb-{id}-");
        known_guids.iter().any(|g| g.starts_with(&prefix))
    };
    let mut phones: Vec<WifiPhone> = Vec::new();
    for s in services.iter().filter(|s| s.kind == MdnsKind::TlsConnect) {
        let Some(id) = device_id_from_instance(&s.instance) else { continue };
        if phones.iter().any(|p| p.device_id == id) {
            continue;
        }
        let tls_serial = format!("{}{TLS_SERIAL_SUFFIX}", s.instance);
        let listed_here = listed.iter().find(|(e, _)| e.transport == Transport::Wifi && (e.serial == tls_serial || e.serial == s.host_port));
        phones.push(WifiPhone {
            device_id: id.to_string(),
            host_port: s.host_port.clone(),
            paired: paired(id),
            connected: listed_here.is_some_and(|(e, _)| e.state == EndpointState::Ready),
            model: listed_here.and_then(|(_, m)| m.clone()),
            pairing_host_port: services
                .iter()
                .find(|p| p.kind == MdnsKind::TlsPairing && p.instance == s.instance)
                .map(|p| p.host_port.clone()),
            announced: true,
            last_address: last_address(info, id),
        });
    }
    for (e, model) in listed {
        let Some(instance) = e.serial.strip_suffix(TLS_SERIAL_SUFFIX) else { continue };
        let Some(id) = device_id_from_instance(instance) else { continue };
        if e.state != EndpointState::Ready || phones.iter().any(|p| p.device_id == id) {
            continue;
        }
        phones.push(WifiPhone {
            device_id: id.to_string(),
            host_port: String::new(),
            paired: paired(id),
            connected: true,
            model: model.clone(),
            pairing_host_port: None,
            announced: false,
            last_address: last_address(info, id),
        });
    }
    // Connected by address (D-026): adb names these `ip:port`.
    for (serial, id) in &info.by_address {
        let Some((_, model)) = listed.iter().find(|(e, _)| &e.serial == serial && e.state == EndpointState::Ready) else { continue };
        if phones.iter().any(|p| &p.device_id == id) {
            continue;
        }
        phones.push(WifiPhone {
            device_id: id.clone(),
            host_port: serial.clone(),
            paired: paired(id),
            connected: true,
            model: model.clone(),
            pairing_host_port: None,
            announced: false,
            last_address: Some(serial.clone()),
        });
    }
    // Paired phones Phonestra reached before, not heard this time: maybe on a network that drops
    // mDNS (the app offers to find them), maybe away.
    for a in &info.remembered {
        if !paired(&a.device_id) || phones.iter().any(|p| p.device_id == a.device_id) {
            continue;
        }
        phones.push(WifiPhone {
            device_id: a.device_id.clone(),
            host_port: String::new(),
            paired: true,
            connected: false,
            model: a.model.clone(),
            pairing_host_port: None,
            announced: false,
            last_address: last_address(info, &a.device_id),
        });
    }
    phones.sort_by(|a, b| b.paired.cmp(&a.paired).then_with(|| a.device_id.cmp(&b.device_id)));
    phones
}

/// `ip:port` serial → `ro.serialno`, learnt once per serial (process-wide, like adb's server).
static ADDRESS_IDS: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

/// The phone behind each ready `ip:port` endpoint that is Wireless debugging (asked once: one
/// greeting to tell it from `adb tcpip`, one getprop).
fn phones_by_address(adb: &Adb, listed: &[(device::Endpoint, Option<String>)]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (e, _) in listed {
        if e.transport != Transport::Wifi || e.state != EndpointState::Ready || e.serial.ends_with(TLS_SERIAL_SUFFIX) {
            continue;
        }
        let Ok(addr) = e.serial.parse::<std::net::SocketAddr>() else { continue };
        let tls = device::address_kind(&e.serial)
            .unwrap_or_else(|| crate::reach::identify_port(addr, Duration::from_secs(1)) == crate::reach::PortKind::WirelessDebugging);
        if !tls {
            continue;
        }
        let cached = ADDRESS_IDS.lock().unwrap_or_else(|p| p.into_inner()).iter().find(|(s, _)| s == &e.serial).map(|(_, id)| id.clone());
        let id = match cached {
            Some(id) => id,
            None => match adb.getprop(&e.serial, "ro.serialno") {
                Ok(id) if !id.is_empty() => {
                    ADDRESS_IDS.lock().unwrap_or_else(|p| p.into_inner()).push((e.serial.clone(), id.clone()));
                    id
                }
                _ => continue,
            },
        };
        out.push((e.serial.clone(), id));
    }
    out
}

/// Phones on this network with Wireless debugging on: one `adb mdns services`, one
/// `adb devices -l`, adb's known-hosts file; with `state_dir`, also paired phones Phonestra
/// reached before (D-026). Never connects to anything (a phone adb reaches by `ip:port` gets one
/// greeting the first time, to tell Wireless debugging from `adb tcpip`). ~50 ms.
pub fn scan_wifi_phones(adb: &Adb, state_dir: Option<&std::path::Path>) -> Result<Vec<WifiPhone>> {
    let services = mdns_services(adb)?;
    let listed = device::parse_devices_l(&adb.run(&["devices", "-l"], DEFAULT_TIMEOUT)?.stdout);
    let info = AddressInfo {
        by_address: phones_by_address(adb, &listed),
        remembered: state_dir.map(crate::reach::load_addresses).unwrap_or_default(),
    };
    Ok(decide_wifi_phones(&listed, &services, &known_wifi_guids(), &info))
}

/// `adb connect` to a **paired** phone's Wireless debugging service (adb's mDNS normally does
/// this by itself within seconds). Refuses anything [`scan_wifi_phones`] doesn't list as paired
/// right now, so it can never reach an open `_adb._tcp` port or a stranger's phone. Returns its
/// `ip:port` (empty if it was already connected and adb missed its announcement).
pub fn connect_wifi_phone(adb: &Adb, device_id: &str) -> Result<String> {
    // The phone's announcements come and go (see decide_wifi_phones): a few scans, 0.5 s apart.
    let mut found = None;
    for attempt in 0..4 {
        if attempt > 0 {
            thread::sleep(Duration::from_millis(500));
        }
        if let Some(p) = scan_wifi_phones(adb, None)?.into_iter().find(|p| p.device_id == device_id) {
            found = Some(p);
            break;
        }
    }
    let phone = found.ok_or_else(|| Error::TransportUnavailable { device: device_id.to_string(), transport: Transport::Wifi })?;
    if !phone.paired {
        return Err(Error::Pairing(format!("{device_id} isn't paired with this computer yet: pair it first")));
    }
    if phone.connected {
        return Ok(phone.host_port.clone());
    }
    check_host_port(&phone.host_port)?;
    let out = adb.run(&["connect", &phone.host_port], DEFAULT_TIMEOUT)?;
    let said = format!("{}{}", out.stdout, out.stderr);
    if said.contains("connected to") {
        crate::info!("connected to {device_id} over Wi-Fi ({})", phone.host_port);
        Ok(phone.host_port.clone())
    } else {
        Err(Error::Pairing(format!("adb connect {}: {}", phone.host_port, said.trim())))
    }
}

// ---- "Wi-Fi through USB": adb tcpip (unencrypted fallback) ---------------------------------------

/// The phone's Wi-Fi IPv4 address from `ip -f inet addr show wlan0` (`inet <a.b.c.d>/<n> …`).
pub(crate) fn parse_wlan_ipv4(ip_addr: &str) -> Option<String> {
    ip_addr.lines().find_map(|l| {
        let rest = l.trim().strip_prefix("inet ")?;
        let addr = rest.split(['/', ' ']).next()?;
        addr.parse::<std::net::Ipv4Addr>().ok().map(|a| a.to_string())
    })
}

/// The phone's Wi-Fi IPv4 address (through any endpoint, e.g. USB).
pub fn phone_wifi_ip(adb: &Adb, serial: &str) -> Result<String> {
    let out = adb.shell(serial, "ip -f inet addr show wlan0")?;
    parse_wlan_ipv4(&out.stdout).ok_or_else(|| Error::InvalidArgument("the phone has no Wi-Fi address (is its Wi-Fi on?)".into()))
}

/// Wait until adb lists `serial` as ready.
pub(crate) fn wait_ready(adb: &Adb, serial: &str, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Ok(out) = adb.run(&["devices"], DEFAULT_TIMEOUT)
            && out.stdout.lines().any(|l| l.split_whitespace().collect::<Vec<_>>() == [serial, "device"])
        {
            return true;
        }
        thread::sleep(Duration::from_millis(250));
    }
    false
}

/// **Unencrypted** "Wi-Fi through USB" (D-015, D-023: an explicit, warned fallback): `adb tcpip
/// 5555` through `serial` (normally USB), then `adb connect <phone's Wi-Fi IP>:5555`, and check
/// that the new endpoint is the same phone (`ro.serialno`). Returns the new serial `ip:5555`.
/// adbd restarts, so every endpoint of the phone drops for a moment. Port 5555 stays open until
/// [`disable_tcpip`] or a reboot. Blocks a few seconds.
pub fn enable_tcpip(adb: &Adb, serial: &str) -> Result<String> {
    let device_id = adb.getprop(serial, "ro.serialno")?;
    let ip = phone_wifi_ip(adb, serial)?;
    let target = format!("{ip}:{TCPIP_PORT}");
    crate::warn!("opening unencrypted adb (tcpip {TCPIP_PORT}) on {device_id}: video and input will cross the network in the clear");
    let port = TCPIP_PORT.to_string();
    adb.run(&["-s", serial, "tcpip", &port], DEFAULT_TIMEOUT)?;
    if !serial.ends_with(TLS_SERIAL_SUFFIX) && !wait_ready(adb, serial, ADBD_RESTART_WAIT) {
        crate::warn!("{serial} did not come back after adbd restarted");
    }
    let deadline = Instant::now() + ADBD_RESTART_WAIT;
    loop {
        let said = match adb.run(&["connect", &target], DEFAULT_TIMEOUT) {
            Ok(out) => format!("{}{}", out.stdout, out.stderr),
            Err(e) => e.to_string(),
        };
        if said.contains("connected to") && !said.contains("failed") && wait_ready(adb, &target, Duration::from_secs(5)) {
            break;
        }
        if Instant::now() >= deadline {
            return Err(Error::Timeout("the phone's adb tcpip port"));
        }
        thread::sleep(Duration::from_millis(500));
    }
    let got = adb.getprop(&target, "ro.serialno").unwrap_or_default();
    if got != device_id {
        let _ = adb.run(&["disconnect", &target], DEFAULT_TIMEOUT);
        return Err(Error::InvalidArgument(format!("{target} answered as another device ({got:?}); disconnected")));
    }
    crate::info!("adb tcpip on {target} ({device_id}), unencrypted");
    Ok(target)
}

/// What [`disable_tcpip`] found afterwards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TcpipClosed {
    /// The endpoint `adb usb` ran on.
    pub via: String,
    /// `getprop service.adb.tcp.port` afterwards (`None`: the phone couldn't be asked, e.g. it was
    /// reachable only through the tcpip endpoint itself). `""` or `"0"` mean closed.
    pub tcp_port_property: Option<String>,
}

impl TcpipClosed {
    pub fn closed(&self) -> Option<bool> {
        self.tcp_port_property.as_deref().map(|p| p.is_empty() || p == "0")
    }
}

/// Close [`enable_tcpip`]'s port again: `adb usb` (adbd back to USB mode; it restarts) through the
/// phone's USB endpoint if it has one, else Wireless debugging, else the tcpip endpoint itself;
/// then `adb disconnect` every tcpip endpoint of the phone, and `<its Wi-Fi IP>:5555` (adb would
/// otherwise keep it as `offline` and retry), wait for the phone and read `service.adb.tcp.port`.
/// Measured: `adb usb` may answer "error: closed" (adbd restarted first) and the property then
/// reads `0`, as after Phase 0 (it was empty before `tcpip`; adbd treats both as "off"; a reboot
/// empties it).
pub fn disable_tcpip(adb: &Adb, device_id: &str) -> Result<TcpipClosed> {
    let devices = device::discover(adb)?;
    let device = device::find(&devices, device_id).ok_or_else(|| Error::DeviceNotFound { wanted: device_id.to_string() })?;
    let ready = |want: &dyn Fn(&device::Endpoint) -> bool| device.endpoints.iter().find(|e| e.state == EndpointState::Ready && want(e)).map(|e| e.serial.clone());
    let via = ready(&|e| e.transport == Transport::Usb)
        .or_else(|| ready(&|e| e.is_tls()))
        .or_else(|| ready(&|e| e.is_tcpip()))
        .ok_or_else(|| device.not_ready_error())?;
    let mut tcpip: Vec<String> = device.endpoints.iter().filter(|e| e.is_tcpip()).map(|e| e.serial.clone()).collect();
    // An endpoint adb lists as offline can't be asked who it is, so it isn't grouped with the
    // phone: also disconnect `<the phone's Wi-Fi IP>:5555` by name.
    if let Ok(ip) = phone_wifi_ip(adb, &via) {
        let ours = format!("{ip}:{TCPIP_PORT}");
        if !tcpip.contains(&ours) {
            tcpip.push(ours);
        }
    }
    match adb.run(&["-s", &via, "usb"], DEFAULT_TIMEOUT) {
        Ok(_) => {}
        // adbd restarts at once and may close the connection before answering (measured: "error:
        // closed", and the port was closed); the property check below decides.
        Err(e) if e.to_string().contains("closed") => crate::debug!("adb usb: {e} (adbd restarting)"),
        Err(e) => return Err(e),
    }
    for t in &tcpip {
        if let Err(e) = adb.run(&["disconnect", t], DEFAULT_TIMEOUT) {
            crate::debug!("adb disconnect {t}: {e}");
        }
    }
    // adbd restarts: the endpoint stays listed for a moment, then drops and comes back (USB) or is
    // re-added by mDNS under the same name (Wireless debugging). Ask until it answers.
    let tcp_port_property = if tcpip.contains(&via) {
        None
    } else {
        let deadline = Instant::now() + ADBD_RESTART_WAIT;
        thread::sleep(Duration::from_millis(1000));
        let mut value = None;
        while value.is_none() && Instant::now() < deadline {
            if wait_ready(adb, &via, deadline.saturating_duration_since(Instant::now())) {
                value = adb.getprop(&via, "service.adb.tcp.port").ok();
            }
            if value.is_none() {
                thread::sleep(Duration::from_millis(300));
            }
        }
        value
    };
    let closed = TcpipClosed { via, tcp_port_property };
    crate::info!("adb tcpip closed on {device_id}: service.adb.tcp.port = {:?}", closed.tcp_port_property);
    Ok(closed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `adb mdns services` (adb 37.0.3, macOS) with the names and addresses replaced: a paired
    /// phone, a neighbour's open adb port, and a phone in the pairing-code dialog.
    const SERVICES: &str = "List of discovered mdns services\n\
adb-192168150	_adb._tcp	192.168.1.77:5555\n\
adb-R5CX00TEST01-gQ7xYz	_adb-tls-connect._tcp	192.168.1.50:37123\n\
adb-R5CX00TEST01-gQ7xYz	_adb-tls-pairing._tcp	192.168.1.50:41234\n\
\n";

    #[test]
    fn scanner_lists_tls_phones_only_and_marks_paired_connected_pairing() {
        let services = parse_mdns_services(&format!("{SERVICES}adb-R5CX00TEST02-aB3dEf\t_adb-tls-connect._tcp\t192.168.1.60:39001\n"));
        let listed = device::parse_devices_l(
            "List of devices attached\nadb-R5CX00TEST01-gQ7xYz._adb-tls-connect._tcp device product:x model:SM_S928B device:e3q transport_id:9\n",
        );
        let phones = decide_wifi_phones(&listed, &services, &["adb-R5CX00TEST01-gQ7xYz".to_string()], &AddressInfo::default());
        assert_eq!(phones.len(), 2, "the open _adb._tcp port is never listed: {phones:?}");
        assert_eq!(
            phones[0],
            WifiPhone {
                device_id: "R5CX00TEST01".into(),
                host_port: "192.168.1.50:37123".into(),
                paired: true,
                connected: true,
                model: Some("SM_S928B".into()),
                pairing_host_port: Some("192.168.1.50:41234".into()),
                announced: true,
                last_address: None,
            }
        );
        assert_eq!(phones[1].device_id, "R5CX00TEST02");
        assert!(!phones[1].paired && !phones[1].connected && phones[1].model.is_none() && phones[1].pairing_host_port.is_none());
        // Same phone, not connected yet, nothing paired.
        let phones = decide_wifi_phones(&[], &services, &[], &AddressInfo::default());
        assert!(phones.iter().all(|p| !p.paired && !p.connected));
        // Connected, but this `adb mdns services` missed its announcement (screen off): still
        // listed, without an address; a connecting (not ready) endpoint alone isn't.
        let phones = decide_wifi_phones(&listed, &[], &["adb-R5CX00TEST01-gQ7xYz".to_string()], &AddressInfo::default());
        assert_eq!(phones.len(), 1);
        assert_eq!((phones[0].device_id.as_str(), phones[0].host_port.as_str()), ("R5CX00TEST01", ""));
        assert!(phones[0].paired && phones[0].connected && phones[0].model.as_deref() == Some("SM_S928B"));
        let offline = device::parse_devices_l("List of devices attached\nadb-R5CX00TEST01-gQ7xYz._adb-tls-connect._tcp offline transport_id:9\n");
        assert!(decide_wifi_phones(&offline, &[], &[], &AddressInfo::default()).is_empty());
        assert_eq!(device_id_from_instance("adb-R5CX00TEST01-gQ7xYz"), Some("R5CX00TEST01"));
        assert_eq!(device_id_from_instance("adb-192168150"), None);
        assert_eq!(device_id_from_instance("phonestra-abc"), None);
    }

    /// D-026: a network that drops mDNS. The phone is connected by address (adb names it
    /// `ip:port`), or only remembered; an unpaired remembered phone isn't listed.
    #[test]
    fn scanner_lists_phones_reached_by_address_and_remembered_ones() {
        use crate::reach::KnownAddress;
        let guids = ["adb-R5CX00TEST01-gQ7xYz".to_string()];
        let remembered = vec![
            KnownAddress { device_id: "R5CX00TEST01".into(), ip: "192.168.1.50".parse().unwrap(), port: 41235, mac: None, model: Some("SM-S928B".into()), seen: 2 },
            KnownAddress { device_id: "RZ8N70ABCDE".into(), ip: "192.168.1.60".parse().unwrap(), port: 0, mac: None, model: None, seen: 1 },
        ];
        // Remembered only: listed as paired, not connected, not announced, with its last address.
        let info = AddressInfo { by_address: vec![], remembered: remembered.clone() };
        let phones = decide_wifi_phones(&[], &[], &guids, &info);
        assert_eq!(phones.len(), 1, "the unpaired one isn't: {phones:?}");
        assert_eq!(
            phones[0],
            WifiPhone {
                device_id: "R5CX00TEST01".into(),
                host_port: String::new(),
                paired: true,
                connected: false,
                model: Some("SM-S928B".into()),
                pairing_host_port: None,
                announced: false,
                last_address: Some("192.168.1.50:41235".into()),
            }
        );
        // Connected by address.
        let listed = device::parse_devices_l("List of devices attached
192.168.1.50:41235 device product:x model:SM_S928B device:e3q transport_id:9
");
        let info = AddressInfo { by_address: vec![("192.168.1.50:41235".into(), "R5CX00TEST01".into())], remembered };
        let phones = decide_wifi_phones(&listed, &[], &guids, &info);
        assert_eq!(phones.len(), 1);
        assert!(phones[0].connected && phones[0].paired && !phones[0].announced);
        assert_eq!(phones[0].host_port, "192.168.1.50:41235");
        assert_eq!(phones[0].model.as_deref(), Some("SM_S928B"));
        // An offline address endpoint is just remembered.
        let offline = device::parse_devices_l("List of devices attached
192.168.1.50:41235 offline transport_id:9
");
        let phones = decide_wifi_phones(&offline, &[], &guids, &info);
        assert!(!phones[0].connected);
    }

    #[test]
    fn parses_mdns_services() {
        let s = parse_mdns_services(SERVICES);
        assert_eq!(s.len(), 3);
        assert_eq!(s[0], MdnsService { instance: "adb-192168150".into(), kind: MdnsKind::OpenAdb, host_port: "192.168.1.77:5555".into() });
        assert_eq!(s[1].kind, MdnsKind::TlsConnect);
        assert_eq!(s[1].host_port, "192.168.1.50:37123");
        assert_eq!(s[2].kind, MdnsKind::TlsPairing);
        // Older adb: trailing dot, spaces instead of tabs; a daemon banner; an unknown type.
        let old = "* daemon started successfully\nList of discovered mdns services\nphonestra-abc123defg _adb-tls-pairing._tcp. 192.168.1.50:40001\nx\t_other._udp\t10.0.0.1:1\nbroken line\n";
        let s = parse_mdns_services(old);
        assert_eq!(s.len(), 2);
        assert_eq!((s[0].instance.as_str(), &s[0].kind, s[0].host_port.as_str()), ("phonestra-abc123defg", &MdnsKind::TlsPairing, "192.168.1.50:40001"));
        assert_eq!(s[1].kind, MdnsKind::Other("_other._udp".into()));
        assert!(parse_mdns_services("List of discovered mdns services\n").is_empty());
    }

    #[test]
    fn chooses_only_pairing_services() {
        let s = parse_mdns_services(SERVICES);
        assert_eq!(choose_pairing_service(&s, None).unwrap().host_port, "192.168.1.50:41234");
        assert!(choose_pairing_service(&s, Some("phonestra-abc")).is_none(), "the QR service isn't there yet");
        assert!(choose_pairing_service(&s, Some("adb-192168150")).is_none(), "never an _adb._tcp service");
        let qr = format!("{SERVICES}phonestra-abc\t_adb-tls-pairing._tcp\t192.168.1.51:40000\nstudio-xyz\t_adb-tls-pairing._tcp\t192.168.1.52:40000\n");
        let s = parse_mdns_services(&qr);
        assert_eq!(choose_pairing_service(&s, Some("phonestra-abc")).unwrap().host_port, "192.168.1.51:40000");
        assert_eq!(choose_pairing_service(&s, None).unwrap().host_port, "192.168.1.50:41234", "the phone's own code dialog first");
        let only_qr = parse_mdns_services("studio-xyz\t_adb-tls-pairing._tcp\t192.168.1.52:40000\n");
        assert_eq!(choose_pairing_service(&only_qr, None).unwrap().instance, "studio-xyz");
        assert!(choose_pairing_service(&parse_mdns_services("a\t_adb._tcp\t192.168.1.77:5555\n"), None).is_none());
    }

    #[test]
    fn qr_payload_format_and_randomness() {
        assert_eq!(qr_text("phonestra-abc", "Pw1"), "WIFI:T:ADB;S:phonestra-abc;P:Pw1;;");
        let a = qr_pairing_payload().unwrap();
        let b = qr_pairing_payload().unwrap();
        assert!(a.service_name.starts_with(QR_SERVICE_PREFIX) && a.service_name.len() == QR_SERVICE_PREFIX.len() + 10);
        assert!(a.service_name[QR_SERVICE_PREFIX.len()..].bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()));
        assert_eq!(a.password.len(), 12);
        assert!(a.password.bytes().all(|c| c.is_ascii_alphanumeric()));
        assert_eq!(a.qr_text, qr_text(&a.service_name, &a.password));
        assert_ne!(a, b);
        // Uniform over the alphabet: every symbol shows up in a long sample.
        let long = random_string(2000, b"abc").unwrap();
        assert!(long.contains('a') && long.contains('b') && long.contains('c') && long.len() == 2000);
    }

    #[test]
    fn parses_pair_output() {
        assert_eq!(
            parse_pair_output("Successfully paired to 192.168.1.50:41234 [guid=adb-R5CX00TEST01-gQ7xYz]\n"),
            Ok(PairResult { paired_to: "192.168.1.50:41234".into(), guid: Some("adb-R5CX00TEST01-gQ7xYz".into()) })
        );
        assert_eq!(parse_pair_output("Successfully paired to 192.168.1.50:41234\n").unwrap().guid, None);
        assert_eq!(parse_pair_output("Failed: Wrong password or connection was dropped.\n"), Err("Failed: Wrong password or connection was dropped.".into()));
        assert!(parse_pair_output("error: protocol fault (couldn't read status length): Undefined error: 0").unwrap_err().contains("protocol fault"));
        assert!(parse_pair_output("").is_err());
    }

    #[test]
    fn host_port_and_code_checks() {
        for ok in ["192.168.1.50:41234", "[fe80::1%en0]:40000", "phone.local:5555"] {
            assert!(check_host_port(ok).is_ok(), "{ok}");
        }
        for bad in ["192.168.1.50", "192.168.1.50:0", "192.168.1.50:99999", "-x:1", ":1", "a b:1", "a;rm:1"] {
            assert!(check_host_port(bad).is_err(), "{bad}");
        }
        let adb = Adb::new(PathBuf::from("/nonexistent/adb"));
        assert!(matches!(pair_with_code(&adb, "192.168.1.50:41234", "12345"), Err(Error::InvalidArgument(_))));
        assert!(matches!(pair_with_code(&adb, "192.168.1.50:41234", "12a456"), Err(Error::InvalidArgument(_))));
        assert!(matches!(pair(&adb, "192.168.1.50:41234", "-rf"), Err(Error::InvalidArgument(_))));
    }

    #[test]
    fn parses_known_hosts_protobuf() {
        // The shape of this Mac's adb_known_hosts.pb (serial replaced, same length): one guid
        // paired twice.
        let guid = b"adb-R5CX00TEST01-gQ7xYz";
        let mut host = vec![0x0a, guid.len() as u8];
        host.extend_from_slice(guid);
        let mut file = Vec::new();
        for _ in 0..2 {
            file.push(0x0a);
            file.push(host.len() as u8);
            file.extend_from_slice(&host);
        }
        assert_eq!(parse_known_hosts(&file), vec!["adb-R5CX00TEST01-gQ7xYz".to_string()]);
        // Unknown fields (varint, fixed64, another string) are skipped.
        let mut extra = vec![0x10, 0x96, 0x01, 0x19, 1, 2, 3, 4, 5, 6, 7, 8, 0x12, 0x01, b'x'];
        extra.extend_from_slice(&file);
        assert_eq!(parse_known_hosts(&extra).len(), 1);
        // Truncated input keeps what was complete.
        assert_eq!(parse_known_hosts(&file[..file.len() - 3]).len(), 1);
        assert!(parse_known_hosts(b"").is_empty());
        assert!(parse_known_hosts(&[0xff, 0xff]).is_empty());
    }

    #[test]
    fn wifi_state_decisions() {
        let id = "R5CX00TEST01";
        let tls = "adb-R5CX00TEST01-gQ7xYz._adb-tls-connect._tcp".to_string();
        let services = parse_mdns_services(SERVICES);
        let paired = vec!["adb-R5CX00TEST01-gQ7xYz".to_string()];
        assert_eq!(decide_wifi_state(id, &[(tls.clone(), EndpointState::Ready)], &services, &paired), WifiState::Connected { serial: tls.clone() });
        assert_eq!(
            decide_wifi_state(id, &[(tls.clone(), EndpointState::Other("offline".into()))], &services, &paired),
            WifiState::Connecting { serial: tls.clone(), state: "offline".into() }
        );
        assert_eq!(decide_wifi_state(id, &[], &services, &paired), WifiState::Advertised { host_port: "192.168.1.50:37123".into() });
        assert_eq!(decide_wifi_state(id, &[], &[], &paired), WifiState::PairedNotReachable);
        assert_eq!(decide_wifi_state(id, &[], &services, &[]), WifiState::NotPaired { advertised: true });
        assert_eq!(decide_wifi_state(id, &[], &[], &["adb-OTHER-x".into()]), WifiState::NotPaired { advertised: false });
        // Another phone's services and guids don't count; neither does an open _adb._tcp port.
        assert_eq!(decide_wifi_state("R5CX00TEST0", &[], &services, &paired), WifiState::NotPaired { advertised: false });
        assert_eq!(WifiState::PairedNotReachable.as_str(), "paired-not-reachable");
    }

    #[test]
    fn parses_the_phone_wifi_address() {
        let out = "47: wlan0: <BROADCAST,MULTICAST,UP,LOWER_UP> mtu 1500 qdisc mq state UP group default qlen 3000\n    inet 192.168.1.50/24 brd 192.168.1.255 scope global wlan0\n       valid_lft forever preferred_lft forever\n";
        assert_eq!(parse_wlan_ipv4(out).as_deref(), Some("192.168.1.50"));
        assert_eq!(parse_wlan_ipv4("Device \"wlan0\" does not exist.\n"), None);
        assert_eq!(parse_wlan_ipv4(""), None);
    }
}
