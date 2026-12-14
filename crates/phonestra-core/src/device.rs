//! Devices. One phone is one [`Device`], identified by `ro.serialno`, however many adb serials it
//! currently has: USB, `ip:5555`, `adb-<id>._adb-tls-connect._tcp` (D-005, FINDINGS §8 C1).

use crate::Result;
use crate::adb::{Adb, DEFAULT_TIMEOUT};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    /// `adb devices -l` shows a `usb:` field.
    Usb,
    /// Anything else (`adb tcpip`, Wireless debugging).
    Wifi,
}

/// Which transport a new session should use (Phase 4b, D-023).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TransportPreference {
    /// A ready USB endpoint, else a ready Wi-Fi one (D-005: "USB stays preferred").
    #[default]
    Auto,
    /// USB only.
    Usb,
    /// Wi-Fi only: Wireless debugging (TLS) first, then an `adb tcpip` endpoint (D-015).
    Wifi,
}

/// What adb says about one serial.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EndpointState {
    /// `device`: usable.
    Ready,
    /// `unauthorized`: the phone shows "Allow USB debugging?".
    Unauthorized,
    /// `offline`, `no permissions`, `recovery`, … (adb's own word kept for the message).
    Other(String),
}

/// One adb serial of a phone.
#[derive(Debug, Clone)]
pub struct Endpoint {
    pub serial: String,
    pub transport: Transport,
    pub state: EndpointState,
}

/// One phone.
#[derive(Debug, Clone)]
pub struct Device {
    /// `ro.serialno`; for endpoints that can't be queried (unauthorized) the adb serial instead.
    pub id: String,
    /// `ro.product.model` (e.g. `SM-S928B`), or the `model:` field of `adb devices -l`.
    pub model: String,
    pub endpoints: Vec<Endpoint>,
}

/// Suffix of a Wireless debugging (TLS) serial: adb names the transport after the phone's mDNS
/// service, `adb-<ro.serialno>-<suffix>._adb-tls-connect._tcp` (FINDINGS §8 C1).
pub const TLS_SERIAL_SUFFIX: &str = "._adb-tls-connect._tcp";

/// `ip:port` serials known to be Wireless debugging (`true`: they answered adb's greeting with
/// STLS) or plain `adb tcpip` (`false`). adb names a Wireless debugging transport after the
/// phone's mDNS service only when mDNS found it; one connected by address (D-026: the network
/// drops mDNS) is plain `ip:port`, like `adb tcpip`. Process-wide: adb's server is too.
static ADDRESS_KINDS: std::sync::Mutex<Vec<(String, bool)>> = std::sync::Mutex::new(Vec::new());

/// Record what an `ip:port` serial is ([`crate::reach::identify_port`] decides).
pub fn note_address_kind(serial: &str, wireless_debugging: bool) {
    let mut kinds = ADDRESS_KINDS.lock().unwrap_or_else(|p| p.into_inner());
    kinds.retain(|(s, _)| s != serial);
    kinds.push((serial.to_string(), wireless_debugging));
}

/// What [`note_address_kind`] recorded for `serial`, if anything.
pub fn address_kind(serial: &str) -> Option<bool> {
    ADDRESS_KINDS.lock().unwrap_or_else(|p| p.into_inner()).iter().find(|(s, _)| s == serial).map(|(_, k)| *k)
}

impl Endpoint {
    /// A Wireless debugging (TLS, paired) endpoint: named after its mDNS service, or an `ip:port`
    /// that answered as Wireless debugging ([`note_address_kind`]).
    pub fn is_tls(&self) -> bool {
        self.serial.ends_with(TLS_SERIAL_SUFFIX) || (self.transport == Transport::Wifi && address_kind(&self.serial) == Some(true))
    }

    /// An `adb tcpip` / `adb connect host:port` endpoint: Wi-Fi, but not TLS (unencrypted, D-015).
    pub fn is_tcpip(&self) -> bool {
        self.transport == Transport::Wifi && !self.is_tls()
    }
}

impl Device {
    /// The endpoint a new session should use: a ready USB endpoint, else a ready Wi-Fi one.
    pub fn preferred_endpoint(&self) -> Option<&Endpoint> {
        self.endpoint_for(TransportPreference::Auto)
    }

    /// The ready endpoint for `preference`: USB first for `Auto`; on Wi-Fi a TLS endpoint before
    /// an `adb tcpip` one (encrypted first, D-015).
    pub fn endpoint_for(&self, preference: TransportPreference) -> Option<&Endpoint> {
        let ready = |want: &dyn Fn(&Endpoint) -> bool| self.endpoints.iter().find(|e| e.state == EndpointState::Ready && want(e));
        let usb = || ready(&|e| e.transport == Transport::Usb);
        let wifi = || ready(&|e| e.is_tls()).or_else(|| ready(&|e| e.is_tcpip()));
        match preference {
            TransportPreference::Auto => usb().or_else(wifi),
            TransportPreference::Usb => usb(),
            TransportPreference::Wifi => wifi(),
        }
    }

    /// [`Device::endpoint_for`], or the error to show: "Allow USB debugging?" pending, no
    /// Wi-Fi endpoint ([`crate::Error::TransportUnavailable`]), or not found.
    pub fn select_endpoint(&self, preference: TransportPreference) -> crate::Result<&Endpoint> {
        if let Some(e) = self.endpoint_for(preference) {
            return Ok(e);
        }
        match preference {
            TransportPreference::Auto => Err(self.not_ready_error()),
            TransportPreference::Usb if self.endpoints.iter().any(|e| e.transport == Transport::Usb && e.state == EndpointState::Unauthorized) => {
                Err(self.not_ready_error())
            }
            TransportPreference::Usb => Err(crate::Error::TransportUnavailable { device: self.id.clone(), transport: Transport::Usb }),
            TransportPreference::Wifi => Err(crate::Error::TransportUnavailable { device: self.id.clone(), transport: Transport::Wifi }),
        }
    }

    /// The error to show when [`Device::preferred_endpoint`] is `None`: unauthorized if any
    /// endpoint waits for "Allow USB debugging?", otherwise not found.
    pub fn not_ready_error(&self) -> crate::Error {
        match self.endpoints.iter().find(|e| e.state == EndpointState::Unauthorized) {
            Some(e) => crate::Error::DeviceUnauthorized { serial: e.serial.clone() },
            None => crate::Error::DeviceNotFound { wanted: self.id.clone() },
        }
    }
}

impl EndpointState {
    /// "ready", "unauthorized", or adb's own word.
    pub fn as_str(&self) -> &str {
        match self {
            EndpointState::Ready => "ready",
            EndpointState::Unauthorized => "unauthorized",
            EndpointState::Other(s) => s,
        }
    }
}

impl Transport {
    pub fn as_str(self) -> &'static str {
        match self {
            Transport::Usb => "usb",
            Transport::Wifi => "wifi",
        }
    }
}

/// List phones: `adb devices -l`, then `getprop ro.serialno` / `ro.product.model` on each ready
/// serial, grouped by `ro.serialno`. Starts the adb server if needed (adb does that itself).
pub fn discover(adb: &Adb) -> Result<Vec<Device>> {
    let out = adb.run(&["devices", "-l"], DEFAULT_TIMEOUT)?;
    Ok(group_endpoints(parse_devices_l(&out.stdout), |serial| {
        let id = match adb.getprop(serial, "ro.serialno") {
            Ok(id) => Some(id),
            Err(e) => {
                crate::warn!("getprop ro.serialno on {serial}: {e}");
                None
            }
        };
        (id, adb.getprop(serial, "ro.product.model").ok())
    }))
}

/// Group endpoints into phones. `query(serial)` returns `(ro.serialno, ro.product.model)` of a
/// ready endpoint; it is not called for endpoints that are not ready.
pub(crate) fn group_endpoints(
    entries: Vec<(Endpoint, Option<String>)>,
    query: impl FnMut(&str) -> (Option<String>, Option<String>),
) -> Vec<Device> {
    group_endpoints_with(entries, query, |_| None)
}

/// [`group_endpoints`], plus `known(serial)`: an identity learnt earlier for an endpoint that is
/// not ready now (the device watcher's cache: a Wi-Fi endpoint going offline stays with its phone).
pub(crate) fn group_endpoints_with(
    entries: Vec<(Endpoint, Option<String>)>,
    mut query: impl FnMut(&str) -> (Option<String>, Option<String>),
    known: impl Fn(&str) -> Option<(String, Option<String>)>,
) -> Vec<Device> {
    let mut devices: Vec<Device> = Vec::new();
    for (endpoint, model_field) in entries {
        let (id, model) = if endpoint.state == EndpointState::Ready {
            let (id, model) = query(&endpoint.serial);
            let id = id.filter(|s| !s.is_empty()).unwrap_or_else(|| endpoint.serial.clone());
            (id, model.filter(|m| !m.is_empty()).or(model_field))
        } else if let Some((id, model)) = known(&endpoint.serial) {
            (id, model.or(model_field))
        } else {
            (endpoint.serial.clone(), model_field)
        };
        match devices.iter_mut().find(|d| d.id == id) {
            Some(d) => {
                // ro.product.model (from a ready endpoint) beats the `model:` field.
                if let Some(m) = model.filter(|_| d.model.is_empty() || endpoint.state == EndpointState::Ready) {
                    d.model = m;
                }
                d.endpoints.push(endpoint);
            }
            None => devices.push(Device { id, model: model.unwrap_or_default(), endpoints: vec![endpoint] }),
        }
    }
    for d in &mut devices {
        // USB first, then Wi-Fi; stable otherwise.
        d.endpoints.sort_by_key(|e| e.transport != Transport::Usb);
    }
    devices
}

/// Find a phone by its id (`ro.serialno`) or by any of its adb serials.
pub fn find<'a>(devices: &'a [Device], wanted: &str) -> Option<&'a Device> {
    devices
        .iter()
        .find(|d| d.id == wanted)
        .or_else(|| devices.iter().find(|d| d.endpoints.iter().any(|e| e.serial == wanted)))
}

/// Fields `adb devices -l` appends after the state (adb's `append_transport`): the device path
/// (`usb:…` for USB only), `product:`, `model:`, `device:`, `transport_id:`.
const KNOWN_FIELDS: [&str; 5] = ["usb:", "product:", "model:", "device:", "transport_id:"];

/// Parse the output of `adb devices -l` into endpoints (without querying the phones).
/// Kept separate so it can be unit-tested on captured output.
pub fn parse_devices_l(output: &str) -> Vec<(Endpoint, Option<String>)> {
    // Returns each endpoint with the `model:` field if present.
    let mut result = Vec::new();
    for line in output.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('*') || line.starts_with("List of devices") {
            continue;
        }
        let mut words = line.split_whitespace();
        let Some(serial) = words.next() else { continue };
        let rest: Vec<&str> = words.collect();
        // The state is every word up to the first known field. "no permissions (…); see
        // [http://…]" contains a colon itself, so only the known prefixes end it.
        let field_start = rest.iter().position(|w| KNOWN_FIELDS.iter().any(|f| w.starts_with(f))).unwrap_or(rest.len());
        let state_text = rest[..field_start].join(" ");
        if state_text.is_empty() {
            continue;
        }
        let fields = &rest[field_start..];
        let transport = if fields.iter().any(|w| w.starts_with("usb:")) { Transport::Usb } else { Transport::Wifi };
        let model = fields.iter().find_map(|w| w.strip_prefix("model:")).map(str::to_string);
        let state = match state_text.as_str() {
            "device" => EndpointState::Ready,
            "unauthorized" => EndpointState::Unauthorized,
            s if s.starts_with("no permissions") => EndpointState::Other("no permissions".to_string()),
            s => EndpointState::Other(s.to_string()),
        };
        result.push((Endpoint { serial: serial.to_string(), transport, state }, model));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    // Captured from adb 37.0.3 (Homebrew) on macOS with the S24 Ultra, plus the shapes adb's
    // append_transport() prints for the other cases.
    const SAMPLE: &str = "List of devices attached\n\
R5CX00TEST01            device usb:35651584X product:e3qxeea model:SM_S928B device:e3q transport_id:1\n\
192.168.1.23:5555      device product:e3qxeea model:SM_S928B device:e3q transport_id:3\n\
adb-R5CX00TEST01-gQ7xYz._adb-tls-connect._tcp device product:e3qxeea model:SM_S928B device:e3q transport_id:4\n\
RZ8N70ABCDE            unauthorized usb:1-1 transport_id:5\n\
emulator-5554          offline transport_id:6\n\
0123456789ABCDEF       no permissions (missing udev rules? user is in the plugdev group); see [http://developer.android.com/tools/device.html] usb:3-2 transport_id:7\n\
\n";

    #[test]
    fn parses_all_shapes() {
        let got = parse_devices_l(SAMPLE);
        let summary: Vec<_> = got.iter().map(|(e, m)| (e.serial.as_str(), e.transport, e.state.clone(), m.as_deref())).collect();
        assert_eq!(
            summary,
            vec![
                ("R5CX00TEST01", Transport::Usb, EndpointState::Ready, Some("SM_S928B")),
                ("192.168.1.23:5555", Transport::Wifi, EndpointState::Ready, Some("SM_S928B")),
                ("adb-R5CX00TEST01-gQ7xYz._adb-tls-connect._tcp", Transport::Wifi, EndpointState::Ready, Some("SM_S928B")),
                ("RZ8N70ABCDE", Transport::Usb, EndpointState::Unauthorized, None),
                ("emulator-5554", Transport::Wifi, EndpointState::Other("offline".into()), None),
                ("0123456789ABCDEF", Transport::Usb, EndpointState::Other("no permissions".into()), None),
            ]
        );
    }

    #[test]
    fn ignores_daemon_banner_and_empty_output() {
        assert!(parse_devices_l("* daemon not running; starting now at tcp:5037\n* daemon started successfully\nList of devices attached\n\n").is_empty());
        assert!(parse_devices_l("").is_empty());
    }

    #[test]
    fn groups_serials_of_one_phone_by_serialno() {
        let mut queried = Vec::new();
        let devices = group_endpoints(parse_devices_l(SAMPLE), |serial| {
            queried.push(serial.to_string());
            match serial {
                "RZ8N70ABCDE" => unreachable!("unauthorized endpoints are not queried"),
                _ => (Some("R5CX00TEST01".to_string()), Some("SM-S928B".to_string())),
            }
        });
        assert_eq!(queried.len(), 3);
        let ids: Vec<_> = devices.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, vec!["R5CX00TEST01", "RZ8N70ABCDE", "emulator-5554", "0123456789ABCDEF"]);
        let phone = &devices[0];
        assert_eq!(phone.model, "SM-S928B");
        assert_eq!(phone.endpoints.len(), 3);
        assert_eq!(phone.endpoints[0].transport, Transport::Usb);
        assert_eq!(phone.preferred_endpoint().unwrap().serial, "R5CX00TEST01");
    }

    #[test]
    fn wifi_only_phone_and_failed_query_fall_back_to_serial() {
        let out = "List of devices attached\n10.0.0.9:5555 device product:x model:Pixel_9 device:y transport_id:2\n";
        let devices = group_endpoints(parse_devices_l(out), |_| (None, None));
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].id, "10.0.0.9:5555");
        assert_eq!(devices[0].model, "Pixel_9");
        assert_eq!(devices[0].preferred_endpoint().unwrap().transport, Transport::Wifi);
    }

    fn ep(serial: &str, transport: Transport, state: EndpointState) -> Endpoint {
        Endpoint { serial: serial.into(), transport, state }
    }

    #[test]
    fn preferred_endpoint_is_ready_usb_then_wifi() {
        let mut d = Device {
            id: "X".into(),
            model: "M".into(),
            endpoints: vec![
                ep("1.2.3.4:5555", Transport::Wifi, EndpointState::Ready),
                ep("X", Transport::Usb, EndpointState::Other("offline".into())),
            ],
        };
        assert_eq!(d.preferred_endpoint().unwrap().serial, "1.2.3.4:5555");
        d.endpoints.push(ep("X", Transport::Usb, EndpointState::Ready));
        assert_eq!(d.preferred_endpoint().unwrap().serial, "X");
        let unauth = Device { id: "Y".into(), model: String::new(), endpoints: vec![ep("Y", Transport::Usb, EndpointState::Unauthorized)] };
        assert!(unauth.preferred_endpoint().is_none());
        assert!(matches!(unauth.not_ready_error(), crate::Error::DeviceUnauthorized { .. }));
    }

    #[test]
    fn endpoint_for_each_transport_preference() {
        let tls = "adb-R5CX00TEST01-gQ7xYz._adb-tls-connect._tcp";
        let mut d = Device {
            id: "R5CX00TEST01".into(),
            model: "SM-S928B".into(),
            endpoints: vec![
                ep("192.168.1.50:5555", Transport::Wifi, EndpointState::Ready),
                ep(tls, Transport::Wifi, EndpointState::Ready),
                ep("R5CX00TEST01", Transport::Usb, EndpointState::Ready),
            ],
        };
        assert!(d.endpoints[1].is_tls() && !d.endpoints[1].is_tcpip());
        assert!(d.endpoints[0].is_tcpip() && !d.endpoints[2].is_tcpip());
        // An address that answered as Wireless debugging counts as TLS (D-026).
        let by_address = ep("192.168.1.50:41235", Transport::Wifi, EndpointState::Ready);
        assert!(by_address.is_tcpip());
        note_address_kind("192.168.1.50:41235", true);
        assert!(by_address.is_tls() && !by_address.is_tcpip());
        note_address_kind("192.168.1.50:41235", false);
        assert!(by_address.is_tcpip());
        assert_eq!(d.endpoint_for(TransportPreference::Auto).unwrap().serial, "R5CX00TEST01");
        assert_eq!(d.endpoint_for(TransportPreference::Usb).unwrap().serial, "R5CX00TEST01");
        assert_eq!(d.endpoint_for(TransportPreference::Wifi).unwrap().serial, tls, "TLS before tcpip");
        d.endpoints[1].state = EndpointState::Other("offline".into());
        assert_eq!(d.endpoint_for(TransportPreference::Wifi).unwrap().serial, "192.168.1.50:5555");
        d.endpoints.remove(0);
        assert!(d.endpoint_for(TransportPreference::Wifi).is_none());
        assert!(matches!(d.select_endpoint(TransportPreference::Wifi), Err(crate::Error::TransportUnavailable { transport: Transport::Wifi, .. })));
        d.endpoints[1].state = EndpointState::Unauthorized;
        assert!(matches!(d.select_endpoint(TransportPreference::Usb), Err(crate::Error::DeviceUnauthorized { .. })));
        d.endpoints[1].state = EndpointState::Other("offline".into());
        assert!(matches!(d.select_endpoint(TransportPreference::Usb), Err(crate::Error::TransportUnavailable { transport: Transport::Usb, .. })));
        assert!(matches!(d.select_endpoint(TransportPreference::Auto), Err(crate::Error::DeviceNotFound { .. })));
    }

    #[test]
    fn find_by_id_or_serial() {
        let devices = vec![Device {
            id: "R5CX00TEST01".into(),
            model: "SM-S928B".into(),
            endpoints: vec![ep("R5CX00TEST01", Transport::Usb, EndpointState::Ready), ep("10.0.0.2:5555", Transport::Wifi, EndpointState::Ready)],
        }];
        assert!(find(&devices, "R5CX00TEST01").is_some());
        assert!(find(&devices, "10.0.0.2:5555").is_some());
        assert!(find(&devices, "nope").is_none());
    }
}
