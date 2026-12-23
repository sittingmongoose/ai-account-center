import AppKit

@MainActor
final class MacAudience: NSObject {
    private static let returns = [
        NSWorkspace.screensDidSleepNotification: NSWorkspace.screensDidWakeNotification,
        NSWorkspace.sessionDidResignActiveNotification: NSWorkspace.sessionDidBecomeActiveNotification
    ]
    private var awaited = Set<Notification.Name>()
    private let changed: () -> Void
    var canWatch: Bool { awaited.isEmpty }

    init(changed: @escaping () -> Void) {
        self.changed = changed
        super.init()
        let center = NSWorkspace.shared.notificationCenter
        for (departure, arrival) in Self.returns {
            center.addObserver(self, selector: #selector(leave), name: departure, object: nil)
            center.addObserver(self, selector: #selector(comeBack), name: arrival, object: nil)
        }
    }

    @objc private func leave(_ notification: Notification) {
        awaited.insert(Self.returns[notification.name]!)
        changed()
    }

    @objc private func comeBack(_ notification: Notification) {
        awaited.remove(notification.name)
        changed()
    }
}
