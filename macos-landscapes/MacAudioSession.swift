import CoreAudio
import Foundation

let AVAudioSessionRouteChangeReasonKey = "AVAudioSessionRouteChangeReasonKey"

final class AVAudioSession: @unchecked Sendable {
    struct Category: RawRepresentable, Hashable, Sendable {
        let rawValue: String
        static let ambient = Category(rawValue: "AVAudioSessionCategoryAmbient")
        static let soloAmbient = Category(rawValue: "AVAudioSessionCategorySoloAmbient")
    }
    struct Mode: RawRepresentable, Hashable, Sendable {
        let rawValue: String
        static let `default` = Mode(rawValue: "AVAudioSessionModeDefault")
    }
    struct CategoryOptions: OptionSet, Sendable {
        let rawValue: UInt
    }
    struct SetActiveOptions: OptionSet, Sendable {
        let rawValue: UInt
        static let notifyOthersOnDeactivation = SetActiveOptions(rawValue: 1)
    }
    enum RouteChangeReason: UInt, Sendable {
        case unknown = 0, newDeviceAvailable = 1, oldDeviceUnavailable = 2, categoryChange = 3, override = 4
        case wakeFromSleep = 6, noSuitableRouteForCategory = 7, routeConfigurationChange = 8
    }
    struct DeactivationContext: Sendable {
        enum Source: Int, Sendable { case system = 0, app = 1 }
        let source: Source
    }
    struct Port: RawRepresentable, Hashable, Sendable {
        let rawValue: String
    }
    struct PortDescription: Sendable {
        let portType: Port
    }
    struct RouteDescription: Sendable {
        let outputs: [PortDescription]
    }

    static let didBecomeInactiveNotification = Notification.Name("AVAudioSessionDidBecomeInactiveNotification")
    static let routeChangeNotification = Notification.Name("AVAudioSessionRouteChangeNotification")
    static let mediaServicesWereLostNotification = Notification.Name("AVAudioSessionMediaServicesWereLostNotification")
    static let mediaServicesWereResetNotification = Notification.Name("AVAudioSessionMediaServicesWereResetNotification")
    static let deactivationContextKey = "AVAudioSessionDeactivationContextKey"

    private static let shared = AVAudioSession()
    static func sharedInstance() -> AVAudioSession { shared }

    private struct Requests {
        var category = Category.soloAmbient
        var mode = Mode.default
        var options = CategoryOptions()
        var sampleRate = 0.0
        var period = 0.0
    }
    private let lock = NSLock()
    private var requests = Requests()

    private func read<T>(_ value: (Requests) -> T) -> T {
        lock.lock()
        defer { lock.unlock() }
        return value(requests)
    }

    private func write(_ change: (inout Requests) -> Void) {
        lock.lock()
        change(&requests)
        lock.unlock()
    }

    var category: Category { read(\.category) }
    var mode: Mode { read(\.mode) }
    var categoryOptions: CategoryOptions { read(\.options) }
    var preferredSampleRate: Double { read(\.sampleRate) }
    var preferredIOBufferDuration: TimeInterval { read(\.period) }

    func setCategory(_ category: Category, mode: Mode, options: CategoryOptions) throws {
        write { $0.category = category; $0.mode = mode; $0.options = options }
    }

    func setPreferredSampleRate(_ rate: Double) throws {
        write { $0.sampleRate = rate }
    }

    func setPreferredIOBufferDuration(_ duration: TimeInterval) throws {
        write { $0.period = duration }
    }

    func setActive(_ active: Bool) throws {}

    func setActive(_ active: Bool, options: SetActiveOptions) throws {}

    var sampleRate: Double { Self.output(kAudioDevicePropertyNominalSampleRate, Float64(0)) }

    var ioBufferDuration: TimeInterval {
        Double(Self.output(kAudioDevicePropertyBufferFrameSize, UInt32(0))) / max(sampleRate, 1)
    }

    var outputLatency: TimeInterval {
        let latency = Self.output(kAudioDevicePropertyLatency, UInt32(0), scope: kAudioObjectPropertyScopeOutput)
        let safety = Self.output(kAudioDevicePropertySafetyOffset, UInt32(0), scope: kAudioObjectPropertyScopeOutput)
        return Double(latency + safety) / max(sampleRate, 1)
    }

    var currentRoute: RouteDescription {
        let transport = Self.output(kAudioDevicePropertyTransportType, UInt32(0))
        let kind: String
        switch transport {
        case kAudioDeviceTransportTypeBuiltIn:
            let headphones: UInt32 = 0x6864_706E
            kind = Self.output(kAudioDevicePropertyDataSource, UInt32(0), scope: kAudioObjectPropertyScopeOutput) == headphones ? "Headphones" : "Speaker"
        case kAudioDeviceTransportTypeUSB: kind = "USBAudio"
        case kAudioDeviceTransportTypeBluetooth, kAudioDeviceTransportTypeBluetoothLE: kind = "BluetoothA2DPOutput"
        case kAudioDeviceTransportTypeHDMI, kAudioDeviceTransportTypeDisplayPort: kind = "HDMI"
        case kAudioDeviceTransportTypeAirPlay: kind = "AirPlay"
        default: kind = "LineOut"
        }
        return RouteDescription(outputs: [PortDescription(portType: Port(rawValue: kind))])
    }

    private static func defaultOutput() -> AudioObjectID {
        var address = AudioObjectPropertyAddress(mSelector: kAudioHardwarePropertyDefaultOutputDevice,
                                                 mScope: kAudioObjectPropertyScopeGlobal, mElement: kAudioObjectPropertyElementMain)
        var device = AudioObjectID(kAudioObjectUnknown)
        var size = UInt32(MemoryLayout<AudioObjectID>.size)
        let status = AudioObjectGetPropertyData(AudioObjectID(kAudioObjectSystemObject), &address, 0, nil, &size, &device)
        return status == noErr ? device : AudioObjectID(kAudioObjectUnknown)
    }

    private static func output<T: BitwiseCopyable>(_ selector: AudioObjectPropertySelector, _ fallback: T,
                                  scope: AudioObjectPropertyScope = kAudioObjectPropertyScopeGlobal) -> T {
        var address = AudioObjectPropertyAddress(mSelector: selector, mScope: scope, mElement: kAudioObjectPropertyElementMain)
        var value = fallback
        var size = UInt32(MemoryLayout<T>.size)
        let status = AudioObjectGetPropertyData(defaultOutput(), &address, 0, nil, &size, &value)
        return status == noErr ? value : fallback
    }
}
