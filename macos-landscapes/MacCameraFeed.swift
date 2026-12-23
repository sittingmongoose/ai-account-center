#if !MAC_TAKE_LAB
import AVFoundation
import CoreVideo
import QuartzCore
import Synchronization

actor MacCameraFeed: NSObject, AVCaptureVideoDataOutputSampleBufferDelegate {
    private struct Selection {
        let device: AVCaptureDevice
        let format: AVCaptureDevice.Format
        let duration: CMTime
        let fieldOfView: Float
    }

    private struct Tally {
        var losses = MacCaptureLoss()
        var cadence = MacFeedCadence()
    }

    private let processor = MacFrameProcessor()
    nonisolated var unownedExecutor: UnownedSerialExecutor { processor.unownedExecutor }
    private let session = AVCaptureSession()
    private let measuresCadence: Bool
    private nonisolated let tally = Mutex(Tally())
    private var receiver: (@Sendable (MacCameraFrame) -> Void)?
    private var selection: Selection?

    init(measuresCadence: Bool) {
        self.measuresCadence = measuresCadence
        super.init()
    }

    private static func formats(_ camera: AVCaptureDevice, maximumRate: Int) -> [MacCameraFormat] {
        camera.formats.enumerated().flatMap { index, format in
            let d = CMVideoFormatDescriptionGetDimensions(format.formatDescription)
            let size = CGSize(width: Int(d.width), height: Int(d.height))
            return format.videoSupportedFrameRateRanges.compactMap {
                MacCameraFormat(index: index, size: size, shortest: $0.minFrameDuration,
                                longest: $0.maxFrameDuration, maximumRate: maximumRate)
            }
        }
    }

    nonisolated func configure(maximumRate: Int) throws -> [String: any Sendable] {
        try processor.queue.sync {
            try assumeIsolated { try $0.select(maximumRate: maximumRate) }
        }
    }

    private func select(maximumRate: Int) throws -> [String: any Sendable] {
        guard let camera = MacWebcam.device() else { throw LandscapeFailure.unavailable }
        let candidates = Self.formats(camera, maximumRate: maximumRate)
        guard let choice = MacCameraFormat.best(in: candidates) else { throw LandscapeFailure.unavailable }
        let chosen = camera.formats[choice.index]
        let input = try AVCaptureDeviceInput(device: camera)
        let output = AVCaptureVideoDataOutput()
        output.alwaysDiscardsLateVideoFrames = true
        output.setSampleBufferDelegate(self, queue: processor.queue)
        session.beginConfiguration()
        defer { session.commitConfiguration() }
        guard session.canAddInput(input) else { throw LandscapeFailure.unavailable }
        session.addInput(input)
        guard session.canAddOutput(output) else {
            session.removeInput(input)
            throw LandscapeFailure.unavailable
        }
        session.addOutput(output)
        guard let pixelFormat = MacCameraFormat.output(from: output.availableVideoPixelFormatTypes) else {
            session.removeOutput(output)
            session.removeInput(input)
            throw LandscapeFailure.unavailable
        }
        output.videoSettings = [kCVPixelBufferPixelFormatTypeKey as String: pixelFormat]
        if let link = output.connection(with: .video), link.isVideoMirroringSupported {
            link.automaticallyAdjustsVideoMirroring = false
            link.isVideoMirrored = false
        }
        let listed = candidates.map { format in
            "\(Int(format.size.width))x\(Int(format.size.height))@\(String(format: "%.2f", format.rate))"
        }
        let d = choice.size
        let reference = MacCameraFormat.reference
        let field = CMFormatDescriptionGetExtension(chosen.formatDescription,
            extensionKey: kCMFormatDescriptionExtension_HorizontalFieldOfView) as? NSNumber
        let advertised = MacCameraFormat.horizontalField(millidegrees: field?.floatValue)
        let fieldOfView = advertised ?? MacFace.assumedFieldOfView
        selection = Selection(device: camera, format: chosen, duration: choice.duration, fieldOfView: fieldOfView)
        return ["camera": camera.localizedName, "width": Int(d.width), "height": Int(d.height), "rate": choice.rate,
                "formats": Array(Set(listed)).sorted(), "duoSensor": [Int(reference.width), Int(reference.height)],
                "coversDuoSensor": choice.coversReference, "assumedFieldOfView": Double(MacFace.assumedFieldOfView),
                "fieldOfView": Double(fieldOfView), "calibratedField": advertised != nil,
                "interPupilMeters": Double(MacFace.interPupilMeters)]
    }

    private func startCapture() throws {
        guard let selection else { throw LandscapeFailure.unavailable }
        let device = selection.device, format = selection.format, duration = selection.duration
        try device.lockForConfiguration()
        defer { device.unlockForConfiguration() }
        session.beginConfiguration()
        device.activeFormat = format
        device.activeVideoMinFrameDuration = duration
        device.activeVideoMaxFrameDuration = duration
        session.commitConfiguration()
        session.startRunning()
        guard session.isRunning, device.activeFormat == format, device.activeVideoMinFrameDuration == duration,
              device.activeVideoMaxFrameDuration == duration else { throw LandscapeFailure.unavailable }
    }

    nonisolated func start(_ receiver: @escaping @Sendable (MacCameraFrame) -> Void,
                           failed: @escaping @Sendable () -> Void) {
        processor.queue.async { [self] in
            assumeIsolated { $0.begin(receiver, failed: failed) }
        }
    }

    private func begin(_ receiver: @escaping @Sendable (MacCameraFrame) -> Void, failed: () -> Void) {
        tally.withLock { $0 = Tally() }
        self.receiver = receiver
        do {
            try startCapture()
        } catch {
            session.stopRunning()
            failed()
        }
    }

    nonisolated func stop() {
        processor.queue.async { [self] in
            assumeIsolated { $0.end() }
        }
    }

    private func end() {
        receiver = nil
        session.stopRunning()
        processor.reset()
    }

    nonisolated func takeMetrics() -> [String: Double] {
        tally.withLock { tally in
            var metrics = tally.losses.take()
            if measuresCadence {
                for (name, value) in tally.cadence.take() { metrics[name] = value }
            }
            return metrics
        }
    }

    private func reject(_ reason: MacCaptureLoss.Reason) {
        tally.withLock { $0.losses.rejected(reason) }
    }

    nonisolated func captureOutput(_ output: AVCaptureOutput, didDrop sampleBuffer: CMSampleBuffer, from connection: AVCaptureConnection) {
        let reason = CMGetAttachment(sampleBuffer, key: kCMSampleBufferAttachmentKey_DroppedFrameReason, attachmentModeOut: nil)
        guard assumeIsolated({ $0.receiver != nil }) else { return }
        tally.withLock { $0.losses.dropped(reason) }
    }

    nonisolated func captureOutput(_ output: AVCaptureOutput, didOutput sampleBuffer: CMSampleBuffer, from connection: AVCaptureConnection) {
        let pts = CMSampleBufferGetPresentationTimeStamp(sampleBuffer)
        let picture = CVReadOnlyPixelBuffer(of: sampleBuffer)
        assumeIsolated { $0.capture(picture, at: pts) }
    }

    private func capture(_ picture: CVReadOnlyPixelBuffer?, at pts: CMTime) {
        guard let receiver else { return }
        if measuresCadence {
            tally.withLock { $0.cadence.receive(CMTimeGetSeconds(pts), arrivalTime: CACurrentMediaTime()) }
        }
        guard let selection, let picture else { return reject(.unconfigured) }
        let size = CMVideoFormatDescriptionGetDimensions(selection.format.formatDescription)
        guard picture.size.width == Int(size.width), picture.size.height == Int(size.height) else { return reject(.geometry) }
        let clock = session.synchronizationClock ?? CMClockGetHostTimeClock()
        let host = CMSyncConvertTime(pts, from: clock, to: CMClockGetHostTimeClock())
        let timestamp = CMTimeGetSeconds(host)
        guard timestamp.isFinite else { return reject(.clock) }
        processor.submit(picture, at: timestamp, fieldOfView: selection.fieldOfView, receive: receiver)
    }
}
#endif
