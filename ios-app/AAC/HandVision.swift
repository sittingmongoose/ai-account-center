import CoreImage
import CoreVideo
import Vision

struct EmptyFrameSearch {
    private static let columns = 96, rows = 72
    private static let tileWidth = columns / 4, tileHeight = rows / 4
    private static let tileSize = tileWidth * tileHeight
    private static let minimumContrast = tileSize * tileSize * 8 * 8
    private static let maximumDrift = tileSize * 5 / 2

    private var previous = [UInt8](repeating: 0, count: EmptyFrameSearch.columns * EmptyFrameSearch.rows * 3)
    private var current = [UInt8](repeating: 0, count: EmptyFrameSearch.columns * EmptyFrameSearch.rows * 3)
    private var blocks = [SIMD4<Int>](repeating: .zero, count: 4)
    private var previousSize = SIMD2<Int>.zero
    private var orientation: CGImagePropertyOrientation?
    private var lastFrame: TimeInterval?
    private var checkedAt: TimeInterval = 0
    private var stillSince: TimeInterval = 0

    mutating func invalidate() {
        lastFrame = nil
    }

    mutating func unchanged(_ buffer: CVPixelBuffer?, image: FrontImage, at now: TimeInterval?) -> Bool {
        guard let now, now.isFinite, let buffer,
              CVPixelBufferGetPixelFormatType(buffer) == kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
              CVPixelBufferGetPlaneCount(buffer) == 2,
              CVPixelBufferLockBaseAddress(buffer, .readOnly) == kCVReturnSuccess else {
            invalidate()
            return false
        }
        defer { CVPixelBufferUnlockBaseAddress(buffer, .readOnly) }
        let size = SIMD2(CVPixelBufferGetWidthOfPlane(buffer, 0), CVPixelBufferGetHeightOfPlane(buffer, 0))
        let stride = CVPixelBufferGetBytesPerRowOfPlane(buffer, 0)
        let pitch = CVPixelBufferGetBytesPerRowOfPlane(buffer, 1)
        guard size.x >= Self.columns * 2, size.y >= Self.rows * 2, (size.x | size.y) & 1 == 0,
              stride >= size.x, pitch >= size.x,
              CVPixelBufferGetWidthOfPlane(buffer, 1) * 2 >= size.x,
              CVPixelBufferGetHeightOfPlane(buffer, 1) * 2 >= size.y,
              let yPlane = CVPixelBufferGetBaseAddressOfPlane(buffer, 0)?.assumingMemoryBound(to: UInt8.self),
              let uv = CVPixelBufferGetBaseAddressOfPlane(buffer, 1)?.assumingMemoryBound(to: UInt8.self) else {
            invalidate()
            return false
        }
        let continuous = lastFrame.map { now > $0 && now - $0 <= 0.18 } ?? false
        lastFrame = now
        var match = continuous && previousSize == size && orientation == image.orientation
        var index = 0
        var flat = false
        for j in 0..<Self.rows {
            let row = ((2 * j + 1) * size.y / (2 * Self.rows)) & ~1
            let first = yPlane + row * stride, second = first + stride
            let chroma = uv + (row / 2) * pitch
            var changes = 0
            var block = SIMD4<Int>.zero
            for i in 0..<Self.columns {
                let x = ((2 * i + 1) * size.x / (2 * Self.columns)) & ~1
                let sum = Int(first[x]) + Int(first[x + 1]) + Int(second[x]) + Int(second[x + 1])
                let luma = (sum + 2) / 4
                let u = Int(chroma[x]), v = Int(chroma[x + 1])
                current[index] = UInt8(luma)
                current[index + 1] = UInt8(u)
                current[index + 2] = UInt8(v)
                if match {
                    let old = Int(previous[index])
                    let l = abs(luma - old)
                    let c = abs(u - Int(previous[index + 1])) + abs(v - Int(previous[index + 2]))
                    let change = l >= 13 || c >= 12 ? 2 : max(l, c) >= 8 ? 1 : -1
                    changes = max(0, changes + change)
                    if changes >= 5 { match = false }
                    block &+= SIMD4(luma, luma * luma, old, old * old)
                    if (i + 1).isMultiple(of: Self.tileWidth) {
                        let slot = i / Self.tileWidth
                        if !j.isMultiple(of: Self.tileHeight) { block &+= blocks[slot] }
                        blocks[slot] = block
                        if (j + 1).isMultiple(of: Self.tileHeight) {
                            if abs(block.x - block.z) > Self.maximumDrift { match = false }
                            if block.y * Self.tileSize - block.x * block.x < Self.minimumContrast ||
                                block.w * Self.tileSize - block.z * block.z < Self.minimumContrast {
                                flat = true
                            }
                        }
                        block = .zero
                    }
                }
                index += 3
            }
        }
        if flat && current != previous { match = false }
        if !match { stillSince = now }
        if !match || now - checkedAt >= 0.96 {
            swap(&previous, &current)
            orientation = image.orientation
            previousSize = size
            checkedAt = now
            return false
        }
        return now - stillSince >= 0.29
    }
}

actor HandVision {
    private var searcher = EmptyFrameSearch()
    private let request: VNDetectHumanHandPoseRequest

    init() {
        request = VNDetectHumanHandPoseRequest()
        request.maximumHandCount = 2
    }

    func observe(_ captured: CIImage, image: FrontImage, search: TimeInterval? = nil) throws -> HandObservation {
        try Task.checkCancellation()
        if searcher.unchanged(captured.pixelBuffer, image: image, at: search) {
            return HandObservation([], image: image)
        }
        let handler = VNImageRequestHandler(ciImage: captured, orientation: image.orientation)
        do {
            try handler.perform([request])
        } catch {
            searcher.invalidate()
            throw error
        }
        if request.results?.isEmpty != true { searcher.invalidate() }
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
