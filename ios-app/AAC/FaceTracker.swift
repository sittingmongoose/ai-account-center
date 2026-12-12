import ARKit
import UIKit
import CoreImage

@MainActor
final class FaceTracker: NSObject, @preconcurrency ARSessionDelegate {
    private let session = ARSession()
    private weak var view: UIView?
    private var pose = EyePose()
    private var deliver: ((SIMD3<Float>?, Double) -> Void)?
    private var failure: ((String) -> Void)?
    private var handEvent: ((HandEvent, Double) -> Void)?
    private var hands = HandTracking()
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

    func start(in view: UIView, gestures: Bool, deliver: @escaping (SIMD3<Float>?, Double) -> Void,
               handEvent: @escaping (HandEvent, Double) -> Void,
               failed: @escaping (String) -> Void) {
        self.view = view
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
        hands.configure(false)
        handTask?.cancel()
        handTask = nil
        failure = nil
        session.delegate = nil
        session.pause()
    }

    func recenter(gestures: Bool) {
        hands.configure(gestures)
        handTask?.cancel()
        pose = EyePose()
        centeredAfter = CACurrentMediaTime()
    }

    func sessionWasInterrupted(_ session: ARSession) {
        failure?("Camera interrupted. Start tracking again when the camera is available.")
    }

    func session(_ session: ARSession, didFailWithError error: Error) {
        failure?("Face tracking stopped. \(error.localizedDescription)")
    }

    func session(_ session: ARSession, didUpdate frame: ARFrame) {
        guard let deliver, frame.timestamp > centeredAfter, frame.timestamp - lastFrame >= 1.0 / 65 else { return }
        lastFrame = frame.timestamp
        let delay = max(0, (CACurrentMediaTime() - frame.timestamp) * 1000)
        guard delay <= 420, case .normal = frame.camera.trackingState,
              let face = frame.anchors.compactMap({ $0 as? ARFaceAnchor }).first, face.isTracked,
              let camera = cameraView(frame) else {
            hands.interrupt()
            return deliver(nil, delay)
        }
        guard face.leftEyeTransform.columns.3 != face.rightEyeTransform.columns.3 else {
            failure?("The front camera cannot track eye positions. Use manual controls.")
            return
        }
        let delta = pose.delta(view: camera.matrix, face: face.transform,
                               left: face.leftEyeTransform, right: face.rightEyeTransform,
                               mount: mount, hinge: history.angle(at: frame.timestamp))
        deliver(delta, delay)
        guard delta != nil, let display = camera.display else { return hands.interrupt() }
        trackHand(frame, display: display)
    }

    private func trackHand(_ frame: ARFrame, display: CGAffineTransform) {
        let timestamp = frame.timestamp
        guard hands.start(at: timestamp, now: CACurrentMediaTime()) else { return }
        let buffer = frame.capturedImage
        guard let image = FrontImage(display: display, width: CVPixelBufferGetWidth(buffer),
                                     height: CVPixelBufferGetHeight(buffer)) else {
            return finishHand(nil, at: timestamp)
        }
        let captured = CIImage(cvPixelBuffer: buffer)
        handTask = Task { [weak self] in
            let observation = try? await HandVision.shared.observe(captured, image: image)
            self?.finishHand(observation, at: timestamp)
        }
    }

    private func finishHand(_ observation: HandObservation?, at timestamp: TimeInterval) {
        handTask = nil
        let now = CACurrentMediaTime()
        guard let event = hands.finish(observation, at: timestamp, now: now) else { return }
        handEvent?(event, (now - timestamp) * 1000)
    }

    private func cameraView(_ frame: ARFrame) -> (matrix: simd_float4x4, display: CGAffineTransform?)? {
        guard let view, let scene = view.window?.windowScene else { return nil }
        let camera = frame.camera
        let size = view.bounds.size
        let needsDisplay = hands.enabled && size.width > 0 && size.height > 0
        let display: CGAffineTransform?
        let matrix: simd_float4x4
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
        matrix = camera.viewMatrix(viewRotationAngle: angle)
        display = needsDisplay ? frame.displayTransform(viewRotationAngle: angle, viewportSize: size) : nil
        if let rotation, angle != rotation {
            recenter(gestures: hands.enabled)
            self.rotation = angle
            return nil
        }
        rotation = angle
        return (matrix, display)
    }
}
