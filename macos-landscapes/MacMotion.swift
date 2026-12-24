import CoreVideo
import Foundation
import simd

struct MacDepthSamples {
    private var previous: (z: Float, time: Double)?
    private var steps = [Float]()
    private var intervals = [Double]()

    mutating func record(_ z: Float?, at time: Double) {
        guard let z, z.isFinite, time.isFinite else {
            previous = nil
            return
        }
        if let previous {
            guard time > previous.time else { return }
            let span = time - previous.time
            if span <= 0.15 {
                steps.append(abs(z - previous.z) * 1000)
                intervals.append(span * 1000)
            }
        }
        previous = (z, time)
    }

    mutating func take() -> (count: Int, p95: Float, peak: Float, interval: Double)? {
        guard !steps.isEmpty else { return nil }
        steps.sort()
        intervals.sort()
        defer {
            steps.removeAll(keepingCapacity: true)
            intervals.removeAll(keepingCapacity: true)
        }
        return (steps.count, steps[steps.count * 95 / 100], steps[steps.count - 1], intervals[steps.count / 2])
    }
}

struct MacMotionSequence {
    static let longestStep = 0.105

    private struct Reading {
        let image: MacMotionImage
        let face: MacFace
        let time: Double
        var fieldOfView: Float?

        func supportsRecovery(at time: Double, fieldOfView: Float) -> Bool {
            self.fieldOfView == fieldOfView && time > self.time && time - self.time <= 0.5
        }
    }

    private var previous: Reading?
    private var interrupted: Reading?
    private var velocity = Pixel.zero
    private var confirmed: Double = 0
    private(set) var generation = 0
    private var lateralError = Pixel.zero
    private var scaleError: Float = 0
    private var referenceShape: Pixel?
    private var samples = [Float]()

    mutating func discardReference() {
        interrupted = nil
        previous?.fieldOfView = nil
    }

    mutating func reset() {
        let next = generation &+ 1
        self = Self()
        generation = next
    }

    mutating func acquire(_ face: MacFace, in image: MacMotionImage, at time: Double, fieldOfView: Float? = nil) {
        var target = face
        if let old = interrupted, let fieldOfView, old.supportsRecovery(at: time, fieldOfView: fieldOfView),
           let fit = old.image.follow(old.face, to: image, fieldOfView: fieldOfView, observation: face) {
            target = fit.recoverDepth(of: face)
        }
        reset()
        confirmed = time
        if let shape = face.proportions {
            referenceShape = Pixel(shape.x, shape.y * target.center.z / face.center.z)
        }
        previous = Reading(image: image, face: target, time: time, fieldOfView: fieldOfView)
    }

    private mutating func depthDrift(_ shape: Pixel?, scale: Float) -> Float? {
        let range: ClosedRange<Float> = 0.7...1.4
        guard let shape, let referenceShape else {
            guard range.contains(scale) else { return nil }
            if let shape {
                referenceShape = Pixel(shape.x, shape.y / scale)
                return 0
            }
            return referenceShape == nil ? scale - 1 : 0
        }
        let vertical = scale * referenceShape.y / shape.y
        guard vertical.isFinite, vertical > 0 else { return nil }
        guard range.contains(scale) || (range.contains(vertical) && range.contains(sqrt(scale * vertical))) else {
            return nil
        }
        let widthChange = scale - 1, heightChange = vertical - 1
        guard widthChange * heightChange > 0 else { return 0 }
        let common = abs(widthChange) < abs(heightChange) ? widthChange : heightChange
        let skew = scale * (shape.x - referenceShape.x) / shape.y
        let deformation = Pixel(skew, scale - vertical)
        let signal = common * common
        return common * (signal / (signal + simd_length_squared(deformation)))
    }

    mutating func verify(_ measured: MacFace, against estimate: MacFace, at time: Double) {
        guard time >= confirmed else { return }
        let p = estimate.center, q = measured.center
        let scale = q.z / p.z
        let residual = Pixel(q.x, q.y) / scale - Pixel(p.x, p.y)
        guard simd_length(residual) < 0.053, let drift = depthDrift(measured.proportions, scale: scale) else { return }
        confirmed = time
        lateralError = 0.5 * lateralError + 0.5 * residual
        if samples.count == 9 { samples.removeFirst() }
        samples.append(drift)
        guard samples.count >= 5 else { return }
        let center = samples.sorted()[samples.count / 2]
        let scatter = samples.map { abs($0 - center) }.sorted()[samples.count / 2]
        let quiet = max(0.007, 2 * scatter)
        scaleError = center > quiet ? center - quiet : min(0, center + quiet)
    }

    mutating func follow(_ image: MacMotionImage, at time: Double, fieldOfView: Float) -> MacMotionFit? {
        guard let old = previous else {
            if interrupted?.supportsRecovery(at: time, fieldOfView: fieldOfView) == false { interrupted = nil }
            return nil
        }
        let elapsed = Float(time - old.time)
        guard time > old.time, time - confirmed <= 0.36, time - old.time <= Self.longestStep,
              let fit = old.image.follow(old.face, to: image, fieldOfView: fieldOfView, guess: velocity * elapsed) else {
            reset()
            if old.supportsRecovery(at: time, fieldOfView: fieldOfView) { interrupted = old }
            return nil
        }
        velocity = fit.displacement / elapsed
        let center = fit.face.center
        let correction = lateralError * (1 - exp(-elapsed / 0.3))
        let shift = min(0.00045, max(-0.00045, scaleError * elapsed / 1.25))
        let corrected = center * (1 + shift) + SIMD3(correction, 0)
        lateralError -= correction
        scaleError -= shift
        previous = Reading(image: image, face: fit.face.placed(at: corrected), time: time, fieldOfView: old.fieldOfView)
        return fit
    }

    var viewer: MacFace? { previous?.face }
}
private typealias Pixel = SIMD2<Float>

private struct GrayPlane {
    let width: Int
    let height: Int
    let data: [UInt8]

    func half() -> Self {
        let w = width / 2, h = height / 2
        var smaller = [UInt8](repeating: 0, count: w * h)
        for y in 0..<h {
            for x in 0..<w {
                let i = (y * width + x) * 2
                let upper = Int(data[i]) + Int(data[i + 1])
                let lower = Int(data[i + width]) + Int(data[i + width + 1])
                smaller[y * w + x] = UInt8((upper + lower + 2) >> 2)
            }
        }
        return Self(width: w, height: h, data: smaller)
    }

    func contains(_ p: Pixel, inset: Int) -> Bool {
        p.x >= Float(inset) && p.y >= Float(inset) &&
        p.x < Float(width - inset - 1) && p.y < Float(height - inset - 1)
    }

    func value(_ p: Pixel) -> Float {
        let x = Int(p.x), y = Int(p.y)
        let i = y * width + x
        let u = p.x - Float(x), v = p.y - Float(y)
        let top = Float(data[i]) * (1 - u) + Float(data[i + 1]) * u
        let bottom = Float(data[i + width]) * (1 - u) + Float(data[i + width + 1]) * u
        return top * (1 - v) + bottom * v
    }
}

struct MacMotionImage {
    private let planes: [GrayPlane]
    let size: SIMD2<Float>

    init?(buffer: CVPixelBuffer) {
        let w = CVPixelBufferGetWidth(buffer), h = CVPixelBufferGetHeight(buffer)
        guard w >= 128, h >= 128, CVPixelBufferLockBaseAddress(buffer, .readOnly) == kCVReturnSuccess else { return nil }
        defer { CVPixelBufferUnlockBaseAddress(buffer, .readOnly) }
        let format = CVPixelBufferGetPixelFormatType(buffer)
        let bgra = format == kCVPixelFormatType_32BGRA
        guard bgra || format == kCVPixelFormatType_420YpCbCr8BiPlanarFullRange ||
              format == kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange else { return nil }
        let stride = bgra ? CVPixelBufferGetBytesPerRow(buffer) : CVPixelBufferGetBytesPerRowOfPlane(buffer, 0)
        let base = bgra ? CVPixelBufferGetBaseAddress(buffer) : CVPixelBufferGetBaseAddressOfPlane(buffer, 0)
        guard let base, stride >= w * (bgra ? 4 : 1) else { return nil }
        let bytes = base.assumingMemoryBound(to: UInt8.self)
        let width = w / 2, height = h / 2
        var data = [UInt8](repeating: 0, count: width * height)
        for y in 0..<height {
            let row = bytes + (h - 2 - y * 2) * stride
            for x in 0..<width {
                let i = x * (bgra ? 8 : 2)
                func luma(_ j: Int) -> Int {
                    if !bgra { return Int(row[j]) }
                    let red = 54 * Int(row[j + 2]), green = 183 * Int(row[j + 1])
                    return (red + green + 19 * Int(row[j])) >> 8
                }
                let next = i + (bgra ? 4 : 1)
                let first = luma(i) + luma(next)
                let second = luma(i + stride) + luma(next + stride)
                data[y * width + x] = UInt8((first + second + 2) >> 2)
            }
        }
        self.init(width: width, height: height, data: data)
    }

    init(width: Int, height: Int, data: [UInt8]) {
        precondition(width >= 64 && height >= 64 && data.count == width * height)
        let base = GrayPlane(width: width, height: height, data: data)
        let half = base.half(), quarter = half.half()
        size = Pixel(Float(width), Float(height))
        planes = [half, quarter, quarter.half()]
    }

    private func track(_ point: Pixel, displacement: Pixel, to image: Self, level: Int) -> Pixel? {
        let radius = 4, side = 9
        let deepest = Float(1 << level)
        var movement = displacement / deepest
        return withUnsafeTemporaryAllocation(of: SIMD4<Float>.self, capacity: side * side) { patch -> Pixel? in
            for step in stride(from: level, through: 1, by: -1) {
                let a = planes[step - 1], b = image.planes[step - 1]
                let p = (point + 0.5) / Float(1 << step) - 0.5
                var q = p + movement
                guard a.contains(p, inset: radius + 1) else { return nil }
                var xx: Float = 0, xy: Float = 0, yy: Float = 0
                var sx: Float = 0, sy: Float = 0
                let area = Float(side * side)
                for v in -radius...radius {
                    for u in -radius...radius {
                        let at = p + Pixel(Float(u), Float(v))
                        let gx = (a.value(at + Pixel(1,0)) - a.value(at - Pixel(1,0))) * 0.5
                        let gy = (a.value(at + Pixel(0,1)) - a.value(at - Pixel(0,1))) * 0.5
                        patch[(v + radius) * side + u + radius] = SIMD4(gx, gy, a.value(at), 0)
                        xx += gx * gx
                        xy += gx * gy
                        yy += gy * gy
                        sx += gx
                        sy += gy
                    }
                }
                xx -= sx * sx / area
                xy -= sx * sy / area
                yy -= sy * sy / area
                let det = xx * yy - xy * xy
                if det > area * (xx + yy) {
                    for _ in 0..<7 {
                        guard b.contains(q, inset: radius) else { return nil }
                        var dx: Float = 0, dy: Float = 0, sum: Float = 0, squared: Float = 0
                        for v in -radius...radius {
                            for u in -radius...radius {
                                let t = patch[(v + radius) * side + u + radius]
                                let error = t.z - b.value(q + Pixel(Float(u), Float(v)))
                                sum += error
                                squared += error * error
                                dx += error * t.x
                                dy += error * t.y
                            }
                        }
                        dx -= sum * sx / area
                        dy -= sum * sy / area
                        let update = Pixel(yy * dx - xy * dy, xx * dy - xy * dx) / det
                        if step == 1 && squared - sum * sum / area > 2 * (xx + yy) + area * 36 { return nil }
                        q += update
                        if simd_length_squared(update) < 0.0009 { break }
                    }
                } else if step == 1 { return nil }
                movement = (q - p) * 2
            }
            return movement
        }
    }

    func follow(_ prior: MacFace, to next: Self, fieldOfView: Float, guess: SIMD2<Float> = .zero,
                observation: MacFace? = nil) -> MacMotionFit? {
        guard size == next.size else { return nil }
        let d = -prior.center.z
        let focal = size.x * 0.5 / tan(fieldOfView * .pi / 360)
        let span = MacFace.interPupilMeters * focal / d
        guard span.isFinite, span >= 12 else { return nil }
        let center = size * 0.5 - 0.5
        let eye = center + Pixel(prior.center.x, prior.center.y) * (focal / d)
        var translation = guess
        var scale: Float = 1
        if let observation {
            let distance = -observation.center.z
            scale = d / distance
            guard scale.isFinite, scale > 0 else { return nil }
            let observed = Pixel(observation.center.x, observation.center.y)
            translation = center + observed * (focal / distance) - eye
        }
        let level = span > 51 ? 3 : 2
        var matches = [MacMotionFit.Match]()
        for y in -3...3 {
            for x in -4...4 {
                let offset = Pixel(Float(x), Float(y)) * (span * 0.18)
                let start = eye + offset
                let projected = translation + offset * (scale - 1)
                guard let movement = track(start, displacement: projected, to: next, level: level) else { continue }
                if observation != nil {
                    guard let backward = next.track(start + movement, displacement: -movement, to: self, level: level),
                          simd_length(movement + backward) <= max(0.75, 0.008 * span) else { continue }
                    matches.append(.init(point: offset * scale, motion: movement - projected))
                } else {
                    matches.append(.init(point: offset, motion: movement))
                }
            }
        }
        return MacMotionFit(prior: observation ?? prior, focal: focal, matches: matches)
    }
}

struct MacMotionFit {
    struct Match {
        let point: SIMD2<Float>
        let motion: SIMD2<Float>
    }
    let face: MacFace
    let origin: SIMD3<Float>
    let focalLength: Float
    let span: Float
    let displacement: SIMD2<Float>
    let inliers: Int
    let residual: Float

    private static func residualLimit(_ span: Float) -> Float { max(0.9, span * 0.036) }

    func recoverDepth(of observation: MacFace) -> MacFace {
        let center = observation.center
        let shift = face.center.z / center.z - 1
        let uncertainty = max(residual, 0.5) / span
        let signal = shift * shift / (shift * shift + uncertainty * uncertainty)
        let noise = residual / Self.residualLimit(span)
        return observation.placed(at: center * (1 + signal * shift / (1 + noise * noise)))
    }

    init?(prior: MacFace, focal: Float, matches: [Match]) {
        guard matches.count >= 9 else { return nil }
        let distance = -prior.center.z, span = MacFace.interPupilMeters * focal / distance
        func median(_ list: [Float]) -> Float { list.sorted()[list.count / 2] }
        var move = Pixel(median(matches.map(\.motion.x)), median(matches.map(\.motion.y)))
        var change = Pixel.zero, turn = Pixel.zero
        let residualMultiplier: Float = 2.5
        var accepted = [Match]()
        func remainder(_ m: Match) -> Pixel {
            let p = m.point
            return m.motion - move - p * change - Pixel(p.y, p.x) * turn
        }
        func error(_ m: Match) -> Float { simd_length(remainder(m)) }
        for pass in 0..<3 {
            let tolerance = pass == 0 ? max(2.0, span * 0.14) : max(0.65, median(matches.map(error)) * residualMultiplier)
            accepted = matches.filter { error($0) <= tolerance }
            let kept = accepted.count
            guard kept >= 9, kept * 2 >= matches.count else { return nil }
            let weight = 1 / Float(kept)
            let center = accepted.reduce(Pixel.zero) { $0 + $1.point } * weight
            let mean = accepted.reduce(Pixel.zero) { $0 + $1.motion } * weight
            var xx: Float = 0, xy: Float = 0, yy: Float = 0
            var mx = Pixel.zero, my = Pixel.zero
            for m in accepted {
                let p = m.point - center
                xx += p.x * p.x
                xy += p.x * p.y
                yy += p.y * p.y
                mx += p.x * (m.motion - mean)
                my += p.y * (m.motion - mean)
            }
            let det = xx * yy - xy * xy
            guard det > span * span * 0.015 * (xx + yy) * Float(kept) else { return nil }
            let ax = (mx * yy - my * xy) / det
            let ay = (my * xx - mx * xy) / det
            change = Pixel(ax.x, ay.y)
            turn = Pixel(ay.x, ax.y)
            move = mean - ax * center.x - ay * center.y
        }
        let typical = median(matches.map(error))
        guard typical < Self.residualLimit(span), simd_length(move) < span * 0.82 else { return nil }
        let meanScale = 0.5 * simd_length(Pixel(2 + change.x + change.y, turn.x - turn.y))
        let anisotropy = 0.5 * simd_length(Pixel(change.x - change.y, turn.x + turn.y))
        let low = abs(meanScale - anisotropy) - 1
        let high = meanScale + anisotropy - 1
        let shared = max(0, low) + min(0, high)
        let agreement = max(0, 1 - (high - low) * span / max(0.8, typical * 3))
        var expansion = shared + agreement * (0.5 * (low + high) - shared)
        let ray = Pixel(prior.center.x, prior.center.y) / distance
        let nextRay = ray + move / focal
        func transverseExpansion(_ normal: Pixel) -> Float {
            let x = simd_dot(normal, Pixel(1 + change.x, turn.y))
            let y = simd_dot(normal, Pixel(turn.x, 1 + change.y))
            let before = SIMD3(x, y, simd_dot(ray, Pixel(x, y)))
            let after = SIMD3(normal, simd_dot(nextRay, normal))
            return sqrt(simd_length_squared(before) / simd_length_squared(after)) - 1
        }
        let parallax = simd_length(move) * span / focal
        let stretch = (high - low) * span
        let uncertainty = stretch * stretch + typical * typical
        if parallax * parallax > uncertainty {
            let across = transverseExpansion(Pixel(-move.y, move.x))
            expansion += (1 - uncertainty / (parallax * parallax)) * (across - expansion)
        }
        var scatter = Pixel.zero
        var cross: Float = 0
        var sum = Pixel.zero, curvature = Pixel.zero
        var radii: Float = 0, fourthMoment: Float = 0
        let limit = typical * residualMultiplier
        for match in accepted {
            var r = remainder(match)
            let magnitude = simd_length(r)
            if magnitude > limit { r *= limit / magnitude }
            scatter += r * r
            cross += r.x * r.y
            let radiusSquared = simd_length_squared(match.point)
            radii += radiusSquared
            fourthMoment += radiusSquared * radiusSquared
            sum += r
            curvature += r * radiusSquared
        }
        let count = Float(accepted.count)
        let precision = focal * Float.ulpOfOne
        let total = scatter.x + scatter.y + count * precision * precision
        let meanRadiusSquared = radii / count
        curvature -= sum * meanRadiusSquared
        let radialVariance = max(0, fourthMoment - meanRadiusSquared * radii)
        let expected = total * radialVariance / (count - 3)
        let signal = simd_length_squared(curvature)
        let perspective = stretch * span / focal
        let projected = count * perspective * perspective
        if signal > expected && total > projected && uncertainty > 0 {
            let support = (1 - expected / signal) * (1 - projected / total)
            let resolved = stretch * stretch / uncertainty
            let across = transverseExpansion(Pixel(-curvature.y, curvature.x))
            expansion += support * resolved * (across - expansion)
        }
        let directional = simd_length(Pixel(scatter.x - scatter.y, 2 * cross))
        let noise = max(0, total - directional)
        if directional > noise {
            let angle = 0.5 * atan2(2 * cross, scatter.x - scatter.y)
            let across = transverseExpansion(Pixel(-sin(angle), cos(angle)))
            expansion += (1 - noise / directional) * (across - expansion)
        }
        guard abs(expansion) < 0.14 else { return nil }
        let z = distance / (1 + expansion)
        let position = nextRay * z
        origin = prior.center
        focalLength = focal
        self.span = span
        face = prior.placed(at: SIMD3(position, -z))
        displacement = move
        inliers = accepted.count
        residual = typical
    }
}
