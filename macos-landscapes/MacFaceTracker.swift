import AppKit
import CoreImage
import simd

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
    private var camera: [String: any Sendable]?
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
        if camera == nil {
            do {
                let selected = try feed.configure(maximumRate: FaceCaptureRate.configured.rawValue)
                camera = selected
                DemoController.instance?.log(["macCamera": selected])
            } catch {
                failed("The built-in camera couldn’t open. Enable Follow to try again.")
                return
            }
        }
        if collectDiagnostics { diagnostics["sensor"] = Int((camera?["rate"] as? Double ?? 0).rounded()) }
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
        if !enabled { vision = nil }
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
        result["selectedHz"] = camera?["rate"] as? Double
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
        let size = frame.picture.size
        frameSize = [size.width, size.height]
        let delay = max(0, (CACurrentMediaTime() - frame.timestamp) * 1000)
        let onTime = delay <= 420
        if collectDiagnostics {
            frameAge.append(delay)
            if readout.isEmpty { readout = [Double(size.width), Double(size.height)] }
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

    private func trackHand(_ frame: MacCameraFrame, angle: CGFloat) {
        frame.picture.withUnsafeBuffer {
            trackHand(MacHandFrame(capturedImage: $0, timestamp: frame.timestamp), angle: angle)
        }
    }
}
