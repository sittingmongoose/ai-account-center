import CoreImage
import CoreVideo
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
    precondition(TrackingCommand(["action": "recenter", "generation": 1, "handsOnly": true])?.handsOnly == true)
    precondition(TrackingCommand(["action": "recenter", "generation": 1, "handsOnly": 1]) == nil)
    precondition(TrackingCommand(["action": "start", "generation": 1, "handsOnly": true]) == nil)
    precondition(TrackingCommand(["action": "recenter", "generation": 1, "viewpointOnly": true])?.viewpointOnly == true)
    precondition(TrackingCommand(["action": "recenter", "generation": 1, "viewpointOnly": 1]) == nil)
    precondition(TrackingCommand(["action": "recenter", "generation": 1, "viewpointOnly": true, "centerSide": true]) == nil)
    let recenter = TrackingCommand(["action": "recenter", "generation": 1, "revision": 42])
    precondition(recenter?.revision == 42)
    precondition(TrackingCommand(["action": "recenter", "generation": 1, "centerSide": true])?.centerSide == true)
    precondition(TrackingCommand(["action": "recenter", "generation": 1, "centerSide": 1]) == nil)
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

    var feedback = PoseFeedback()
    var sent = 0
    for i in 0..<600 {
        if feedback.shouldSend(valid: true, at: Double(i) / 60, age: 45, statusOnly: true) { sent += 1 }
    }
    precondition((54...60).contains(sent))
    precondition(feedback.shouldSend(valid: false, at: 10, age: 50, statusOnly: true))
    precondition(!feedback.shouldSend(valid: false, at: 10.04, age: 50, statusOnly: true))
    precondition(feedback.shouldSend(valid: false, at: 10.1, age: 50, statusOnly: true))
    precondition(feedback.shouldSend(valid: true, at: 10.11, age: 234, statusOnly: true))
    precondition(feedback.shouldSend(valid: true, at: 10.13, age: 235, statusOnly: true))
    for i in 0..<120 {
        precondition(feedback.shouldSend(valid: true, at: 10.14 + Double(i) / 120, age: 40, statusOnly: false))
    }
    precondition(feedback.shouldSend(valid: true, at: 11.14, age: 40, statusOnly: true))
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
    let reversed = sample(center, view: simd_float4x4(simd_quatf(angle: .pi, axis: SIMD3(0, 0, 1))))!
    precondition(abs(reversed.x + 24) < 0.001)
}

func checkSelectedEye() {
    for reversed in [false,true] {
        for (mode, bias): (String, Float) in [("both",0),("left",-32),("right",32),("auto",32)] {
            let mount = CameraMount(["mode": "duo", "auto": true, "angle": 116, "rangeScale": 110, "trim": 2,
                                     "viewingEye": mode, "mirror": reversed])
            let rotation = -Float(26) * .pi / 180
            let cy = 300 * cos(rotation) + 420 * sin(rotation) - 33.5
            let cz = -300 * sin(rotation) + 420 * cos(rotation)
            for sign: Float in [-1,1] {
                var pose = EyePose(registerHeight: true, lensSide: -48.35)
                for x: Float in [0, -35, 29] {
                    let face = translation(-sign * (mount.sideSign * x + 48.35) / 1100, cy / 1100, -cz / 1100)
                    var offset = pose.delta(view: matrix_identity_float4x4, face: face,
                                            left: translation(sign * 32 / 1100, 0, 0), right: translation(-sign * 32 / 1100, 0, 0),
                                            mount: mount, hinge: 114, openEye: 1)!
                    offset.x *= mount.sideSign
                    let shift = mode == "auto" ? bias * mount.sideSign : bias
                    precondition(simd_distance(offset, SIMD3(x + shift, 40, 70)) < 0.001)
                }
            }
        }
    }
}

func checkMountedEyes() {
    for upper in [false, true] {
        for reverse in [false, true] {
            for axis: Float in [-1, 1] {
                let mid = SIMD3<Float>(0.049, 0.023, -0.395)
                let half = SIMD3<Float>(0.030 * axis, 0.007, -0.009)
                let left = translation(half.x, half.y, half.z)
                let right = translation(-half.x, -half.y, -half.z)
                func measured(_ at: SIMD3<Float>, _ mode: String, _ open: Float = 0) -> SIMD3<Float> {
                    let mount = CameraMount(["mode": "duo", "auto": true, "camera": upper ? "top" : "floor",
                                             "mirror": reverse, "viewingEye": mode, "rangeScale": 106])
                    var pose = EyePose(registerHeight: true, lensSide: upper ? -48.35 : 48.35, upperLeftCamera: upper)
                    var result = pose.delta(view: matrix_identity_float4x4, face: translation(at.x, at.y, at.z),
                                            left: left, right: right, mount: mount, hinge: 134.06, openEye: open)!
                    result.x *= mount.sideSign
                    return result
                }
                let a = measured(mid + half, "both")
                let b = measured(mid - half, "both")
                let (low, high) = a.x < b.x ? (a, b) : (b, a)
                precondition(abs(high.x - low.x - 63.6) < 0.001)
                precondition(simd_distance(measured(mid, "both"), (low + high) * 0.5) < 0.001)
                precondition(simd_distance(measured(mid, "left"), low) < 0.001)
                precondition(simd_distance(measured(mid, "right"), high) < 0.001)
                for eye: Float in [-1, -0.5, 0, 0.5, 1] {
                    let expected = a + (b - a) * ((eye + 1) * 0.5)
                    precondition(simd_distance(measured(mid, "auto", eye), expected) < 0.001)
                }
                for closingLeft in [false, true] {
                    var choice = OpenEye()
                    var gaze: Float = 0
                    for sample in 0...60 {
                        gaze = choice.observe(leftClosed: closingLeft ? 1 : 0, rightClosed: closingLeft ? 0 : 1,
                                              at: Double(sample) / 60)
                    }
                    precondition(simd_distance(measured(mid, "auto", gaze), closingLeft ? b : a) < 0.001)
                }
            }
        }
    }
}

func checkTippedBase() {
    let left = translation(0.033, 0.025, 0.015)
    let right = translation(-0.031, 0.025, 0.015)
    let samples: [(Double, SIMD3<Float>)] = [
        (111.823, SIMD3(11, 249.63, 185.49)),
        (133.987, SIMD3(12.22, 245.84, 190.42)),
        (143.407, SIMD3(6.47, 251.36, 186.49))
    ]
    for (reported, seat) in samples {
        let opening = DuoGlass.opticalOpening(reported)
        for upper in [false, true] {
            let mount = CameraMount(["mode": "duo", "auto": true, "camera": upper ? "top" : "floor", "viewingEye": "both"])
            let theta: Float = upper ? Float(opening - 90) * .pi / 180 : .pi / 2
            let side: Float = upper ? -48.35 : 48.35
            for pitch: Float in [-3, -1, 0, 1, 3] {
                let room = simd_float4x4(simd_quatf(angle: pitch * .pi / 180, axis: SIMD3(1, 0, 0)))
                let hinge: Float = upper ? 0.0335 : -0.0335
                let view = translation(0, -hinge, 0) * room * translation(0, hinge, 0)
                let radians = pitch * .pi / 180
                var pose = EyePose(registerHeight: true, lensSide: side, upperLeftCamera: upper)
                var level = pose
                for (i, dx) in [0, 0, 0, 0, -80, 80, 0].enumerated() {
                    let eye = seat + SIMD3<Float>(Float(dx), Float(dx) / 2, -Float(dx) * 0.4)
                    let x = (eye.x - side) * (upper ? 1 : -1)
                    let y = eye.y * cos(theta) - eye.z * sin(theta) + (upper ? -33.5 : 33.5)
                    let distance = eye.y * sin(theta) + eye.z * cos(theta)
                    func head(_ pitch: Float, _ yaw: Float) -> simd_float4x4 {
                        let a = pitch * .pi / 180, b = yaw * .pi / 180
                        let rightward = cos(b) + 15 * sin(b)
                        let depth = 15 * cos(b) - sin(b)
                        let upward = 25 * cos(a) - depth * sin(a)
                        let forward = 25 * sin(a) + depth * cos(a)
                        let origin = translation((x - rightward) / 1000, (y - upward) / 1000, (-distance - forward) / 1000)
                        let nod = simd_quatf(angle: a, axis: SIMD3(1, 0, 0))
                        let turn = simd_quatf(angle: b, axis: SIMD3(0, 1, 0))
                        return origin * simd_float4x4(nod * turn)
                    }
                    if i == 0 {
                        for outside in [head(82, 10), head(5, 80)] {
                            precondition(pose.delta(view: view, face: outside, left: left, right: right,
                                                    mount: mount, hinge: opening, time: -0.05) == nil)
                        }
                    }
                    let yaw: Float = [20, 20, 20, 20, 40, -40, 0][i]
                    let face = head(i == 6 ? 15 : -20, yaw)
                    let sample = pose.delta(view: view, face: face, left: left, right: right,
                                            mount: mount, hinge: opening, time: Double(i) / 30)
                    let shared = level.delta(view: room.transpose, face: room * face, left: left, right: right,
                                             mount: mount, hinge: opening, time: Double(i) / 30)
                    if i < 3 {
                        precondition(sample == nil && shared == nil)
                    } else {
                        guard let shared, let sample else { preconditionFailure("A visible face did not register") }
                        let tilted = SIMD3(eye.x, eye.y * cos(radians) + eye.z * sin(radians),
                                          eye.z * cos(radians) - eye.y * sin(radians))
                        let base = SIMD3<Float>(0, 260, 350)
                        precondition(simd_distance(shared + base, eye) < 0.001)
                        precondition(simd_distance(sample + base, tilted) < 0.001)
                        if pitch != 0 { precondition(simd_distance(sample, shared) > 4) }
                    }
                }
            }
        }
    }
}

func checkRegisteredDisplay() {
    checkTippedBase()
    checkSelectedEye()
    checkMountedEyes()
    for reverse in [false, true] {
        for chosen in ["left", "right", "both"] {
            var relative = EyePose(registerHeight: true)
            let origin: Float = chosen == "left" ? -32 : chosen == "right" ? 32 : 0
            func reading(_ mode: String, x: Float, reverse: Bool) -> Float {
                let setting = CameraMount(["mode": "duo", "auto": true, "viewingEye": mode, "mirror": reverse])
                return relative.delta(view: matrix_identity_float4x4, face: translation(-x / 1000, 0, -0.4),
                                      left: translation(0.032, 0, 0), right: translation(-0.032, 0, 0),
                                      mount: setting, hinge: 116)!.x * setting.sideSign
            }
            precondition(abs(reading(chosen, x: 34, reverse: reverse)) < 0.001)
            precondition(abs(reading(chosen, x: 34, reverse: !reverse)) < 0.001)
            precondition(abs(reading("both", x: 34, reverse: reverse) + origin) < 0.001)
            precondition(abs(reading("right", x: 34, reverse: reverse) + origin - 32) < 0.001)
            precondition(abs(reading("left", x: 34, reverse: reverse) + origin + 32) < 0.001)
            precondition(abs(reading(chosen, x: 54, reverse: reverse) - (reverse ? -20 : 20)) < 0.001)
        }
    }
    let screen = CGRect(x: 0, y: 0, width: 669, height: 951)
    let division = CGRect(x: 0, y: 475.5, width: 669, height: 0)
    let lens = CGRect(x: 22.44249, y: 230.44831, width: 39.54153, height: 61.97528)
    let glass = DuoGlass(screen: screen, division: division, occlusion: lens)
    for (reported, optical) in [(112.774, 111.13), (124.93, 121.71), (118.852, 116.42)] {
        let opening = DuoGlass.opticalOpening(reported)
        precondition(abs(opening - optical) < 0.001)
        precondition(abs(DuoGlass.bendRadius(at: opening) * Double.pi * (180 - opening) / 360 - 3.1) < 0.0001)
    }
    for degree in 901...1500 {
        let x = Double(degree) / 10
        let step = DuoGlass.opticalOpening(x) - DuoGlass.opticalOpening(x - 0.1)
        precondition((0...0.101).contains(step))
    }
    precondition(DuoGlass.opticalOpening(175) == 175 && DuoGlass.bendRadius(at: 175) == 0)
    let mount = CameraMount(["mode": "duo", "auto": true])
    precondition(glass.crease == 475.5 && glass.cameraOnTop == true)
    precondition(mount.distance == 33.5 && glass.side(for: mount) == -48.35)
    precondition(glass.side(for: CameraMount(["mode": "duo"])) == nil)
    for sign: Float in [-1, 1] {
        for reversed in [false,true] {
            for (choice,shift): (String, Float) in [("both", 0), ("left", -32), ("right", 32)] {
                let active = CameraMount(["mode":"duo", "auto":true, "viewingEye":choice, "mirror":reversed])
                var camera = glass.capturePose(for: active, registerHeight: true)
                var centered = glass.capturePose(for: active, registerHeight: true, centerSide: true)
                let left = translation(sign*0.032, 0, 0)
                let right = translation(-sign*0.032, 0, 0)
                for side: Float in [31, 0, 60, -60, 30, -30, 0] {
                    let face = translation(sign*(side+48.35)/1000, 0.10, -0.32)
                    let absolute = camera.delta(view: matrix_identity_float4x4, face: face, left: left, right: right,
                                                mount: active, hinge: 111.13)!
                    let relative = centered.delta(view: matrix_identity_float4x4, face: face, left: left, right: right,
                                                  mount: active, hinge: 111.13)!
                    precondition(abs(absolute.x * active.sideSign - (active.sideSign * side + shift)) < 0.001)
                    precondition(abs(relative.x * active.sideSign - active.sideSign * (side-31)) < 0.001)
                    precondition(abs(absolute.y - relative.y) < 0.001 && abs(absolute.z - relative.z) < 0.001)
                }
            }
        }
    }
    let rotated = CGRect(x: screen.width - lens.maxX, y: screen.height - lens.maxY, width: lens.width, height: lens.height)
    let lower = DuoGlass(screen: screen, division: division, occlusion: rotated)
    precondition(lower.side(for: mount) == nil)
    let floor = CameraMount(["mode": "duo", "camera": "floor", "auto": true])
    precondition(lower.side(for: floor) == 48.35)
    let missed = DuoGlass(screen: screen, division: lens, occlusion: nil)
    precondition(missed.crease == screen.midY && missed.side(for: mount) == nil)
    precondition(DuoGlass(screen: screen, division: nil, occlusion: division).cameraOnTop == nil)
    for percent in [80, 100, 120] {
        for reversed in [false, true] {
            let active = CameraMount(["mode": "duo", "auto": true, "viewingEye": "both", "mirror": reversed, "rangeScale": percent])
            var registered = glass.capturePose(for: active, registerHeight: true)
            var fallback = missed.capturePose(for: active, registerHeight: true)
            for side: Float in [24, 0, -51, 51, 0] {
                func sample(_ pose: inout EyePose) -> Float {
                    let rawMillimeters = (side + DuoGlass.lensToMidline) / active.scale
                    let face = translation(rawMillimeters / 1000, 0.10 / active.scale, -0.32 / active.scale)
                    return pose.delta(view: matrix_identity_float4x4, face: face,
                                      left: translation(0.032, 0, 0), right: translation(-0.032, 0, 0),
                                      mount: active, hinge: 111.13)!.x
                }
                precondition(abs(sample(&registered) - side) < 0.001)
                precondition(abs(sample(&fallback) - (side - 24)) < 0.001)
            }
        }
    }
    for angle: Float in [90, 105, 115.91, 126, 150] {
        let rotation = (90 - angle) * .pi / 180
        for start: Float in [-37, 0, 37] {
            var calibrated = EyePose(registerHeight: true, lensSide: glass.side(for: mount))
            var relative = EyePose(registerHeight: true)
            func reading(_ x: Float, _ pose: inout EyePose) -> SIMD3<Float> {
                let y: Float = 197 * cos(rotation) + 430 * sin(rotation) - 33.5
                let z: Float = -197 * sin(rotation) + 430 * cos(rotation)
                let face = translation(-(x + 48.35) * 0.001, y * 0.001, -z * 0.001)
                return pose.delta(view: matrix_identity_float4x4, face: face,
                                  left: translation(0.032, 0, 0), right: translation(-0.032, 0, 0),
                                  mount: mount, hinge: Double(angle))!
            }
            for side: Float in [start, -52, 52, 0] {
                precondition(simd_distance(reading(side, &calibrated), SIMD3(side, -63, 80)) < 0.001)
                precondition(simd_distance(reading(side, &relative), SIMD3(side - start, -63, 80)) < 0.001)
            }
        }
    }
}

func checkRegistration() {
    checkRegisteredDisplay()
    let mount = CameraMount(["mode": "duo", "auto": true])
    precondition(mount.measuredEye)
    precondition(!CameraMount(["mode": "duo", "auto": true, "manualEye": true]).measuredEye)
    precondition(!CameraMount(["mode": "flat", "auto": true]).measuredEye)
    precondition(!CameraMount(["mode": "duo", "auto": false]).measuredEye)
    let left = translation(0.032, 0, 0)
    let right = translation(-0.032, 0, 0)
    for rate: Double in [30, 60] {
        var acquired = EyePose(registerHeight: true, lensSide: -48.35, upperLeftCamera: true)
        for i in 0..<5 {
            let reading = acquired.delta(view: matrix_identity_float4x4, face: translation(0.04835, 0, -0.36),
                                         left: left, right: right, mount: mount, hinge: 130, time: Double(i)/rate)
            if i < 3 {
                precondition(reading == nil)
            } else {
                precondition(abs(reading!.x) < 0.001)
            }
        }
        var pose = EyePose(registerHeight: true)
        var clock = 0.0
        func measure(_ x: Float, eye: Float = 0) -> Float? {
            defer { clock += 1 / rate }
            return pose.delta(view: matrix_identity_float4x4, face: translation(-x * 0.001, 0, -0.39),
                              left: left, right: right, mount: mount, hinge: 126, time: clock, openEye: eye)?.x
        }
        precondition(measure(37) == nil)
        while clock < 0.24 { precondition(measure(36 - Float(clock) * 150) == nil) }
        while clock < 0.75 { _ = measure(0) }
        precondition(abs(measure(-50)! + 50) < 2)
        precondition(abs(measure(50)! - 50) < 2)
        precondition(abs(measure(0, eye: -1)! + 32) < 2)
        precondition(abs(measure(0, eye: 1)! - 32) < 2)
        for direction: Float in [-1, 1] {
            for held in [false, true] {
                var auto = OpenEye()
                var relative = EyePose(registerHeight: true)
                var received = false
                for i in (held ? -Int(rate) : 0)...Int(rate) {
                    let time = Double(i) / rate
                    let value = auto.observe(leftClosed: direction == 1 ? 1 : 0,
                                             rightClosed: direction == -1 ? 1 : 0, at: time)
                    if i < 0 { continue }
                    let offset = relative.delta(view: matrix_identity_float4x4, face: translation(-0.034, 0, -0.4),
                                                left: left, right: right, mount: mount, hinge: 116,
                                                time: time, openEye: value, choosingEye: auto.isChoosing)
                    if let offset {
                        precondition(abs(offset.x) < 0.001 && value == direction)
                        received = true
                    }
                }
                precondition(received)
            }
        }
        var blink = OpenEye()
        func sample(_ left: Float, _ right: Float) -> Float {
            defer { clock += 1 / rate }
            return blink.observe(leftClosed: left, rightClosed: right, at: clock)
        }
        for _ in 0..<Int(rate * 0.20) {
            precondition(sample(0.95, 0.02) == 0)
        }
        precondition(sample(0, 0) == 0)
        for _ in 0..<Int(rate) { _ = sample(0, 0.95) }
        precondition(sample(0, 1) == -1)
        for _ in 0..<Int(rate * 0.6) { _ = sample(0, 0) }
        precondition(sample(0, 0) == 0)
        for _ in 0..<Int(rate) { _ = sample(0.94, 0.10) }
        precondition(sample(1, 0) == 1)
        clock += 0.3
        precondition(sample(0, 0) == 0)
    }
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
    for (normal, up): (Float, Float) in [(-1,-1), (-1,1), (1,-1), (1,1)] {
        var aligned = EyePose(registerHeight: true)
        let angle: Float = 126
        let rotation = (90 - angle) * .pi / 180
        func measure(_ x: Float, _ y: Float, _ z: Float) -> SIMD3<Float> {
            let cy = y*cos(rotation) + z*sin(rotation) - 68
            let cz = -y*sin(rotation) + z*cos(rotation)
            var face = translation(normal*(x+37)/1000, up*cy/1000, -cz/1000)
            face.columns.1.y = up
            return aligned.delta(view: matrix_identity_float4x4, face: face,
                                 left: translation(-normal*0.033, 0, 0), right: translation(normal*0.033, 0, 0),
                                 mount: mount, hinge: Double(angle))!
        }
        precondition(simd_distance(measure(0,285,390), SIMD3(0,25,40)) < 0.001)
        precondition(simd_distance(measure(55,285,390), SIMD3(55,25,40)) < 0.001)
        precondition(simd_distance(measure(0,315,390), SIMD3(0,55,40)) < 0.001)
        precondition(simd_distance(measure(0,285,320), SIMD3(0,25,-30)) < 0.001)
        precondition(simd_distance(measure(46,249,302), SIMD3(46,-11,-48)) < 0.001)
        precondition(simd_distance(measure(-48,262,326), SIMD3(-48,2,-24)) < 0.001)
        let raised = SIMD3<Float>(32, 4, 6)
        let half = SIMD3<Float>(normal * raised.x, up * raised.y, -raised.z) * 0.001
        let along = translation(half.x,half.y,half.z)
        let opposite = translation(-half.x,-half.y,-half.z)
        var face = translation(normal * 0.037, up * 0.008, -0.44)
        face.columns.1.y = 1
        let eyeOffset = mount.viewer(raised, at: 126) - mount.viewer(.zero, at: 126)
        for side: Float in [-1, 1] {
            let one = aligned.delta(view: matrix_identity_float4x4, face: face,
                                    left: opposite, right: along,
                                    mount: mount, hinge: 126, openEye: side)!
            let both = aligned.delta(view: matrix_identity_float4x4, face: face,
                                     left: opposite, right: along, mount: mount, hinge: 126)!
            precondition(simd_distance(one - both, side * eyeOffset) < 0.001)
        }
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

func checkChoiceAtTheEdge() {
    let settled = Array(repeating: hand(0.48), count: 5)
    let traces = (0..<7).map { i in hand(0.48 + Double(i) * 0.033, 0.35 + sin(Double(i) * .pi / 6) * 0.031) }
    precondition(actions(settled + traces, step: 1.0/15) == [.previous])
    precondition(actions(Array(traces.reversed()), step: 1.0/15) == [.next])
    var soft = (0..<8).map { i in hand(0.36 + Double(i) * 0.039) }
    soft[3] = .unknown
    precondition(actions(soft,step:1.0/15) == [.previous])
    precondition(actions(soft,step:0.1).isEmpty)
    for frame in [HandShape.unknown, .absent, .released] {
        soft[3] = frame
        precondition(actions(soft,step:1.0/15) == [.previous])
        precondition(actions(soft,step:0.1).isEmpty)
    }
    for frame in [hand(0.48, fist:true), hand(0.48, pointing:true), hand(0.48, pinch:true), .multiple] {
        soft[3] = frame
        precondition(actions(soft,step:1.0/15).isEmpty)
    }
    let backswing = [0.44,0.41,0.38,0.44,0.48,0.55,0.61,0.65].map { hand($0) }
    precondition(actions(backswing,step:1.0/15) == [.previous])
    precondition(actions(Array(repeating: hand(0.56),count:12),step:1.0/15).isEmpty)
    let halfSeen = (0..<7).map { i in hand(0.55 - 0.036 * Double(i), missing:.littleTip) }
    precondition(actions(halfSeen,step:1.0/15) == [.next])
    let sideways = (0..<7).map { i in hand(0.52 - 0.036 * Double(i), 0.33 + 0.022 * Double(i)) }
    precondition(actions(sideways,step:1.0/15).isEmpty)
    let image = FrontImage(display:CGAffineTransform(scaleX:-1,y:1),width:1440,height:1080)!
    var tracking = HandTracking()
    tracking.configure(true)
    var detected = [HandAction]()
    for (n,frame) in traces.enumerated() {
        let time = 5 + Double(n)/15
        precondition(tracking.start(at:time,now:time+0.127))
        if case .gesture(let a) = tracking.finish(HandObservation([frame], image:image), at:time, now:time+0.147) {
            detected.append(a)
        }
    }
    precondition(detected == [.previous])
    precondition(!tracking.start(at:6,now:6.19))
    func sweepOverMissingFace(_ gap:Double) -> [HandAction] {
        var input = HandTracking()
        input.configure(true)
        var commands = [HandAction]()
        for i in 0...5 {
            let t = 1.0 + Double(i) / 15.0 + (i > 2 ? gap : 0.0)
            precondition(input.start(at:t,now:t+0.09))
            let sample = hand(0.33 + Double(i)*0.042)
            if case .gesture(let command) = input.finish(HandObservation([sample],image:image),at:t,now:t+0.108) {
                commands.append(command)
            }
            if i == 2 { input.lostFace(at:t+gap) }
        }
        return commands
    }
    precondition(sweepOverMissingFace(1.0/30) == [.previous])
    precondition(sweepOverMissingFace(0.16).isEmpty)
    var stale = HandTracking()
    stale.configure(true)
    precondition(stale.start(at:1,now:1.079))
    stale.lostFace(at:1.016)
    precondition(stale.finish(nil,at:1,now:1.106) == nil && stale.enabled)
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

func checkHandSearchCadence() {
    let clear = HandObservation([], image: front)
    let candidate = HandObservation([.unknown], image: front)
    let point = HandObservation([hand(0.5, pointing: true)], image: front)
    for rate in [30, 60] {
        for direction in [-1.0, 1.0] {
            var tracking = HandTracking()
            tracking.configure(true)
            let entering = rate * 3 + 1
            let end = entering + (rate == 60 ? 16 : 8)
            var moves = [HandAction]()
            for frame in 0..<(rate * 4) {
                let t = Double(frame) / Double(rate)
                guard tracking.start(at: t, now: t + 0.048) else { continue }
                let dx = Double(frame - entering) * (rate == 60 ? 0.02 : 0.035)
                let palm = hand(0.5 + direction * (dx - 0.2))
                let sample = (entering..<end).contains(frame) ? HandObservation([palm], image: front) : clear
                if case .gesture(let action) = tracking.finish(sample, at: t, now: t + 0.07) {
                    moves.append(action)
                }
            }
            precondition(moves == [direction > 0 ? .previous : .next])
        }
        for phase in 0..<(rate / 10) {
            var tracking = HandTracking()
            tracking.configure(true)
            var empty = 0
            var first: Int?
            var hit: Int?
            let entering = 3 * rate + phase
            for frame in 0..<(4 * rate) {
                let t = Double(frame) / Double(rate)
                if !tracking.start(at: t, now: t + 0.048) { continue }
                if (rate..<(3 * rate)).contains(frame) { empty += 1 }
                if frame == entering - rate / 10 { precondition(tracking.searching) }
                if first != nil { precondition(!tracking.searching) }
                var sample = clear
                if frame >= entering {
                    sample = first == nil ? candidate : point
                    if first == nil { first = frame }
                }
                if case .control(let control) = tracking.finish(sample, at: t, now: t + 0.07), hit == nil {
                    precondition(control.kind == .point)
                    hit = frame
                }
            }
            precondition(empty == (rate == 60 ? 40 : 30))
            guard let first, let hit else { preconditionFailure() }
            precondition(first - entering < (rate == 60 ? 3 : 2))
            precondition(hit - first == (rate == 60 ? 6 : 4))
        }
    }
}

func checkEmptyFrameSearch() {
    func make(_ width: Int = 640, _ height: Int = 480,
              _ format: OSType = kCVPixelFormatType_420YpCbCr8BiPlanarFullRange) -> CVPixelBuffer {
        var image: CVPixelBuffer?
        let status = CVPixelBufferCreate(nil, width, height, format, nil, &image)
        precondition(status == kCVReturnSuccess)
        return image!
    }
    func fill(_ image: CVPixelBuffer, slope: Int = 0, flat: Bool = false,
              edge: Int? = nil, chroma: Bool = false) {
        precondition(CVPixelBufferLockBaseAddress(image, []) == kCVReturnSuccess)
        defer { CVPixelBufferUnlockBaseAddress(image, []) }
        for plane in 0...1 {
            let base = CVPixelBufferGetBaseAddressOfPlane(image, plane)!.assumingMemoryBound(to: UInt8.self)
            let stride = CVPixelBufferGetBytesPerRowOfPlane(image, plane)
            let height = CVPixelBufferGetHeightOfPlane(image, plane)
            let width = CVPixelBufferGetWidth(image)
            for j in 0..<height {
                for i in 0..<width {
                    let change = edge.map { abs(i - $0) < 35 } ?? false
                    let delta = (change && chroma == (plane == 1)) ? 17 : 0
                    let checker = (i / 16 + j / 17).isMultiple(of: 2)
                    let wall = (flat && i < 176 && j < 140) || plane == 1
                    let value = wall ? 116 : checker ? 54 : 168
                    base[j * stride + i] = UInt8(value + delta + (plane == 0 ? slope : 0))
                }
            }
        }
    }
    let image = make()
    fill(image)
    let rotated = FrontImage(display: CGAffineTransform(rotationAngle: .pi / 2), width: 640, height: 480)!
    for edge in [0, 310, 639] {
        for chroma in [false, true] {
            var search = EmptyFrameSearch()
            fill(image)
            for i in 0...20 {
                let skipped = search.unchanged(image, image: front, at: Double(i) / 10)
                precondition(skipped == (i >= 3 && i != 10 && i != 20))
            }
            fill(image, edge: edge, chroma: chroma)
            precondition(!search.unchanged(image, image: front, at: 2.1))
            precondition(!search.unchanged(image, image: front, at: 2.2))
        }
    }

    var search = EmptyFrameSearch()
    func prime() {
        search.invalidate()
        for i in 0...4 {
            let skipped = search.unchanged(image, image: front, at: Double(i) / 10)
            if i == 4 { precondition(skipped) }
        }
    }
    fill(image)
    prime()
    for stamp: Double? in [nil, .nan, .infinity, 0.39, 0.4, 0.65] {
        precondition(!search.unchanged(image, image: front, at: stamp))
        prime()
    }
    let resized = make(384, 288)
    fill(resized)
    for input: CVPixelBuffer? in [nil, make(128, 96), make(640, 480, kCVPixelFormatType_32BGRA), resized] {
        precondition(!search.unchanged(input, image: front, at: 0.5))
        prime()
    }
    precondition(!search.unchanged(image, image: rotated, at: 0.5))
    prime()
    fill(image, slope: 3)
    precondition(!search.unchanged(image, image: front, at: 0.5))
    fill(image, flat: true)
    prime()
    fill(image, slope: 1, flat: true)
    precondition(!search.unchanged(image, image: front, at: 0.5))
    prime()
    search.invalidate()
    precondition(!search.unchanged(image, image: front, at: 0.5))
}

func checkBlankFrame() async throws {
    let source = CIImage(color: .black).cropped(to: CGRect(x: 0, y: 0, width: 640, height: 480))
    let image = FrontImage(display: CGAffineTransform(scaleX: -1, y: 1), width: 640, height: 480)!
    let detector = HandVision()
    for _ in 0..<3 {
        let observation = try await detector.observe(source, image: image)
        guard case .absent = observation.shape else { preconditionFailure() }
    }
}

checkRegistration()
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
checkChoiceAtTheEdge()
checkHandSearchCadence()
checkEmptyFrameSearch()
try await checkBlankFrame()
print("AAC origin, command, session, eye, hinge, hand gesture and display checks passed")
