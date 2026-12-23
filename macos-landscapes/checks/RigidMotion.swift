import Foundation
import simd

private struct RigidHead {
    typealias Point = SIMD3<Double>

    enum Path: String, CaseIterable {
        case still, lateral, vertical, circle, lean, shallow, oblique
        case yaw, pitch, roll, turn, orbit, leanTurn, yawSlide, pitchSlide, rollSlide

        var leanMeters: Double {
            switch self {
            case .shallow: return 0.020
            case .lean, .oblique, .leanTurn: return 0.120
            default: return 0
            }
        }
    }

    enum Orientation: String, CaseIterable {
        case front, tilted, facing
    }

    static let width = 1760, height = 1328
    static let focal = Float(Double(width) / 4 / tan(Double(MacFace.assumedFieldOfView) * .pi / 360))
    static let sites: [Point] = {
        let spacing = Double(MacFace.interPupilMeters)
        func bell(_ offset: Double) -> Double { exp(-offset * offset) }
        var points = [Point]()
        for row in -3...3 {
            for column in -4...4 {
                let u = Double(column) * 0.18, v = Double(row) * 0.18
                let curve = 0.012 * (u * u - 0.25) + 0.008 * v * v
                let brow = 0.005 * (bell((v - 0.32) / 0.19) - bell(0.32 / 0.19))
                let bridge = (0.010 - 0.018 * v) * (bell(u / 0.22) - bell(0.5 / 0.22))
                points.append(Point(u * spacing, v * spacing, curve - brow - bridge))
            }
        }
        return points
    }()

    let center: Point
    let pixels: [SIMD2<Float>]

    init(_ path: Path, _ orientation: Orientation, seat: Point, phase: Double) {
        let a = sin(phase), b = cos(phase)
        var position = seat
        switch path {
        case .lateral: position.x += 0.110 * a
        case .vertical: position.y += 0.075 * a
        case .circle, .oblique: position += Point(0.082 * a, 0.082 * b, 0)
        case .yawSlide, .pitchSlide, .rollSlide: position += Point(0.1 * a, 0.06 * b, 0)
        default: break
        }
        position.z -= path.leanMeters * 0.5 * (1 - b)
        var yaw = 0.0, pitch = 0.0, roll = 0.0
        switch orientation {
        case .front: break
        case .tilted: (yaw, pitch, roll) = (0.28, -0.17, 0.12)
        case .facing:
            yaw = atan2(position.x, position.z)
            pitch = -atan2(position.y, hypot(position.x, position.z))
        }
        switch path {
        case .yaw: yaw += 0.34 * a
        case .pitch: pitch += 0.24 * a
        case .roll: roll += 0.24 * a
        case .yawSlide: yaw += 0.16 * a
        case .pitchSlide: pitch += 0.18 * b
        case .rollSlide: roll += 0.13 * b
        case .turn, .orbit, .leanTurn:
            yaw += 0.30 * a
            pitch += 0.19 * b
            roll += 0.12 * sin(2 * phase)
        default: break
        }
        let sx = sin(pitch), cx = cos(pitch), sy = sin(yaw), cy = cos(yaw), sz = sin(roll), cz = cos(roll)
        func rotate(_ p: Point) -> Point {
            let y = cx * p.y - sx * p.z, z = sx * p.y + cx * p.z
            let x = cy * p.x + sy * z
            return Point(cz * x - sz * y, sz * x + cz * y, cy * z - sy * p.x)
        }
        if path == .orbit {
            let pivot = Point(0, 0, 0.090)
            position += pivot - rotate(pivot)
        }
        center = position
        pixels = Self.sites.map { point in
            let world = position + rotate(point)
            let pixel = SIMD2(world.x, world.y) * (Double(Self.focal) / world.z)
            precondition(world.z > 0 && abs(pixel.x) < Double(Self.width) / 4 && abs(pixel.y) < Double(Self.height) / 4)
            return SIMD2<Float>(pixel)
        }
    }

    var anchor: MacFace {
        let half = CGFloat(Self.focal * MacFace.interPupilMeters / Float(center.z))
        let x = CGFloat(Self.width) * 0.5, y = CGFloat(Self.height) * 0.5
        let nominal = MacFace(CGPoint(x: x - half, y: y), CGPoint(x: x + half, y: y),
                              width: Self.width, height: Self.height)!
        return nominal.placed(at: truth)
    }

    var truth: SIMD3<Float> { SIMD3(Float(center.x), Float(center.y), -Float(center.z)) }
}

private struct RigidResult: Encodable {
    let path: String
    let orientation: String
    let offAxis: Bool
    let leanMM: Double
    let trueZRangeMM: Double
    let trueDistanceRangeMM: Double
    let shownZRangeMM: Double
    let peakFitZErrorMM: Double
    let peakShownZErrorMM: Double
    let peakXYErrorMM: Double
    let peakZStepErrorMM: Double
    let returnZErrorMM: Double
    let noisePx: Double
    let seed: UInt32
    let rmsZThirdDifferenceMM: Double
    let accepted: Int

    init(_ path: RigidHead.Path, _ orientation: RigidHead.Orientation, offAxis: Bool, noisePx: Double, seed: UInt32) {
        self.noisePx = noisePx
        self.seed = seed
        var state = seed
        func perturb() -> Float {
            state = state &* 1664525 &+ 1013904223
            return Float((Double(state >> 8) / 16777216 - 0.5) * 2 * noisePx)
        }
        self.path = path.rawValue
        self.orientation = orientation.rawValue
        self.offAxis = offAxis
        leanMM = path.leanMeters * 1000
        let seat = SIMD3<Double>(offAxis ? 0.087 : 0, offAxis ? -0.061 : 0, 0.55)
        var head = RigidHead(path, orientation, seat: seat, phase: 0)
        var prior = head.anchor
        var estimator = MacWebcamPose()
        var shown = estimator.update(prior, at: 0)!.center
        var axial = [head.center.z], radial = [simd_length(head.center)], tracked = [-Double(shown.z)]
        var fitError: Float = 0, depthError: Float = 0, lateralError: Float = 0, stepError: Float = 0
        var updates = 0
        var lastError = 0.0, lastStep = 0.0, lastAcceleration = 0.0, energy = 0.0
        for frame in 1...180 {
            let time = Double(frame) / 30
            let next = RigidHead(path, orientation, seat: seat, phase: 2 * .pi * time / 3)
            let eye = SIMD2(prior.center.x, prior.center.y) * (RigidHead.focal / -prior.center.z)
            let matches = zip(head.pixels, next.pixels).map { p, q in
                MacMotionFit.Match(point: p - eye, motion: q - p + SIMD2(perturb(), perturb()))
            }
            guard let fit = MacMotionFit(prior: prior, focal: RigidHead.focal, matches: matches) else {
                preconditionFailure("Lost rigid fit at \(path) \(orientation) \(seat) frame \(frame)")
            }
            prior = fit.face
            let before = shown
            shown = estimator.update(prior, at: time, motion: fit)!.center
            if estimator.accepted == time { updates += 1 }
            let error = shown - next.truth
            fitError = max(fitError, abs(prior.center.z - next.truth.z))
            depthError = max(depthError, abs(error.z))
            lateralError = max(lateralError, simd_length(SIMD2(error.x, error.y)))
            stepError = max(stepError, abs(error.z - (before.z - head.truth.z)))
            let current = -Double(error.z) * 1000
            let step = current - lastError
            let acceleration = step - lastStep
            let jerk = acceleration - lastAcceleration
            if frame >= 3 { energy += jerk * jerk }
            lastError = current
            lastStep = step
            lastAcceleration = acceleration
            axial.append(next.center.z)
            radial.append(simd_length(next.center))
            tracked.append(-Double(shown.z))
            head = next
        }
        func rangeMM(_ values: [Double]) -> Double { (values.max()! - values.min()!) * 1000 }
        trueZRangeMM = rangeMM(axial)
        trueDistanceRangeMM = rangeMM(radial)
        shownZRangeMM = rangeMM(tracked)
        peakFitZErrorMM = Double(fitError) * 1000
        peakShownZErrorMM = Double(depthError) * 1000
        peakXYErrorMM = Double(lateralError) * 1000
        peakZStepErrorMM = Double(stepError) * 1000
        returnZErrorMM = 1000 * (tracked.last! - axial.last!)
        rmsZThirdDifferenceMM = sqrt(energy / Double(axial.count - 3))
        accepted = updates
    }
}

extension Checks {
    static func rigidMotion(noisePx: Double = 0, seed: UInt32 = 302) throws {
        precondition(noisePx.isFinite && noisePx >= 0)
        let start = Date.timeIntervalSinceReferenceDate
        var results = [RigidResult]()
        for offAxis in [false, true] {
            for orientation in RigidHead.Orientation.allCases {
                for path in RigidHead.Path.allCases {
                    results.append(RigidResult(path, orientation, offAxis: offAxis, noisePx: noisePx, seed: seed))
                }
            }
        }
        let elapsed = Date.timeIntervalSinceReferenceDate - start
        let encoded = try JSONEncoder().encode(results)
        FileHandle.standardOutput.write(encoded + Data([10]))
        let origin = RigidHead(.still, .front, seat: SIMD3(0, 0, 0.55), phase: 0)
        let side: Float = 0.006
        let displacement = side * RigidHead.focal / -origin.truth.z
        let slope = tan(Float(0.2)) * side / -origin.truth.z
        for isotropic in [false, true] {
            let samples = origin.pixels.map { p in
                let motion = SIMD2(displacement + slope * p.x, isotropic ? slope * p.y : 0)
                return MacMotionFit.Match(point: p, motion: motion)
            }
            let single = MacMotionFit(prior: origin.anchor, focal: RigidHead.focal, matches: samples)!
            let expected = origin.truth.z / (isotropic ? 1 + slope : 1)
            precondition(abs(single.face.center.z - expected) < 0.0001, "One-axis perspective and true expansion must stay distinct")
        }
        for sample in results {
            let context = "\(sample.path) \(sample.orientation) offAxis=\(sample.offAxis)"
            precondition(sample.accepted == 180, "Held rigid frame \(context)")
            precondition(sample.peakXYErrorMM < 6, "Rigid XY \(context) \(sample.peakXYErrorMM) mm")
            let depthLimit = sample.trueZRangeMM == 0 ? 9.0 : 12.0
            let rangeLimit = sample.leanMM > 0 ? 0.1 * sample.leanMM : 9.0
            precondition(abs(sample.shownZRangeMM - sample.trueZRangeMM) < rangeLimit, "Rigid depth travel \(context) \(sample.shownZRangeMM) mm")
            precondition(sample.peakFitZErrorMM < depthLimit, "Rigid fit Z \(context) \(sample.peakFitZErrorMM) mm")
            precondition(sample.peakShownZErrorMM < depthLimit, "Rigid Z \(context) \(sample.peakShownZErrorMM) mm")
        }
        print("PASS rigid perspective", results.count, "paths, generated matches + fit + pose ms/frame", elapsed * 1000 / Double(results.count * 180))
    }
}
