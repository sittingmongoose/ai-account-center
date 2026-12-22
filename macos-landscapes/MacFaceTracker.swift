import AppKit
import AVFoundation
import CoreImage
import Vision
import simd

#if !MAC_TAKE_LAB
final class MacCameraFeed: NSObject, AVCaptureVideoDataOutputSampleBufferDelegate, @unchecked Sendable {
    let session = AVCaptureSession()
    private let processor = MacFrameProcessor()
    private var queue: DispatchQueue { processor.queue }
    private let lock = NSLock()
    private var losses = MacCaptureLoss()
    private var cadence = MacFeedCadence()
    private let measuresCadence: Bool
    private var receiver: (@Sendable (MacCameraFrame) -> Void)?
    private(set) var formatInfo: [String: Any] = [:]
    private var device: AVCaptureDevice?
    private var format: AVCaptureDevice.Format?
    private var duration = CMTime.invalid
    private var fieldOfView = MacFace.assumedFieldOfView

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

    func configure(maximumRate: Int) throws {
        guard let camera = MacWebcam.device() else { throw LandscapeFailure.unavailable }
        let candidates = Self.formats(camera, maximumRate: maximumRate)
        guard let choice = MacCameraFormat.best(in: candidates) else { throw LandscapeFailure.unavailable }
        let chosen = camera.formats[choice.index]
        let input = try AVCaptureDeviceInput(device: camera)
        let output = AVCaptureVideoDataOutput()
        output.alwaysDiscardsLateVideoFrames = true
        output.setSampleBufferDelegate(self, queue: queue)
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
        fieldOfView = advertised ?? MacFace.assumedFieldOfView
        device = camera
        format = chosen
        duration = choice.duration
        formatInfo = ["camera": camera.localizedName, "width": Int(d.width), "height": Int(d.height), "rate": choice.rate,
                      "formats": Array(Set(listed)).sorted(), "duoSensor": [Int(reference.width), Int(reference.height)],
                      "coversDuoSensor": choice.coversReference, "assumedFieldOfView": Double(MacFace.assumedFieldOfView),
                      "fieldOfView": Double(fieldOfView), "calibratedField": advertised != nil,
                      "interPupilMeters": Double(MacFace.interPupilMeters)]
    }

    private func startCapture() throws {
        guard let device, let format else { throw LandscapeFailure.unavailable }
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

    func start(_ receiver: @escaping @Sendable (MacCameraFrame) -> Void,
               failed: @escaping @Sendable () -> Void) {
        lock.lock()
        losses = MacCaptureLoss()
        cadence = MacFeedCadence()
        self.receiver = receiver
        lock.unlock()
        queue.async { [self] in
            do {
                try startCapture()
            } catch {
                session.stopRunning()
                failed()
            }
        }
    }

    func stop() {
        lock.lock()
        receiver = nil
        lock.unlock()
        queue.async { [self] in
            session.stopRunning()
            processor.reset()
        }
    }

    func takeMetrics() -> [String: Double] {
        lock.lock()
        defer { lock.unlock() }
        var metrics = losses.take()
        if measuresCadence {
            for (name, value) in cadence.take() { metrics[name] = value }
        }
        return metrics
    }

    private func reject(_ reason: MacCaptureLoss.Reason) {
        lock.lock()
        defer { lock.unlock() }
        if receiver != nil { losses.rejected(reason) }
    }

    func captureOutput(_ output: AVCaptureOutput, didDrop sampleBuffer: CMSampleBuffer, from connection: AVCaptureConnection) {
        let reason = CMGetAttachment(sampleBuffer, key: kCMSampleBufferAttachmentKey_DroppedFrameReason, attachmentModeOut: nil)
        lock.lock()
        defer { lock.unlock() }
        if receiver != nil { losses.dropped(reason) }
    }

    func captureOutput(_ output: AVCaptureOutput, didOutput sampleBuffer: CMSampleBuffer, from connection: AVCaptureConnection) {
        let pts = CMSampleBufferGetPresentationTimeStamp(sampleBuffer)
        lock.lock()
        let receiver = self.receiver
        if measuresCadence, receiver != nil {
            cadence.receive(CMTimeGetSeconds(pts), arrivalTime: CACurrentMediaTime())
        }
        lock.unlock()
        guard let receiver else { return }
        guard let format, let buffer = CMSampleBufferGetImageBuffer(sampleBuffer) else { return reject(.unconfigured) }
        let size = CMVideoFormatDescriptionGetDimensions(format.formatDescription)
        guard CVPixelBufferGetWidth(buffer) == size.width, CVPixelBufferGetHeight(buffer) == size.height else { return reject(.geometry) }
        let clock = session.synchronizationClock ?? CMClockGetHostTimeClock()
        let host = CMSyncConvertTime(pts, from: clock, to: CMClockGetHostTimeClock())
        let timestamp = CMTimeGetSeconds(host)
        guard timestamp.isFinite else { return reject(.clock) }
        processor.submit(buffer, at: timestamp, fieldOfView: fieldOfView, receive: receiver)
    }
}
#endif

@MainActor
final class MacFaceTracker {
    #if MAC_TAKE_LAB
    private let feed = MacTakeSource()
    var takeFinished: (@MainActor @Sendable (MacTakeReport) -> Void)?

    func drainHands() async {
        await handTask?.value
    }
    #else
    private let feed: MacCameraFeed
    #endif
    private weak var view: NSView?
    private let collectDiagnostics: Bool
    private let exerciseVision = ProcessInfo.processInfo.environment["LANDSCAPE_VISION"] == "1"
    var frameAge = [Double]()
    var readout = [Double]()
    var diagnostics = [String: Int]()
    var mount = CameraMount()
    var handSample: ((Double, String) -> Void)?
    private var pose = EyePose()
    private var viewer: MacFace?
    private var webcamPose = MacWebcamPose()
    private var rawDepth = MacDepthSamples()
    private var filteredDepth = MacDepthSamples()
    private var deliver: ((SIMD3<Float>?, TimeInterval) -> Void)?
    private var failure: ((String) -> Void)?
    private var handEvent: ((HandEvent, Double, TimeInterval) -> Void)?
    private var handAlignment = FrontImage.Alignment()
    private var hands = HandTracking()
    private var vision: HandVision?
    private var handRouteKey = ""
    private var aspectRatio: Int?
    private var aspectOrientation: UInt32 = 0
    private var aspectKey = ""
    private var handTask: Task<Void, Never>?
    private var kept: (timestamp: TimeInterval, captured: CIImage, image: FrontImage)?
    private var lastFacePose: TimeInterval?
    private var orientationMark: UInt32?
    private var centeredAfter: TimeInterval = 0
    private var lastFrame: TimeInterval = 0
    private var watchdog: (any DispatchSourceTimer)?
    private var configured = false
    private var faceTimes = [Double]()
    private var motionTimes = [Double]()
    private var trackedCounts = [Int]()
    private var residuals = [Float]()
    private var faceCounts = [Int: Int]()
    private var frameSize = [Int]()

    init(collectDiagnostics: Bool = false) {
        self.collectDiagnostics = collectDiagnostics
        #if !MAC_TAKE_LAB
        feed = MacCameraFeed(measuresCadence: collectDiagnostics)
        #endif
    }

    func start(in view: NSView, gestures: Bool, deliver: @escaping (SIMD3<Float>?, TimeInterval) -> Void,
               handEvent: @escaping (HandEvent, Double, TimeInterval) -> Void,
               failed: @escaping (String) -> Void) {
        self.view = view
        recenter(gestures: gestures, registerHeight: true)
        self.deliver = deliver
        self.handEvent = handEvent
        failure = failed
        #if MAC_TAKE_LAB
        guard let takeFinished else { failed("Missing take receiver"); return }
        feed.start(receive: { [weak self] frame in self?.receive(frame) }, finished: takeFinished,
                   failed: { [weak self] reason in self?.failure?(reason) })
        #else
        if !configured {
            do { try feed.configure(maximumRate: FaceCaptureRate.configured.rawValue) } catch {
                failed("The built-in camera couldn’t open. Enable Follow to try again.")
                return
            }
            configured = true
            DemoController.instance?.log(["macCamera": feed.formatInfo])
        }
        if collectDiagnostics { diagnostics["sensor"] = Int((feed.formatInfo["rate"] as? Double ?? 0).rounded()) }
        feed.start({ [weak self] frame in
            Task { @MainActor in self?.receive(frame) }
        }, failed: { [weak self] in
            Task { @MainActor in self?.failure?("The camera couldn’t start in the selected format. Enable Follow to try again.") }
        })
        #endif
        let timer = DispatchSource.makeTimerSource(queue: .main)
        timer.setEventHandler { [weak self] in
            MainActor.assumeIsolated {
                guard let self, self.watchdog != nil, CACurrentMediaTime() - max(self.lastFrame, self.centeredAfter) >= 5 else { return }
                self.failure?("Camera interrupted. Enable Follow to try again.")
            }
        }
        timer.schedule(deadline: .now() + 5)
        timer.activate()
        watchdog = timer
    }

    func stop() {
        watchdog?.cancel()
        watchdog = nil
        deliver = nil
        handEvent = nil
        lastFacePose = nil
        configureHands(false)
        failure = nil
        feed.stop()
    }

    func configureHands(_ enabled: Bool) {
        hands.configure(enabled)
        kept = nil
        if !enabled {
            vision = nil
            handRouteKey = ""
        }
        handTask?.cancel()
    }

    func recenter(gestures: Bool, registerHeight: Bool = false) {
        lastFacePose = nil
        viewer = nil
        webcamPose = MacWebcamPose()
        rawDepth = MacDepthSamples()
        filteredDepth = MacDepthSamples()
        configureHands(gestures)
        pose = EyePose(registerHeight: registerHeight, upperLeftCamera: mount.folded && mount.upper)
        handAlignment = FrontImage.Alignment()
        centeredAfter = CACurrentMediaTime()
    }

    func captureTiming(_ timing: [String: Double]) -> [String: Double] {
        #if MAC_TAKE_LAB
        return timing
        #else
        var result = timing
        for (name, value) in feed.takeMetrics() { result[name] = value }
        result["requestedHz"] = Double(FaceCaptureRate.configured.rawValue)
        result["selectedHz"] = feed.formatInfo["rate"] as? Double
        return result
        #endif
    }

    func faceSummary() -> [String: Any]? {
        guard !motionTimes.isEmpty else { return nil }
        faceTimes.sort()
        var summary: [String: Any] = ["requests": faceTimes.count, "found": faceCounts.filter { $0.key > 0 }.values.reduce(0, +), "frame": frameSize]
        if !faceTimes.isEmpty {
            summary["msMedian"] = faceTimes[faceTimes.count / 2]
            summary["ms95"] = faceTimes[faceTimes.count * 95 / 100]
        }
        motionTimes.sort()
        summary["trackedFrames"] = trackedCounts.count
        summary["cameraFrames"] = motionTimes.count
        summary["processingMedian"] = motionTimes[motionTimes.count / 2]
        summary["processing95"] = motionTimes[motionTimes.count * 95 / 100]
        if !trackedCounts.isEmpty {
            trackedCounts.sort()
            residuals.sort()
            summary["featureMedian"] = trackedCounts[trackedCounts.count / 2]
            summary["residual95"] = residuals[residuals.count * 95 / 100]
        }
        motionTimes.removeAll(keepingCapacity: true)
        residuals.removeAll(keepingCapacity: true)
        trackedCounts.removeAll(keepingCapacity: true)
        if let raw = rawDepth.take() {
            summary["rawDepthStep95"] = raw.p95
            summary["rawDepthIntervals"] = raw.count
            summary["rawDepthMedianMs"] = raw.interval
        }
        if let filtered = filteredDepth.take() {
            summary["depthStep95"] = filtered.p95
            summary["depthStepMax"] = filtered.peak
            summary["depthIntervals"] = filtered.count
            summary["depthMedianMs"] = filtered.interval
        }
        faceTimes.removeAll(keepingCapacity: true)
        faceCounts.removeAll(keepingCapacity: true)
        return summary
    }

    private func receive(_ frame: MacCameraFrame) {
        guard let deliver, frame.timestamp.isFinite, frame.timestamp > centeredAfter, frame.timestamp > lastFrame else { return }
        lastFrame = frame.timestamp
        watchdog?.schedule(deadline: .now() + 5)
        motionTimes.append(frame.trackingMs)
        if let detection = frame.detection {
            faceTimes.append(detection.ms)
            faceCounts[detection.faces, default: 0] += 1
            if collectDiagnostics, detection.timestamp > centeredAfter {
                let raw = MacFace.viewer(in: detection.candidates, following: viewer)
                rawDepth.record(raw?.center.z, at: detection.timestamp)
            }
        }
        if let flow = frame.flow {
            trackedCounts.append(flow.inliers)
            residuals.append(flow.residual)
        }
        frameSize = [CVPixelBufferGetWidth(frame.capturedImage), CVPixelBufferGetHeight(frame.capturedImage)]
        let delay = max(0, (CACurrentMediaTime() - frame.timestamp) * 1000)
        let onTime = delay <= 420
        let width = CVPixelBufferGetWidth(frame.capturedImage), height = CVPixelBufferGetHeight(frame.capturedImage)
        if collectDiagnostics {
            frameAge.append(delay)
            if readout.isEmpty { readout = [Double(width), Double(height)] }
            if onTime { diagnostics["onTime", default: 0] += 1 }
            diagnostics["normal", default: 0] += 1
            if (frame.detection?.faces ?? 0) > 0 { diagnostics["anchor", default: 0] += 1 }
            if !frame.candidates.isEmpty { diagnostics["tracked", default: 0] += 1 }
        }
        guard onTime, let face = MacFace.viewer(in: frame.candidates, following: viewer) else {
            let bridging = !exerciseVision && onTime && hands.bridgesLostFace(at: frame.timestamp, lastFace: lastFacePose)
            if exerciseVision || bridging, onTime {
                if bridging, collectDiagnostics { diagnostics["handFaceBridge", default: 0] += 1 }
                trackHand(frame, angle: 0)
            } else {
                lastFacePose = nil
                kept = nil
                hands.lostFace(at: frame.timestamp)
            }
            if collectDiagnostics { filteredDepth.record(nil, at: frame.timestamp) }
            return deliver(nil, frame.timestamp)
        }
        if collectDiagnostics { diagnostics["view", default: 0] += 1 }
        let stable = webcamPose.update(face, at: frame.timestamp, motion: frame.flow)
        if collectDiagnostics {
            if webcamPose.accepted != frame.timestamp { diagnostics["held", default: 0] += 1 }
            filteredDepth.record(stable?.center.z, at: frame.timestamp)
        }
        if let stable { viewer = stable }
        let delta = stable?.delta(&pose, mount: mount, time: frame.timestamp)
        deliver(delta, frame.timestamp)
        guard stable == nil || delta != nil else {
            lastFacePose = nil
            if hands.enabled { hands.interrupt() }
            return
        }
        lastFacePose = frame.timestamp
        guard hands.enabled else { return }
        trackHand(frame, angle: 0)
    }

}
