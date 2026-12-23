import Foundation
import simd

extension Checks {
    static func motion() {
        var depth = MacDepthSamples()
        depth.record(-0.5, at: 0)
        depth.record(-0.501, at: 0.1)
        depth.record(-0.81, at: 0.09)
        depth.record(-0.499, at: 0.2)
        let readings = depth.take()!
        precondition(readings.count == 2 && abs(readings.p95 - 2) < 0.001 && abs(readings.interval - 100) < 0.01)
        depth.record(-0.498, at: 0.3)
        precondition(depth.take()?.count == 1 && depth.take() == nil)
        depth.record(-0.75, at: 0.8)
        depth.record(nil, at: 0.85)
        depth.record(-0.8, at: 0.9)
        precondition(depth.take() == nil)
        let fov: Float = 48
        let width = 480, height = 360
        let focal = Float(width) / 2 / tan(fov * .pi / 360)
        let rest: Float = 0.55
        let span = focal * 0.063 / rest
        let center = CGPoint(x: width / 2, y: height / 2)
        func measured(_ point: SIMD3<Float>, turn: Float = 0, opening: Float = 0, slip: Float = 0,
                      occluded: Bool = false, reverse: Bool = false) -> MacFace {
            let scale = focal / -point.z
            let x = center.x + CGFloat(scale * point.x)
            let y = center.y + CGFloat(scale * point.y)
            let wing = CGFloat(scale * 0.0315 * cos(turn))
            let lower = CGPoint(x: x + CGFloat(scale * slip), y: y - CGFloat(scale * (0.071 + opening)))
            let first = CGPoint(x: x - wing, y: y), second = CGPoint(x: x + wing, y: y)
            return MacFace(reverse ? second : first, reverse ? first : second, width: width, height: height,
                           fieldOfView: fov, lowerFace: occluded ? nil : lower)!
        }
        let neutral = measured(SIMD3(0, 0, -rest))
        var matches = [MacMotionFit.Match]()
        for y in -3...3 {
            for x in -4...4 {
                let site = SIMD2(Float(x), Float(y)) * (span * 0.18)
                matches.append(.init(point: site, motion: SIMD2(-17, 8) + site * 0.035))
            }
        }
        func fit(_ points: [MacMotionFit.Match]) -> MacMotionFit? {
            MacMotionFit(prior: neutral, focal: focal, matches: points)
        }
        precondition(fit([]) == nil)
        precondition(fit(matches.filter { $0.point.y == 0 }) == nil)
        let wrong = matches.prefix(18).map { MacMotionFit.Match(point: $0.point, motion: SIMD2(13, -9)) }
        let robust = fit(wrong + matches.dropFirst(18))!
        precondition(robust.inliers == 45)
        precondition(abs(robust.face.center.z + rest / 1.035) < 0.0001)
        precondition(simd_distance(robust.displacement, SIMD2(-17, 8)) < 0.01)
        let yaw = fit(matches.map { .init(point: $0.point, motion: SIMD2(-17 - 0.12 * $0.point.x, 0)) })!
        precondition(abs(yaw.face.center.z + rest) < 0.0001)
        for degrees: Float in [0, 15, 30, 45, 60, 75, 90, 120, 135] {
            let radians = degrees * .pi / 180
            let axis = SIMD2(cos(radians), sin(radians))
            for change: Float in [-0.04, 0.035] {
                let tip = matches.map { sample in
                    let shift = axis * (change * simd_dot(axis, sample.point))
                    return MacMotionFit.Match(point: sample.point, motion: shift + SIMD2(-6, 3))
                }
                let tilted = fit(tip)!
                precondition(abs(tilted.face.center.z + rest) < 0.0001, "A change along one axis must not imply depth at \(degrees) degrees")
                precondition(simd_distance(tilted.displacement, SIMD2(-6, 3)) < 0.01)
            }
        }
        for radians: Float in [-0.1, 0, 0.1] {
            for change: Float in [-0.04, 0.035] {
                let scaled = matches.map { sample in
                    let p = sample.point
                    let rotated = SIMD2(p.x * cos(radians) - p.y * sin(radians), p.x * sin(radians) + p.y * cos(radians))
                    return MacMotionFit.Match(point: p, motion: rotated * (1 + change) - p)
                }
                let lean = fit(scaled)!
                precondition(abs(lean.face.center.z + rest / (1 + change)) < 0.0001)
            }
        }
        func image(_ point: SIMD3<Float>, light: Int = 0, blank: Bool = false) -> MacMotionImage {
            let scale = -point.z / rest
            let cx = Float(width - 1) / 2 + point.x * focal / -point.z
            let cy = Float(height - 1) / 2 + point.y * focal / -point.z
            var pixels = [UInt8](repeating: 92, count: width * height)
            if !blank {
                for j in 0..<height {
                    let y = (Float(j) - cy) * scale
                    if abs(y) > span { continue }
                    for i in 0..<width {
                        let x = (Float(i) - cx) * scale
                        if abs(x) > span * 1.1 { continue }
                        let a = 33 * sin(0.25 * x + 0.08 * y + sin(0.11 * y))
                        let b = 30 * cos(0.19 * y - 0.13 * x + cos(0.22 * x))
                        let c = 27 * sin(0.57 * x + 0.43 * y + 0.004 * x * y)
                        let d = 14 * cos(0.82 * y - 0.72 * x)
                        pixels[j * width + i] = UInt8(clamping: Int(a + b + c + d) + 125 + light)
                    }
                }
            }
            return MacMotionImage(width: width, height: height, data: pixels)
        }
        for d: Float in [rest, rest * 1.85] {
            func dim(_ x: Float, phase: UInt32) -> MacMotionImage {
                var pixels = [UInt8](repeating: 0, count: width * height)
                let shift = x * focal / d
                var rng = phase
                for j in 0..<height {
                    for i in 0..<width {
                        let u = (Float(i) - shift - Float(width / 2)) * d / rest
                        let v = Float(j - height / 2) * d / rest
                        let feature = 10 * sin(0.14 * u + 0.21 * v) + 11 * cos(0.24 * u - 0.19 * v)
                        rng = rng &* 1664525 &+ 1013904223
                        let noise = Float(rng >> 24) / 16 - 8
                        pixels[j * width + i] = UInt8(clamping: Int(56 + feature + noise))
                    }
                }
                return MacMotionImage(width: width, height: height, data: pixels)
            }
            var peak: Float = 0
            var count = 0
            var prior = dim(0, phase: 73)
            var x: Float = 0
            for i in 1...18 {
                let nextX = sin(.pi * Float(i) / 9) * 0.033
                let nextFrame = dim(nextX, phase: UInt32(i))
                let at = measured(SIMD3(x,0,-d))
                let shift = SIMD2((nextX - x) * focal / d, 0)
                if let tracked = prior.follow(at, to: nextFrame, fieldOfView: fov, guess: shift * 0.9) {
                    peak = max(peak, simd_length(tracked.displacement - shift) * d / focal)
                    count += 1
                }
                x = nextX
                prior = nextFrame
            }
            print("Dim moving texture matches",count,"peak lateral mm",peak * 1000)
            precondition(count == 18 && peak < 0.0025, "Follow a dim moving face across reversals without a new distance anchor")
        }
        var continuity = MacWebcamPose()
        _ = continuity.update(neutral, at: 0)
        for step in 1...12 {
            let erroneous = measured(SIMD3(0,0,-1.3))
            let chosen = step % 3 == 0 ? neutral : erroneous
            let samples = matches.map { MacMotionFit.Match(point:$0.point,motion:.zero) }
            let flow = MacMotionFit(prior:chosen,focal:focal,matches:samples)!
            let recovered = continuity.update(chosen,at:Double(step)/30,motion:flow)!
            precondition(abs(recovered.center.z + rest) < 0.002, "A relocked image patch cannot reset the distance")
            precondition(flow.displacement == .zero)
        }
        let staticMatches = matches.map { MacMotionFit.Match(point: $0.point, motion: .zero) }
        let distant = measured(SIMD3(0, 0, -1.3))
        let strayPatch = MacMotionFit(prior: distant, focal: focal, matches: staticMatches)!
        let homePatch = MacMotionFit(prior: neutral, focal: focal, matches: staticMatches)!
        for hz in [30.0, 60.0] {
            var transient = MacWebcamPose()
            _ = transient.update(neutral, at: 0)
            let first = transient.update(distant, at: 0.2)
            let next = transient.update(distant, at: 0.2 + 1 / hz, motion: strayPatch)!
            let restored = transient.update(neutral, at: 0.2 + 2 / hz, motion: homePatch)!
            precondition(first == nil, "The first face after a loss is not a reading yet")
            precondition([next, restored].allSatisfy { simd_distance($0.center, neutral.center) < 0.002 },
                         "A brief loss followed by motion on a distant patch must not move the viewer to it")
            for desynchronized in [false, true] {
                let target = measured(SIMD3(0.11, -0.05, -rest - 0.18))
                let settled = MacMotionFit(prior: target, focal: focal, matches: staticMatches)!
                var moved = MacWebcamPose()
                var before = moved.update(neutral, at: 0)!
                for i in 0...Int(hz) {
                    let time = 1 + Double(i) / hz
                    let tracked = moved.update(target, at: time, motion: i == 0 || (desynchronized && i % 4 == 0) ? nil : settled)
                    precondition((tracked == nil) == (i == 0), "Only the first face after a loss waits for the second")
                    guard let tracked else { continue }
                    let travel = simd_distance(tracked.center, before.center)
                    precondition(travel <= 1.2 / Float(hz) + 0.004, "A new seat must not snap into place on the second observation")
                    before = tracked
                }
                precondition(simd_distance(before.center, target.center) < 0.006, "Follow a real seat change after losing visibility")
            }
        }
        for relocated in [measured(SIMD3(0.14, -0.045, -rest)), measured(SIMD3(0, 0, -rest - 0.18))] {
            var viewer = MacWebcamPose()
            _ = viewer.update(neutral, at: 0)
            _ = viewer.update(relocated, at: 1)
            let still = matches.map { MacMotionFit.Match(point: $0.point, motion: .zero) }
            let locked = MacMotionFit(prior: relocated, focal: focal, matches: still)!
            var shown = neutral
            for i in 1...30 {
                shown = viewer.update(relocated, at: 1 + Double(i)/30, motion: locked)!
            }
            precondition(simd_distance(shown.center, relocated.center) < 0.006, "Resume after moving to a different seat out of view")
        }
        var movement = MacWebcamPose()
        var point = neutral
        _ = movement.update(point,at:0)
        for step in 1...12 {
            let expansion: Float = 0.017
            let lateral: Float = 0.009 * focal / -point.center.z
            let samples = matches.map { MacMotionFit.Match(point:$0.point,motion:SIMD2(lateral,0) + $0.point * expansion) }
            let flow = MacMotionFit(prior:point,focal:focal,matches:samples)!
            point = flow.face
            let shown = movement.update(point,at:Double(step)/30,motion:flow)!
            precondition(simd_distance(shown.center,point.center)<0.006,"Verified movement keeps lateral and depth travel")
        }
        let start = image(neutral.center)
        let blank = image(neutral.center, blank: true)
        func heldDepth(_ measurement: (Int) -> MacFace, initial: MacFace = neutral) -> Float {
            var tracking = MacMotionSequence()
            tracking.acquire(initial, in: start, at: 0, fieldOfView: fov)
            for frame in 1...150 {
                let at = Double(frame) / 30
                precondition(tracking.follow(start, at: at, fieldOfView: fov) != nil)
                if frame.isMultiple(of: 3) {
                    tracking.verify(measurement(frame), against: tracking.viewer!, at: at)
                }
            }
            return -tracking.viewer!.center.z - rest
        }
        let turnedInPlace = heldDepth { measured(neutral.center, turn: 0.34, reverse: $0.isMultiple(of: 2)) }
        let speaking = heldDepth { frame in
            let mouth = 0.008 * sin(Float(frame) * 0.17)
            return measured(neutral.center, turn: 0.34, opening: mouth, slip: 0.005, occluded: (45...93).contains(frame))
        }
        let shifted = measured(neutral.center * 1.055)
        let skewed = heldDepth { frame in
            measured(shifted.center, turn: 0, slip: 0.019, reverse: frame.isMultiple(of: 2))
        }
        let lateHeight = heldDepth({ _ in measured(neutral.center, turn: 0.34) },
                                   initial: measured(neutral.center, turn: 0, occluded: true))
        let uniform = heldDepth { _ in shifted }
        let widthOnly = heldDepth({ _ in measured(shifted.center, turn: 0, occluded: true) },
                                  initial: measured(neutral.center, turn: 0, occluded: true))
        let invalid = heldDepth { frame in
            frame.isMultiple(of: 2) ? neutral : measured(neutral.center * 1.6)
        }
        print("Stationary correction mm, turn / speech / uniform / width only / unrelated",
              [turnedInPlace, speaking, uniform, widthOnly, invalid].map { $0 * 1000 })
        precondition(abs(turnedInPlace) < 0.003, "Turning at a fixed distance must not push the scene away")
        precondition(abs(speaking) < 0.004, "Speech and intermittent landmarks must not steer a held pose")
        precondition(abs(skewed) < 0.003, "A distorted face is insufficient evidence for a uniform depth change")
        let profile = heldDepth { _ in measured(neutral.center, turn: 0.82) }
        precondition(abs(profile) < 0.003, "A narrow eye gap with stable face height must not expire a good track")
        precondition(abs(lateHeight) < 0.003, "The first visible lower landmark must respect the tracked depth")
        precondition(uniform > 0.016 && uniform < 0.034 && abs(widthOnly - uniform) < 0.001,
                     "Consistent depth evidence must still correct sustained scale drift")
        precondition(abs(invalid) < 0.001, "Unrelated landmark scales must not move a stable track")
        var unseen = MacMotionSequence()
        unseen.acquire(neutral, in: start, at: 0, fieldOfView: fov)
        for frame in 1...10 {
            let at = Double(frame) / 30
            precondition(unseen.follow(start, at: at, fieldOfView: fov) != nil)
            unseen.verify(measured(neutral.center * 1.6), against: unseen.viewer!, at: at)
        }
        precondition(unseen.follow(start, at: 0.37, fieldOfView: fov) == nil,
                     "An unrelated scale on both axes must not renew detection")
        var leanTrack = MacMotionSequence()
        leanTrack.acquire(neutral, in: start, at: 0, fieldOfView: fov)
        var peak: Float = 0
        var lastImage = start
        for frame in 1...150 {
            let progress = min(Float(frame) / 45, 1)
            let z = 0.03 * (1 - cos(progress * .pi))
            let eye = SIMD3<Float>(-0.04 * progress, 0.022 * progress, z - rest)
            if frame <= 45 { lastImage = image(eye) }
            let at = Double(frame) / 30
            precondition(leanTrack.follow(lastImage, at: at, fieldOfView: fov) != nil)
            let tracked = leanTrack.viewer!
            if frame.isMultiple(of: 3) {
                leanTrack.verify(measured(eye, turn: 0.34 * progress), against: tracked, at: at)
            }
            peak = max(peak, abs(tracked.center.z - eye.z))
        }
        print("Depth error during diagonal lean and turn, mm", peak * 1000)
        precondition(peak < 0.006, "A true lean must survive a simultaneous turn and hold")
        precondition(blank.follow(neutral, to: blank, fieldOfView: fov) == nil)
        precondition(start.follow(neutral, to: blank, fieldOfView: fov) == nil)
        func afterLoss(_ goal: SIMD3<Float>, factor: Float, at time: Double, reset: Bool = false) -> SIMD3<Float> {
            var sequence = MacMotionSequence()
            sequence.acquire(neutral, in: start, at: 0, fieldOfView: fov)
            precondition(sequence.follow(start, at: 0.03, fieldOfView: fov) != nil)
            let later = image(goal, light: 7)
            precondition(sequence.follow(later, at: time, fieldOfView: fov) == nil)
            precondition(sequence.viewer == nil)
            if reset { sequence.reset() }
            let observation = measured(goal * factor)
            sequence.acquire(observation, in: later, at: time, fieldOfView: fov)
            let result = sequence.viewer!.center
            let ray = SIMD2(result.x, result.y) / result.z
            let detectedRay = SIMD2(observation.center.x, observation.center.y) / observation.center.z
            precondition(simd_distance(ray, detectedRay) < 0.00001)
            return result
        }
        let side = SIMD3<Float>(-0.045, 0.026, -rest)
        let oldReading = side * 1.07
        precondition(simd_distance(afterLoss(side, factor: 1.07, at: 0.86), oldReading) < 0.00001)
        precondition(simd_distance(afterLoss(side, factor: 1.07, at: 0.26, reset: true), oldReading) < 0.00001)
        func expectFreshDetection(_ latest: MacMotionImage, ambiguous: Bool = false, first: Double = 0.26,
                                  resumed: Double = 0.29, newAngle: Float? = nil) {
            var interrupted = MacMotionSequence()
            interrupted.acquire(neutral, in: start, at: 0, fieldOfView: fov)
            if ambiguous { interrupted.discardReference() }
            precondition(interrupted.follow(latest, at: first, fieldOfView: fov) == nil)
            interrupted.acquire(measured(oldReading), in: latest, at: resumed, fieldOfView: newAngle ?? fov)
            precondition(simd_distance(interrupted.viewer!.center, oldReading) < 0.00001)
        }
        let turned = image(side)
        expectFreshDetection(blank)
        expectFreshDetection(turned, ambiguous: true)
        expectFreshDetection(turned, newAngle: 60)
        expectFreshDetection(turned, resumed: 0.6)
        expectFreshDetection(turned, first: -0.1)
        let recovered = afterLoss(side, factor: 1.07, at: 0.26)
        let near = SIMD3<Float>(-0.026, 0.012, -rest + 0.065)
        let far = SIMD3<Float>(0.025, -0.012, -rest - 0.055)
        let closer = afterLoss(near, factor: 1.015, at: 0.24)
        let farther = afterLoss(far, factor: 0.985, at: 0.39)
        let error = simd_distance(recovered, side)
        print("Reacquisition errors mm", error * 1000, simd_distance(near, closer) * 1000, simd_distance(far, farther) * 1000)
        precondition(simd_distance(near, closer) < 0.012 && simd_distance(far, farther) < 0.012)
        precondition(error < 0.009, "Reacquiring after a lateral turn changed the viewing distance")
        var track = MacMotionSequence()
        track.acquire(neutral, in: start, at: 0)
        var peakDepth: Float = 0, peakSide: Float = 0, maxLean: Float = 0
        let began = Date.timeIntervalSinceReferenceDate
        for i in 1...120 {
            let time = Double(i) / 30
            let t = Float(time)
            let x: Float = t < 1 ? -0.1 * sin(t * .pi) : 0
            let y: Float = t < 1 ? 0.042 * sin(2 * t * .pi) : 0
            let z: Float = t < 1 || t > 3 ? -rest : -rest + 0.12 * sin((t - 1) * .pi / 2)
            let goal = SIMD3(x,y,z)
            let next = image(goal, light: i % 2 == 0 ? 5 : -4)
            guard track.follow(next, at: time, fieldOfView: fov) != nil else { preconditionFailure("Lost track at \(i)") }
            let result = track.viewer!.center
            if i % 3 == 0 {
                let noisy = measured(goal * (i % 2 == 0 ? 0.84 : 1.17))
                track.verify(noisy, against: track.viewer!, at: time)
            }
            if i < 30 || i > 91 { peakDepth = max(peakDepth, abs(result.z - z)) }
            peakSide = max(peakSide, simd_length(SIMD2(x - result.x, y - result.y)))
            maxLean = max(maxLean, result.z + rest)
        }
        let cost = (Date.timeIntervalSinceReferenceDate - began) * 1000 / 120
        print("Flow 30 Hz, lateral error mm", peakSide * 1000, "depth error mm", peakDepth * 1000, "lean mm", maxLean * 1000, "generated image + tracking ms", cost)
        precondition(peakSide < 0.006 && peakDepth < 0.009 && abs(maxLean - 0.12) < 0.012)
        precondition(track.follow(start, at: 5, fieldOfView: fov) == nil && track.viewer == nil)
        track.acquire(neutral, in: start, at: 6)
        for i in 1...10 { precondition(track.follow(start, at: 6 + Double(i) / 30, fieldOfView: fov) != nil) }
        precondition(track.follow(start, at: 6.37, fieldOfView: fov) == nil)
        print("PASS optical tracking with exposure changes, depth, false landmarks and expiry")
    }
}
