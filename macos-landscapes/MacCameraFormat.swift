import AVFoundation
import CoreGraphics
import CoreMedia
import CoreVideo

enum MacWebcam {
    private static let type = AVCaptureDevice.DeviceType.builtInWideAngleCamera

    static func accepts(_ candidate: AVCaptureDevice.DeviceType, connected: Bool, suspended: Bool, continuity: Bool) -> Bool {
        candidate == type && connected && !suspended && !continuity
    }

    static func device() -> AVCaptureDevice? {
        guard let camera = AVCaptureDevice.default(type, for: .video, position: .unspecified),
              accepts(camera.deviceType, connected: camera.isConnected, suspended: camera.isSuspended,
                      continuity: camera.isContinuityCamera) else { return nil }
        return camera
    }
}

struct MacCameraFormat {
    static let reference = CGSize(width: 1440, height: 1080)
    let index: Int
    let size: CGSize
    let duration: CMTime

    var rate: Double { 1 / duration.seconds }
    var coversReference: Bool {
        let aspectError = abs(size.width / size.height - Self.reference.width / Self.reference.height)
        return size.width >= Self.reference.width && size.height >= Self.reference.height &&
            aspectError <= 0.02 * Self.reference.width / Self.reference.height
    }

    init?(index: Int, size: CGSize, shortest: CMTime, longest: CMTime, maximumRate: Int) {
        guard shortest.isNumeric, longest.isNumeric, shortest.seconds > 0,
              shortest <= longest, maximumRate > 0, size.width > 0, size.height > 0 else { return nil }
        let limit = CMTime(value: 1, timescale: CMTimeScale(maximumRate))
        let chosen = max(shortest, limit)
        guard chosen <= longest else { return nil }
        self.index = index
        self.size = size
        duration = chosen
    }

    static func best(in choices: [Self]) -> Self? {
        let fullHD = CGSize(width: 1920, height: 1080)
        func rank(_ choice: Self) -> (Double, CGFloat, Int) {
            let dx = choice.size.width / fullHD.width - 1
            let dy = choice.size.height / fullHD.height - 1
            return (-choice.rate, dx * dx + dy * dy, choice.index)
        }
        return choices.min { rank($0) < rank($1) }
    }

    static func output(from available: [OSType]) -> OSType? {
        [kCVPixelFormatType_420YpCbCr8BiPlanarFullRange, kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
         kCVPixelFormatType_32BGRA].first(where: available.contains)
    }

    static func horizontalField(millidegrees: Float?) -> Float? {
        guard let value = millidegrees, value > 0, value < 180_000 else { return nil }
        return value / 1000
    }
}

struct MacFeedCadence {
    private var frames = 0
    private var feed = CaptureCadence()
    private var arrival = CaptureCadence()

    mutating func receive(_ timestamp: Double, arrivalTime: Double) {
        frames += 1
        feed.receive(timestamp)
        arrival.receive(arrivalTime)
    }

    mutating func take() -> [String: Double] {
        var result = ["feedFrames": Double(frames)]
        frames = 0
        for (prefix, times) in [("feed", feed.take()), ("arrival", arrival.take())] {
            for (metric, value) in times {
                let key = prefix + metric.prefix(1).uppercased() + metric.dropFirst()
                result[key] = value
            }
        }
        return result
    }
}

struct MacCaptureLoss {
    enum Reason: String, CaseIterable {
        case late = "avLate"
        case buffers = "avBuffers"
        case discontinuity = "avDiscontinuity"
        case other = "avOther"
        case unconfigured = "avMissingImage"
        case geometry = "avFormat"
        case clock = "avClock"
    }

    private var counts = [Reason: Int]()

    mutating func dropped(_ value: CFTypeRef?) {
        guard let value else { return rejected(.other) }
        if CFEqual(value, kCMSampleBufferDroppedFrameReason_FrameWasLate) {
            rejected(.late)
        } else if CFEqual(value, kCMSampleBufferDroppedFrameReason_OutOfBuffers) {
            rejected(.buffers)
        } else if CFEqual(value, kCMSampleBufferDroppedFrameReason_Discontinuity) {
            rejected(.discontinuity)
        } else {
            rejected(.other)
        }
    }

    mutating func rejected(_ reason: Reason) {
        counts[reason, default: 0] += 1
    }

    mutating func take() -> [String: Double] {
        defer { counts.removeAll(keepingCapacity: true) }
        return Dictionary(uniqueKeysWithValues: Reason.allCases.map { ($0.rawValue, Double(counts[$0] ?? 0)) })
    }
}
