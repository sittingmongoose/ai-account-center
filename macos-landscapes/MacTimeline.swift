import AppKit
import IOKit
import Darwin

struct MacRow: Sendable {
    let utc, now: Double
    let thermal: Int
    let lowPower: Bool
    let headroom, potential, reference: Double
    let event: String?

    var fields: [String: Any] {
        ["utc": utc, "now": now, "thermal": thermal, "lowPower": lowPower,
         "headroom": headroom, "potential": potential, "reference": reference, "event": event ?? NSNull()]
    }
}

@MainActor
final class MacTimeline {
    private let panel: MacPanel
    private let handle: FileHandle?
    private let queue = DispatchQueue(label: "aac.mac.timeline", qos: .utility)
    private var timer: Timer?
    private var observer: NSObjectProtocol?
    private let battery: io_service_t

    init(panel: MacPanel, file: URL) {
        self.panel = panel
        try? Data().write(to: file)
        handle = try? FileHandle(forWritingTo: file)
        battery = IOServiceGetMatchingService(kIOMainPortDefault, IOServiceMatching("AppleSmartBattery"))
    }

    deinit {
        if battery != 0 { IOObjectRelease(battery) }
    }

    static func describe(_ panel: MacPanel) -> [String: Any] {
        let screen = panel.screen
        var info: [String: Any] = [
            "points": [screen.frame.width, screen.frame.height], "backingScale": screen.backingScaleFactor,
            "backingPixels": [panel.backingPixels.width, panel.backingPixels.height],
            "nativePixels": [panel.nativePixels.width, panel.nativePixels.height],
            "millimeters": [panel.millimeters.width, panel.millimeters.height],
            "maximumFramesPerSecond": screen.maximumFramesPerSecond,
            "headroom": panel.headroom, "potential": panel.potential, "reference": panel.reference,
            "safeArea": [screen.safeAreaInsets.top, screen.safeAreaInsets.left, screen.safeAreaInsets.bottom, screen.safeAreaInsets.right],
            "model": sysctl("hw.model"), "cpu": sysctl("machdep.cpu.brand_string"),
            "os": ProcessInfo.processInfo.operatingSystemVersionString,
            "processors": ProcessInfo.processInfo.activeProcessorCount, "memory": ProcessInfo.processInfo.physicalMemory
        ]
        if let mode = CGDisplayCopyDisplayMode(panel.displayID) {
            info["mode"] = ["width": mode.width, "height": mode.height, "pixelWidth": mode.pixelWidth, "pixelHeight": mode.pixelHeight, "refresh": mode.refreshRate]
        }
        return info
    }

    private static func sysctl(_ name: String) -> String {
        var size = 0
        guard sysctlbyname(name, nil, &size, nil, 0) == 0, size > 0 else { return "" }
        var buffer = [CChar](repeating: 0, count: size)
        guard sysctlbyname(name, &buffer, &size, nil, 0) == 0 else { return "" }
        return String(decoding: buffer.prefix { $0 != 0 }.map { UInt8(bitPattern: $0) }, as: UTF8.self)
    }

    func start() {
        observer = NotificationCenter.default.addObserver(forName: ProcessInfo.thermalStateDidChangeNotification, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.sample(event: "thermalChange") }
        }
        let timer = Timer(timeInterval: 1, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.sample(event: nil) }
        }
        timer.tolerance = 0.02
        RunLoop.main.add(timer, forMode: .common)
        self.timer = timer
        sample(event: "start")
    }

    func stop() {
        timer?.invalidate()
        timer = nil
        if let observer { NotificationCenter.default.removeObserver(observer) }
        queue.sync { try? handle?.synchronize() }
    }

    private nonisolated func telemetry() -> [String: Any]? {
        guard battery != 0,
              let value = IORegistryEntryCreateCFProperty(battery, "PowerTelemetryData" as CFString, kCFAllocatorDefault, 0)?.takeRetainedValue() as? [String: Any] else { return nil }
        var fields = value
        for key in ["ExternalConnected", "IsCharging", "FullyCharged", "CurrentCapacity", "Temperature", "InstantAmperage", "Voltage"] {
            if let item = IORegistryEntryCreateCFProperty(battery, key as CFString, kCFAllocatorDefault, 0)?.takeRetainedValue() {
                fields["battery." + key] = item
            }
        }
        return fields
    }

    private nonisolated func usage() -> [String: Any] {
        var self_ = rusage()
        getrusage(RUSAGE_SELF, &self_)
        let cpu = Double(self_.ru_utime.tv_sec) + Double(self_.ru_utime.tv_usec) / 1e6 + Double(self_.ru_stime.tv_sec) + Double(self_.ru_stime.tv_usec) / 1e6
        var info = task_vm_info_data_t()
        var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<natural_t>.size)
        let result = withUnsafeMutablePointer(to: &info) {
            $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) { task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count) }
        }
        var fields: [String: Any] = ["processCPU": cpu]
        if result == KERN_SUCCESS { fields["footprint"] = info.phys_footprint }
        return fields
    }

    private func sample(event: String?) {
        let sampled = MacRow(utc: Date().timeIntervalSince1970, now: CACurrentMediaTime(),
                             thermal: ProcessInfo.processInfo.thermalState.rawValue,
                             lowPower: ProcessInfo.processInfo.isLowPowerModeEnabled,
                             headroom: panel.headroom, potential: panel.potential, reference: panel.reference,
                             event: event)
        queue.async { [weak self] in self?.write(sampled) }
    }

    private nonisolated func write(_ sampled: MacRow) {
        var row = sampled.fields
        if let power = telemetry() { row["power"] = power }
        row.merge(usage()) { _, new in new }
        guard JSONSerialization.isValidJSONObject(row),
              let data = try? JSONSerialization.data(withJSONObject: row, options: [.sortedKeys]) else { return }
        handle?.write(data)
        handle?.write(Data([10]))
    }
}
