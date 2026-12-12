import Foundation

/// A phone adb reports (the core's device watcher, D-022).
public struct PhoneDevice: Equatable, Sendable {
    public enum State: Equatable, Sendable {
        /// Ready over USB.
        case ready
        /// Ready over Wi-Fi only: Connect works, but it doesn't connect by itself (Phase 4b).
        case wireless
        case unauthorized, offline
        case other(String)
    }

    public var serial: String
    /// "SM-S928B"; nil until adb knows it (unauthorised phones).
    public var model: String?
    public var state: State

    public init(serial: String, model: String?, state: State) {
        self.serial = serial
        self.model = model
        self.state = state
    }
}

/// Plug-in → connected (D-022): connect when a phone *becomes* ready, so a phone left plugged in
/// after Disconnect isn't reconnected behind the user's back.
public struct AutoConnect {
    private var ready: Set<String> = []

    public init() {}

    public enum Summary: Equatable {
        case noPhone
        /// "Allow USB debugging?" is waiting on the phone.
        case unauthorized
        case offline
        case ready(name: String)
    }

    /// Feed every list the watcher reports. `connect`: a phone became ready.
    public mutating func update(_ devices: [PhoneDevice]) -> (connect: Bool, summary: Summary) {
        let nowReady = Set(devices.filter { $0.state == .ready }.map(\.serial))
        let connect = !nowReady.subtracting(ready).isEmpty
        ready = nowReady
        return (connect, Self.summary(devices))
    }

    public static func summary(_ devices: [PhoneDevice]) -> Summary {
        if let phone = devices.first(where: { $0.state == .ready }) ?? devices.first(where: { $0.state == .wireless }) {
            return .ready(name: phone.model ?? phone.serial)
        }
        if devices.contains(where: { $0.state == .unauthorized }) { return .unauthorized }
        if !devices.isEmpty { return .offline }
        return .noPhone
    }
}
