import CoreImage
import CoreVideo
import Vision
import CoreML

struct EmptyFrameSearch {
    static let columns = 96, rows = 72
    private static let tileWidth = columns / 4, tileHeight = rows / 4
    private static let tileSize = tileWidth * tileHeight
    private static let minimumContrast = tileSize * tileSize * 8 * 8
    private static let maximumDrift = tileSize * 5 / 2
    private static let flatMaximumDrift = tileSize * 3 / 4
    private static let flatMaximumChromaDrift = tileSize
    private static let flatMaximumVarianceDelta = tileSize * tileSize * 16

    private var previous = [UInt8](repeating: 0, count: EmptyFrameSearch.columns * EmptyFrameSearch.rows * 3)
    private var current = [UInt8](repeating: 0, count: EmptyFrameSearch.columns * EmptyFrameSearch.rows * 3)
    private var blocks = [SIMD4<Int>](repeating: .zero, count: 4)
    private var chromaBlocks = [SIMD2<Int>](repeating: .zero, count: 4)
    private var xOffsets = [Int](repeating: 0, count: EmptyFrameSearch.columns)
    private var yOffsets = [Int](repeating: 0, count: EmptyFrameSearch.rows)
    private var cachedWidth = 0
    private var cachedHeight = 0
    private var previousSize = SIMD2<Int>.zero
    private var orientation: CGImagePropertyOrientation?
    private var lastFrame: TimeInterval?
    private var checkedAt: TimeInterval = 0
    private var stillSince: TimeInterval = 0

    mutating func invalidate() {
        lastFrame = nil
    }

    mutating func unchanged(_ buffer: CVPixelBuffer?, image: FrontImage, at now: TimeInterval?,
                            gating: Bool = true) -> Bool {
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
        if cachedWidth != size.x {
            cachedWidth = size.x
            for i in 0..<Self.columns {
                xOffsets[i] = ((2 * i + 1) * size.x / (2 * Self.columns)) & ~1
            }
        }
        if cachedHeight != size.y {
            cachedHeight = size.y
            for j in 0..<Self.rows {
                yOffsets[j] = ((2 * j + 1) * size.y / (2 * Self.rows)) & ~1
            }
        }
        let continuous = lastFrame.map { now > $0 && now - $0 <= 0.18 } ?? false
        lastFrame = now
        var match = gating && continuous && previousSize == size && orientation == image.orientation
        let columns = Self.columns
        let rows = Self.rows
        let tileWidth = Self.tileWidth
        let tileHeight = Self.tileHeight
        current.withUnsafeMutableBufferPointer { cur in
            previous.withUnsafeBufferPointer { prev in
                blocks.withUnsafeMutableBufferPointer { blk in
                    chromaBlocks.withUnsafeMutableBufferPointer { cblk in
                        xOffsets.withUnsafeBufferPointer { xs in
                            yOffsets.withUnsafeBufferPointer { ys in
                                var index = 0
                                for j in 0..<rows {
                                    let row = ys[j]
                                    let first = yPlane + row * stride
                                    let second = first + stride
                                    let chroma = uv + (row >> 1) * pitch
                                    if !match {
                                        for i in 0..<columns {
                                            let x = xs[i]
                                            let sum = Int(first[x]) + Int(first[x + 1]) + Int(second[x]) + Int(second[x + 1])
                                            cur[index] = UInt8((sum + 2) >> 2)
                                            cur[index + 1] = chroma[x]
                                            cur[index + 2] = chroma[x + 1]
                                            index += 3
                                        }
                                        continue
                                    }
                                    var changes = 0
                                    let tileStartRow = j.isMultiple(of: tileHeight)
                                    let tileEndRow = (j + 1).isMultiple(of: tileHeight)
                                    for slot in 0..<4 {
                                        let colBase = slot * tileWidth
                                        if !match {
                                            for offset in 0..<tileWidth {
                                                let x = xs[colBase + offset]
                                                let sum = Int(first[x]) + Int(first[x + 1]) + Int(second[x]) + Int(second[x + 1])
                                                cur[index] = UInt8((sum + 2) >> 2)
                                                cur[index + 1] = chroma[x]
                                                cur[index + 2] = chroma[x + 1]
                                                index += 3
                                            }
                                            continue
                                        }
                                        var block = SIMD4<Int>.zero
                                        var chromaBlock = SIMD2<Int>.zero
                                        for offset in 0..<tileWidth {
                                            let x = xs[colBase + offset]
                                            let sum = Int(first[x]) + Int(first[x + 1]) + Int(second[x]) + Int(second[x + 1])
                                            let luma = (sum + 2) >> 2
                                            let u = Int(chroma[x])
                                            let v = Int(chroma[x + 1])
                                            cur[index] = UInt8(luma)
                                            cur[index + 1] = UInt8(u)
                                            cur[index + 2] = UInt8(v)
                                            if match {
                                                let old = Int(prev[index])
                                                let du = u - Int(prev[index + 1])
                                                let dv = v - Int(prev[index + 2])
                                                let l = abs(luma - old)
                                                let c = abs(du) + abs(dv)
                                                let change = l >= 13 || c >= 12 ? 2 : max(l, c) >= 8 ? 1 : -1
                                                changes = max(0, changes + change)
                                                if changes >= 5 {
                                                    match = false
                                                } else {
                                                    block &+= SIMD4(luma, luma * luma, old, old * old)
                                                    chromaBlock &+= SIMD2(du, dv)
                                                }
                                            }
                                            index += 3
                                        }
                                        if match {
                                            if !tileStartRow {
                                                block &+= blk[slot]
                                                chromaBlock &+= cblk[slot]
                                            }
                                            blk[slot] = block
                                            cblk[slot] = chromaBlock
                                            if tileEndRow && Self.tileChanged(block, chroma: chromaBlock) {
                                                match = false
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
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

    private static func tileChanged(_ block: SIMD4<Int>, chroma: SIMD2<Int>) -> Bool {
        let lumaDrift = abs(block.x - block.z)
        if lumaDrift > maximumDrift { return true }
        let curVar = block.y * tileSize - block.x * block.x
        let prevVar = block.w * tileSize - block.z * block.z
        guard curVar < minimumContrast || prevVar < minimumContrast else { return false }
        return lumaDrift > flatMaximumDrift ||
            abs(chroma.x) + abs(chroma.y) > flatMaximumChromaDrift ||
            abs(curVar - prevVar) > flatMaximumVarianceDelta
    }
}

actor HandVision {
    typealias InferenceAudit = @Sendable ([VNHumanHandPoseObservation]) throws -> Void

    private var searcher = EmptyFrameSearch()
    private let request: VNDetectHumanHandPoseRequest
    private let audit: InferenceAudit?

    let route: String
    init(audit: InferenceAudit? = nil) {
        let detect = VNDetectHumanHandPoseRequest()
        detect.maximumHandCount = 2
        let routeChoice = ProcessInfo.processInfo.environment["LANDSCAPE_ROUTE"] ?? "default"
        var selected = ""
        if let choices = try? detect.supportedComputeStageDevices[.main] {
            for choice in choices {
                let key: String
                switch choice {
                case .cpu: key = "cpu"
                case .neuralEngine: key = "ane"
                case .gpu: key = "gpu"
                @unknown default: key = "unknown"
                }
                selected += "." + key
                if routeChoice == key {
                    detect.setComputeDevice(choice, for: .main)
                    selected += "On"
                }
            }
        }
        request = detect
        self.audit = audit
        route = selected
    }

    func observe(_ captured: CIImage, image: FrontImage, search: TimeInterval? = nil,
                 at timestamp: TimeInterval? = nil, reset: Bool = false) throws -> HandObservation {
        if reset { searcher.invalidate() }
        try Task.checkCancellation()
        if searcher.unchanged(captured.pixelBuffer, image: image, at: search ?? timestamp, gating: search != nil) {
            return HandObservation([], image: image, acquisition: .gated)
        }
        let observations = try track(captured, orientation: image.orientation)
        let shapes = extract(from: observations, image: image)
        if search != nil && !shapes.isEmpty { searcher.invalidate() }
        return HandObservation(shapes, image: image)
    }

    func inspect(_ captured: CIImage, image: FrontImage) throws -> HandObservation {
        try Task.checkCancellation()
        let observations = try perform(captured, orientation: image.orientation)
        return HandObservation(extract(from: observations, image: image), image: image)
    }

    private func track(_ input: CIImage, orientation: CGImagePropertyOrientation) throws -> [VNHumanHandPoseObservation] {
        do {
            return try perform(input, orientation: orientation)
        } catch {
            searcher.invalidate()
            throw error
        }
    }

    private func perform(_ input: CIImage, orientation: CGImagePropertyOrientation) throws -> [VNHumanHandPoseObservation] {
        try VNImageRequestHandler(ciImage: input, orientation: orientation).perform([request])
        let observations = request.results ?? []
        try audit?(observations)
        return observations
    }

    private func extract(from observations: [VNHumanHandPoseObservation], image: FrontImage) -> [HandShape] {
        observations.map { hand in
            HandShape { name in
                guard let point = try? hand.recognizedPoint(name), point.confidence >= 0.5,
                      (0...1).contains(point.location.x), (0...1).contains(point.location.y) else { return nil }
                return image.joint(point.location)
            }
        }
    }
}
