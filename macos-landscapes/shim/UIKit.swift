import Foundation

public enum UIApplication {
    public static let didReceiveMemoryWarningNotification: Notification.Name = {
        MemoryPressure.source.activate()
        return MemoryPressure.name
    }()
}

enum MemoryPressure {
    static let name = Notification.Name("UIApplicationDidReceiveMemoryWarningNotification")
    static let source: any DispatchSourceMemoryPressure = {
        let source = DispatchSource.makeMemoryPressureSource(eventMask: [.warning, .critical], queue: .main)
        source.setEventHandler { NotificationCenter.default.post(name: name, object: nil) }
        return source
    }()
}
