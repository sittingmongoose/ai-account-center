import AppKit

extension Checks {
    @MainActor
    static func audience() {
        let display = (NSWorkspace.screensDidSleepNotification, NSWorkspace.screensDidWakeNotification)
        let session = (NSWorkspace.sessionDidResignActiveNotification, NSWorkspace.sessionDidBecomeActiveNotification)
        for (events, expected, rule) in [
            ([display.0, display.1], [false, true], "a sleeping display"),
            ([session.0, session.1], [false, true], "another user's session"),
            ([display.0, display.0, display.1], [false, false, true], "a display told twice to sleep"),
            ([session.0, display.0, display.1, session.1], [false, false, false, true], "a display that wakes for another user"),
            ([display.1, session.1], [true, true], "a return without a departure")
        ] {
            var told = [Bool]()
            var audience: MacAudience!
            audience = MacAudience { told.append(audience.canWatch) }
            precondition(audience.canWatch, "nobody watches at the start")
            for event in events { NSWorkspace.shared.notificationCenter.post(name: event, object: NSWorkspace.shared) }
            precondition(told == expected, "\(rule): \(told)")
        }
        print("PASS Mac audience: display sleep and other users")
    }
}
