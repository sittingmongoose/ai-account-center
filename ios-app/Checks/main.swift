import CoreImage
import Foundation
import Vision
import simd

func checkOrigins() throws {
    let origin = try DashboardOrigin("  HTTPS://Dashboard.Example:443/  ")
    precondition(origin.address == "https://dashboard.example")
    precondition(origin.matches(URL(string: "https://dashboard.example/analytics?a=1#tab")))
    precondition(origin.matches(scheme: "https", host: "dashboard.example", port: 0))
    precondition(origin.matches(scheme: "https", host: "dashboard.example", port: 443))
    precondition(!origin.matches(scheme: "https", host: "dashboard.example", port: 8443))
    precondition(!origin.matches(scheme: "http", host: "dashboard.example", port: 443))
    precondition(!origin.matches(URL(string: "https://dashboard.example:0/")))
    precondition(!origin.matches(URL(string: "https://dashboard.example.invalid/")))
    precondition(!origin.matches(URL(string: "https://user@dashboard.example/")))
    precondition(!origin.matches(nil))

    let local = try DashboardOrigin("https://[::1]:9443/")
    precondition(local.matches(local.url))
    precondition(local.matches(scheme: "https", host: "::1", port: 9443))
    precondition(!local.matches(scheme: "https", host: "::1", port: 0))
    precondition(!local.matches(URL(string: "https://[::1]/")))
    for invalid in [
        "", "aac.example", "https://", "http://dashboard.example", "http://localhost.example",
        "http://127.0.0.1", "http://localhost:8080", "http://[::1]:8080", "javascript:alert(1)",
        "https://a/b", "https://a?", "https://a#", "https://user:pass@a", "https://a@b",
        "https://a%2eb", "https://a\\b", "https://a\nb", "https://a:0", "https://a:65536",
        "https://a:99999999999999999999999999999999", "https://a:", "https://a..b"
    ] {
        precondition((try? DashboardOrigin(invalid)) == nil, invalid)
    }
}

func checkCommands() {
    for name in ["start", "stop", "recenter"] {
        let command = TrackingCommand(["action": name, "generation": 12])
        precondition(command?.generation == 12 && command?.action.rawValue == name)
    }
    for action in ["start", "recenter"] {
        precondition(TrackingCommand(["action": action, "generation": 1])?.gestures == false)
        for value in [true, false] {
            precondition(TrackingCommand(["action": action, "generation": 1, "gestures": value])?.gestures == value)
        }
        for invalid: Any in [0, 1, "true", "false", NSNull()] {
            precondition(TrackingCommand(["action": action, "generation": 1, "gestures": invalid]) == nil)
        }
    }
    precondition(TrackingCommand(["action": "stop", "generation": 1, "gestures": 1])?.action == .stop)
    for invalid: Any in [true, false, "1", -1, 0.1, Double.infinity, 9_007_199_254_740_992, NSNull()] {
        precondition(TrackingCommand(["action": "start", "generation": invalid]) == nil)
    }
    precondition(TrackingCommand(["action": "allow", "generation": 1]) == nil)
    precondition(TrackingCommand(["action": "start"]) == nil)

    for invalid: Any in [true, -1, 0.4, "3", NSNull()] {
        precondition(TrackingCommand(["action": "recenter", "generation": 1, "revision": invalid]) == nil)
    }
    let recenter = TrackingCommand(["action": "recenter", "generation": 1, "revision": 42])
    precondition(recenter?.revision == 42)
    var session = TrackingSession()
    let first = session.begin(1)!
    precondition(session.begin(1) == nil)
    precondition(session.begin(0) == nil)
    precondition(session.request == first)
    session.stop()
    precondition(session.request == nil)
    precondition(session.begin(1) == nil)
    let next = session.begin(2)!
    precondition(next != first && session.request == next)
    session = TrackingSession()
    let newDocument = session.begin(1)!
    precondition(newDocument != first && session.request != next)
}

func checkDisplay() {
    func command(_ generation: Any, _ active: Any) -> DisplayCommand? {
        DisplayCommand(["action": "display", "generation": generation, "active": active])
    }
    precondition(DisplayCommand(["action": "display", "generation": 1]) == nil)
    precondition(DisplayCommand(["action": "start", "generation": 1, "active": true]) == nil)
    precondition(TrackingCommand(["action": "display", "generation": 1, "active": true]) == nil)
    for invalid: Any in [true, false, "1", 0, -1, 1.5, Double.infinity, Double.nan, 9_007_199_254_740_992, NSNull()] {
        precondition(command(invalid, true) == nil)
    }
    for invalid: Any in [0, 1, "true", "false", NSNull()] {
        precondition(command(1, invalid) == nil)
    }
    precondition(command(9_007_199_254_740_991, true)?.generation == 9_007_199_254_740_991)
    precondition(command(1, true)?.fast == true)
    for fast in [false, true] {
        precondition(DisplayCommand(["action": "display", "generation": 2, "active": true, "fast": fast])?.fast == fast)
    }
    for invalid: Any in [0, 1, "true", NSNull()] {
        precondition(DisplayCommand(["action": "display", "generation": 2, "active": true, "fast": invalid]) == nil)
    }
    let detail = DisplayHeadroom(current: 1.25, potential: 4).detail
    precondition(detail["currentEDRHeadroom"] as? Double == 1.25)
    precondition(detail["potentialEDRHeadroom"] as? Double == 4)
    for invalid: Double in [.nan, .infinity, -.infinity, -1, 0, 0.99] {
        precondition(DisplayHeadroom(current: invalid, potential: 4).current == 1)
        precondition(DisplayHeadroom(current: 2, potential: invalid).potential == 2)
        precondition(DisplayHeadroom(current: invalid, potential: invalid).potential == 1)
    }
    precondition(DisplayHeadroom(current: 2, potential: 1.5).potential == 2)
    var session = DisplaySession()
    precondition(session.accept(command(1, true)!))
    precondition(!session.accept(command(1, true)!))
    precondition(session.accept(command(2, true)!))
    precondition(!session.accept(command(1, false)!))
    precondition(session.accept(command(2, false)!))
    precondition(!session.accept(command(2, true)!))
    precondition(session.accept(command(3, false)!))
    precondition(!session.accept(command(3, true)!))
    precondition(session.accept(command(4, true)!))
    session = DisplaySession()
    precondition(session.accept(command(1, true)!))

    var cadence = DisplayCadence()
    for rate in [120, 80, 60, 30] {
        for tick in 0..<rate {
            precondition(cadence.tick(at: Double(tick) / Double(rate)) == nil)
        }
        precondition(cadence.tick(at: 1) == Double(rate))
    }
    precondition(cadence.tick(at: 10) == nil)
    precondition(cadence.tick(at: 10.25) == nil)
    precondition(cadence.tick(at: 10.5) == nil)
    precondition(cadence.tick(at: 11.5) == 2)
}

func translation(_ x: Float, _ y: Float, _ z: Float) -> simd_float4x4 {
    var transform = matrix_identity_float4x4
    transform.columns.3 = SIMD4(x, y, z, 1)
    return transform
}

func checkEyes() {
    let left = translation(0.033, 0.025, 0.015)
    let right = translation(-0.031, 0.025, 0.015)
    var pose = EyePose()
    func sample(_ face: simd_float4x4, view: simd_float4x4 = matrix_identity_float4x4,
                leftEye: simd_float4x4 = left) -> SIMD3<Float>? {
        pose.delta(view: view, face: face, left: leftEye, right: right)
    }
    let center = translation(0, 0, -0.415)
    precondition(sample(translation(0, 0, .nan)) == nil)
    precondition(sample(matrix_identity_float4x4) == nil)
    precondition(sample(center) == .zero)
    let closer = sample(translation(-0.042, 0.015, -0.334))!
    precondition(simd_distance(closer, SIMD3(42, 15, -81)) < 0.001)
    let midpoint = sample(center, leftEye: translation(0.035, 0.021, 0.015))!
    precondition(simd_distance(midpoint, SIMD3(-1, -2, 0)) < 0.001)
    let movedCamera = sample(center, view: translation(0.025, 0, -0.018))!
    precondition(simd_distance(movedCamera, SIMD3(-25, 0, 18)) < 0.001)
    pose = EyePose()
    let rotated = simd_float4x4(simd_quatf(angle: .pi / 2, axis: SIMD3(0, 0, 1)))
    precondition(sample(center, view: rotated) == .zero)
    let sideways = sample(translation(0, 0.025, -0.415), view: rotated)!
    precondition(simd_distance(sideways, SIMD3(25, 0, 0)) < 0.001)
}

func checkFold() {
    var history = HingeHistory()
    history.receive(105, at: 1)
    history.receive(110, at: 1.15)
    precondition(history.angle(at: 1.05) == 105)
    precondition(history.angle(at: 1.15) == 110)
    history.receive(nil, at: 1.25)
    precondition(history.angle(at: 1.30) == nil)
    precondition(history.angle(at: 1.18) == 110)
    let mount = CameraMount(["mode": "duo", "auto": true, "cameraMm": 68])
    var pose = EyePose()
    for angle: Float in [105, 125, 90, 150] {
        let rotation: Float = (90 - angle) * .pi / 180
        let y = 260 * cos(rotation) + 350 * sin(rotation) - 68
        let z = -260 * sin(rotation) + 350 * cos(rotation)
        let face = translation(0, y / 1000, -z / 1000)
        let motion = pose.delta(view: matrix_identity_float4x4, face: face,
                                left: translation(0.032, 0, 0), right: translation(-0.032, 0, 0),
                                mount: mount, hinge: Double(angle))!
        precondition(simd_length(motion) < 0.0002)
    }
    let lower = CameraMount(["mode": "duo", "camera": "floor", "cameraMm": 52])
    precondition(simd_distance(lower.viewer(SIMD3(30, -298, 260), at: 110), SIMD3(30, 260, 350)) < 0.0002)
}

func hand(_ x: Double, _ y: Double = 0.35, pinch: Bool = false, fist: Bool = false, pointing: Bool = false, reach: Double? = nil,
          missing: VNHumanHandPoseObservation.JointName? = nil) -> HandShape {
    let points: [VNHumanHandPoseObservation.JointName: SIMD2<Double>] = [
        .wrist: [0, -0.08], .indexMCP: [-0.07, 0.08], .littleMCP: [0.07, 0.08],
        .thumbTip: pinch ? [-0.09, 0.166] : [-0.17, 0.085],
        .indexTip: fist ? [-0.04, 0.02] : pinch ? [-0.08, 0.17] : [-0.085, reach.map { 0.08 + 0.14 * $0 } ?? 0.24],
        .middleTip: [0, fist || pointing ? 0.02 : 0.28], .ringTip: [0.05, fist || pointing ? 0.02 : 0.25],
        .littleTip: [0.1, fist || pointing ? 0.02 : 0.18]
    ]
    return HandShape { name in
        guard name != missing, let offset = points[name] else { return nil }
        return SIMD2(x, y) + offset
    }
}

let front = FrontImage(display: CGAffineTransform(scaleX: -1, y: 1), width: 640, height: 480)!

func events(_ frames: [[HandShape]], step: Double = 0.05, image: FrontImage = front) -> [HandEvent] {
    var gestures = HandGestures()
    return frames.enumerated().compactMap { index, hands in
        gestures.observe(HandObservation(hands, image: image), at: Double(index) * step)
    }
}

func actions(_ samples: [HandShape], step: Double = 0.1) -> [HandAction] {
    events(samples.map { [$0] }, step: step).compactMap {
        if case .gesture(let action) = $0, action != .release, action != .cancel { return action }
        return nil
    }
}

func controls(_ samples: [HandEvent], _ kind: HandControl.Kind) -> [HandControl] {
    samples.compactMap {
        if case .control(let sample) = $0, sample.kind == kind { return sample }
        return nil
    }
}

func commands(_ samples: [HandEvent]) -> [HandAction] {
    samples.compactMap {
        if case .gesture(let action) = $0 { return action }
        return nil
    }
}

func checkGestureSequences() {
    let path = [0.75, 0.67, 0.59, 0.51, 0.43, 0.35]
    let left = path.map { hand($0) }
    let right = Array(left.reversed())
    precondition(actions(left) == [.next])
    precondition(actions(right, step: 0.125) == [.previous])
    precondition(actions(left + right) == [.next])
    let sustained = (0..<19).map { hand(0.9 - Double($0) * 0.044) }
    precondition(actions(sustained) == [.next])
    precondition(actions(left + Array(repeating: .unknown, count: 10) + right) == [.next, .previous])
    precondition(actions(left + Array(repeating: hand(0.35), count: 10) + right) == [.next, .previous])
    precondition(actions(left, step: 0.25).isEmpty)
    precondition(actions([left[0], left[1], left[2], .unknown, left[3], left[4], left[5]]).isEmpty)
    precondition(actions(path.map { hand($0, $0) }).isEmpty)
    precondition(actions(path.map { hand($0, fist: true) }).isEmpty)
    precondition(actions(path.map { hand($0, missing: .middleTip) }).isEmpty)
    precondition(actions([0.6, 0.6, 0.59, 0.39, 0.38, 0.38].map { hand($0) }).isEmpty)
    precondition(actions([0.6, 0.53, 0.59, 0.52, 0.6, 0.52, 0.44, 0.37].map { hand($0) }).isEmpty)
    let hold = Array(repeating: hand(0.5, pinch: true), count: 25)
    let brief = Array(hold.prefix(5))
    precondition(actions(brief + [.unknown] + brief).isEmpty)
    precondition(actions(hold + [.unknown] + hold) == [.replay])
    precondition(actions(hold + [.absent, .absent, .absent] + hold) == [.replay])
    precondition(actions(hold + Array(repeating: .absent, count: 10) + hold) == [.replay, .replay])
    precondition(actions(hold + [hand(0.5)] + hold) == [.replay])
    precondition(actions(hold + Array(repeating: hand(0.5), count: 4) + hold) == [.replay, .replay])
    precondition(actions(hold, step: 0.3).isEmpty)
    precondition(actions((0..<12).map { hand(0.2 + Double($0) * 0.04, pinch: true) }).isEmpty)
    precondition(actions((0..<12).map { _ in hand(0.5, pinch: true, missing: .thumbTip) }).isEmpty)
}

func checkDirectGestures() {
    let pointing = [hand(0.5, pointing: true)]
    let pinching = [hand(0.5, pinch: true)]
    let unknown = [hand(0.5, pointing: true, missing: .middleTip)]
    precondition(events([pointing, pinching, unknown, pointing, []]).isEmpty)
    let samples = events([pointing, pointing, pointing, [], pointing, pointing,
                          pinching, pinching, pinching, [], [], [], [], []])
    let aims = controls(samples, .point)
    let grabs = controls(samples, .pinch)
    precondition(aims.count == 3 && grabs.count == 2)
    precondition(simd_distance(aims[0].position, SIMD2(0.415, 1 - 0.59 / 0.75)) < 1e-6)
    precondition(simd_distance(grabs[0].position, SIMD2(0.415, 1 - 0.518 / 0.75)) < 1e-6)
    precondition(aims[0].span == nil && grabs[0].span == nil)
    precondition(commands(samples) == [.cancel])
    let open = Array(repeating: [hand(0.5)], count: 7)
    precondition(commands(events([pinching, pinching] + open)) == [.release])

    let jitter = (0..<40).map { [hand($0.isMultiple(of: 2) ? 0.505 : 0.495, pinch: true)] }
    precondition(commands(events(jitter)) == [.replay])
    precondition(commands(events(Array(jitter.prefix(11)))).isEmpty)
    precondition(commands(events(Array(jitter.prefix(12)))) == [.replay])
    let drag = [0.26, 0.27, 0.31, 0.42, 0.50].map { [hand($0, pinch: true)] }
    let moved = events(drag + jitter)
    precondition(commands(moved).isEmpty)
    precondition(controls(moved, .pinch).count == drag.count + jitter.count - 1)
    precondition(commands(events(drag + [[.unknown], []] + jitter)).isEmpty)
    precondition(commands(events(drag + open + jitter)) == [.release, .replay])
    let acrossOrigin = [0.5, 0.525, 0.475].map { [hand($0, pinch: true)] }
    precondition(commands(events(acrossOrigin + jitter)).isEmpty)
    let lift = [0.35, 0.383].map { [hand(0.5, $0, pinch: true)] }
    precondition(commands(events(lift + jitter)).isEmpty)
    let duringCooldown = [0.75, 0.67, 0.59, 0.51, 0.43, 0.35].map { [hand($0)] }
    precondition(commands(events(duringCooldown + drag + jitter)) == [.next])
    let lost = Array(repeating: [HandShape.unknown], count: 5)
    precondition(commands(events([pinching, pinching] + lost)) == [.cancel])
    let flick = [0.5, 0.5, 0.6, 0.8].map { [hand($0, pointing: true)] }
    let fast = controls(events(flick), .point)
    precondition(fast.count == 3 && abs(fast[2].position.x - fast[0].position.x - 0.3) < 1e-6)
}

func checkIndexTaps() {
    let point = [hand(0.5, pointing: true)]
    let aim = Array(repeating: point, count: 5) + [[hand(0.51, pointing: true)]]
    let bend = [hand(0.5, fist: true)]
    let tap = aim + [bend, bend, point]
    let samples = events(tap)
    let taps = controls(samples, .tap)
    precondition(taps.count == 1 && commands(samples).isEmpty)
    precondition(taps[0].position == controls(samples, .point).last?.position)
    precondition(controls(events(tap + tap), .tap).count == 1)
    precondition(controls(events(tap + aim + tap), .tap).count == 2)
    let curl = [0.43, -0.07, -0.43, -0.11, 0.43, 1.14].map { [hand(0.5, pointing: true, reach: $0)] }
    let gradual = events(aim + curl)
    precondition(controls(gradual, .tap).count == 1 && commands(gradual).isEmpty)
    precondition(controls(gradual, .tap).first?.position == controls(gradual, .point).last?.position)
    precondition(controls(events(aim + Array(repeating: curl[0], count: 6) + curl), .tap).isEmpty)
    precondition(controls(events(aim + [[hand(0.62, pointing: true, reach: 0.43)]] + curl), .tap).isEmpty)
    for invalid in [
        [point, point, bend, bend, point],
        aim + [bend, point],
        aim + [bend, bend, [], point],
        aim + [bend, bend, [hand(0.7, pointing: true)]],
        aim + [[hand(0.7, fist: true)], bend, bend, point],
        aim + Array(repeating: bend, count: 8) + [point],
        aim + [[hand(0.5, pinch: true)], bend, bend, point],
        aim + [[hand(0.5, pointing: true), hand(0.7)], bend, bend, point]
    ] {
        precondition(controls(events(invalid), .tap).isEmpty)
    }
    precondition(commands(events(aim + Array(repeating: bend, count: 10))) == [.release])
}

func checkPairs() {
    let left = hand(0.3)
    let right = hand(0.7)
    let pair = [left, right]
    let spread = [hand(0.2, pinch: true), hand(0.8, pinch: true)]
    let samples = events([pair, pair, [right, left], spread, [right], spread, spread, pair])
    let pairs = controls(samples, .pair)
    precondition(pairs.count == 5 && pairs.count == samples.count)
    for (sample, span) in zip(pairs, [0.4, 0.4, 0.6, 0.6, 0.4]) {
        precondition(abs(sample.span! - span) < 1e-6)
        precondition(simd_distance(sample.position, SIMD2(0.5, 1 - 0.35 / 0.75)) < 1e-6)
    }
    let portrait = FrontImage(display: CGAffineTransform(a: 0, b: 1, c: 1, d: 0, tx: 0, ty: 0),
                              width: 1920, height: 1080)!
    let diagonal = [hand(0.25, 0.25), hand(0.85, 1.4)]
    let scale = controls(events([diagonal, diagonal], image: portrait), .pair)[0]
    precondition(abs(scale.span! - hypot(0.6, 1.15)) < 1e-6)
    precondition(abs(scale.position.y - (1 - 0.825 / portrait.heightOverWidth)) < 1e-6)
    let hold = Array(repeating: [hand(0.5, pinch: true)], count: 25)
    let rest = Array(repeating: [hand(0.5)], count: 6)
    let swipe = [0.75, 0.67, 0.59, 0.51, 0.43, 0.35].map { [hand($0)] }
    for invalid in [[left, .unknown], [left, hand(0.7, pointing: true)], [left, left]] {
        precondition(events([invalid, invalid] + swipe + hold).isEmpty)
    }
    let dropout = events([pair, pair] + hold)
    precondition(commands(dropout) == [.release] && controls(dropout, .pinch).isEmpty)
    let interrupted = events(Array(hold.prefix(3)) + [[left, .unknown]] + hold)
    precondition(controls(interrupted, .pinch).count == 2 && commands(interrupted).isEmpty)
    precondition(commands(events([spread, spread] + swipe)) == [.release])
    precondition(commands(events([pair, pair] + hold + rest + hold)) == [.release, .replay])
    precondition(commands(events([pair, pair] + rest + swipe)) == [.release, .next])
}

func checkMirroredGestures() {
    let source = CIImage(color: .black).cropped(to: CGRect(x: 0, y: 0, width: 640, height: 480))
    let frontDisplays = [
        CGAffineTransform(a: -1, b: 0, c: 0, d: 1, tx: 1, ty: 0),
        CGAffineTransform(a: 0, b: 1, c: 1, d: 0, tx: 0, ty: 0),
        CGAffineTransform(a: 1, b: 0, c: 0, d: -1, tx: 0, ty: 1),
        CGAffineTransform(a: 0, b: -1, c: -1, d: 0, tx: 1, ty: 1)
    ]
    for display in frontDisplays {
        let image = FrontImage(display: display, width: 640, height: 480)!
        let mapping = source.orientationTransform(for: image.orientation)
        let size = source.oriented(image.orientation).extent.size
        precondition(image.heightOverWidth == size.height / size.width)
        let frames = [0.75, 0.67, 0.59, 0.51, 0.43].map { x in
            let raw = CGPoint(x: x, y: 0.4).applying(display.inverted())
            let oriented = CGPoint(x: raw.x * 640, y: (1 - raw.y) * 480).applying(mapping)
            precondition(abs(oriented.x / size.width - x) < 1e-6)
            precondition(abs(oriented.y / size.height - 0.6) < 1e-6)
            let tip = SIMD2(oriented.x / size.width, oriented.y / size.width)
            let shape = hand(tip.x + 0.085, tip.y - 0.24, pointing: true)
            let aim = controls(events([[shape], [shape]], image: image), .point)[0]
            precondition(simd_distance(aim.position, SIMD2(x, 0.4)) < 1e-6)
            return hand(tip.x, tip.y)
        }
        precondition(actions(frames) == [.next])
        precondition(actions(frames.reversed()) == [.previous])
    }
}

func checkHandTracking() {
    var tracking = HandTracking()
    precondition(!tracking.start(at: 1, now: 1))
    tracking.configure(true)
    precondition(!tracking.start(at: 1, now: 1.3))
    precondition(tracking.start(at: 1.4, now: 1.41))
    precondition(!tracking.start(at: 1.6, now: 1.61))
    tracking.configure(false)
    tracking.configure(true)
    precondition(!tracking.start(at: 1.7, now: 1.71))
    precondition(tracking.finish(nil, at: 1.4, now: 1.72) == nil)
    precondition(tracking.enabled)
    for i in 0..<4 {
        let t = 2 + Double(i) * 0.1
        precondition(tracking.start(at: t, now: t))
        let sample = hand(0.7 - Double(i) * 0.08)
        precondition(tracking.finish(HandObservation([sample], image: front), at: t, now: t + (i == 3 ? 0.4 : 0.01)) == nil)
    }
    precondition(tracking.start(at: 3, now: 3.01))
    precondition(tracking.finish(HandObservation([hand(0.6)], image: front), at: 3, now: 3.02) == nil)
    precondition(!tracking.start(at: 3.03, now: 3.04))
    precondition(tracking.start(at: 3.1, now: 3.11))
    tracking.interrupt()
    precondition(tracking.finish(nil, at: 3.1, now: 3.12) == nil)
    precondition(tracking.start(at: 3.2, now: 3.21))
    guard case .unavailable = tracking.finish(nil, at: 3.2, now: 3.22) else { preconditionFailure() }
    precondition(!tracking.enabled && !tracking.start(at: 4, now: 4))
    tracking.configure(true)
    var received: [HandAction] = []
    for i in 0..<6 {
        let t = 5 + Double(i) * 0.1
        precondition(tracking.start(at: t, now: t + 0.01))
        let shape = hand(0.25 + Double(i) * 0.08)
        if case .gesture(let action) = tracking.finish(HandObservation([shape], image: front), at: t, now: t + 0.07) {
            received.append(action)
        }
    }
    precondition(received == [.previous])
}

func checkHandCadence() {
    let observation = HandObservation([hand(0.5, pointing: true)], image: front)
    for rate in [30, 60] {
        var tracking = HandTracking()
        tracking.configure(true)
        var count = 0
        for frame in 0...rate {
            let t = Double(frame) / Double(rate)
            if tracking.start(at: t, now: t) {
                precondition(!tracking.start(at: t + 0.1, now: t + 0.1))
                if case .control(let sample) = tracking.finish(observation, at: t, now: t + 0.015) {
                    precondition(sample.kind == .point)
                    count += 1
                }
            }
        }
        precondition(count == (rate == 60 ? 20 : 15))
    }

    var tracking = HandTracking()
    tracking.configure(true)
    precondition(tracking.start(at: 1, now: 1))
    precondition(tracking.finish(observation, at: 1, now: 1.01) == nil)
    precondition(tracking.start(at: 1.05, now: 1.05))
    precondition(tracking.finish(observation, at: 1.05, now: 1.25) == nil)
    precondition(tracking.start(at: 1.3, now: 1.3))
    precondition(tracking.finish(observation, at: 1.3, now: 1.31) == nil)
    precondition(tracking.start(at: 1.35, now: 1.35))
    tracking.configure(true)
    precondition(tracking.finish(observation, at: 1.35, now: 1.36) == nil)
    precondition(tracking.start(at: 1.4, now: 1.4))
    precondition(tracking.finish(observation, at: 1.4, now: 1.41) == nil)
    precondition(tracking.start(at: 1.45, now: 1.45))
    guard case .control = tracking.finish(observation, at: 1.45, now: 1.46) else { preconditionFailure() }
    precondition(!tracking.start(at: 1.4, now: 1.5))
    precondition(tracking.start(at: 1.5, now: 1.5))
    precondition(tracking.finish(nil, at: 1.5, now: 1.7) == nil && tracking.enabled)
}

func checkBlankFrame() async throws {
    let source = CIImage(color: .black).cropped(to: CGRect(x: 0, y: 0, width: 640, height: 480))
    let image = FrontImage(display: CGAffineTransform(scaleX: -1, y: 1), width: 640, height: 480)!
    let observation = try await HandVision.shared.observe(source, image: image)
    guard case .absent = observation.shape else { preconditionFailure() }
}

checkFold()
try checkOrigins()
checkCommands()
checkDisplay()
checkEyes()
checkGestureSequences()
checkDirectGestures()
checkPairs()
checkIndexTaps()
checkMirroredGestures()
checkHandTracking()
checkHandCadence()
try await checkBlankFrame()
print("AAC origin, command, session, eye, hinge, hand gesture and display checks passed")
