@_exported import CoreMedia
@_exported import CoreVideo
@_exported import Foundation

public struct AVMediaType: Sendable {
    public static let video = AVMediaType()
}

public class AVFrameRateRange: NSObject {
    public let minFrameDuration = CMTime(value: 1, timescale: 30)
    public let maxFrameDuration = CMTime(value: 1, timescale: 15)
}

public class AVCaptureDevice: NSObject {
    public enum DeviceType: Sendable { case builtInWideAngleCamera }
    public enum Position: Sendable { case unspecified }
    public class Format: NSObject {
        public let formatDescription: CMFormatDescription
        public let videoSupportedFrameRateRanges = [AVFrameRateRange()]

        init(width: Int32, height: Int32) {
            var description: CMFormatDescription?
            CMVideoFormatDescriptionCreate(allocator: nil, codecType: kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
                                           width: width, height: height, extensions: nil, formatDescriptionOut: &description)
            formatDescription = description!
        }
    }

    public let deviceType = DeviceType.builtInWideAngleCamera
    public let isConnected = true
    public let isSuspended = false
    public let isContinuityCamera = false
    public let localizedName = "Stand-in"
    public let formats = [Format(width: 640, height: 480), Format(width: 1920, height: 1080)]
    public var activeFormat: Format?
    public var activeVideoMinFrameDuration = CMTime.invalid
    public var activeVideoMaxFrameDuration = CMTime.invalid

    public static func `default`(_ type: DeviceType, for media: AVMediaType, position: Position) -> AVCaptureDevice? {
        AVCaptureDevice()
    }

    public func lockForConfiguration() throws {}
    public func unlockForConfiguration() {}
}

public class AVCaptureInput: NSObject {}

public class AVCaptureDeviceInput: AVCaptureInput {
    public init(device: AVCaptureDevice) throws {}
}

public class AVCaptureConnection: NSObject {
    public let isVideoMirroringSupported = true
    public var automaticallyAdjustsVideoMirroring = true
    public var isVideoMirrored = true
}

@objc public protocol AVCaptureVideoDataOutputSampleBufferDelegate: NSObjectProtocol {
    @objc optional func captureOutput(_ output: AVCaptureOutput, didOutput sampleBuffer: CMSampleBuffer, from connection: AVCaptureConnection)
    @objc optional func captureOutput(_ output: AVCaptureOutput, didDrop sampleBuffer: CMSampleBuffer, from connection: AVCaptureConnection)
}

public class AVCaptureOutput: NSObject {}

public class AVCaptureVideoDataOutput: AVCaptureOutput {
    public var alwaysDiscardsLateVideoFrames = false
    public let availableVideoPixelFormatTypes = [kCVPixelFormatType_420YpCbCr8BiPlanarFullRange]
    public var videoSettings: [String: Any] = [:]
    weak var delegate: (any AVCaptureVideoDataOutputSampleBufferDelegate)?
    var queue: DispatchQueue?
    let link = AVCaptureConnection()

    public func setSampleBufferDelegate(_ delegate: (any AVCaptureVideoDataOutputSampleBufferDelegate)?, queue: DispatchQueue?) {
        self.delegate = delegate
        self.queue = queue
    }

    public func connection(with media: AVMediaType) -> AVCaptureConnection? { link }
}

public enum StandInCamera {
    public typealias Picture = CMReadySampleBuffer<CMSampleBuffer.DynamicContent>

    private static let lock = NSLock()
    private static var connected: AVCaptureVideoDataOutput?
    private static var broken = false

    public static var starts: Bool {
        get { lock.withLock { !broken } }
        set { lock.withLock { broken = !newValue } }
    }

    static func connect(_ output: AVCaptureOutput) {
        lock.withLock { connected = output as? AVCaptureVideoDataOutput }
    }

    public static func deliver(_ picture: Picture) {
        let output = lock.withLock { connected! }
        output.queue!.async {
            picture.withUnsafeSampleBuffer { output.delegate?.captureOutput?(output, didOutput: $0, from: output.link) }
        }
    }

    public static func drop(_ picture: Picture) {
        let output = lock.withLock { connected! }
        output.queue!.async {
            picture.withUnsafeSampleBuffer {
                CMSetAttachment($0, key: kCMSampleBufferAttachmentKey_DroppedFrameReason,
                                value: kCMSampleBufferDroppedFrameReason_FrameWasLate, attachmentMode: kCMAttachmentMode_ShouldPropagate)
                output.delegate?.captureOutput?(output, didDrop: $0, from: output.link)
            }
        }
    }
}

public class AVCaptureSession: NSObject {
    public private(set) var isRunning = false
    public let synchronizationClock: CMClock? = CMClockGetHostTimeClock()

    public func beginConfiguration() {}
    public func commitConfiguration() {}
    public func canAddInput(_ input: AVCaptureInput) -> Bool { true }
    public func addInput(_ input: AVCaptureInput) {}
    public func removeInput(_ input: AVCaptureInput) {}
    public func canAddOutput(_ output: AVCaptureOutput) -> Bool { true }
    public func addOutput(_ output: AVCaptureOutput) { StandInCamera.connect(output) }
    public func removeOutput(_ output: AVCaptureOutput) {}
    public func startRunning() { isRunning = StandInCamera.starts }
    public func stopRunning() { isRunning = false }
}
