import Foundation

/// Runs `body` on the main thread, in submission order, in all common run-loop modes.
///
/// Used instead of `DispatchQueue.main.async` for session events: the main queue is serial, so
/// while one of its blocks runs a nested run loop (an `NSAlert.runModal()`, or the modal loop
/// AppKit runs while a quit waits on `.terminateLater`), no other main-queue block runs, and
/// a quit waiting for the session's "ended" event would hang. Run-loop blocks don't have that
/// problem.
func onMainRunLoop(_ body: @escaping @MainActor () -> Void) {
    let main = CFRunLoopGetMain()
    CFRunLoopPerformBlock(main, CFRunLoopMode.commonModes.rawValue) {
        MainActor.assumeIsolated(body)
    }
    CFRunLoopWakeUp(main)
}

/// A main-run-loop timer in common modes (fires in modal loops too).
@discardableResult
func scheduleOnMain(after seconds: TimeInterval, repeats: Bool = false, _ body: @escaping @MainActor (Timer) -> Void) -> Timer {
    let timer = Timer(timeInterval: seconds, repeats: repeats) { timer in
        MainActor.assumeIsolated { body(timer) }
    }
    RunLoop.main.add(timer, forMode: .common)
    return timer
}
