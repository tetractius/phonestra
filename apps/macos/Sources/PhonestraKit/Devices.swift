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
    /// Root tasks of the previous session's display to bring back (reconnect, transport switch).
    public var restoreTasks: [Int32]

    public init(transport: Transport = .auto, wifiBitRateMbps: Int = 8, restoreTasks: [Int32] = []) {
        self.transport = transport
        self.wifiBitRateMbps = wifiBitRateMbps
        self.restoreTasks = restoreTasks
    }
}
