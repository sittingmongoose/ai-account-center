import ARKit
import AVFoundation
import UIKit
import CoreImage

extension DuoGlass {
    @MainActor
    init?(in view: UIView) {
        guard let screen = view.window?.windowScene?.screen else { return nil }
        func region(_ kind: UIView.ReservedRegion.Kind) -> CGRect? {
            guard let section = view.reservedRegions(kind: kind, options: .includeInactive).first else { return nil }
            return view.convert(section.frame.inset(by: section.margins), to: screen.coordinateSpace)
        }
        self.init(screen: screen.bounds, division: region(.division), occlusion: region(.occlusion))
    }
}

@MainActor
final class FaceTracker: NSObject, @preconcurrency ARSessionDelegate {
    private let session = ARSession()
    private weak var view: UIView?
    private let collectDiagnostics: Bool
    private let exerciseVision = ProcessInfo.processInfo.environment["LANDSCAPE_VISION"] == "1"
    var frameAge = [Double]()
    var readout = [Double]()
    var unpacedFrames = false
    private let preferredRate: FaceCaptureRate?
    var findingSight = false
    var halfSpan: Float = 0
    var diagnostics = [String:Int]()
    private var cadence = CaptureCadence()
    private var selectedRate = 0
    private var pose = EyePose()
    private var sight = OpenEye()
    private var deliver: ((SIMD3<Float>?, TimeInterval) -> Void)?
    private var failure: ((String) -> Void)?
    private var handEvent: ((HandEvent, Double, TimeInterval) -> Void)?
    private var handAlignment = FrontImage.Alignment()
    var handSample: ((Double, String) -> Void)?
    private var hands = HandTracking() {
        didSet { if !hands.keptValid { kept = nil } }
    }
    private var vision: HandVision?
    private var handRouteKey = ""
    private var aspectRatio: Int?
    private var aspectOrientation: UInt32 = 0
    private var aspectKey = ""
    private var handTask: Task<Void, Never>?
    private var kept: (timestamp: TimeInterval, captured: CIImage, image: FrontImage)?
    private var lastFacePose: TimeInterval?
    private var orientationMark: UInt32?
    var mount = CameraMount()
    private var history = HingeHistory()
    func updateHinge(_ angle: Double?) {
        history.receive(angle, at: CACurrentMediaTime())
    }
    private var rotation: CGFloat?
    private var centeredAfter: TimeInterval = 0
    private var lastFrame: TimeInterval = 0
    private var watchdog: Task<Void, Never>?

    init(collectDiagnostics: Bool = false, preferredRate: FaceCaptureRate? = FaceCaptureRate.configured) {
        self.collectDiagnostics = collectDiagnostics
        self.preferredRate = preferredRate
        super.init()
    }

    func start(in view: UIView, gestures: Bool, deliver: @escaping (SIMD3<Float>?, TimeInterval) -> Void,
               handEvent: @escaping (HandEvent, Double, TimeInterval) -> Void,
               failed: @escaping (String) -> Void) {
        self.view = view
        pose = DuoGlass(in: view)?.capturePose(for: mount, registerHeight: true)
            ?? EyePose(registerHeight: true, upperLeftCamera: mount.folded && mount.upper)
        sight = OpenEye()
        handAlignment = FrontImage.Alignment()
        self.deliver = deliver
        self.handEvent = handEvent
        lastFacePose = nil
        hands.configure(gestures)
        failure = failed
        session.delegateQueue = .main
        session.delegate = self
        session.viewLayer = unpacedFrames ? nil : view.layer
        let configuration = ARFaceTrackingConfiguration()
        configuration.maximumNumberOfTrackedFaces = 1
        configuration.isLightEstimationEnabled = false
        let current = configuration.videoFormat
        let size = FaceCaptureSize.configured ?? current.imageResolution
        if let rate = preferredRate, current.framesPerSecond != rate.rawValue || current.imageResolution != size,
           let format = rate.format(in: ARFaceTrackingConfiguration.supportedVideoFormats,
                                    matching: size,
                                    rate: \.framesPerSecond, resolution: \.imageResolution) {
            configuration.videoFormat = format
        }
        if collectDiagnostics {
            cadence = CaptureCadence()
            selectedRate = configuration.videoFormat.framesPerSecond
            diagnostics["sensor"] = selectedRate
        }
        session.run(configuration, options: [.resetTracking, .removeExistingAnchors])
        watchdog = Task { [weak self] in
            while !Task.isCancelled {
                let previous = self?.lastFrame
                try? await Task.sleep(for: .seconds(5))
                guard !Task.isCancelled, let self else { return }
                if previous == self.lastFrame {
                    self.failure?("The camera stopped producing frames. Try tracking again or use manual controls.")
                    return
                }
            }
        }
    }

    func captureTiming() -> [String: Any] {
        guard collectDiagnostics else { return [:] }
        var result: [String: Any] = cadence.take(requested: preferredRate)
        if let preferredRate { result["requestedHz"] = preferredRate.rawValue }
        result["selectedHz"] = selectedRate
        guard let camera = ARFaceTrackingConfiguration.configurableCaptureDeviceForPrimaryCamera else { return result }
        result["autoFrameRateSupported"] = camera.activeFormat.isAutoVideoFrameRateSupported
        result["autoFrameRateEnabled"] = camera.isAutoVideoFrameRateEnabled
        let pressure = camera.systemPressureState
        result["pressure"] = pressure.level.rawValue
        result["factors"] = pressure.factors.rawValue
        for (key, duration) in [("minFrameMs", camera.activeVideoMinFrameDuration),
                                ("maxFrameMs", camera.activeVideoMaxFrameDuration),
                                ("exposureMs", camera.exposureDuration)] {
            let ms = duration.seconds * 1000
            if ms.isFinite, ms > 0 { result[key] = ms }
        }
        return result
    }

    func stop() {
        watchdog?.cancel()
        watchdog = nil
        deliver = nil
        handEvent = nil
        lastFacePose = nil
        configureHands(false)
        handTask = nil
        failure = nil
        session.delegate = nil
        session.pause()
    }

    func configureHands(_ enabled: Bool) {
        hands.configure(enabled)
        if !enabled {
            vision = nil
            handRouteKey = ""
        }
        handTask?.cancel()
    }

    func recenter(gestures: Bool, registerHeight: Bool = false, centerSide: Bool = false) {
        lastFacePose = nil
        configureHands(gestures)
        pose = view.flatMap { DuoGlass(in: $0) }?.capturePose(for: mount, registerHeight: registerHeight, centerSide: centerSide)
            ?? EyePose(registerHeight: registerHeight, upperLeftCamera: mount.folded && mount.upper)
        handAlignment = FrontImage.Alignment()
        if !centerSide { sight = OpenEye() }
        centeredAfter = CACurrentMediaTime()
    }

    func sessionWasInterrupted(_ session: ARSession) {
        failure?("Camera interrupted. Start tracking again when the camera is available.")
    }

    func session(_ session: ARSession, didFailWithError error: Error) {
        failure?("Face tracking stopped. \(error.localizedDescription)")
    }

    func session(_ session: ARSession, didUpdate frame: ARFrame) {
        guard let deliver, frame.timestamp > centeredAfter, frame.timestamp > lastFrame else { return }
        lastFrame = frame.timestamp
        let delay = max(0, (CACurrentMediaTime() - frame.timestamp) * 1000)
        let onTime = delay <= 420
        let normalTracking: Bool
        if case .normal = frame.camera.trackingState { normalTracking = true } else { normalTracking = false }
        let observed = frame.anchors.first(where: { $0 is ARFaceAnchor }) as? ARFaceAnchor
        if collectDiagnostics {
            cadence.receive(frame.timestamp)
            frameAge.append(delay)
            if readout.isEmpty, let hardware = ARFaceTrackingConfiguration.configurableCaptureDeviceForPrimaryCamera {
                let K = frame.camera.intrinsics
                let s = frame.camera.imageResolution
                readout = [Double(s.width), Double(s.height), Double(K[0].x), Double(K[1].y), Double(hardware.videoZoomFactor), Double(hardware.minAvailableVideoZoomFactor), Double(hardware.activeFormat.videoFieldOfView)]
            }
            if onTime { diagnostics["onTime", default: 0] += 1 }
            if normalTracking { diagnostics["normal", default: 0] += 1 }
            if let observed {
                diagnostics["anchor", default: 0] += 1
                if observed.isTracked { diagnostics["tracked", default: 0] += 1 }
            }
        }
        guard onTime, normalTracking, let face = observed, face.isTracked,
              let angle = viewAngle() else {
            let bridging = !exerciseVision && onTime && normalTracking &&
                hands.bridgesLostFace(at: frame.timestamp, lastFace: lastFacePose)
            if (exerciseVision || bridging), onTime, let angle = viewAngle() {
                if bridging, collectDiagnostics { diagnostics["handFaceBridge", default: 0] += 1 }
                trackHand(frame, angle: angle)
            } else {
                lastFacePose = nil
                hands.lostFace(at: frame.timestamp)
            }
            return deliver(nil, frame.timestamp)
        }
        let left = face.leftEyeTransform
        let right = face.rightEyeTransform
        if collectDiagnostics { diagnostics["view", default: 0] += 1 }
        guard left.columns.3 != right.columns.3 else {
            failure?("The front camera cannot track eye positions. Use manual controls.")
            return
        }
        let matrix = frame.camera.viewMatrix(viewRotationAngle: angle)
        if findingSight {
            let blink = face.blendShapes
            let open = max(blink[.eyeBlinkLeft]?.floatValue ?? 1,blink[.eyeBlinkRight]?.floatValue ?? 1) < 0.36
            let eyes = matrix * (face.transform * (left.columns.3 - right.columns.3))
            halfSpan = open ? abs(eyes.x)*500*mount.scale : 0
        }
        var openEye: Float = 0
        if mount.folded && mount.selectedEye == nil {
            let shapes = face.blendShapes
            openEye = sight.observe(leftClosed: shapes[.eyeBlinkLeft]?.floatValue ?? 0,
                                    rightClosed: shapes[.eyeBlinkRight]?.floatValue ?? 0,
                                    at: frame.timestamp)
        }
        let delta = pose.delta(view: matrix, face: face.transform,
                               left: left, right: right,
                               mount: mount, hinge: history.angle(at: frame.timestamp),
                               time: frame.timestamp, openEye: openEye, choosingEye: sight.isChoosing)
        deliver(delta, frame.timestamp)
        guard delta != nil else {
            lastFacePose = nil
            if hands.enabled { hands.interrupt() }
            return
        }
        lastFacePose = frame.timestamp
        guard hands.enabled else { return }
        if mount.folded && handAlignment.orientation == nil {
            handAlignment.register(faceInCamera: frame.camera.transform.inverse * face.transform,
                                   left: left.columns.3, right: right.columns.3)
        }
        trackHand(frame, angle: angle)
    }

    private func trackHand(_ frame: ARFrame, angle: CGFloat) {
        let timestamp = frame.timestamp
        guard let size = view?.bounds.size, size.width > 0 && size.height > 0 else { return hands.interrupt() }
        let starting = hands.start(at: timestamp, now: CACurrentMediaTime())
        guard starting || hands.keep(at: timestamp) else { return }
        let display = frame.displayTransform(viewRotationAngle: angle, viewportSize: size)
        let buffer = frame.capturedImage
        guard let image = FrontImage(display: display, width: CVPixelBufferGetWidth(buffer),
                                     height: CVPixelBufferGetHeight(buffer), alignment: handAlignment,
                                     upperLeftCamera: pose.upperLeftCamera) else {
            if starting { finishHand(nil, at: timestamp) }
            return
        }
        guard starting else {
            kept = (timestamp, CIImage(cvPixelBuffer: buffer), image)
            return
        }
        if collectDiagnostics, orientationMark == nil || orientationMark != image.orientation.rawValue {
            orientationMark = image.orientation.rawValue
            diagnostics["sensorAngle", default:0] = Int(angle.rounded())
            diagnostics["sensorB", default:0] = Int((display.b * 1000).rounded())
            diagnostics["sensorD", default:0] = Int((display.d * 1000).rounded())
            diagnostics["mountUpper", default:0] = mount.upper ? 1 : 0
            diagnostics["mounted", default:0] = mount.folded ? 1 : 0
            diagnostics["fromFace", default:0] = handAlignment.orientation == nil ? 0 : 1
            diagnostics["mapped", default:0] = Int(image.orientation.rawValue)
        }
        let detector = vision ?? HandVision()
        vision = detector
        let captured = CIImage(cvPixelBuffer: buffer)
        let search = hands.searching ? timestamp : nil
        let reset = hands.consumeReset()
        let collect = collectDiagnostics
        let routeKey: String
        let aspect: String
        if collect {
            if handRouteKey.isEmpty {
                handRouteKey = "hand" + detector.route
            }
            routeKey = handRouteKey
            let ratio = Int(image.heightOverWidth * 100)
            let mapped = image.orientation.rawValue
            if aspectRatio != ratio || aspectOrientation != mapped {
                aspectRatio = ratio
                aspectOrientation = mapped
                aspectKey = "aspect" + String(ratio) + "." + String(mapped)
            }
            aspect = aspectKey
        } else {
            routeKey = ""
            aspect = ""
        }
        let earlier = kept
        kept = nil
        handTask = Task { [weak self] in
            let began = CACurrentMediaTime()
            let observation = try? await detector.observe(captured, image: image, search: search, at: timestamp, reset: reset)
            let observed = CACurrentMediaTime()
            var preceding: (observation: HandObservation, at: TimeInterval)?
            if let observation,
               self?.hands.looksBack(before: observation, at: timestamp, finishing: observed + (observed - began)) == true {
                if collect { self?.diagnostics["handEntry", default: 0] += 1 }
                if let earlier {
                    var look: HandObservation?
                    if !Task.isCancelled { look = try? await detector.inspect(earlier.captured, image: earlier.image) }
                    if let look { preceding = (look, earlier.timestamp) }
                    if collect {
                        let replay = look != nil ? "handLookback" : Task.isCancelled ? "handLookbackCancelled" : "handLookbackFailed"
                        self?.diagnostics[replay, default: 0] += 1
                    }
                }
            }
            guard !Task.isCancelled else {
                if collect { self?.diagnostics["handCancelled", default:0] += 1 }
                self?.finishHand(nil,at:timestamp)
                return
            }
            let finished = CACurrentMediaTime()
            if collect {
                switch observation?.acquisition {
                case .gated: self?.diagnostics["handGated", default: 0] += 1
                case .cropped: self?.diagnostics["handCropped", default: 0] += 1
                case .recovered: self?.diagnostics["handRecovered", default: 0] += 1
                case .full, nil: break
                }
                switch observation?.continuation {
                case .point: self?.diagnostics["partialPoint",default:0] += 1
                case .sweep: self?.diagnostics["partialPalm",default:0] += 1
                case nil: break
                }
                self?.diagnostics[routeKey, default: 0] += 1
                self?.diagnostics[aspect, default: 0] += 1
                self?.diagnostics[HandTracking.fresh(timestamp, at: finished) ? "handFresh":"handLate",default:0] += 1
            }
            if observation?.acquisition != .gated, let sample = self?.handSample {
                let identified: String
                switch observation?.shape {
                case .absent: identified = "absent"
                case .unknown: identified = "unknown"
                case .open: identified = "open"
                case .point: identified = "point"
                case .pinch: identified = "pinch"
                case .multiple: identified = "multiple"
                case .released, .partial: identified = "released"
                case .pair: identified = "pair"
                case .flexed, .curling: identified = "bent"
                case nil: identified = "error"
                }
                sample((observed - began) * 1000, identified)
            }
            self?.finishHand(observation, at: timestamp, now: finished, preceding: preceding)
        }
    }

    private func finishHand(_ observation: HandObservation?, at timestamp: TimeInterval, now: TimeInterval = CACurrentMediaTime(),
                            preceding: (observation: HandObservation, at: TimeInterval)? = nil) {
        handTask = nil
        guard let event = hands.finish(observation, at: timestamp, now: now, preceding: preceding) else { return }
        handEvent?(event, (now - timestamp) * 1000, timestamp)
    }

    private func viewAngle() -> CGFloat? {
        guard let view, let scene = view.window?.windowScene else { return nil }
        let angle: CGFloat
        if let current = session.viewRotationAngle, current.isFinite {
            angle = current
        } else {
            switch scene.effectiveGeometry.interfaceOrientation {
            case .landscapeRight: angle = 0
            case .portrait: angle = 90
            case .landscapeLeft: angle = 180
            case .portraitUpsideDown: angle = 270
            default: return nil
            }
        }
        if let rotation, angle != rotation {
            recenter(gestures: hands.enabled, registerHeight: mount.follow)
            self.rotation = angle
            return nil
        }
        rotation = angle
        return angle
    }
}
