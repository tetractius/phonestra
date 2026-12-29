//! Reaching a paired phone over Wi-Fi when the network doesn't carry its mDNS announcements
//! (D-026, FINDINGS §18).
//!
//! Normally adb hears a paired phone's `_adb-tls-connect._tcp` announcement and connects by
//! itself. Some networks drop multicast between Wi-Fi devices (mesh nodes, "multicast
//! enhancement", client isolation): the phone announces (its `dumpsys servicediscovery` says so)
//! but the computer never hears it. The Wireless debugging port is random and changes every time
//! Wireless debugging restarts (adbd binds port 0, AOSP adb `daemon/adb_wifi.cpp:88-99`), and adbd
//! hands it to the system server (`adbd_send_tls_server_port`, `:169`), not to a property. So:
//!
//! 1. **Through the cable** ([`connect_over_cable`]): any ready endpoint (USB) reads the phone's
//!    Wi-Fi address and adbd's listening port from its socket table, then `adb connect`s it.
//! 2. **The address it had** ([`reconnect_remembered`]): one quick check of the last `ip:port`
//!    (still right if Wireless debugging didn't restart), then `adb connect`.
//! 3. **A port scan** ([`find_by_scanning`]): only after the user agreed (managed networks may
//!    flag port scans), only the remembered address of a paired phone, only while the device at
//!    that address is still the phone (its MAC address), only the range Android picks from.
//! 4. **Typed** ([`connect_address`]): the "IP address & Port" the phone shows.
//!
//! Every path ends in [`connect_address`]: the port must answer adb's greeting as Wireless
//! debugging (STLS) before adb is asked to connect, and the phone that answers must be the one
//! expected. An unencrypted adb port is never connected to. Recognising the port is the only adb
//! protocol Phonestra speaks itself (one header each way); connecting is adb's job (D-026).

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::adb::{Adb, DEFAULT_TIMEOUT};
use crate::device::{self, TransportPreference};
use crate::wifi::{check_host_port, known_wifi_guids, parse_wlan_ipv4, wait_ready};
use crate::{Error, Result};

// ---- recognising Wireless debugging --------------------------------------------------------------

// adb's message header and constants: AOSP packages/modules/adb at 1cf2f01
// (.ref/aosp-adb-1cf2f01): `struct amessage` types.h:148-155 (six little-endian u32: command,
// arg0, arg1, data_length, data_check, magic = command ^ 0xffffffff).
const A_CNXN: u32 = 0x4e58_4e43; // adb.h:43
const A_AUTH: u32 = 0x4854_5541; // adb.h:48
const A_STLS: u32 = 0x534c_5453; // adb.h:49
const A_VERSION: u32 = 0x0100_0001; // adb.h:58
const MAX_PAYLOAD: u32 = 1024 * 1024; // adb.h:34
/// The banner a host sends in its CNXN (adb's own adds `features=…`; adbd accepts the bare one).
const HOST_BANNER: &[u8] = b"host::\0";
const HEADER_LEN: usize = 24;

/// What answers on a port ([`identify_port`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortKind {
    /// adbd's Wireless debugging (TLS) server: it answers a CNXN with STLS
    /// (adb.cpp:420-424, `send_tls_request`, adb.cpp:318-325).
    WirelessDebugging,
    /// An unencrypted adb port (`adb tcpip`): AUTH or CNXN (adb.cpp:425-430). Never used.
    PlainAdb,
    /// Something else, or nothing within the time allowed.
    NotAdb,
    /// The connection was refused or timed out.
    Closed,
}

/// adb's CNXN message: what an adb host sends first.
pub(crate) fn greeting() -> Vec<u8> {
    let check: u32 = HOST_BANNER.iter().map(|&b| u32::from(b)).sum();
    let mut out = Vec::with_capacity(HEADER_LEN + HOST_BANNER.len());
    for word in [A_CNXN, A_VERSION, MAX_PAYLOAD, HOST_BANNER.len() as u32, check, A_CNXN ^ 0xffff_ffff] {
        out.extend_from_slice(&word.to_le_bytes());
    }
    out.extend_from_slice(HOST_BANNER);
    out
}

/// What the first header of the reply says.
pub(crate) fn classify_reply(header: &[u8; HEADER_LEN]) -> PortKind {
    let word = |i: usize| u32::from_le_bytes([header[i], header[i + 1], header[i + 2], header[i + 3]]);
    let command = word(0);
    if word(20) != command ^ 0xffff_ffff {
        return PortKind::NotAdb;
    }
    match command {
        A_STLS => PortKind::WirelessDebugging,
        A_AUTH | A_CNXN => PortKind::PlainAdb,
        _ => PortKind::NotAdb,
    }
}

/// Greet an open connection and read the first header back.
fn identify_on(stream: &mut TcpStream, timeout: Duration) -> PortKind {
    if stream.set_read_timeout(Some(timeout)).is_err() || stream.set_write_timeout(Some(timeout)).is_err() {
        return PortKind::NotAdb;
    }
    if stream.write_all(&greeting()).is_err() {
        return PortKind::NotAdb;
    }
    let mut header = [0u8; HEADER_LEN];
    match stream.read_exact(&mut header) {
        Ok(()) => classify_reply(&header),
        Err(_) => PortKind::NotAdb,
    }
}

/// Connect to `addr`, send adb's greeting, read one header back, close. Harmless to whatever
/// listens there (adbd just sees a client that gave up before TLS). Also notes the answer for
/// [`device::Endpoint::is_tls`].
pub fn identify_port(addr: SocketAddr, timeout: Duration) -> PortKind {
    let kind = match TcpStream::connect_timeout(&addr, timeout) {
        Ok(mut stream) => identify_on(&mut stream, timeout),
        Err(_) => PortKind::Closed,
    };
    match kind {
        PortKind::WirelessDebugging => device::note_address_kind(&addr.to_string(), true),
        PortKind::PlainAdb => device::note_address_kind(&addr.to_string(), false),
        _ => {}
    }
    kind
}

// ---- the phone's own view, through any endpoint --------------------------------------------------

/// adbd's user: user builds run adbd as `shell` (AID_SHELL). Measured on the S24 Ultra:
/// `ps -A -o USER,UID,NAME` lists `shell 2000 adbd` (FINDINGS §18).
const ADBD_UID: u32 = 2000;

/// One shell round trip: Wireless debugging on? (`Settings.Global.ADB_WIFI_ENABLED`), the
/// `adb tcpip` port (to leave out), the Wi-Fi address, and the socket table.
const PHONE_WIFI_SCRIPT: &str = "echo @wd; settings get global adb_wifi_enabled; echo @tcpip; getprop service.adb.tcp.port; \
                                 echo @ip; ip -f inet addr show wlan0; echo @tcp; cat /proc/net/tcp6 /proc/net/tcp 2>/dev/null";

/// The phone's Wireless debugging, as it sees it ([`phone_wifi`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PhoneWifi {
    /// Settings › Developer options › Wireless debugging is on.
    pub wireless_debugging: bool,
    /// Its Wi-Fi IPv4 address.
    pub ip: Option<Ipv4Addr>,
    /// adbd's listening TCP ports other than the `adb tcpip` one: the Wireless debugging port
    /// (one, normally).
    pub ports: Vec<u16>,
}

/// Listening (`st` 0A) sockets of `uid` in `/proc/net/tcp` or `tcp6` text: their local ports.
/// Columns: `sl local_address rem_address st tx:rx tr:when retrnsmt uid …`; the port is the hex
/// after the last `:` of `local_address`.
pub(crate) fn parse_listening_ports(text: &str, uid: u32) -> Vec<u16> {
    let mut ports = Vec::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 8 || f[3] != "0A" || f[7].parse::<u32>().ok() != Some(uid) {
            continue;
        }
        if let Some(port) = f[1].rsplit_once(':').and_then(|(_, p)| u16::from_str_radix(p, 16).ok())
            && port != 0
            && !ports.contains(&port)
        {
            ports.push(port);
        }
    }
    ports
}

/// [`PHONE_WIFI_SCRIPT`]'s output.
pub(crate) fn parse_phone_wifi(text: &str) -> PhoneWifi {
    let mut sections: Vec<(&str, String)> = Vec::new();
    for line in text.lines() {
        if let Some(name) = line.trim().strip_prefix('@') {
            sections.push((name, String::new()));
        } else if let Some((_, body)) = sections.last_mut() {
            body.push_str(line);
            body.push('\n');
        }
    }
    let section = |name: &str| sections.iter().find(|(n, _)| *n == name).map(|(_, b)| b.as_str()).unwrap_or("");
    let tcpip_port = section("tcpip").trim().parse::<u16>().unwrap_or(0);
    PhoneWifi {
        wireless_debugging: section("wd").trim() == "1",
        ip: parse_wlan_ipv4(section("ip")).and_then(|a| a.parse().ok()),
        ports: parse_listening_ports(section("tcp"), ADBD_UID).into_iter().filter(|&p| p != tcpip_port).collect(),
    }
}

/// [`PhoneWifi`] through `serial` (any ready endpoint). One shell command, ~50 ms over USB.
pub fn phone_wifi(adb: &Adb, serial: &str) -> Result<PhoneWifi> {
    Ok(parse_phone_wifi(&adb.shell(serial, PHONE_WIFI_SCRIPT)?.stdout))
}

// ---- remembered addresses ------------------------------------------------------------------------

/// In the state folder: the last Wi-Fi address of each phone (local only; never leaves the Mac).
pub const ADDRESSES_FILE: &str = "wifi-addresses.tsv";
/// Phones remembered at most.
const MAX_ADDRESSES: usize = 16;

/// Where a phone was last reached over Wi-Fi.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownAddress {
    /// `ro.serialno`.
    pub device_id: String,
    pub ip: Ipv4Addr,
    /// Its Wireless debugging port then; 0 when unknown (learnt from pairing).
    pub port: u16,
    /// Its Wi-Fi MAC address as this computer saw it (Android uses one per network, so it
    /// identifies the phone on this network): a scan only goes ahead while the address still
    /// leads to this MAC.
    pub mac: Option<String>,
    /// `ro.product.model` (`SM-S928B`).
    pub model: Option<String>,
    /// Unix seconds.
    pub seen: u64,
}

impl KnownAddress {
    /// `ip:port`, or `None` while the port is unknown.
    pub fn host_port(&self) -> Option<String> {
        (self.port != 0).then(|| format!("{}:{}", self.ip, self.port))
    }
}

fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Tab-separated: id, ip, port, mac or `-`, model or `-`, seen. `#` lines and bad lines are
/// skipped.
pub(crate) fn parse_addresses(text: &str) -> Vec<KnownAddress> {
    let opt = |s: &str| (s != "-" && !s.is_empty()).then(|| s.to_string());
    text.lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            let [id, ip, port, mac, model, seen] = f.as_slice() else { return None };
            Some(KnownAddress {
                device_id: (!id.is_empty()).then(|| id.to_string())?,
                ip: ip.parse().ok()?,
                port: port.parse().ok()?,
                mac: opt(mac).and_then(|m| normalize_mac(&m)),
                model: opt(model),
                seen: seen.parse().ok()?,
            })
        })
        .collect()
}

pub(crate) fn format_addresses(list: &[KnownAddress]) -> String {
    let mut out = String::from("# Phonestra: where each phone was last reached over Wi-Fi (D-026). Safe to delete.\n");
    for a in list {
        let clean = |s: &str| s.replace(['\t', '\n'], " ");
        out.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\t{}\n",
            clean(&a.device_id),
            a.ip,
            a.port,
            a.mac.as_deref().unwrap_or("-"),
            a.model.as_deref().map(clean).unwrap_or_else(|| "-".into()),
            a.seen
        ));
    }
    out
}

/// `new` into `list`, most recent first. The same phone at the same address keeps what `new`
/// doesn't know (port, MAC, model); another phone listed at that address loses it (addresses
/// get handed out again).
pub(crate) fn merge_address(list: &mut Vec<KnownAddress>, mut new: KnownAddress) {
    if let Some(old) = list.iter().find(|a| a.device_id == new.device_id && a.ip == new.ip) {
        if new.port == 0 {
            new.port = old.port;
        }
        if new.mac.is_none() {
            new.mac = old.mac.clone();
        }
    }
    if new.model.is_none() {
        new.model = list.iter().find(|a| a.device_id == new.device_id).and_then(|a| a.model.clone());
    }
    list.retain(|a| a.device_id != new.device_id && a.ip != new.ip);
    list.insert(0, new);
    list.truncate(MAX_ADDRESSES);
}

fn addresses_path(state_dir: &Path) -> PathBuf {
    state_dir.join(ADDRESSES_FILE)
}

/// Every remembered address, most recent first.
pub fn load_addresses(state_dir: &Path) -> Vec<KnownAddress> {
    let mut list = std::fs::read_to_string(addresses_path(state_dir)).map(|t| parse_addresses(&t)).unwrap_or_default();
    list.sort_by_key(|a| std::cmp::Reverse(a.seen));
    list
}

/// The remembered address of `device_id` (any phone when `None`), if this computer is paired
/// with that phone (adb's known hosts).
pub fn remembered(state_dir: &Path, device_id: Option<&str>) -> Option<KnownAddress> {
    let guids = known_wifi_guids();
    load_addresses(state_dir).into_iter().find(|a| device_id.is_none_or(|id| a.device_id == id) && is_paired(&guids, &a.device_id))
}

fn is_paired(guids: &[String], device_id: &str) -> bool {
    let prefix = format!("adb-{device_id}-");
    guids.iter().any(|g| g.starts_with(&prefix))
}

/// Save `new` ([`merge_address`]). Replaces the file in one rename.
pub fn remember(state_dir: &Path, new: KnownAddress) -> Result<()> {
    let mut list = load_addresses(state_dir);
    merge_address(&mut list, new);
    let path = addresses_path(state_dir);
    let tmp = path.with_extension("tsv.tmp");
    std::fs::write(&tmp, format_addresses(&list))?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

/// [`remember`], logging instead of failing (it is a convenience).
fn remember_quietly(state_dir: Option<&Path>, new: KnownAddress) {
    if let Some(dir) = state_dir
        && let Err(e) = remember(dir, new)
    {
        crate::warn!("could not save the phone's Wi-Fi address: {e}");
    }
}

/// After pairing (`paired_to` = the pairing service's `ip:port`, `guid` = `adb-<id>-<suffix>`):
/// remember the phone's address (the port is the pairing one, so it isn't kept).
pub fn remember_pairing(state_dir: &Path, paired_to: &str, guid: Option<&str>) {
    let Some(id) = guid.and_then(crate::wifi::device_id_from_instance) else { return };
    let Some(ip) = paired_to.rsplit_once(':').and_then(|(ip, _)| ip.parse::<Ipv4Addr>().ok()) else { return };
    remember_quietly(Some(state_dir), KnownAddress { device_id: id.to_string(), ip, port: 0, mac: neighbor_mac(ip), model: None, seen: now_unix() });
}

/// A session started over Wi-Fi on `serial`: remember where the phone is (its address and
/// Wireless debugging port, read from the phone; ~50 ms). Call off the session's critical path.
pub fn remember_wifi_session(adb: &Adb, state_dir: &Path, serial: &str, device_id: &str, model: Option<&str>) {
    match phone_wifi(adb, serial) {
        Ok(PhoneWifi { ip: Some(ip), ports, .. }) => {
            let port = serial
                .rsplit_once(':')
                .and_then(|(_, p)| p.parse::<u16>().ok())
                .filter(|p| ports.contains(p))
                .or(ports.first().copied())
                .unwrap_or(0);
            remember_quietly(
                Some(state_dir),
                KnownAddress { device_id: device_id.to_string(), ip, port, mac: neighbor_mac(ip), model: model.map(str::to_string), seen: now_unix() },
            );
        }
        Ok(_) => crate::debug!("no Wi-Fi address on {serial}"),
        Err(e) => crate::debug!("could not read the Wi-Fi address on {serial}: {e}"),
    }
}

// ---- MAC addresses (is the device at that address still the phone?) -----------------------------

/// `02:1a:2b:3:4c:5d` (macOS drops leading zeros) → `02:1a:2b:03:4c:5d`. `None` for anything
/// that isn't six octets, or all zeros / broadcast.
pub(crate) fn normalize_mac(s: &str) -> Option<String> {
    let octets: Vec<u8> = s.split([':', '-']).map(|o| u8::from_str_radix(o, 16).ok()).collect::<Option<Vec<u8>>>()?;
    if octets.len() != 6 || octets.iter().all(|&o| o == 0) || octets.iter().all(|&o| o == 0xff) {
        return None;
    }
    Some(octets.iter().map(|o| format!("{o:02x}")).collect::<Vec<_>>().join(":"))
}

/// The MAC address for `ip` in an ARP table listing: macOS `arp -n <ip>` (`? (192.168.1.50) at
/// 2:1a:… on en0`; `(incomplete)` or `no entry` when unknown), Linux `/proc/net/arp` (`ip hwtype
/// flags mac mask device`), Windows `arp -a <ip>` (`  192.168.1.50   02-1a-…   dynamic`): the
/// first MAC-shaped word of the first line that names `ip`.
pub(crate) fn parse_arp(text: &str, ip: Ipv4Addr) -> Option<String> {
    let ip = ip.to_string();
    let bracketed = format!("({ip})");
    text.lines()
        .map(|line| line.split_whitespace().collect::<Vec<&str>>())
        .find(|f| f.first() == Some(&ip.as_str()) || f.contains(&bracketed.as_str()))
        .and_then(|f| f.iter().find_map(|w| normalize_mac(w)))
}

/// The MAC address this computer's ARP table has for `ip` (only after talking to it).
pub fn neighbor_mac(ip: Ipv4Addr) -> Option<String> {
    #[cfg(target_os = "linux")]
    let text = std::fs::read_to_string("/proc/net/arp").ok()?;
    #[cfg(windows)]
    let text = crate::process::run(std::process::Command::new("arp").args(["-a", &ip.to_string()]), Duration::from_secs(2)).ok()?.stdout;
    #[cfg(not(any(target_os = "linux", windows)))]
    let text = crate::process::run(std::process::Command::new("/usr/sbin/arp").args(["-n", &ip.to_string()]), Duration::from_secs(2)).ok()?.stdout;
    parse_arp(&text, ip)
}

// ---- connecting ----------------------------------------------------------------------------------

/// A phone connected by address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reached {
    /// `ro.serialno`.
    pub device_id: String,
    /// adb's serial for it: `ip:port`, or the mDNS name when adb already had it that way.
    pub serial: String,
    pub model: Option<String>,
}

/// How long [`identify_port`] waits when the address is known (typed, remembered, from the phone).
const IDENTIFY_TIMEOUT: Duration = Duration::from_secs(3);
/// A remembered address: the phone answers in well under a second if it is there at all.
const REMEMBERED_TIMEOUT: Duration = Duration::from_millis(1200);
/// `adb connect` of a paired phone becomes `device` in well under a second (FINDINGS §18).
const CONNECT_WAIT: Duration = Duration::from_secs(8);

fn parse_socket_addr(host_port: &str) -> Result<SocketAddr> {
    check_host_port(host_port)?;
    host_port.parse::<SocketAddr>().map_err(|_| {
        Error::InvalidArgument(format!("\"{host_port}\" isn't an IP address and port. Type the one under “IP address & Port”, e.g. 192.168.1.20:37123."))
    })
}

/// `adb connect <host_port>` to a phone's Wireless debugging, carefully: the port must answer
/// as Wireless debugging first ([`identify_port`]), the phone must accept this computer (paired),
/// and with `expect`, be that phone (`ro.serialno`); otherwise adb is disconnected again.
/// Remembers the address in `state_dir`. Blocks up to ~11 s.
pub fn connect_address(adb: &Adb, host_port: &str, expect: Option<&str>, state_dir: Option<&Path>) -> Result<Reached> {
    let addr = parse_socket_addr(host_port.trim())?;
    let host_port = addr.to_string();
    match identify_port(addr, IDENTIFY_TIMEOUT) {
        PortKind::WirelessDebugging => {}
        PortKind::PlainAdb => {
            return Err(Error::Unreachable(format!(
                "{host_port} is an unencrypted adb port (adb tcpip), not Wireless debugging. Phonestra only connects to Wireless debugging."
            )));
        }
        PortKind::NotAdb => {
            return Err(Error::Unreachable(format!(
                "Something answers at {host_port}, but it isn't Wireless debugging. Check the port under “IP address & Port” on the phone (it changes every time Wireless debugging is turned on)."
            )));
        }
        PortKind::Closed => {
            return Err(Error::Unreachable(format!(
                "Nothing answers at {host_port}. Check the address under “IP address & Port” on the phone (the port changes every time Wireless debugging is turned on), and that the phone is on the same Wi-Fi as this computer."
            )));
        }
    }
    let out = adb.run(&["connect", &host_port], DEFAULT_TIMEOUT)?;
    let said = format!("{}{}", out.stdout, out.stderr);
    if !said.contains("connected to") {
        return Err(Error::Unreachable(format!("adb couldn't connect to {host_port}: {}", said.trim())));
    }
    let disconnect = || {
        let _ = adb.run(&["disconnect", &host_port], DEFAULT_TIMEOUT);
    };
    if !wait_ready(adb, &host_port, CONNECT_WAIT) {
        disconnect();
        return Err(Error::Unreachable(format!(
            "The phone at {host_port} didn't accept this computer. Pair this computer with it first (a pairing code or QR code, shown on the phone)."
        )));
    }
    let (id, model) = match adb.shell(&host_port, "getprop ro.serialno; getprop ro.product.model") {
        Ok(out) => {
            let mut lines = out.stdout.lines().map(str::trim);
            let id = lines.next().filter(|s| !s.is_empty()).map(str::to_string);
            (id, lines.next().filter(|s| !s.is_empty()).map(str::to_string))
        }
        Err(e) => {
            disconnect();
            return Err(e);
        }
    };
    let Some(id) = id else {
        disconnect();
        return Err(Error::Unreachable(format!("The phone at {host_port} didn't say who it is.")));
    };
    if let Some(want) = expect
        && want != id
    {
        disconnect();
        return Err(Error::Unreachable(format!(
            "{host_port} is another phone ({}), not the one expected. The phone has probably got a new address: type the one it shows.",
            model.as_deref().unwrap_or("unknown model")
        )));
    }
    if let SocketAddr::V4(v4) = addr {
        remember_quietly(
            state_dir,
            KnownAddress { device_id: id.clone(), ip: *v4.ip(), port: v4.port(), mac: neighbor_mac(*v4.ip()), model: model.clone(), seen: now_unix() },
        );
    }
    crate::info!("connected to {id} over Wi-Fi by address ({host_port})");
    Ok(Reached { device_id: id, serial: host_port, model })
}

/// The phone's ready Wi-Fi endpoint, if adb has one.
fn ready_wifi_serial(adb: &Adb, device_id: &str) -> Option<String> {
    let devices = device::discover(adb).ok()?;
    device::find(&devices, device_id)?.endpoint_for(TransportPreference::Wifi).map(|e| e.serial.clone())
}

/// Through `serial` (a ready endpoint, normally USB): if the phone's Wireless debugging is on and
/// adb has no ready Wi-Fi endpoint for it, connect to it by address, with the port the phone
/// itself reports (no scan). Remembers the address either way. `Ok(None)`: Wireless debugging is
/// off, or the phone has no Wi-Fi address. Blocks ~0.1 s, or up to ~11 s while connecting.
pub fn connect_over_cable(adb: &Adb, serial: &str, state_dir: Option<&Path>) -> Result<Option<Reached>> {
    let id = adb.getprop(serial, "ro.serialno")?;
    if id.is_empty() {
        return Err(Error::DeviceNotFound { wanted: serial.to_string() });
    }
    let model = adb.getprop(serial, "ro.product.model").ok().filter(|m| !m.is_empty());
    let info = phone_wifi(adb, serial)?;
    let Some(ip) = info.ip.filter(|_| info.wireless_debugging) else {
        crate::debug!("Wi-Fi through the cable: Wireless debugging is off or there is no Wi-Fi on {id}");
        return Ok(None);
    };
    if let Some(existing) = ready_wifi_serial(adb, &id) {
        let port = info.ports.first().copied().unwrap_or(0);
        remember_quietly(state_dir, KnownAddress { device_id: id.clone(), ip, port, mac: neighbor_mac(ip), model: model.clone(), seen: now_unix() });
        return Ok(Some(Reached { device_id: id, serial: existing, model }));
    }
    let mut last = None;
    for port in &info.ports {
        match connect_address(adb, &format!("{ip}:{port}"), Some(&id), state_dir) {
            Ok(r) => return Ok(Some(r)),
            Err(e) => {
                crate::debug!("Wi-Fi through the cable, {ip}:{port}: {e}");
                last = Some(e);
            }
        }
    }
    match last {
        Some(e) => Err(e),
        None => {
            crate::debug!("Wi-Fi through the cable: Wireless debugging is on but adbd listens on no TCP port yet");
            Ok(None)
        }
    }
}

/// A paired phone's remembered `ip:port`, if it still answers there as Wireless debugging (one
/// short probe each): connected. `device_id` `None`: every remembered phone, most recent first.
/// Never scans. `Ok(None)`: none answered.
pub fn reconnect_remembered(adb: &Adb, state_dir: &Path, device_id: Option<&str>) -> Result<Option<Reached>> {
    let guids = known_wifi_guids();
    for a in load_addresses(state_dir) {
        if device_id.is_some_and(|id| id != a.device_id) || !is_paired(&guids, &a.device_id) {
            continue;
        }
        let Some(host_port) = a.host_port() else { continue };
        let Ok(addr) = host_port.parse::<SocketAddr>() else { continue };
        if identify_port(addr, REMEMBERED_TIMEOUT) != PortKind::WirelessDebugging {
            crate::debug!("{} isn't at its remembered address {host_port} any more", a.device_id);
            continue;
        }
        match connect_address(adb, &host_port, Some(&a.device_id), Some(state_dir)) {
            Ok(r) => return Ok(Some(r)),
            Err(e) => crate::debug!("remembered address {host_port}: {e}"),
        }
    }
    Ok(None)
}

// ---- the port scan (only after the user agreed) --------------------------------------------------

/// Where Android picks a Wireless debugging port from: adbd binds port 0, so the kernel takes it
/// from `net.ipv4.ip_local_port_range`, Linux's default 32768–60999 (FINDINGS §18 has the
/// phone's value).
pub const SCAN_PORTS: std::ops::RangeInclusive<u16> = 32768..=60999;

/// How hard a scan pushes (FINDINGS §18 has the measurements behind the defaults).
#[derive(Debug, Clone, Copy)]
pub struct ScanSettings {
    /// Connections in flight at once (each one a socket).
    pub workers: usize,
    /// Per port: a closed port refuses at once, a missed packet waits this long.
    pub connect_timeout: Duration,
    /// For an open port to answer adb's greeting.
    pub reply_timeout: Duration,
}

impl Default for ScanSettings {
    /// Measured on the S24 Ultra over this network (FINDINGS §18): an open port answers in
    /// ~50 ms, a closed one only after ~1.1 s (the phone ignores the first SYN), so "no answer in
    /// 0.3 s" means closed. 256 × 0.3 s ≈ 800 ports/s: the whole range in ~35 s. The Mac app raises
    /// its open-file limit for this; with fewer sockets [`connect_for_scan`] waits, never skips.
    fn default() -> Self {
        ScanSettings { workers: 256, connect_timeout: Duration::from_millis(300), reply_timeout: Duration::from_millis(1500) }
    }
}

/// What a scan found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanReport {
    /// The first port that answered as Wireless debugging.
    pub found: Option<u16>,
    pub cancelled: bool,
    /// Ports tried, and how many were open.
    pub tried: u32,
    pub open: u32,
    pub elapsed: Duration,
}

/// One port of a scan: `None` when it refuses or doesn't answer in time. Running out of sockets on
/// this computer (EMFILE/ENFILE: a Mac app may hold only 256 files by default; or no local port
/// left) says nothing about the phone's port, so that is retried, never taken for "closed".
fn connect_for_scan(addr: SocketAddr, timeout: Duration, stop: &AtomicBool) -> Option<TcpStream> {
    const EMFILE: i32 = 24; // the same number on macOS and Linux
    const ENFILE: i32 = 23;
    for _ in 0..400 {
        match TcpStream::connect_timeout(&addr, timeout) {
            Ok(stream) => return Some(stream),
            Err(e) if matches!(e.raw_os_error(), Some(EMFILE | ENFILE)) || e.kind() == std::io::ErrorKind::AddrNotAvailable => {
                if stop.load(Ordering::Relaxed) {
                    return None;
                }
                thread::sleep(Duration::from_millis(25));
            }
            Err(_) => return None,
        }
    }
    crate::warn!("port scan: no socket for {addr} after 10 s; skipped");
    None
}

/// Try `ports` of `ip` (in that order, `settings.workers` at a time) until one answers adb's
/// greeting as Wireless debugging. `progress(tried, total)` and `cancelled()` run on the calling
/// thread, ~10 times a second.
pub(crate) fn scan_ports(ip: IpAddr, ports: &[u16], settings: ScanSettings, progress: &dyn Fn(u32, u32), cancelled: &dyn Fn() -> bool) -> ScanReport {
    let started = Instant::now();
    let total = ports.len() as u32;
    let next = AtomicU32::new(0);
    let tried = AtomicU32::new(0);
    let open = AtomicU32::new(0);
    let found = AtomicU32::new(0);
    let stop = AtomicBool::new(false);
    let mut was_cancelled = false;
    thread::scope(|scope| {
        for _ in 0..settings.workers.max(1) {
            scope.spawn(|| {
                while !stop.load(Ordering::Relaxed) {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(&port) = ports.get(i as usize) else { break };
                    if let Some(mut stream) = connect_for_scan(SocketAddr::new(ip, port), settings.connect_timeout, &stop) {
                        open.fetch_add(1, Ordering::Relaxed);
                        if identify_on(&mut stream, settings.reply_timeout) == PortKind::WirelessDebugging {
                            let _ = found.compare_exchange(0, u32::from(port), Ordering::SeqCst, Ordering::SeqCst);
                            stop.store(true, Ordering::Relaxed);
                        }
                    }
                    tried.fetch_add(1, Ordering::Relaxed);
                }
            });
        }
        loop {
            thread::sleep(Duration::from_millis(100));
            let done = tried.load(Ordering::Relaxed);
            progress(done.min(total), total);
            if !was_cancelled && cancelled() {
                was_cancelled = true;
                stop.store(true, Ordering::Relaxed);
            }
            if done >= total || stop.load(Ordering::Relaxed) {
                break;
            }
        }
    });
    let port = found.load(Ordering::SeqCst);
    ScanReport {
        found: (port != 0).then_some(port as u16),
        cancelled: was_cancelled && port == 0,
        tried: tried.load(Ordering::Relaxed),
        open: open.load(Ordering::Relaxed),
        elapsed: started.elapsed(),
    }
}

/// The order a scan tries ports in: the remembered one first, then [`SCAN_PORTS`].
pub(crate) fn scan_order(last_port: u16) -> Vec<u16> {
    let mut ports = Vec::with_capacity(SCAN_PORTS.len() + 1);
    if last_port != 0 {
        ports.push(last_port);
    }
    ports.extend(SCAN_PORTS.filter(|&p| p != last_port));
    ports
}

/// How a scan ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanOutcome {
    Found(Reached),
    NotFound,
    Cancelled,
}

/// **A port scan**, only after the user agreed to one (D-026: managed networks may flag it).
/// Scans the remembered address of the paired phone `device_id` for its Wireless debugging port
/// and connects to it. Refuses when Phonestra knows no address for it, when nothing answers at
/// the address, or when the device there isn't the phone any more (another MAC address: the
/// address was handed to someone else). Blocks up to ~35 s (FINDINGS §18).
pub fn find_by_scanning(
    adb: &Adb,
    state_dir: &Path,
    device_id: &str,
    settings: ScanSettings,
    progress: &dyn Fn(u32, u32),
    cancelled: &dyn Fn() -> bool,
) -> Result<ScanOutcome> {
    let Some(a) = remembered(state_dir, Some(device_id)) else {
        return Err(Error::Unreachable(
            "Phonestra doesn't know this phone's address yet. Type the address shown under “IP address & Port” on the phone.".into(),
        ));
    };
    // Talking to the address fills the ARP table; the remembered port may simply still be right.
    let first = SocketAddr::new(IpAddr::V4(a.ip), if a.port != 0 { a.port } else { 9 });
    if a.port != 0 && identify_port(first, REMEMBERED_TIMEOUT) == PortKind::WirelessDebugging {
        return connect_address(adb, &first.to_string(), Some(device_id), Some(state_dir)).map(ScanOutcome::Found);
    }
    if a.port == 0 {
        let _ = TcpStream::connect_timeout(&first, Duration::from_millis(500));
    }
    match (neighbor_mac(a.ip), &a.mac) {
        (None, _) => {
            return Err(Error::Unreachable(format!(
                "Nothing answers at {}: the phone may be asleep, on another Wi-Fi, or have a new address. Type the address shown under “IP address & Port” on the phone.",
                a.ip
            )));
        }
        (Some(now), Some(then)) if &now != then => {
            crate::warn!("{} is now a different device ({now}, the phone was {then}): not scanning it", a.ip);
            return Err(Error::Unreachable(format!(
                "{} now belongs to another device, so Phonestra won't scan it. The phone probably has a new address: type the one under “IP address & Port” on the phone.",
                a.ip
            )));
        }
        _ => {}
    }
    crate::info!("scanning {} for {device_id}'s Wireless debugging port (the user agreed)", a.ip);
    let ports = scan_order(a.port);
    let report = scan_ports(IpAddr::V4(a.ip), &ports, settings, progress, cancelled);
    crate::info!(
        "scan of {}: {} of {} ports in {:.1} s, {} open, {}",
        a.ip,
        report.tried,
        ports.len(),
        report.elapsed.as_secs_f32(),
        report.open,
        match (report.found, report.cancelled) {
            (Some(p), _) => format!("Wireless debugging on {p}"),
            (None, true) => "cancelled".into(),
            (None, false) => "no Wireless debugging".into(),
        }
    );
    match report.found {
        Some(port) => connect_address(adb, &format!("{}:{port}", a.ip), Some(device_id), Some(state_dir)).map(ScanOutcome::Found),
        None if report.cancelled => Ok(ScanOutcome::Cancelled),
        None => Ok(ScanOutcome::NotFound),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn greeting_is_a_well_formed_cnxn() {
        let g = greeting();
        assert_eq!(g.len(), 24 + 7);
        assert_eq!(&g[0..4], b"CNXN", "A_CNXN spells CNXN in little-endian");
        let word = |i: usize| u32::from_le_bytes(g[i..i + 4].try_into().unwrap());
        assert_eq!(word(4), 0x0100_0001);
        assert_eq!(word(8), 1024 * 1024);
        assert_eq!(word(12), 7);
        assert_eq!(word(16), b"host::\0".iter().map(|&b| u32::from(b)).sum::<u32>());
        assert_eq!(word(20), word(0) ^ 0xffff_ffff);
        assert_eq!(&g[24..], b"host::\0");
    }

    fn header(command: u32, magic_ok: bool) -> [u8; 24] {
        let mut h = [0u8; 24];
        h[0..4].copy_from_slice(&command.to_le_bytes());
        h[4..8].copy_from_slice(&0x0100_0000u32.to_le_bytes());
        let magic = if magic_ok { command ^ 0xffff_ffff } else { command };
        h[20..24].copy_from_slice(&magic.to_le_bytes());
        h
    }

    #[test]
    fn classifies_replies() {
        assert_eq!(&header(A_STLS, true)[0..4], b"STLS");
        assert_eq!(classify_reply(&header(A_STLS, true)), PortKind::WirelessDebugging);
        assert_eq!(classify_reply(&header(A_AUTH, true)), PortKind::PlainAdb);
        assert_eq!(classify_reply(&header(A_CNXN, true)), PortKind::PlainAdb);
        assert_eq!(classify_reply(&header(A_STLS, false)), PortKind::NotAdb, "bad magic");
        let mut http = [0u8; 24];
        http.copy_from_slice(b"HTTP/1.1 400 Bad Request");
        assert_eq!(classify_reply(&http), PortKind::NotAdb);
    }

    /// A local server that reads the greeting and answers with `reply` (or closes).
    fn fake_server(reply: Option<[u8; 24]>) -> (SocketAddr, thread::JoinHandle<Vec<u8>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut got = vec![0u8; 31];
            let _ = s.read_exact(&mut got);
            if let Some(r) = reply {
                let _ = s.write_all(&r);
            }
            got
        });
        (addr, handle)
    }

    #[test]
    fn identifies_wireless_debugging_plain_adb_and_others() {
        let (addr, h) = fake_server(Some(header(A_STLS, true)));
        assert_eq!(identify_port(addr, Duration::from_secs(2)), PortKind::WirelessDebugging);
        assert_eq!(h.join().unwrap(), greeting(), "the server got adb's greeting");
        assert_eq!(device::address_kind(&addr.to_string()), Some(true));

        let (addr, _) = fake_server(Some(header(A_AUTH, true)));
        assert_eq!(identify_port(addr, Duration::from_secs(2)), PortKind::PlainAdb);
        assert_eq!(device::address_kind(&addr.to_string()), Some(false));

        let (addr, _) = fake_server(None);
        assert_eq!(identify_port(addr, Duration::from_secs(2)), PortKind::NotAdb, "closed without answering");

        let free = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        assert_eq!(identify_port(free, Duration::from_secs(2)), PortKind::Closed);
    }

    #[test]
    fn scan_finds_wireless_debugging_among_other_open_ports() {
        let (decoy, _d) = fake_server(Some(header(A_AUTH, true)));
        let (target, _t) = fake_server(Some(header(A_STLS, true)));
        let closed: Vec<u16> = (0..20).map(|_| TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()).collect();
        let mut ports = closed.clone();
        ports.insert(5, decoy.port());
        ports.push(target.port());
        let calls = std::cell::Cell::new(0);
        let settings = ScanSettings { workers: 4, connect_timeout: Duration::from_millis(500), reply_timeout: Duration::from_millis(500) };
        let report = scan_ports(IpAddr::V4(Ipv4Addr::LOCALHOST), &ports, settings, &|_, _| calls.set(calls.get() + 1), &|| false);
        assert_eq!(report.found, Some(target.port()));
        assert!(report.open >= 2, "{report:?}");
        assert!(!report.cancelled);
        assert!(calls.get() >= 1, "progress was reported");
    }

    #[test]
    fn scan_stops_when_cancelled() {
        // 192.0.2.0/24 (TEST-NET-1) never answers: every connect waits out its timeout, or fails
        // at once where there is no route. Either way 20 000 tries take far longer than the
        // ~0.1 s before the first check of `cancelled`.
        let ports = vec![9u16; 20_000];
        let settings = ScanSettings { workers: 1, connect_timeout: Duration::from_millis(50), reply_timeout: Duration::from_millis(50) };
        let report = scan_ports(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1)), &ports, settings, &|_, _| {}, &|| true);
        assert!(report.cancelled && report.found.is_none());
        assert!(report.tried < 20_000, "{report:?}");
    }

    #[test]
    fn scan_order_starts_with_the_remembered_port() {
        let order = scan_order(41235);
        assert_eq!(order[0], 41235);
        assert_eq!(order.len(), SCAN_PORTS.len());
        assert_eq!(order.iter().filter(|&&p| p == 41235).count(), 1);
        assert_eq!(scan_order(0).len(), SCAN_PORTS.len());
        assert_eq!(scan_order(5555).len(), SCAN_PORTS.len() + 1, "a port outside the range is tried too");
    }

    /// `/proc/net/tcp6` and `/proc/net/tcp` in the layout an S24 Ultra prints over `adb shell`
    /// (made-up addresses and ports): adbd's Wireless debugging port 41235 (uid 2000), an app's
    /// port, a connection (not listening) of uid 2000, a system port on loopback.
    const PROC_NET: &str = "\
  sl  local_address                         remote_address                        st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 00000000000000000000000000000000:A113 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  2000        0 123 1 0000000000000000 100 0 0 10 0
   1: 00000000000000000000000000000000:9C27 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000 10095        0 124 1 0000000000000000 100 0 0 10 0
   2: 0000000000000000FFFF00003201A8C0:A113 0000000000000000FFFF00000A01A8C0:D431 01 00000000:00000000 00:00000000 00000000  2000        0 125 1 0000000000000000 20 4 30 10 -1
  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:1A0A 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 126 1 0000000000000000 100 0 0 10 0
";

    #[test]
    fn finds_adbds_listening_ports() {
        assert_eq!(parse_listening_ports(PROC_NET, 2000), vec![0xA113]);
        assert_eq!(0xA113, 41235);
        assert_eq!(parse_listening_ports(PROC_NET, 10095), vec![0x9C27]);
        assert!(parse_listening_ports("garbage\n\n", 2000).is_empty());
    }

    #[test]
    fn parses_the_phone_side_script() {
        let text = format!(
            "@wd\n1\n@tcpip\n0\n@ip\n47: wlan0: <BROADCAST,MULTICAST,UP,LOWER_UP> mtu 1500\n    inet 192.168.1.50/24 brd 192.168.1.255 scope global wlan0\n@tcp\n{PROC_NET}"
        );
        let w = parse_phone_wifi(&text);
        assert!(w.wireless_debugging);
        assert_eq!(w.ip, Some(Ipv4Addr::new(192, 168, 1, 50)));
        assert_eq!(w.ports, vec![41235]);
        // Wireless debugging off, `adb tcpip 41235` on: that port is left out.
        let off = parse_phone_wifi(&text.replace("@wd\n1", "@wd\n0").replace("@tcpip\n0", "@tcpip\n41235"));
        assert!(!off.wireless_debugging);
        assert!(off.ports.is_empty());
        assert_eq!(parse_phone_wifi(""), PhoneWifi::default());
    }

    #[test]
    fn normalizes_and_finds_mac_addresses() {
        assert_eq!(normalize_mac("02:1a:2b:3:4c:5d").as_deref(), Some("02:1a:2b:03:4c:5d"));
        assert_eq!(normalize_mac("02-1A-2B-03-4C-5D").as_deref(), Some("02:1a:2b:03:4c:5d"));
        assert_eq!(normalize_mac("(incomplete)"), None);
        assert_eq!(normalize_mac("00:00:00:00:00:00"), None);
        assert_eq!(normalize_mac("ff:ff:ff:ff:ff:ff"), None);
        let ip = Ipv4Addr::new(192, 168, 1, 50);
        assert_eq!(parse_arp("? (192.168.1.50) at 02:1a:2b:3:4c:5d on en0 ifscope [ethernet]\n", ip).as_deref(), Some("02:1a:2b:03:4c:5d"));
        assert_eq!(parse_arp("? (192.168.1.50) at (incomplete) on en0 ifscope [ethernet]\n", ip), None);
        assert_eq!(parse_arp("192.168.1.50 (192.168.1.50) -- no entry\n", ip), None);
        assert_eq!(parse_arp("? (192.168.1.5) at 02:1a:2b:3:4c:5d on en0\n", ip), None, "another address");
        let linux = "IP address       HW type     Flags       HW address            Mask     Device\n192.168.1.50     0x1         0x2         02:1a:2b:03:4c:5d     *        wlan0\n";
        assert_eq!(parse_arp(linux, ip).as_deref(), Some("02:1a:2b:03:4c:5d"));
        let windows = "\r\nInterface: 192.168.1.10 --- 0x5\r\n  Internet Address      Physical Address      Type\r\n  192.168.1.50          02-1a-2b-03-4c-5d     dynamic   \r\n";
        assert_eq!(parse_arp(windows, ip).as_deref(), Some("02:1a:2b:03:4c:5d"));
        assert_eq!(parse_arp("No ARP Entries Found.\r\n", ip), None);
        assert_eq!(parse_arp("Interface: 192.168.1.50 --- 0x5\r\n", ip), None, "the computer's own address isn't a neighbour");
    }

    fn known(id: &str, ip: [u8; 4], port: u16, mac: Option<&str>, seen: u64) -> KnownAddress {
        KnownAddress { device_id: id.into(), ip: Ipv4Addr::from(ip), port, mac: mac.map(str::to_string), model: None, seen }
    }

    #[test]
    fn addresses_round_trip_and_merge() {
        let mut list = Vec::new();
        merge_address(&mut list, KnownAddress { model: Some("SM-S928B".into()), ..known("R5CX00TEST01", [192, 168, 1, 50], 41235, Some("02:1a:2b:03:4c:5d"), 100) });
        // Wireless debugging restarted: new port, the rest kept.
        merge_address(&mut list, known("R5CX00TEST01", [192, 168, 1, 50], 39001, None, 200));
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].port, 39001);
        assert_eq!(list[0].mac.as_deref(), Some("02:1a:2b:03:4c:5d"));
        assert_eq!(list[0].model.as_deref(), Some("SM-S928B"));
        // Learnt from pairing (port 0): the known port stays.
        merge_address(&mut list, known("R5CX00TEST01", [192, 168, 1, 50], 0, None, 300));
        assert_eq!((list[0].port, list[0].seen), (39001, 300));
        // A new address: its MAC and port start over.
        merge_address(&mut list, known("R5CX00TEST01", [192, 168, 1, 51], 0, None, 400));
        assert_eq!((list[0].ip, list[0].port, list[0].mac.clone()), (Ipv4Addr::new(192, 168, 1, 51), 0, None));
        assert_eq!(list[0].model.as_deref(), Some("SM-S928B"), "the model is the phone's, wherever it is");
        // Another phone takes that address: the first one loses it.
        merge_address(&mut list, known("RZ8N70ABCDE", [192, 168, 1, 51], 40000, None, 500));
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].device_id, "RZ8N70ABCDE");

        let two = vec![KnownAddress { model: Some("SM-S928B".into()), ..known("R5CX00TEST01", [192, 168, 1, 50], 41235, Some("02:1a:2b:03:4c:5d"), 100) }, known("RZ8N70ABCDE", [192, 168, 1, 51], 0, None, 50)];
        let text = format_addresses(&two);
        assert!(text.starts_with('#'));
        assert_eq!(parse_addresses(&text), two);
        assert_eq!(two[0].host_port().as_deref(), Some("192.168.1.50:41235"));
        assert_eq!(two[1].host_port(), None);
        assert!(parse_addresses("bad\tline\nR5CX00TEST01\tnot-an-ip\t1\t-\t-\t1\n").is_empty());
    }

    #[test]
    fn remember_writes_the_state_folder() {
        let dir = std::env::temp_dir().join(format!("phonestra-reach-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        remember(&dir, known("R5CX00TEST01", [192, 168, 1, 50], 41235, None, 100)).unwrap();
        remember(&dir, known("RZ8N70ABCDE", [192, 168, 1, 60], 39001, None, 200)).unwrap();
        let list = load_addresses(&dir);
        assert_eq!(list.iter().map(|a| a.device_id.as_str()).collect::<Vec<_>>(), ["RZ8N70ABCDE", "R5CX00TEST01"], "most recent first");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
