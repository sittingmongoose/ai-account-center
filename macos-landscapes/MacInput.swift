import CoreGraphics
import Foundation
import QuartzCore
import simd

enum MacLaunch {
    static func resolution(_ config: [String: String]) -> DisplayPlan.Resolution {
        config["LANDSCAPE_POLICY"].flatMap(DisplayPlan.Resolution.init(rawValue:)) ??
            (benchmark(config) && usesPanel(config) ? .native : .auto)
    }

    static func benchmark(_ config: [String: String]) -> Bool {
        !(config["LANDSCAPE_LIST"] ?? "").split(separator: ",").isEmpty ||
            config["LANDSCAPE_CAPACITY"] != nil || config["LANDSCAPE_CHECK_SONGS"] == "1"
    }

    static func usesPanel(_ config: [String: String]) -> Bool {
        guard benchmark(config) else { return true }
        if let layout = config["LANDSCAPE_LAYOUT"] { return layout == "window" }
        return config["LANDSCAPE_CAPACITY"] != nil
    }

    static func closeUps(_ config: [String: String], visits: Int) -> [Bool]? {
        guard visits > 0 else { return [] }
        let request = config["LANDSCAPE_CLOSER"] ?? "0"
        if !request.contains(",") { return Array(repeating: request == "1", count: visits) }
        let entries = request.split(separator: ",", omittingEmptySubsequences: false)
        guard entries.count == visits, entries.allSatisfy({ $0 == "1" || $0 == "0" }) else { return nil }
        return entries.map { $0 == "1" }
    }

    static func hdr(_ config: [String: String], supported: Bool) -> Bool {
        !usesPanel(config) || supported
    }
}

enum MacAction: Equatable {
    case scene(Int), step(Int), rotate(Double), detail, tour, replay, camera, center, hands, controls, sound, quit

    static func key(_ characters: String, command: Bool = false, repeating: Bool = false, mixerFocused: Bool = false) -> Self? {
        let key = characters.lowercased()
        if command { return key == "q" || key == "w" ? .quit : nil }
        switch key {
        case "a": return .rotate(-0.08)
        case "d": return .rotate(0.08)
        default: break
        }
        guard !repeating else { return nil }
        switch key {
        case "\u{1b}": return .quit
        case "\u{f702}": return .step(-1)
        case "\u{f703}": return .step(1)
        case " ", "\r": return mixerFocused ? nil : .detail
        case "t": return .tour
        case "r": return .replay
        case "f": return .camera
        case "c": return .center
        case "g": return .hands
        case "h": return .controls
        case "s": return .sound
        default:
            guard let number = Int(key), (1...MacScene.order.count).contains(number) else { return nil }
            return .scene(number - 1)
        }
    }
}

enum MacScene {
    static let order = ["skyline", "beams", "heat", "ring", "deck", "columns", "stack", "ribbon"]
    static let names = ["Rainy Skyline", "Singapore Strait", "Atlantic Light", "Crater Cove",
                        "Kyoto", "Prairie Storm", "Sandstone Canyon", "Alpine Valley"]

    static func step(from index: Int, by distance: Int) -> Int {
        (index + distance + order.count) % order.count
    }
}

struct MacControlFrames {
    let title: CGRect
    let bar: CGRect
    let mixer: CGRect

    init(bounds: CGRect, top: CGFloat, bottom: CGFloat, soundOpen: Bool = false) {
        let width = min(bounds.width - 32, 850)
        bar = CGRect(x: bounds.midX - width / 2, y: bounds.maxY - bottom - 114, width: width, height: 90)
        title = CGRect(x: bounds.minX + 22, y: bounds.minY + top + 14, width: 298, height: 56)
        let mixerWidth = soundOpen ? min(612, bounds.width - 44) : 124
        let x = bounds.maxX - 22 - mixerWidth
        let y = x < title.maxX + 12 ? title.maxY + 8 : title.minY
        mixer = CGRect(x: x, y: y, width: mixerWidth, height: title.height)
    }
}

enum MacSurface {
    static func composedByTheWindowServer(on device: (any MTLDevice)?) -> CAMetalLayer {
        let layer = CAMetalLayer()
        layer.device = device
        layer.pixelFormat = .rgba16Float
        layer.colorspace = CGColorSpace(name: CGColorSpace.extendedLinearSRGB)
        layer.isOpaque = false
        layer.maximumDrawableCount = 3
        layer.framebufferOnly = true
        return layer
    }
}

struct MacViewport {
    static let headShare = 0.7
    let points: CGSize
    let millimeters: CGSize
    var safeTop: CGFloat = 0
    var safeBottom: CGFloat = 0

    static func useHDR(potential: Double, reference: Double) -> Bool {
        potential.isFinite && potential > 1 && reference.isFinite && reference > 0
    }

    static func refresh(maximum: Int, mode: Double) -> Int {
        let ceiling = maximum > 0 ? min(maximum, 120) : 60
        guard mode.isFinite, mode >= 1, mode < Double(ceiling) else { return ceiling }
        return Int(mode.rounded())
    }

    static func cadence(peak: Int, fast: Bool, nativeRate: Bool) -> Int {
        guard fast else { return min(peak, 30) }
        return nativeRate ? peak : min(peak, 60)
    }

    func layout(controls: MacControlFrames? = nil) -> [String: Any] {
        let size: [String: CGFloat] = [
            "width": points.width, "height": points.height,
            "top": controls.map { max($0.title.maxY, $0.mixer.maxY) } ?? safeTop,
            "bottom": controls?.bar.minY ?? points.height - safeBottom
        ]
        let config: [String: Any] = [
            "mode": "flat", "window": true, "widthMm": millimeters.width, "heightMm": millimeters.height,
            "auto": true, "instrument": false, "tabletop": true, "reference": "margin", "mirror": false,
            "gentle": true, "hinge": 0.5, "stripMm": 0, "angle": 180,
            "eyeX": 0, "eyeY": 0, "eyeZ": 550,
            "headShare": Self.headShare
        ]
        return ["size": size, "config": config]
    }

    static func pane(in bounds: CGRect, emulating pixels: CGSize?) -> CGRect {
        guard let pixels, pixels.width > 0, pixels.height > 0 else { return bounds }
        let fit = min(bounds.width / pixels.width, bounds.height / pixels.height)
        let size = CGSize(width: pixels.width * fit, height: pixels.height * fit)
        return CGRect(x: bounds.midX - size.width / 2, y: bounds.midY - size.height / 2, width: size.width, height: size.height)
    }

    static func normalized(_ point: CGPoint, in pane: CGRect) -> CGPoint? {
        guard pane.width > 0, pane.height > 0 else { return nil }
        let x = (point.x - pane.minX) / pane.width
        let y = (point.y - pane.minY) / pane.height
        guard (0...1).contains(x), (0...1).contains(y) else { return nil }
        return CGPoint(x: x, y: y)
    }
}

struct MacPress {
    let origin: CGPoint
    let time: Double
    let id: Int
    private(set) var dragging = false
    private var previous: CGFloat

    init(origin: CGPoint, time: Double, id: Int) {
        self.origin = origin
        self.time = time
        self.id = id
        previous = origin.x
    }

    mutating func turn(to position: CGPoint, width: CGFloat) -> Double? {
        guard width > 0, dragging || hypot(position.x - origin.x, position.y - origin.y) >= 4 else { return nil }
        dragging = true
        defer { previous = position.x }
        return (position.x - previous) / width * 4.8
    }

    func payload(in pane: CGRect) -> [String: Any]? {
        guard !dragging, let p = MacViewport.normalized(origin, in: pane) else { return nil }
        return ["id": id, "x": p.x, "y": p.y, "pressedAt": time]
    }
}

struct CameraIntent {
    private enum State {
        case idle
        case requested(UUID)
        case approved
    }

    private var state: State = .idle

    var pending: UUID? {
        if case .requested(let token) = state { return token }
        return nil
    }

    var granted: Bool {
        switch state {
        case .idle, .requested: return false
        case .approved: return true
        }
    }

    mutating func request() -> UUID {
        let token = UUID()
        state = .requested(token)
        return token
    }

    mutating func answer(_ token: UUID, allowed: Bool) -> Bool {
        guard pending == token else { return false }
        state = allowed ? .approved : .idle
        return true
    }

    func shouldStart(active: Bool, tracking: Bool) -> Bool {
        granted && active && !tracking
    }

    mutating func cancel() { state = .idle }
}

struct MacFace: Sendable {
    static let interPupilMeters: Float = 0.063
    static let assumedFieldOfView: Float = 68
    let left: SIMD3<Float>
    let right: SIMD3<Float>
    let proportions: SIMD2<Float>?
    var heightRatio: Float? { proportions?.y }

    init?(_ a: CGPoint, _ b: CGPoint, width: Int, height: Int, yaw: Float? = nil,
          fieldOfView: Float = MacFace.assumedFieldOfView, lowerFace: CGPoint? = nil) {
        let yaw = yaw ?? 0
        let span = Float(hypot(a.x - b.x, a.y - b.y))
        guard width > 0, height > 0, span.isFinite, span > 1, abs(yaw) < .pi / 2,
              (0...CGFloat(width)).contains(a.x), (0...CGFloat(width)).contains(b.x),
              (0...CGFloat(height)).contains(a.y), (0...CGFloat(height)).contains(b.y) else { return nil }
        guard fieldOfView > 0, fieldOfView < 180 else { return nil }
        let focal = Float(width) * 0.5 / tan(fieldOfView * .pi / 360)
        let scale = Self.interPupilMeters * cos(yaw) / span
        func point(_ p: CGPoint) -> SIMD3<Float> {
            SIMD3((Float(p.x) - Float(width) * 0.5) * scale,
                  (Float(p.y) - Float(height) * 0.5) * scale, -focal * scale)
        }
        left = point(a.x > b.x ? a : b)
        right = point(a.x > b.x ? b : a)
        if let lowerFace {
            let dx = Float(a.x - b.x), dy = Float(a.y - b.y)
            let u = Float(a.x - lowerFace.x), v = Float(a.y - lowerFace.y)
            let perpendicular = (dx * v - dy * u) / (span * span)
            let parallel = (dx * u + dy * v) / (span * span) - 0.5
            let offset = perpendicular < 0 ? -parallel : parallel
            proportions = perpendicular.isFinite && perpendicular != 0 && offset.isFinite
                ? SIMD2(offset, abs(perpendicular)) : nil
        } else {
            proportions = nil
        }
    }

    var center: SIMD3<Float> { (left + right) * 0.5 }

    private init(left: SIMD3<Float>, right: SIMD3<Float>, proportions: SIMD2<Float>?) {
        self.left = left
        self.right = right
        self.proportions = proportions
    }

    func placed(at point: SIMD3<Float>) -> Self {
        let half = (left - right) * 0.5
        return Self(left: point + half, right: point - half, proportions: proportions)
    }

    static func viewer(in candidates: [Self], following previous: Self?) -> Self? {
        let target = previous?.center ?? .zero
        return candidates.min { simd_distance_squared($0.center, target) < simd_distance_squared($1.center, target) }
    }

    func delta(_ pose: inout EyePose, mount: CameraMount, time: Double) -> SIMD3<Float>? {
        let half = (left - right) * 0.5
        var head = matrix_identity_float4x4
        head.columns.3 = SIMD4(center, 1)
        var leftEye = matrix_identity_float4x4
        leftEye.columns.3 = SIMD4(half, 1)
        var rightEye = matrix_identity_float4x4
        rightEye.columns.3 = SIMD4(-half, 1)
        return pose.delta(view: matrix_identity_float4x4, face: head, left: leftEye, right: rightEye,
                          mount: mount, hinge: nil, time: time, openEye: 0, choosingEye: false)
    }
}

struct MacWebcamPose {
    private struct Interruption {
        let began: Double
        var scale: Float?
    }

    private static let headSpeed: Float = 0.62
    private static let sameMovement: Float = 0.25
    private var stamp: Double?
    private var interruption: Interruption?
    private(set) var accepted: Double = 0
    private var ratio: Float?
    private var origin: Float = 0
    private var distance: Float = 0
    private var reading: Float = 0
    private var previous: Float = 0
    private var preceding: Float = 0
    private var depthRates = SIMD2<Float>.zero
    private var position = SIMD2<Float>.zero

    static func centroid(_ points: [CGPoint]) -> CGPoint? {
        guard !points.isEmpty else { return nil }
        var x = CGFloat.zero, y = CGFloat.zero
        for point in points {
            x += point.x
            y += point.y
        }
        guard x.isFinite, y.isFinite else { return nil }
        return CGPoint(x: x / CGFloat(points.count), y: y / CGFloat(points.count))
    }

    private static func shared(_ a: Float, _ b: Float) -> Float {
        a * b > 0 ? (abs(a) < abs(b) ? a : b) : 0
    }

    private func heightRatio(_ face: MacFace) -> Float? {
        face.heightRatio.map { $0 * distance / -face.center.z }
    }

    private func heightDepth(_ face: MacFace) -> Float? {
        guard let height = face.heightRatio, let ratio else { return nil }
        return -face.center.z * ratio / height
    }

    private func resumedScale(_ face: MacFace) -> Float {
        let width = -face.center.z
        let absolute = width - distance
        let seen = Self.shared(absolute, width * distance / reading - distance)
        let agreed = Self.shared(seen, heightDepth(face).map { $0 - distance } ?? absolute)
        let trust = seen == 0 ? 0 : agreed / seen
        return (distance + agreed + (seen - agreed) * trust * trust) / width
    }

    mutating func update(_ face: MacFace, at time: Double, motion: MacMotionFit? = nil) -> MacFace? {
        let raw = face.center
        let horizontal = -raw.z
        let ray = SIMD2(raw.x, raw.y) / horizontal
        guard let last = stamp else {
            stamp = time
            accepted = time
            ratio = face.heightRatio
            origin = horizontal
            distance = horizontal
            reading = horizontal
            previous = horizontal
            preceding = horizontal
            position = ray * distance
            return face
        }
        guard time > last else { return face.placed(at: SIMD3(position, -distance)) }
        let history = depthRates
        depthRates = .zero
        let elapsed = Float(time - accepted)
        let dt = min(Float(time - last), 1 / 15)
        stamp = time
        if time - last > MacMotionSequence.longestStep {
            interruption = Interruption(began: accepted)
            return nil
        }
        if let motion, interruption == nil, elapsed <= 0.15 {
            let scale = motion.face.center.z / motion.origin.z
            let angular = motion.displacement / motion.focalLength
            let lateral = simd_length(angular) * distance
            let radial = abs(scale - 1) * distance
            let ratio = lateral / max(0.001, radial + 0.004)
            let noise = motion.residual / max(0.8, 0.016 * motion.span)
            let weight = 1 / (1 + ratio * ratio * noise * noise * 1.7)
            let expansion = distance * (scale - 1)
            let limit = 0.9 * dt + 0.002
            let valid = dt > 0 && abs(expansion) <= limit
            var change: Float = 0
            var rates = SIMD2<Float>.zero
            if valid {
                let measured = weight * expansion
                rates.x = history.x + (measured / dt - history.x) / 3
                rates.y = history.y + (rates.x - history.y) / 3
                let forecast = (2 * rates.x - rates.y) * dt
                let uncertainty = motion.residual * distance / motion.span
                let correction = max(-uncertainty, min(uncertainty, forecast - measured))
                change = max(-limit, min(limit, measured + correction))
            }
            let predicted = distance + change
            let disagreement = horizontal - predicted
            let alignment = max(0, 1 - abs(disagreement) / (0.18 * distance))
            let correction = min(1, dt * 1.7) * max(-0.02, min(0.02, disagreement)) * weight
            let z = predicted + alignment * correction
            let trackedRay = position / distance + angular
            let drift = (ray - trackedRay) * z
            let reliable = simd_length(drift) < 0.03
            let estimate = trackedRay * z + (reliable ? drift * min(1, dt * 8) : .zero)
            let shift = estimate - position
            guard simd_length(shift) <= 0.004 + 1.2 * dt else {
                return face.placed(at: SIMD3(position, -distance))
            }
            accepted = time
            reading = horizontal
            depthRates = rates
            position = estimate
            distance = z
            previous = z
            preceding = z
            return face.placed(at: SIMD3(position, -z))
        }
        let stepLimit = dt * 0.54
        let departure = simd_distance(position, ray * distance)
        let aperture = max(0.085, distance * 0.18)
        let unseen = Float(time - (interruption?.began ?? accepted))
        guard abs(horizontal - distance) <= aperture + unseen * 0.8,
              departure <= 0.035 + unseen * 0.8 else {
            return face.placed(at: SIMD3(position, -distance))
        }
        accepted = time
        if let gap = interruption {
            let here = SIMD3(position, -distance)
            let scale = gap.scale ?? resumedScale(face)
            interruption?.scale = scale
            let goal = raw * scale
            let shift = goal - here
            let length = simd_length(shift)
            let continued = gap.scale == nil && unseen <= Self.sameMovement && length <= unseen * Self.headSpeed
            let limit = continued ? length : dt * 0.9
            let resumed = length > limit ? here + shift * (limit / length) : goal
            position = SIMD2(resumed.x, resumed.y)
            distance = -resumed.z
            previous = distance
            preceding = distance
            if length <= limit {
                interruption = nil
                reading = horizontal
                if !continued {
                    ratio = heightRatio(face)
                    origin = distance
                }
            }
            return face.placed(at: resumed)
        }
        reading = horizontal
        if ratio == nil { ratio = heightRatio(face) }
        var goal = distance
        if let vertical = heightDepth(face) {
            let x = horizontal - distance, y = vertical - distance
            let near = Self.shared(x, y)
            if near != 0 {
                let agreement = max(0, 1 - abs(x - y) / (0.08 * origin))
                goal += near + agreement * ((x + y) * 0.5 - near)
            }
        } else if ratio == nil {
            goal = horizontal
        }
        let median = max(min(previous, preceding), min(max(previous, preceding), goal))
        preceding = previous
        previous = goal
        let error = median - distance
        let change = abs(error) / origin
        let moving = min(1, change / 0.050)
        let settle = 1 - exp(-dt / (0.19 - 0.15 * moving))
        let confidence = min(1, change / 0.028)
        let forward = error * settle * confidence * confidence
        let shift = ray * (distance + forward) - position
        let speed = min(1, simd_length(shift) / (0.29 * dt))
        let travel = shift * (1 - exp(-dt / (0.052 - 0.042 * speed)))
        let length = simd_length(SIMD3(travel, forward))
        let blend = length > stepLimit ? stepLimit / length : 1
        position += travel * blend
        distance += forward * blend
        return face.placed(at: SIMD3(position, -distance))
    }
}
