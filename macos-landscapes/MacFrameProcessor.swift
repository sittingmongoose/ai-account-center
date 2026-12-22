import CoreVideo
import Foundation
import QuartzCore
import Vision

struct MacCameraFrame: @unchecked Sendable {
    let capturedImage: CVPixelBuffer
    func displayTransform(viewRotationAngle: CGFloat, viewportSize: CGSize) -> CGAffineTransform {
        CGAffineTransform(a: -1, b: 0, c: 0, d: 1, tx: 1, ty: 0)
    }
    let timestamp: TimeInterval
    let candidates: [MacFace]
    let detection: MacFaceDetection?
    let flow: MacMotionFit?
    let trackingMs: Double
}

struct MacFaceDetection: Sendable {
    let timestamp: TimeInterval
    let faces: Int
    let candidates: [MacFace]
    let ms: Double
}

private struct MacDetectionFrame: @unchecked Sendable {
    let image: CVPixelBuffer
}

final class MacFrameProcessor: @unchecked Sendable {
    typealias Search = @Sendable (CVPixelBuffer, Float) throws -> (faces: Int, candidates: [MacFace])
    private let search: Search

    init(search: @escaping Search = MacFrameProcessor.landmarks) {
        self.search = search
    }

    func finish(_ done: @escaping @Sendable () -> Void) {
        recognition.async { [self] in queue.async(execute: done) }
    }

    let queue = DispatchQueue(label: "aac.mac.camera", qos: .userInitiated)
    private let recognition = DispatchQueue(label: "aac.mac.recognition", qos: .userInitiated)
    private var recognizing = false
    private var checkTime: Double = 0
    private var checkResult: MacFaceDetection?
    private var sequence = MacMotionSequence()
    private var viewer: MacFace?

    #if MAC_TAKE_LAB
    private var detections = MacTakeDetections()

    func drain(_ done: @escaping @Sendable (MacTakeDetections) -> Void) {
        finish { [self] in done(detections) }
    }
    #endif

    private var acquisition: ((MacFaceDetection?, MacFace?) -> Void)?

    func reset() {
        sequence.reset()
        checkResult = nil
        acquisition = nil
        viewer = nil
    }

    private func deliverAcquisition(_ detection: MacFaceDetection?, viewer: MacFace? = nil) {
        let delivery = acquisition
        acquisition = nil
        delivery?(detection, viewer)
    }

    func submit(_ buffer: CVPixelBuffer, at timestamp: Double, fieldOfView: Float,
                receive: @escaping @Sendable (MacCameraFrame) -> Void) {
        deliverAcquisition(nil)
        let began = CACurrentMediaTime()
        let image = MacMotionImage(buffer: buffer)
        let flow = image.flatMap { sequence.follow($0, at: timestamp, fieldOfView: fieldOfView) }
        let current = flow == nil ? nil : sequence.viewer
        let detected = checkResult
        checkResult = nil
        let request = !recognizing && (current == nil || timestamp - checkTime >= 0.09)
        if let current { viewer = current }
        if request && current == nil {
            acquisition = { result, viewer in
                receive(MacCameraFrame(capturedImage: buffer, timestamp: timestamp,
                                       candidates: viewer.map { [$0] } ?? result?.candidates ?? [],
                                       detection: result ?? detected,
                                       flow: nil, trackingMs: (CACurrentMediaTime() - began) * 1000))
            }
        } else {
            receive(MacCameraFrame(capturedImage: buffer, timestamp: timestamp,
                                   candidates: current.map { [$0] } ?? [], detection: detected,
                                   flow: flow, trackingMs: (CACurrentMediaTime() - began) * 1000))
        }
        guard request else { return }
        checkTime = timestamp
        recognizing = true
        let source = MacDetectionFrame(image: buffer)
        let epoch = sequence.generation
        recognition.async { [self] in
            let result = detect(source.image, fieldOfView: fieldOfView, at: timestamp)
            queue.async { [self] in
                recognizing = false
                guard sequence.generation == epoch else { return }
                if result.faces > 1 { sequence.discardReference() }
                if let current {
                    checkResult = result
                    if let face = MacFace.viewer(in: result.candidates, following: current) {
                        sequence.verify(face, against: current, at: timestamp)
                    }
                } else {
                    var matched: MacFace?
                    if let image, let face = MacFace.viewer(in: result.candidates, following: viewer) {
                        let single = result.faces == 1 && result.candidates.count == 1
                        sequence.acquire(face, in: image, at: timestamp, fieldOfView: single ? fieldOfView : nil)
                        if single { matched = sequence.viewer }
                        if acquisition != nil { viewer = sequence.viewer }
                    }
                    if acquisition == nil { checkResult = result }
                    deliverAcquisition(result, viewer: matched)
                }
            }
        }
    }

    private func detect(_ buffer: CVPixelBuffer, fieldOfView: Float, at timestamp: TimeInterval) -> MacFaceDetection {
        let began = CACurrentMediaTime()
        let result: (faces: Int, candidates: [MacFace])
        do {
            result = try search(buffer, fieldOfView)
        } catch {
            result = (0, [])
            #if MAC_TAKE_LAB
            queue.async { [self] in detections.errors += 1 }
            #endif
        }
        let ms = (CACurrentMediaTime() - began) * 1000
        #if MAC_TAKE_LAB
        queue.async { [self] in detections.record(faces: result.faces, ms: ms) }
        #endif
        return MacFaceDetection(timestamp: timestamp, faces: result.faces, candidates: result.candidates, ms: ms)
    }

    private static func landmarks(_ buffer: CVPixelBuffer, fieldOfView: Float) throws -> (Int, [MacFace]) {
        let request = VNDetectFaceLandmarksRequest()
        try VNSequenceRequestHandler().perform([request], on: buffer, orientation: .up)
        let observations = request.results ?? []
        let candidates = observations.compactMap {
            locate($0, width: CVPixelBufferGetWidth(buffer), height: CVPixelBufferGetHeight(buffer), fieldOfView: fieldOfView)
        }
        return (observations.count, candidates)
    }

    private static func locate(_ observation: VNFaceObservation, width: Int, height: Int, fieldOfView: Float) -> MacFace? {
        let size = CGSize(width: width, height: height)
        func midpoint(_ region: VNFaceLandmarkRegion2D?) -> CGPoint? {
            guard let region else { return nil }
            return MacWebcamPose.centroid(region.pointsInImage(imageSize: size))
        }
        guard let landmarks = observation.landmarks,
              let left = midpoint(landmarks.leftEye) ?? midpoint(landmarks.leftPupil),
              let right = midpoint(landmarks.rightEye) ?? midpoint(landmarks.rightPupil) else { return nil }
        let mouth = midpoint(landmarks.outerLips)
        return MacFace(left, right, width: width, height: height, fieldOfView: fieldOfView, lowerFace: mouth)
    }
}
