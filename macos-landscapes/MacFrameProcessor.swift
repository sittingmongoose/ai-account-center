import CoreMedia
import CoreVideo
import Foundation
import QuartzCore
import Vision

extension CVReadOnlyPixelBuffer {
    convenience init?(of sample: CMSampleBuffer) {
        guard let buffer = CMSampleBufferGetImageBuffer(sample) else { return nil }
        nonisolated(unsafe) let picture = buffer
        self.init(unsafeBuffer: picture)
    }
}

struct MacCameraFrame: Sendable {
    let picture: CVReadOnlyPixelBuffer
    let timestamp: TimeInterval
    let candidates: [MacFace]
    let detection: MacFaceDetection?
    let flow: MacMotionFit?
    let trackingMs: Double
}

struct MacHandFrame {
    let capturedImage: CVPixelBuffer
    let timestamp: TimeInterval

    func displayTransform(viewRotationAngle: CGFloat, viewportSize: CGSize) -> CGAffineTransform {
        CGAffineTransform(a: -1, b: 0, c: 0, d: 1, tx: 1, ty: 0)
    }
}

struct MacFaceDetection: Sendable {
    let timestamp: TimeInterval
    let faces: Int
    let candidates: [MacFace]
    let ms: Double
}

actor MacFrameProcessor {
    typealias Search = @Sendable (CVPixelBuffer, Float) throws -> (faces: Int, candidates: [MacFace])
    private let search: Search

    init(search: @escaping Search = MacFrameProcessor.landmarks) {
        self.search = search
    }

    nonisolated func finish(_ done: @escaping @Sendable () -> Void) {
        recognition.async { [self] in queue.async(execute: done) }
    }

    nonisolated let queue = DispatchSerialQueue(label: "aac.mac.camera", qos: .userInitiated)
    nonisolated var unownedExecutor: UnownedSerialExecutor { queue.asUnownedSerialExecutor() }
    private let recognition = DispatchQueue(label: "aac.mac.recognition", qos: .userInitiated)
    private var recognizing = false
    private var checkTime: Double = 0
    private var checkResult: MacFaceDetection?
    private var sequence = MacMotionSequence()
    private var viewer: MacFace?

    #if MAC_TAKE_LAB
    private var detections = MacTakeDetections()

    nonisolated func drain(_ done: @escaping @Sendable (MacTakeDetections) -> Void) {
        finish { [self] in done(assumeIsolated { $0.detections }) }
    }
    #endif

    private var acquisition: ((MacFaceDetection?, MacFace?) -> Void)?

    nonisolated func reset() {
        assumeIsolated { $0.forget() }
    }

    private func forget() {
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

    nonisolated func submit(_ picture: CVReadOnlyPixelBuffer, at timestamp: Double, fieldOfView: Float,
                            receive: @escaping @Sendable (MacCameraFrame) -> Void) {
        assumeIsolated { $0.follow(picture, at: timestamp, fieldOfView: fieldOfView, receive: receive) }
    }

    private func follow(_ picture: CVReadOnlyPixelBuffer, at timestamp: Double, fieldOfView: Float,
                        receive: @escaping @Sendable (MacCameraFrame) -> Void) {
        deliverAcquisition(nil)
        let began = CACurrentMediaTime()
        let image = picture.withUnsafeBuffer { MacMotionImage(buffer: $0) }
        let flow = image.flatMap { sequence.follow($0, at: timestamp, fieldOfView: fieldOfView) }
        let current = flow == nil ? nil : sequence.viewer
        let detected = checkResult
        checkResult = nil
        let request = !recognizing && (current == nil || timestamp - checkTime >= 0.09)
        if let current { viewer = current }
        if request && current == nil {
            acquisition = { result, viewer in
                receive(MacCameraFrame(picture: picture, timestamp: timestamp,
                                       candidates: viewer.map { [$0] } ?? result?.candidates ?? [],
                                       detection: result ?? detected,
                                       flow: nil, trackingMs: (CACurrentMediaTime() - began) * 1000))
            }
        } else {
            receive(MacCameraFrame(picture: picture, timestamp: timestamp,
                                   candidates: current.map { [$0] } ?? [], detection: detected,
                                   flow: flow, trackingMs: (CACurrentMediaTime() - began) * 1000))
        }
        guard request else { return }
        checkTime = timestamp
        recognizing = true
        let epoch = sequence.generation
        recognition.async { [self] in
            let result = detect(picture, fieldOfView: fieldOfView, at: timestamp)
            queue.async { [self] in
                assumeIsolated { $0.recognized(result, in: image, following: current, fieldOfView: fieldOfView, epoch: epoch) }
            }
        }
    }

    private func recognized(_ result: MacFaceDetection, in image: MacMotionImage?, following current: MacFace?,
                            fieldOfView: Float, epoch: Int) {
        recognizing = false
        guard sequence.generation == epoch else { return }
        if result.faces > 1 { sequence.discardReference() }
        if let current {
            checkResult = result
            if let face = MacFace.viewer(in: result.candidates, following: current) {
                sequence.verify(face, against: current, at: result.timestamp)
            }
        } else {
            var matched: MacFace?
            if let image, let face = MacFace.viewer(in: result.candidates, following: viewer) {
                let single = result.faces == 1 && result.candidates.count == 1
                sequence.acquire(face, in: image, at: result.timestamp, fieldOfView: single ? fieldOfView : nil)
                if single { matched = sequence.viewer }
                if acquisition != nil { viewer = sequence.viewer }
            }
            if acquisition == nil { checkResult = result }
            deliverAcquisition(result, viewer: matched)
        }
    }

    private nonisolated func detect(_ picture: CVReadOnlyPixelBuffer, fieldOfView: Float, at timestamp: TimeInterval) -> MacFaceDetection {
        let began = CACurrentMediaTime()
        let result: (faces: Int, candidates: [MacFace])
        do {
            result = try picture.withUnsafeBuffer { try search($0, fieldOfView) }
        } catch {
            result = (0, [])
            #if MAC_TAKE_LAB
            queue.async { [self] in assumeIsolated { $0.detections.errors += 1 } }
            #endif
        }
        let ms = (CACurrentMediaTime() - began) * 1000
        #if MAC_TAKE_LAB
        queue.async { [self] in assumeIsolated { $0.detections.record(faces: result.faces, ms: ms) } }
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
