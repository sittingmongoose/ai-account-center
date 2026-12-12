import CoreImage
import Vision

actor HandVision {
    static let shared = HandVision()

    func observe(_ captured: CIImage, image: FrontImage) throws -> HandObservation {
        try Task.checkCancellation()
        let handler = VNImageRequestHandler(ciImage: captured, orientation: image.orientation)
        let request = VNDetectHumanHandPoseRequest()
        request.maximumHandCount = 2
        try handler.perform([request])
        let shapes = (request.results ?? []).map { hand in
            HandShape { name in
                guard let point = try? hand.recognizedPoint(name), point.confidence >= 0.5,
                      (0...1).contains(point.location.x), (0...1).contains(point.location.y) else { return nil }
                return SIMD2(point.location.x, point.location.y * image.heightOverWidth)
            }
        }
        return HandObservation(shapes, image: image)
    }
}
