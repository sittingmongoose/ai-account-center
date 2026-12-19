import ARKit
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
    private var pose = EyePose()
    private var sight = OpenEye()
    private var deliver: ((SIMD3<Float>?, TimeInterval) -> Void)?
    private var failure: ((String) -> Void)?
    private var handEvent: ((HandEvent, Double) -> Void)?
    private var hands = HandTracking()
    private var vision: HandVision?
    private var handTask: Task<Void, Never>?
    var mount = CameraMount()
    private var history = HingeHistory()
    func updateHinge(_ angle: Double?) {
        history.receive(angle, at: CACurrentMediaTime())
    }
    private var rotation: CGFloat?
    private var centeredAfter: TimeInterval = 0
    private var lastFrame: TimeInterval = 0
    private var watchdog: Task<Void, Never>?

    func start(in view: UIView, gestures: Bool, deliver: @escaping (SIMD3<Float>?, TimeInterval) -> Void,
               handEvent: @escaping (HandEvent, Double) -> Void,
               failed: @escaping (String) -> Void) {
        self.view = view
        pose = DuoGlass(in: view)?.capturePose(for: mount, registerHeight: true)
            ?? EyePose(registerHeight: true, upperLeftCamera: mount.folded && mount.upper)
        sight = OpenEye()
        self.deliver = deliver
        self.handEvent = handEvent
        hands.configure(gestures)
        failure = failed
        session.delegateQueue = .main
        session.delegate = self
        session.viewLayer = view.layer
        let configuration = ARFaceTrackingConfiguration()
        configuration.maximumNumberOfTrackedFaces = 1
        configuration.isLightEstimationEnabled = false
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

    func stop() {
        watchdog?.cancel()
        watchdog = nil
        deliver = nil
        handEvent = nil
        configureHands(false)
        handTask = nil
        failure = nil
        session.delegate = nil
        session.pause()
    }

    func configureHands(_ enabled: Bool) {
        hands.configure(enabled)
        if !enabled { vision = nil }
        handTask?.cancel()
    }

    func recenter(gestures: Bool, registerHeight: Bool = false, centerSide: Bool = false) {
        configureHands(gestures)
        pose = view.flatMap { DuoGlass(in: $0) }?.capturePose(for: mount, registerHeight: registerHeight, centerSide: centerSide)
            ?? EyePose(registerHeight: registerHeight, upperLeftCamera: mount.folded && mount.upper)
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
        guard delay <= 420, case .normal = frame.camera.trackingState,
              let face = frame.anchors.first(where: { $0 is ARFaceAnchor }) as? ARFaceAnchor, face.isTracked,
              let camera = cameraView(frame) else {
            hands.lostFace(at: frame.timestamp)
            return deliver(nil, frame.timestamp)
        }
        let left = face.leftEyeTransform
        let right = face.rightEyeTransform
        guard left.columns.3 != right.columns.3 else {
            failure?("The front camera cannot track eye positions. Use manual controls.")
            return
        }
        var openEye: Float = 0
        if mount.folded && mount.selectedEye == nil {
            let shapes = face.blendShapes
            openEye = sight.observe(leftClosed: shapes[.eyeBlinkLeft]?.floatValue ?? 0,
                                    rightClosed: shapes[.eyeBlinkRight]?.floatValue ?? 0,
                                    at: frame.timestamp)
        }
        let delta = pose.delta(view: camera.matrix, face: face.transform,
                               left: left, right: right,
                               mount: mount, hinge: history.angle(at: frame.timestamp),
                               time: frame.timestamp, openEye: openEye, choosingEye: sight.isChoosing)
        deliver(delta, frame.timestamp)
        guard hands.enabled else { return }
        guard delta != nil else { return hands.interrupt() }
        trackHand(frame, angle: camera.angle)
    }

    private func trackHand(_ frame: ARFrame, angle: CGFloat) {
        let timestamp = frame.timestamp
        guard let size = view?.bounds.size, size.width > 0 && size.height > 0 else { return hands.interrupt() }
        guard hands.start(at: timestamp, now: CACurrentMediaTime()) else { return }
        let display = frame.displayTransform(viewRotationAngle: angle, viewportSize: size)
        let buffer = frame.capturedImage
        guard let image = FrontImage(display: display, width: CVPixelBufferGetWidth(buffer),
                                     height: CVPixelBufferGetHeight(buffer)) else {
            return finishHand(nil, at: timestamp)
        }
        let detector = vision ?? HandVision()
        vision = detector
        let captured = CIImage(cvPixelBuffer: buffer)
        let search = hands.searching ? timestamp : nil
        handTask = Task { [weak self] in
            let observation = try? await detector.observe(captured, image: image, search: search)
            self?.finishHand(observation, at: timestamp)
        }
    }

    private func finishHand(_ observation: HandObservation?, at timestamp: TimeInterval) {
        handTask = nil
        let now = CACurrentMediaTime()
        guard let event = hands.finish(observation, at: timestamp, now: now) else { return }
        handEvent?(event, (now - timestamp) * 1000)
    }

    private func cameraView(_ frame: ARFrame) -> (matrix: simd_float4x4, angle: CGFloat)? {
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
        return (frame.camera.viewMatrix(viewRotationAngle: angle), angle)
    }
}
