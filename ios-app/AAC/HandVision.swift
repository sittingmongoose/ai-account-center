import CoreImage
import CoreVideo
import Vision
import CoreML

struct EmptyFrameSearch {
    struct GridMask: Equatable, Sendable {
        let colStart: Int
        let colEnd: Int
        let rowStart: Int
        let rowEnd: Int
    }

    struct Scan: Equatable, Sendable {
        let unchanged: Bool
        let outsideMotion: Bool
        let valid: Bool
    }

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

    mutating func unchanged(_ buffer: CVPixelBuffer?, image: FrontImage, at now: TimeInterval?) -> Bool {
        scan(buffer, image: image, at: now, gating: true, mask: nil).unchanged
    }

    mutating func scan(_ buffer: CVPixelBuffer?, image: FrontImage, at now: TimeInterval?,
                       gating: Bool, mask: GridMask?) -> Scan {
        guard let now, now.isFinite, let buffer,
              CVPixelBufferGetPixelFormatType(buffer) == kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
              CVPixelBufferGetPlaneCount(buffer) == 2,
              CVPixelBufferLockBaseAddress(buffer, .readOnly) == kCVReturnSuccess else {
            invalidate()
            return Scan(unchanged: false, outsideMotion: true, valid: false)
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
            return Scan(unchanged: false, outsideMotion: true, valid: false)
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
        let comparable = continuous && previousSize == size && orientation == image.orientation
        var match = gating && comparable
        var outsideMotion = !comparable
        var outsideChanged = 0
        var compare = comparable && (match || mask != nil)
        let columns = Self.columns
        let rows = Self.rows
        let tileWidth = Self.tileWidth
        let tileHeight = Self.tileHeight
        let maximumDrift = Self.maximumDrift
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
                                    if !compare {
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
                                    var outsideStreak = 0
                                    let tileStartRow = j.isMultiple(of: tileHeight)
                                    let tileEndRow = (j + 1).isMultiple(of: tileHeight)
                                    let tileRowStart = (j / tileHeight) * tileHeight
                                    let tileRowEnd = tileRowStart + tileHeight
                                    let rowInMask = mask.map { j >= $0.rowStart && j < $0.rowEnd } ?? false
                                    if !match, let mask {
                                        for slot in 0..<4 {
                                            let colBase = slot * tileWidth
                                            if !compare {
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
                                            let tileDisjoint = colBase + tileWidth <= mask.colStart || colBase >= mask.colEnd || tileRowEnd <= mask.rowStart || tileRowStart >= mask.rowEnd
                                            var sumLuma = 0
                                            var sumOld = 0
                                            for offset in 0..<tileWidth {
                                                let i = colBase + offset
                                                let x = xs[i]
                                                let sum = Int(first[x]) + Int(first[x + 1]) + Int(second[x]) + Int(second[x + 1])
                                                let luma = (sum + 2) >> 2
                                                let u = Int(chroma[x])
                                                let v = Int(chroma[x + 1])
                                                cur[index] = UInt8(luma)
                                                cur[index + 1] = UInt8(u)
                                                cur[index + 2] = UInt8(v)
                                                if !outsideMotion {
                                                    if rowInMask && i >= mask.colStart && i < mask.colEnd {
                                                        outsideStreak = 0
                                                    } else {
                                                        let old = Int(prev[index])
                                                        let l = abs(luma - old)
                                                        let c = abs(u - Int(prev[index + 1])) + abs(v - Int(prev[index + 2]))
                                                        let change = l >= 13 || c >= 12 ? 2 : max(l, c) >= 8 ? 1 : -1
                                                        outsideStreak = max(0, outsideStreak + change)
                                                        if outsideStreak >= 5 { outsideMotion = true }
                                                        if l >= 13 || c >= 12 {
                                                            outsideChanged += 1
                                                            if outsideChanged >= 8 { outsideMotion = true }
                                                        }
                                                        if tileDisjoint {
                                                            sumLuma += luma
                                                            sumOld += old
                                                        }
                                                    }
                                                }
                                                index += 3
                                            }
                                            if outsideMotion {
                                                compare = false
                                            } else if tileDisjoint {
                                                var acc = tileStartRow ? SIMD4<Int>.zero : blk[slot]
                                                acc.x &+= sumLuma
                                                acc.z &+= sumOld
                                                blk[slot] = acc
                                                if tileEndRow && abs(acc.x - acc.z) > maximumDrift {
                                                    outsideMotion = true
                                                    compare = false
                                                }
                                            }
                                        }
                                        continue
                                    }
                                    if mask == nil {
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
                                                        compare = false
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
                                                    compare = false
                                                }
                                            }
                                        }
                                        continue
                                    }
                                    for slot in 0..<4 {
                                        var block = SIMD4<Int>.zero
                                        var chromaBlock = SIMD2<Int>.zero
                                        let colBase = slot * tileWidth
                                        for offset in 0..<tileWidth {
                                            let i = colBase + offset
                                            let x = xs[i]
                                            let sum = Int(first[x]) + Int(first[x + 1]) + Int(second[x]) + Int(second[x + 1])
                                            let luma = (sum + 2) >> 2
                                            let u = Int(chroma[x])
                                            let v = Int(chroma[x + 1])
                                            cur[index] = UInt8(luma)
                                            cur[index + 1] = UInt8(u)
                                            cur[index + 2] = UInt8(v)
                                            if compare {
                                                let old = Int(prev[index])
                                                let du = u - Int(prev[index + 1])
                                                let dv = v - Int(prev[index + 2])
                                                let l = abs(luma - old)
                                                let c = abs(du) + abs(dv)
                                                let change = l >= 13 || c >= 12 ? 2 : max(l, c) >= 8 ? 1 : -1
                                                if match {
                                                    changes = max(0, changes + change)
                                                    if changes >= 5 {
                                                        match = false
                                                        if mask == nil || outsideMotion { compare = false }
                                                    }
                                                }
                                                if let mask, !outsideMotion {
                                                    if rowInMask && i >= mask.colStart && i < mask.colEnd {
                                                        outsideStreak = 0
                                                    } else {
                                                        outsideStreak = max(0, outsideStreak + change)
                                                        if outsideStreak >= 5 { outsideMotion = true }
                                                        if l >= 13 || c >= 12 {
                                                            outsideChanged += 1
                                                            if outsideChanged >= 8 { outsideMotion = true }
                                                        }
                                                        if outsideMotion && !match { compare = false }
                                                    }
                                                }
                                                if compare {
                                                    block &+= SIMD4(luma, luma * luma, old, old * old)
                                                    chromaBlock &+= SIMD2(du, dv)
                                                }
                                            }
                                            index += 3
                                        }
                                        if compare {
                                            if !tileStartRow {
                                                block &+= blk[slot]
                                                chromaBlock &+= cblk[slot]
                                            }
                                            blk[slot] = block
                                            cblk[slot] = chromaBlock
                                            if tileEndRow {
                                                let drifted = abs(block.x - block.z) > maximumDrift
                                                if match && Self.tileChanged(block, chroma: chromaBlock) {
                                                    match = false
                                                    if mask == nil || outsideMotion { compare = false }
                                                }
                                                if let mask, !outsideMotion, drifted {
                                                    let c0 = colBase
                                                    let c1 = c0 + tileWidth
                                                    if c1 <= mask.colStart || c0 >= mask.colEnd || tileRowEnd <= mask.rowStart || tileRowStart >= mask.rowEnd {
                                                        outsideMotion = true
                                                        if !match { compare = false }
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
            }
        }
        if !gating {
            swap(&previous, &current)
            orientation = image.orientation
            previousSize = size
            stillSince = now
            checkedAt = now
            return Scan(unchanged: false, outsideMotion: outsideMotion, valid: true)
        }
        if !match { stillSince = now }
        if !match || now - checkedAt >= 0.96 {
            swap(&previous, &current)
            orientation = image.orientation
            previousSize = size
            checkedAt = now
            return Scan(unchanged: false, outsideMotion: true, valid: true)
        }
        return Scan(unchanged: now - stillSince >= 0.29, outsideMotion: false, valid: true)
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

struct HandCrop: Equatable, Sendable {
    let rawPixels: CGRect
    let oriented: CGRect
    let gridMask: EmptyFrameSearch.GridMask

    func mapPoint(_ point: CGPoint) -> CGPoint {
        CGPoint(
            x: Double(oriented.minX) + Double(point.x) * Double(oriented.width),
            y: Double(oriented.minY) + Double(point.y) * Double(oriented.height)
        )
    }

    func touchesInternalEdge(_ points: [CGPoint], margin: Double = 0.05) -> Bool {
        let eps = 0.002
        let minX = Double(oriented.minX), maxX = Double(oriented.maxX)
        let minY = Double(oriented.minY), maxY = Double(oriented.maxY)
        for p in points {
            let x = Double(p.x), y = Double(p.y)
            if minX > eps && x < minX + margin { return true }
            if maxX < 1 - eps && x > maxX - margin { return true }
            if minY > eps && y < minY + margin { return true }
            if maxY < 1 - eps && y > maxY - margin { return true }
        }
        return false
    }
}

struct HandRegion: Sendable {
    private static let maxGap: TimeInterval = 0.08
    private static let maxFullInterval: TimeInterval = 0.12
    private static let maxCroppedStreak = 3
    private static let minSpan = 0.42
    private static let baseMargin = 0.14
    private static let spanMargin = 0.70
    private static let shiftMargin = 0.50
    private static let maxAreaRatio = 0.70
    private static let maxPixelRatio = 0.72
    private static let maxSpeed = 3.5

    let time: TimeInterval
    let bounds: CGRect
    let palm: SIMD2<Double>
    let width: Double
    let velocity: SIMD2<Double>
    let orientation: CGImagePropertyOrientation
    let extent: CGSize
    let lastFullFrame: TimeInterval
    let croppedStreak: Int

    static func orientedToRaw(_ rect: CGRect, orientation: CGImagePropertyOrientation) -> CGRect {
        let x0 = Double(rect.minX), x1 = Double(rect.maxX)
        let y0 = Double(rect.minY), y1 = Double(rect.maxY)
        switch orientation {
        case .up:
            return CGRect(x: x0, y: y0, width: x1 - x0, height: y1 - y0)
        case .upMirrored:
            return CGRect(x: 1 - x1, y: y0, width: x1 - x0, height: y1 - y0)
        case .down:
            return CGRect(x: 1 - x1, y: 1 - y1, width: x1 - x0, height: y1 - y0)
        case .downMirrored:
            return CGRect(x: x0, y: 1 - y1, width: x1 - x0, height: y1 - y0)
        case .leftMirrored:
            return CGRect(x: 1 - y1, y: 1 - x1, width: y1 - y0, height: x1 - x0)
        case .right:
            return CGRect(x: 1 - y1, y: x0, width: y1 - y0, height: x1 - x0)
        case .rightMirrored:
            return CGRect(x: y0, y: x0, width: y1 - y0, height: x1 - x0)
        case .left:
            return CGRect(x: y0, y: 1 - x1, width: y1 - y0, height: x1 - x0)
        @unknown default:
            return CGRect(x: 0, y: 0, width: 1, height: 1)
        }
    }

    static func rawToOriented(_ rect: CGRect, orientation: CGImagePropertyOrientation) -> CGRect {
        let u0 = Double(rect.minX), u1 = Double(rect.maxX)
        let v0 = Double(rect.minY), v1 = Double(rect.maxY)
        switch orientation {
        case .up:
            return CGRect(x: u0, y: v0, width: u1 - u0, height: v1 - v0)
        case .upMirrored:
            return CGRect(x: 1 - u1, y: v0, width: u1 - u0, height: v1 - v0)
        case .down:
            return CGRect(x: 1 - u1, y: 1 - v1, width: u1 - u0, height: v1 - v0)
        case .downMirrored:
            return CGRect(x: u0, y: 1 - v1, width: u1 - u0, height: v1 - v0)
        case .leftMirrored:
            return CGRect(x: 1 - v1, y: 1 - u1, width: v1 - v0, height: u1 - u0)
        case .right:
            return CGRect(x: v0, y: 1 - u1, width: v1 - v0, height: u1 - u0)
        case .rightMirrored:
            return CGRect(x: v0, y: u0, width: v1 - v0, height: u1 - u0)
        case .left:
            return CGRect(x: 1 - v1, y: u0, width: v1 - v0, height: u1 - u0)
        @unknown default:
            return CGRect(x: 0, y: 0, width: 1, height: 1)
        }
    }

    static func updated(from previous: HandRegion?, bounds: CGRect, palm: SIMD2<Double>, width: Double,
                        orientation: CGImagePropertyOrientation, extent: CGSize,
                        at now: TimeInterval, fullFrame: Bool) -> HandRegion {
        var velocity = SIMD2<Double>.zero
        var lastFull = now
        var streak = 0
        if let previous, previous.orientation == orientation, previous.extent == extent {
            let dt = now - previous.time
            if dt > 0 && dt <= 0.12 {
                let raw = (palm - previous.palm) / dt
                let speed = (raw.x * raw.x + raw.y * raw.y).squareRoot()
                velocity = speed > maxSpeed ? raw * (maxSpeed / speed) : raw
            }
            if !fullFrame {
                lastFull = previous.lastFullFrame
                streak = previous.croppedStreak + 1
            }
        }
        return HandRegion(time: now, bounds: bounds, palm: palm, width: width, velocity: velocity,
                          orientation: orientation, extent: extent, lastFullFrame: lastFull, croppedStreak: streak)
    }

    func proposal(for image: FrontImage, extent: CGRect, at now: TimeInterval) -> HandCrop? {
        guard now.isFinite, extent.minX.isFinite, extent.minY.isFinite,
              extent.width.isFinite, extent.height.isFinite,
              extent.width >= 128, extent.height >= 128,
              extent.width <= 16384, extent.height <= 16384,
              orientation == image.orientation, self.extent == extent.size else { return nil }
        let dt = now - time
        guard dt > 0, dt <= Self.maxGap,
              croppedStreak < Self.maxCroppedStreak,
              now - lastFullFrame < Self.maxFullInterval else { return nil }
        let shiftX = velocity.x * dt
        let shiftY = velocity.y * dt
        let bMinX = Double(bounds.minX), bMaxX = Double(bounds.maxX)
        let bMinY = Double(bounds.minY), bMaxY = Double(bounds.maxY)
        let uMinX = min(bMinX, bMinX + shiftX)
        let uMaxX = max(bMaxX, bMaxX + shiftX)
        let uMinY = min(bMinY, bMinY + shiftY)
        let uMaxY = max(bMaxY, bMaxY + shiftY)
        let aspect = image.heightOverWidth.isFinite && image.heightOverWidth > 0.2 ? image.heightOverWidth : 1
        let spanX = max(Double(bounds.width), width * 2.2)
        let spanY = max(Double(bounds.height), width * 2.2 / aspect)
        let padX = max(Self.baseMargin, spanX * Self.spanMargin) + abs(shiftX) * Self.shiftMargin
        let padY = max(Self.baseMargin, spanY * Self.spanMargin) + abs(shiftY) * Self.shiftMargin
        let (ox0, ox1) = Self.clampSpan(uMinX - padX, uMaxX + padX, minimum: Self.minSpan)
        let (oy0, oy1) = Self.clampSpan(uMinY - padY, uMaxY + padY, minimum: Self.minSpan)
        let ow = ox1 - ox0, oh = oy1 - oy0
        guard ow > 0, oh > 0, ow * oh < Self.maxAreaRatio else { return nil }
        let rawNormalized = Self.orientedToRaw(CGRect(x: ox0, y: oy0, width: ow, height: oh), orientation: image.orientation)
        let fullW = Double(extent.width), fullH = Double(extent.height)
        let w = Int(fullW.rounded(.down)) & ~1
        let h = Int(fullH.rounded(.down)) & ~1
        guard w >= 128, h >= 128 else { return nil }
        let x0 = max(0, Int((Double(rawNormalized.minX) * Double(w)).rounded(.down)) & ~1)
        let y0 = max(0, Int((Double(rawNormalized.minY) * Double(h)).rounded(.down)) & ~1)
        let x1 = min(w, (Int((Double(rawNormalized.maxX) * Double(w)).rounded(.up)) + 1) & ~1)
        let y1 = min(h, (Int((Double(rawNormalized.maxY) * Double(h)).rounded(.up)) + 1) & ~1)
        let rw = x1 - x0, rh = y1 - y0
        guard rw >= 64, rh >= 64, Double(rw * rh) < Double(w * h) * Self.maxPixelRatio else { return nil }
        let u0 = Double(x0) / fullW
        let u1 = Double(x1) / fullW
        let v0 = Double(y0) / fullH
        let v1 = Double(y1) / fullH
        let effectiveOriented = Self.rawToOriented(CGRect(x: u0, y: v0, width: u1 - u0, height: v1 - v0), orientation: image.orientation)
        let rawPixels = CGRect(x: Double(extent.minX) + Double(x0), y: Double(extent.minY) + Double(y0),
                               width: Double(rw), height: Double(rh))
        let cols = EmptyFrameSearch.columns, rows = EmptyFrameSearch.rows
        let colStart = x0 == 0 ? 0 : min(cols, Int((u0 * Double(cols)).rounded(.up)) + 1)
        let colEnd = x1 == w ? cols : max(colStart, Int((u1 * Double(cols)).rounded(.down)) - 1)
        let rowStart = y1 == h ? 0 : min(rows, Int(((1 - v1) * Double(rows)).rounded(.up)) + 1)
        let rowEnd = y0 == 0 ? rows : max(rowStart, Int(((1 - v0) * Double(rows)).rounded(.down)) - 1)
        let mask = EmptyFrameSearch.GridMask(colStart: colStart, colEnd: colEnd, rowStart: rowStart, rowEnd: rowEnd)
        return HandCrop(rawPixels: rawPixels, oriented: effectiveOriented, gridMask: mask)
    }

    private static func clampSpan(_ low: Double, _ high: Double, minimum: Double) -> (Double, Double) {
        var a = low, b = high
        if b - a < minimum {
            let center = (a + b) * 0.5
            a = center - minimum * 0.5
            b = center + minimum * 0.5
        }
        if a < 0 {
            b = min(1, b - a)
            a = 0
        }
        if b > 1 {
            a = max(0, a - (b - 1))
            b = 1
        }
        return (a, b)
    }
}

actor HandVision {
    typealias InferenceAudit = @Sendable ([VNHumanHandPoseObservation]) throws -> Void

    private struct TrackedSample {
        let bounds: CGRect
        let palm: SIMD2<Double>
        let width: Double
        let shape: HandShape
    }

    private var searcher = EmptyFrameSearch()
    private var region: HandRegion?
    private let request: VNDetectHumanHandPoseRequest
    private let context: CIContext?
    private let audit: InferenceAudit?
    private let trackRegion = LandscapeK5.launch.enabled("HANDREGION")

    let route: String
    init(audit: InferenceAudit? = nil) {
        let detect = VNDetectHumanHandPoseRequest()
        detect.maximumHandCount = 2
        let routeChoice = ProcessInfo.processInfo.environment["LANDSCAPE_ROUTE"] ?? "default"
        let sharedContext = LandscapeK5.launch.enabled("VISIONCTX")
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
        context = sharedContext ? CIContext() : nil
        route = selected + (context == nil ? "" : ".ctx")
    }

    func observe(_ captured: CIImage, image: FrontImage, search: TimeInterval? = nil,
                 at timestamp: TimeInterval? = nil, reset: Bool = false) throws -> HandObservation {
        if reset { resetState() }
        try Task.checkCancellation()
        let now = timestamp ?? search
        let crop: HandCrop?
        if let search {
            region = nil
            let probe = searcher.scan(captured.pixelBuffer, image: image, at: search, gating: true, mask: nil)
            if probe.unchanged {
                return HandObservation([], image: image, acquisition: .gated)
            }
            crop = nil
        } else {
            let candidate = now.flatMap { region?.proposal(for: image, extent: captured.extent, at: $0) }
            let probe = searcher.scan(captured.pixelBuffer, image: image, at: now, gating: false, mask: candidate?.gridMask)
            crop = (probe.valid && !probe.outsideMotion) ? candidate : nil
        }
        var acquisition: HandObservation.Acquisition = crop == nil ? .full : .cropped
        var usedFullFrame = crop == nil
        var extracted: (shapes: [HandShape], tracked: TrackedSample?, edgeClip: Bool)
        if let crop {
            let input = captured
                .cropped(to: crop.rawPixels)
                .transformed(by: CGAffineTransform(translationX: -crop.rawPixels.minX, y: -crop.rawPixels.minY))
            let observations = try track(input, orientation: image.orientation)
            extracted = extract(from: observations, image: image, crop: crop)
            if observations.isEmpty || observations.count > 1 || extracted.edgeClip {
                try Task.checkCancellation()
                let fullObservations = try track(captured, orientation: image.orientation)
                extracted = extract(from: fullObservations, image: image, crop: nil)
                acquisition = .recovered
                usedFullFrame = true
            }
        } else {
            let observations = try track(captured, orientation: image.orientation)
            extracted = extract(from: observations, image: image, crop: nil)
        }
        if search != nil && !extracted.shapes.isEmpty { searcher.invalidate() }
        if let now, let tracked = extracted.tracked, Self.trackable(tracked.shape) {
            region = HandRegion.updated(from: region, bounds: tracked.bounds, palm: tracked.palm,
                                        width: tracked.width, orientation: image.orientation,
                                        extent: captured.extent.size, at: now, fullFrame: usedFullFrame)
        } else {
            region = nil
        }
        return HandObservation(extracted.shapes, image: image, acquisition: acquisition)
    }

    func inspect(_ captured: CIImage, image: FrontImage) throws -> HandObservation {
        try Task.checkCancellation()
        let observations = try perform(captured, orientation: image.orientation)
        return HandObservation(extract(from: observations, image: image, crop: nil).shapes, image: image)
    }

    private func resetState() {
        searcher.invalidate()
        region = nil
    }

    private func track(_ input: CIImage, orientation: CGImagePropertyOrientation) throws -> [VNHumanHandPoseObservation] {
        do {
            return try perform(input, orientation: orientation)
        } catch {
            resetState()
            throw error
        }
    }

    private func perform(_ input: CIImage, orientation: CGImagePropertyOrientation) throws -> [VNHumanHandPoseObservation] {
        if let context {
            try VNImageRequestHandler(ciImage: input, orientation: orientation, options: [.ciContext: context]).perform([request])
        } else {
            try VNImageRequestHandler(ciImage: input, orientation: orientation).perform([request])
        }
        let observations = request.results ?? []
        try audit?(observations)
        return observations
    }

    private func extract(from observations: [VNHumanHandPoseObservation], image: FrontImage,
                         crop: HandCrop?) -> (shapes: [HandShape], tracked: TrackedSample?, edgeClip: Bool) {
        var tracked: TrackedSample?
        var edgeClip = false
        let locateRegion = trackRegion && observations.count == 1
        let shapes = observations.map { hand in
            var points = [CGPoint]()
            if locateRegion { points.reserveCapacity(21) }
            var wrist: CGPoint?
            var indexMCP: CGPoint?
            var littleMCP: CGPoint?
            let shape = HandShape { name in
                guard let point = try? hand.recognizedPoint(name), point.confidence >= 0.5,
                      (0...1).contains(point.location.x), (0...1).contains(point.location.y) else { return nil }
                let mapped = crop?.mapPoint(point.location) ?? point.location
                if locateRegion {
                    points.append(mapped)
                    switch name {
                    case .wrist: wrist = mapped
                    case .indexMCP: indexMCP = mapped
                    case .littleMCP: littleMCP = mapped
                    default: break
                    }
                }
                return image.joint(mapped)
            }
            if locateRegion {
                if let crop {
                    switch shape {
                    case .unknown, .partial:
                        if points.isEmpty || crop.touchesInternalEdge(points, margin: 0.12) { edgeClip = true }
                    default:
                        if crop.touchesInternalEdge(points) { edgeClip = true }
                    }
                }
                if let wrist, let indexMCP, let littleMCP, !points.isEmpty {
                    var minX = Double(points[0].x), maxX = minX
                    var minY = Double(points[0].y), maxY = minY
                    for p in points.dropFirst() {
                        let x = Double(p.x), y = Double(p.y)
                        if x < minX { minX = x }
                        if x > maxX { maxX = x }
                        if y < minY { minY = y }
                        if y > maxY { maxY = y }
                    }
                    let knuckles = SIMD2((Double(indexMCP.x) + Double(littleMCP.x)) * 0.5,
                                         (Double(indexMCP.y) + Double(littleMCP.y)) * 0.5)
                    let palm = (knuckles + SIMD2(Double(wrist.x), Double(wrist.y))) * 0.5
                    let dx = Double(indexMCP.x - littleMCP.x)
                    let dy = Double(indexMCP.y - littleMCP.y) * image.heightOverWidth
                    let width = (dx * dx + dy * dy).squareRoot()
                    let bounds = CGRect(x: minX, y: minY, width: maxX - minX, height: maxY - minY)
                    tracked = TrackedSample(bounds: bounds, palm: palm, width: width, shape: shape)
                }
            }
            return shape
        }
        return (shapes, tracked, edgeClip)
    }

    private static func trackable(_ shape: HandShape) -> Bool {
        switch shape {
        case .open, .point, .pinch, .curling, .flexed: return true
        default: return false
        }
    }
}
