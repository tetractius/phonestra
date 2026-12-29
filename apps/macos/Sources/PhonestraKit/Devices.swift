import Foundation

/// How a phone is (or would be) connected.
public enum PhoneTransport: String, Sendable, Hashable {
    case usb = "USB"
    case wifi = "Wi-Fi"
}

/// A phone adb reports (the core's device watcher, D-022), with its USB and Wi-Fi links.
public struct PhoneDevice: Equatable, Sendable {
    public enum Link: Equatable, Sendable {
        case ready, unauthorized, offline
        case other(String)
    }

    /// The phone as a whole, for messages.
    public enum State: Equatable, Sendable {
        /// Ready over USB.
        case ready
        /// Ready over Wi-Fi only (Wireless debugging, paired).
        case wireless
        case unauthorized, offline
        case other(String)
    }

    public var serial: String
    /// "SM-S928B"; nil until adb knows it (unauthorised phones).
    public var model: String?
    /// Nil: not seen over that transport.
    public var usb: Link?
    public var wifi: Link?

    public init(serial: String, model: String?, usb: Link? = nil, wifi: Link? = nil) {
        self.serial = serial
        self.model = model
        self.usb = usb
        self.wifi = wifi
    }

    public var state: State {
        if usb == .ready { return .ready }
        if wifi == .ready { return .wireless }
        if usb == .unauthorized || wifi == .unauthorized { return .unauthorized }
        if usb == .offline || wifi == .offline { return .offline }
        if case .other(let word)? = usb ?? wifi { return .other(word) }
        return .offline
    }

    public func isReady(over transport: PhoneTransport) -> Bool {
        (transport == .usb ? usb : wifi) == .ready
    }

    public var name: String { model ?? serial }
}

/// Plug-in → connected (D-022, D-023): connect when a phone *becomes* ready over USB or Wi-Fi,
/// so a phone left plugged in (or in reach) after Disconnect isn't reconnected behind the
/// user's back. Each transport counts on its own: plugging in a phone already reachable over
/// Wi-Fi counts, and so does Wi-Fi coming back after a drop.
public struct AutoConnect {
    private struct Key: Hashable {
        let serial: String
        let transport: PhoneTransport
    }

    private var ready: Set<Key> = []
    /// After the user disconnects, a phone reappearing over Wi-Fi (it slept, roamed, Wireless
    /// debugging restarted) doesn't reconnect by itself; plugging it in still does. Cleared when
    /// the user connects again.
    public var wifiPaused = false

    public init() {}

    public enum Summary: Equatable {
        case noPhone
        /// "Allow USB debugging?" is waiting on the phone.
        case unauthorized
        case offline
        case ready(name: String)
    }

    /// Feed every list the watcher reports. `connect`: a phone became ready over some transport.
    public mutating func update(_ devices: [PhoneDevice]) -> (connect: Bool, summary: Summary) {
        var now: Set<Key> = []
        for device in devices {
            for transport in [PhoneTransport.usb, .wifi] where device.isReady(over: transport) {
                now.insert(Key(serial: device.serial, transport: transport))
            }
        }
        let connect = now.subtracting(ready).contains { $0.transport == .usb || !wifiPaused }
        ready = now
        return (connect, Self.summary(devices))
    }

    public static func summary(_ devices: [PhoneDevice]) -> Summary {
        if let phone = devices.first(where: { $0.state == .ready }) ?? devices.first(where: { $0.state == .wireless }) {
            return .ready(name: phone.name)
        }
        if devices.contains(where: { $0.state == .unauthorized }) { return .unauthorized }
        if !devices.isEmpty { return .offline }
        return .noPhone
    }
}

/// What a session shows (D-027).
public enum ScreenMode: String, Sendable, CaseIterable {
    /// A DeX desktop at the chosen preset (Samsung phones). The default.
    case desktop
    /// The phone's own screen, as on the phone (any Android phone).
    case phone

    /// Menu titles: Device ▸ Show DeX Desktop / Show Phone Screen.
    public var menuTitle: String {
        switch self {
        case .desktop: return "Show DeX Desktop"
        case .phone: return "Show Phone Screen"
        }
    }
}

/// How the next session connects (Phase 4b, D-023).
public struct ConnectOptions: Equatable, Sendable {
    public enum Transport: Equatable, Sendable {
        /// USB if ready, else Wi-Fi.
        case auto
        case only(PhoneTransport)
    }

    public var transport: Transport
    /// Wi-Fi bit rate in Mbit/s (the core's Wi-Fi profile otherwise; USB keeps its own).
    public var wifiBitRateMbps: Int
    /// App window tasks of the previous session to bring back (reconnect, transport switch).
    public var restoreTasks: [Int32]
    /// The phone (`ro.serialno`) to connect to; nil: the first one ready (D-024 picks one).
    public var deviceId: String?
    /// Phase 4d: play the phone's sound on this Mac (the phone's speaker is silent meanwhile).
    public var sound: Bool
    /// D-027: the DeX desktop or the phone's own screen.
    public var screen: ScreenMode

    public init(transport: Transport = .auto, wifiBitRateMbps: Int = 8, restoreTasks: [Int32] = [], deviceId: String? = nil, sound: Bool = false,
                screen: ScreenMode = .desktop) {
        self.transport = transport
        self.wifiBitRateMbps = wifiBitRateMbps
        self.restoreTasks = restoreTasks
        self.deviceId = deviceId
        self.sound = sound
        self.screen = screen
    }
}

/// A phone on this network with Wireless debugging on (D-024 scanner, the core's
/// `scanWifiPhones`). Open `_adb._tcp` ports never appear here.
public struct WifiPhone: Equatable, Sendable {
    /// `ro.serialno`.
    public var deviceId: String
    /// Its Wireless debugging service, `ip:port`; empty for a connected phone whose announcement
    /// this scan missed.
    public var hostPort: String
    public var paired: Bool
    /// adb has a ready Wi-Fi endpoint for it.
    public var connected: Bool
    /// adb's `model:` field (`SM_S928B`), when adb lists the phone.
    public var model: String?
    /// Its "Pair device with pairing code" dialog is open: the pairing service's `ip:port`.
    public var pairingHostPort: String?
    /// adb heard its announcement this time. A paired phone neither announced nor connected may
    /// be on a network that drops announcements (D-026): it is found by address instead.
    public var announced: Bool
    /// Where Phonestra last reached it (`ip:port`, or just `ip`).
    public var lastAddress: String?

    public init(deviceId: String, hostPort: String, paired: Bool, connected: Bool, model: String? = nil, pairingHostPort: String? = nil,
                announced: Bool = true, lastAddress: String? = nil) {
        self.deviceId = deviceId
        self.hostPort = hostPort
        self.paired = paired
        self.connected = connected
        self.model = model
        self.pairingHostPort = pairingHostPort
        self.announced = announced
        self.lastAddress = lastAddress
    }

    /// "SM-S928B" (adb writes `SM_S928B`), or "Android phone" for one never connected.
    public var displayName: String {
        model.map { $0.replacingOccurrences(of: "_", with: "-") } ?? "Android phone"
    }

    /// "R5CX00TEST01 · 192.168.1.50" (its last address when it isn't announced; "R5CX00TEST01"
    /// without any).
    public var detail: String {
        let address = hostPort.isEmpty ? (lastAddress ?? "") : hostPort
        let host = address.lastIndex(of: ":").map { String(address[..<$0]) } ?? address
        return host.isEmpty ? deviceId : "\(deviceId) · \(host)"
    }

    public enum Action: Equatable, Sendable {
        /// This phone is the session's, over Wi-Fi.
        case inUse
        /// Paired: one click connects (switching from USB or another phone).
        case connect
        /// Not paired with this Mac: pair first (code or QR, on the phone).
        case pair
        /// Paired, but not announced and not connected (D-026): connect by address.
        case find
    }

    /// What the row offers, given the running session (its phone and transport).
    public func action(sessionDeviceId: String?, sessionTransport: PhoneTransport?) -> Action {
        if sessionDeviceId == deviceId, sessionTransport == .wifi { return .inUse }
        if !paired { return .pair }
        return connected || announced ? .connect : .find
    }

    public var status: String {
        if pairingHostPort != nil, !paired { return "Showing a pairing code" }
        if connected { return "Connected over Wi-Fi" }
        if paired, !announced { return "Not announced on this Wi-Fi" }
        return paired ? "Paired with this Mac" : "Not paired with this Mac"
    }
}

/// The Phones on Wi-Fi window's list: each scan's phones, plus phones a scan missed that were
/// seen in the last `grace` seconds. A phone with its screen off (as during a session) answers
/// mDNS irregularly, so single scans drop it every few seconds. A missing address keeps the
/// last one seen.
public struct WifiPhoneList: Sendable {
    public static let grace: TimeInterval = 10
    private var seen: [String: (phone: WifiPhone, at: Date)] = [:]

    public init() {}

    /// Paired first, then by id (as the core sorts a scan).
    public mutating func update(_ found: [WifiPhone], now: Date = Date()) -> [WifiPhone] {
        for var phone in found {
            if phone.hostPort.isEmpty, let last = seen[phone.deviceId]?.phone.hostPort {
                phone.hostPort = last
            }
            seen[phone.deviceId] = (phone, now)
        }
        seen = seen.filter { now.timeIntervalSince($0.value.at) <= Self.grace }
        return seen.values.map(\.phone).sorted { ($0.paired ? 0 : 1, $0.deviceId) < ($1.paired ? 0 : 1, $1.deviceId) }
    }
}
