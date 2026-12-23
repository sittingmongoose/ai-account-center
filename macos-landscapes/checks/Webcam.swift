import Foundation
import simd

extension Checks {
    static func webcam() {
        let focal = 880.0 / tan(68 * Double.pi / 360)
        let rest = focal * 63 / 150
        func observation(_ x: Double, _ y: Double, _ z: Double, _ error: Double, turn: Double = 0) -> MacFace {
            let cx = 880 + x * focal / z, cy = 590 + y * focal / z
            let gap = 63 * focal * cos(turn) / z + error
            return MacFace(CGPoint(x: cx - gap / 2, y: cy), CGPoint(x: cx + gap / 2, y: cy),
                           width: 1760, height: 1328, lowerFace: CGPoint(x: cx, y: cy - 73 * focal / z))!
        }
        precondition(MacWebcamPose.centroid([]) == nil)
        precondition(MacWebcamPose.centroid([CGPoint(x: 39, y: 45), CGPoint(x: 41, y: 55)]) == CGPoint(x: 40, y: 50))
        for hz in [30, 60] {
            var estimator = MacWebcamPose()
            let neutral = observation(0, 0, rest, 0).center
            var still: [Float] = [], depths: [Float] = []
            var left: Float = 0, right: Float = 0, down: Float = 0, up: Float = 0
            let noise = [0.0, -2, 3, -1, -3, 1]
            for i in 0..<(hz * 6) {
                let t = Double(i) / Double(hz)
                let x = t <= 1 ? 0 : sin((t - 1) * 2.7) * 105
                let y = t <= 1 ? 0 : sin((t - 1) * 3.3) * 60
                let r = estimator.update(observation(x, y, rest, noise[i % noise.count], turn: abs(x) > 55 ? .pi / 6 : 0), at: t)!
                depths.append(-r.center.z * 1000)
                if t <= 1 { still.append(-r.center.z * 1000) }
                let offset = r.center - neutral
                left = min(left, offset.x)
                right = max(right, offset.x)
                up = max(up, offset.y)
                down = min(down, offset.y)
            }
            let range = depths.max()! - depths.min()!
            let stillRange = still.max()! - still.min()!
            precondition(stillRange < 3 && range < 10)
            precondition(left < -0.098 && right > 0.098 && up > 0.054 && down < -0.054)
            let spike = estimator.update(observation(0, 0, rest - 195, 0), at: 6)!
            precondition(abs(-spike.center.z * 1000 - Float(rest)) < 10)
            var near: Float = 0, far: Float = 0
            for i in 1...(hz * 4) {
                let t = Double(i) / Double(hz)
                let offset = min(1, max(0, t - 0.25)) - min(1, max(0, t - 2))
                let z = rest - 120 * offset
                let next = estimator.update(observation(0, 0, z, noise[i % noise.count]), at: t + 6)!
                if i == hz * 2 { near = -next.center.z * 1000 }
                far = -next.center.z * 1000
            }
            print("Webcam", hz, "still mm", stillRange, "side depth mm", range, "forward mm", far - near, "return mm", far - Float(rest))
            precondition(far - near > 107 && far - near < 133)
            precondition(abs(far - Float(rest)) < 8)
            for i in 0..<(hz * 2) {
                let mismatch = i % 11 < 4 ? 2900.0 : rest
                let step = estimator.update(observation(0, 0, mismatch, 0), at: 11 + Double(i) / Double(hz))
                precondition((step == nil) == (i == 0), "Only the first face after a second away waits for the next")
                guard let step else { continue }
                precondition(abs(-step.center.z * 1000 - far) < 5)
            }
            var diagonal = MacWebcamPose()
            var prior = diagonal.update(observation(0, 0, rest, 0), at: 0)!
            for i in 1...(hz * 2) {
                let t = Double(i) / Double(hz)
                let next = diagonal.update(observation(sin(6 * t) * 95, cos(6 * t) * 48, rest - 115 * min(1,t), 0), at: t)!
                precondition(simd_distance(prior.center, next.center) <= 0.6 / Float(hz))
                prior = next
            }
            precondition(abs(-prior.center.z * 1000 - (Float(rest) - 115)) < 10)
        }
    }
}
