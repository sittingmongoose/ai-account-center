import Foundation
import simd

struct DisplayHeadroom {
    let current: Double
    let potential: Double

    init(current: Double, potential: Double) {
        self.current = current.isFinite && current >= 1 ? current : 1
        self.potential = potential.isFinite ? max(self.current, potential) : self.current
    }

    var detail: [String: Any] {
        ["currentEDRHeadroom": current, "potentialEDRHeadroom": potential]
    }
}

struct DisplayCommand {
    let generation: Int
    let active: Bool
    let fast: Bool

    init?(_ body: Any) {
        guard let message = body as? [String: Any], message["action"] as? String == "display",
              let number = message["generation"] as? NSNumber, CFGetTypeID(number) != CFBooleanGetTypeID(),
              let generation = Int(exactly: number.doubleValue),
              (1...9_007_199_254_740_991).contains(generation),
              let flag = message["active"] as? NSNumber, CFGetTypeID(flag) == CFBooleanGetTypeID()
        else { return nil }
        if let value = message["fast"] {
            guard let fast = value as? NSNumber, CFGetTypeID(fast) == CFBooleanGetTypeID() else { return nil }
            self.fast = fast.boolValue
        } else {
            fast = true
        }
        self.generation = generation
        active = flag.boolValue
    }
}

struct DisplaySession {
    private var latest = 0

    mutating func accept(_ command: DisplayCommand) -> Bool {
        guard command.generation > latest || (!command.active && command.generation == latest) else { return false }
        latest = command.generation
        return true
    }
}

struct DisplayCadence {
    private var start: TimeInterval?
    private var intervals = 0

    mutating func tick(at now: TimeInterval) -> Double? {
        guard let start else {
            start = now
            return nil
        }
        intervals += 1
        let elapsed = now - start
        guard elapsed >= 1 else { return nil }
        let hz = Double(intervals) / elapsed
        self.start = nil
        intervals = 0
        return hz
    }
}

enum FaceCaptureRate: Int {
    case matched = 30
    case live = 60
    #if LANDSCAPE_LAB
    static let configured = preferred(ProcessInfo.processInfo.environment["LANDSCAPE_SENSOR"])
    #else
    static let configured = Self.matched
    #endif

    static func preferred(_ value: String?) -> Self { requested(value) ?? .matched }

    static func requested(_ value: String?) -> Self? {
        value.flatMap(Int.init).flatMap(Self.init(rawValue:))
    }

    func format<Format>(in formats: [Format], matching size: CGSize,
                        rate: KeyPath<Format, Int>, resolution: KeyPath<Format, CGSize>) -> Format? {
        let available = formats.filter { $0[keyPath: rate] == rawValue }
        return available.first { $0[keyPath: resolution] == size } ?? (self == .live ? available.first : nil)
    }
}

#if LANDSCAPE_LAB
enum FaceCaptureSize {
    static let configured = requested(ProcessInfo.processInfo.environment["LANDSCAPE_SENSOR_SIZE"])

    static func requested(_ value: String?) -> CGSize? {
        let sides = (value ?? "").split(separator: "x", omittingEmptySubsequences: false).map { Int($0) ?? 0 }
        return sides.count == 2 && sides.allSatisfy { $0 > 0 } ? CGSize(width: sides[0], height: sides[1]) : nil
    }
}
#endif

struct CaptureCadence {
    private var previous: TimeInterval?
    private var intervals = [Double]()

    mutating func receive(_ timestamp: TimeInterval) {
        guard timestamp.isFinite else { return }
        if let previous {
            guard timestamp > previous else { return }
            intervals.append((timestamp - previous) * 1000)
        }
        previous = timestamp
    }

    mutating func take(requested: FaceCaptureRate? = .configured) -> [String: Double] {
        guard !intervals.isEmpty else { return [:] }
        defer { intervals.removeAll(keepingCapacity: true) }
        intervals.sort()
        let count = intervals.count
        let span = intervals.reduce(0,+)
        var timing = ["intervals": Double(count), "hz": Double(count) * 1000 / span, "spanMs": span,
                      "medianMs": intervals[count/2], "p95Ms": intervals[count*95/100], "maxMs": intervals[count-1]]
        if let requested {
            let period = 1000 / Double(requested.rawValue)
            let long = intervals.suffix(from: intervals.firstIndex { $0 > 1.5 * period } ?? intervals.endIndex)
            timing["longIntervals"] = Double(long.count)
            timing["missedFramesEstimate"] = long.reduce(0) { $0 + ($1 / period).rounded() - 1 }
        }
        return timing
    }
}

struct TrackingCommand {
    enum Action: String {
        case start, stop, recenter
    }

    let revision: Int
    let mount: CameraMount
    let action: Action
    let generation: Int
    let gestures: Bool
    let handsOnly: Bool
    let centerSide: Bool
    let viewpointOnly: Bool

    init?(_ body: Any) {
        guard let message = body as? [String: Any],
              let name = message["action"] as? String, let action = Action(rawValue: name),
              let number = message["generation"] as? NSNumber,
              CFGetTypeID(number) != CFBooleanGetTypeID(),
              let generation = Int(exactly: number.doubleValue),
              (0...9_007_199_254_740_991).contains(generation) else { return nil }
        guard let change = (message["revision"] ?? 0) as? NSNumber,
              CFGetTypeID(change) != CFBooleanGetTypeID(),
              let revision = Int(exactly: change.doubleValue),
              (0...9_007_199_254_740_991).contains(revision) else { return nil }
        if action != .stop, let flag = message["gestures"] {
            guard let value = flag as? NSNumber, CFGetTypeID(value) == CFBooleanGetTypeID() else { return nil }
            gestures = value.boolValue
        } else {
            gestures = false
        }
        if let flag = message["handsOnly"] {
            guard action == .recenter, let value = flag as? NSNumber, CFGetTypeID(value) == CFBooleanGetTypeID() else { return nil }
            handsOnly = value.boolValue
        } else {
            handsOnly = false
        }
        if let flag = message["centerSide"] {
            guard action == .recenter, let value = flag as? NSNumber, CFGetTypeID(value) == CFBooleanGetTypeID() else { return nil }
            centerSide = value.boolValue
        } else {
            centerSide = false
        }
        if let flag = message["viewpointOnly"] {
            guard action == .recenter, !handsOnly, !centerSide, let value = flag as? NSNumber,
                  CFGetTypeID(value) == CFBooleanGetTypeID() else { return nil }
            viewpointOnly = value.boolValue
        } else {
            viewpointOnly = false
        }
        self.revision = revision
        mount = CameraMount(message)
        self.action = action
        self.generation = generation
    }
}

struct HingeHistory {
    private var changes: [(time: TimeInterval, angle: Double?)] = []

    mutating func receive(_ angle: Double?, at time: TimeInterval) {
        changes.append((time, angle))
        while changes.count > 1 && (changes[1].time < time - 0.5 || changes.count > 128) {
            changes.removeFirst()
        }
    }

    func angle(at time: TimeInterval) -> Double? {
        changes.last { $0.time <= time }?.angle
    }
}

struct DuoGlass {
    static let lensToFold: Float = 33.5
    static let lensToMidline: Float = 48.35
    static let halfBendMillimeters = 3.1

    static func opticalOpening(_ reported: Double) -> Double {
        guard (90...150).contains(reported) else { return reported }
        let upright = (sensor: 112.774, glass: 111.13)
        let reclined = (sensor: 124.93, glass: 121.71)
        let fraction = min(1, max(0, (reported - upright.sensor) / (reclined.sensor - upright.sensor)))
        let bias = (1 - fraction) * (upright.sensor - upright.glass) + fraction * (reclined.sensor - reclined.glass)
        return max(90, reported - bias)
    }

    static func bendRadius(at opening: Double) -> Double {
        guard (90...150).contains(opening) else { return 0 }
        return halfBendMillimeters * 360 / (Double.pi * (180 - opening))
    }

    let crease: CGFloat
    let cameraOnTop: Bool?

    init(screen: CGRect, division: CGRect?, occlusion: CGRect?) {
        let seam = division?.midY ?? screen.midY
        crease = abs(seam - screen.midY) < screen.height * 0.06 ? seam : screen.midY
        guard screen.height > screen.width, screen.width > 0, let region = occlusion,
              screen.contains(region), region.width > 0, region.height > 0 else {
            cameraOnTop = nil
            return
        }
        let x = (region.midX - screen.midX) * 110.9 / screen.width
        let y = (crease - region.midY) * 157.7 / screen.height
        cameraOnTop = abs(abs(x) - CGFloat(Self.lensToMidline)) <= 4 &&
            abs(abs(y) - CGFloat(Self.lensToFold)) <= 5 && x * y < 0 ? y > 0 : nil
    }

    func capturePose(for mount: CameraMount, registerHeight: Bool, centerSide: Bool = false) -> EyePose {
        let lens = centerSide ? nil : side(for: mount)
        return EyePose(registerHeight: registerHeight, lensSide: lens,
                       upperLeftCamera: mount.folded && mount.upper && cameraOnTop != false)
    }

    func side(for mount: CameraMount) -> Float? {
        guard mount.folded, mount.follow else { return nil }
        guard let cameraOnTop, mount.upper == cameraOnTop else { return nil }
        return mount.upper ? -Self.lensToMidline : Self.lensToMidline
    }
}

struct CameraMount {
    static func setTravel(in config: inout [String: Any], share: Double?, even: Bool) {
        let aligning = config["instrument"] as? Bool == true
        let folded = config["mode"] as? String == "duo"
        let even = even && !aligning
        config["gentle"] = share != nil && !aligning
        config["headShare"] = share
        config["viewResponse"] = folded && !even ? "window" : nil
        config["evenTravel"] = even ? true : nil
    }

    let upper: Bool
    let folded: Bool
    let follow: Bool
    let measuredEye: Bool
    let opening: Float
    let distance: Float
    let scale: Float
    let trim: Float
    let sideSign: Float
    let selectedEye: Float?

    init(_ message: [String: Any] = [:]) {
        upper = message["camera"] as? String != "floor"
        folded = message["mode"] as? String == "duo"
        follow = message["auto"] as? Bool == true
        measuredEye = follow && folded && message["manualEye"] as? Bool != true
        let angle = (message["angle"] as? NSNumber)?.floatValue ?? 105
        opening = (90...150).contains(angle) ? angle : 105
        let adjustment = (message["trim"] as? NSNumber)?.floatValue ?? 0
        trim = (-6...6).contains(adjustment) ? adjustment : 0
        let percent = (message["rangeScale"] as? NSNumber)?.floatValue ?? 100
        scale = folded && (80...120).contains(percent) ? percent / 100 : 1
        sideSign = message["mirror"] as? Bool == true ? -1 : 1
        switch message["viewingEye"] as? String {
        case "left": selectedEye = -1
        case "right": selectedEye = 1
        case "both": selectedEye = 0
        #if LANDSCAPE_LAB
        case "fitted": selectedEye = (message["sightBias"] as? NSNumber)?.floatValue ?? 0
        #endif
        default: selectedEye = nil
        }
        let offset = (message["cameraMm"] as? NSNumber)?.floatValue ?? DuoGlass.lensToFold
        distance = (0...130).contains(offset) ? offset : DuoGlass.lensToFold
    }

    func viewer(_ local: SIMD3<Float>, at hinge: Double?) -> SIMD3<Float> {
        guard folded else { return local }
        let angle: Float
        if follow, let hinge, (90...150).contains(hinge) {
            angle = min(150, max(90, Float(hinge) + trim))
        } else {
            angle = opening
        }
        let rotation: Float = upper ? (90 - angle) * .pi / 180 : -.pi / 2
        let y = local.y + (upper ? distance : -distance)
        return SIMD3(local.x, y * cos(rotation) - local.z * sin(rotation),
                     y * sin(rotation) + local.z * cos(rotation))
    }
}

struct TrackingRequest: Identifiable, Equatable {
    let id = UUID()
    let generation: Int
}

struct PoseFeedback {
    private var valid: Bool?
    private var deadline = 0.0

    mutating func shouldSend(valid next: Bool, at time: Double, age: Double, statusOnly: Bool) -> Bool {
        if !statusOnly {
            valid = nil
            return true
        }
        guard next != valid || time >= deadline else { return false }
        valid = next
        deadline = time + (next ? min(0.17, max(0, 0.25 - age / 1000)) : 0.09)
        return true
    }
}

struct TrackingSession {
    private(set) var request: TrackingRequest?
    private var latestGeneration: Int?

    mutating func begin(_ generation: Int) -> TrackingRequest? {
        if let latestGeneration, generation <= latestGeneration { return nil }
        latestGeneration = generation
        let new = TrackingRequest(generation: generation)
        request = new
        return new
    }

    mutating func stop() {
        request = nil
    }
}

struct EyeRegistration {
    private var start: TimeInterval?
    private var last: TimeInterval?
    private var reference = SIMD3<Float>.zero
    private var mean = SIMD3<Float>.zero
    private var count = 0

    mutating func register(_ location: SIMD3<Float>, at time: TimeInterval, absolute: Bool = false) -> SIMD3<Float>? {
        guard time.isFinite, time > (last ?? -.infinity) else { return nil }
        if let last, time - last > 0.15 {
            start = nil
            count = 0
        }
        last = time
        if start == nil { start = time }
        let elapsed = time - (start ?? time)
        if !absolute && elapsed < 0.18 { return nil }
        if count == 0 || simd_distance(location, reference) > 8 {
            reference = location
            mean = location
            count = 1
        } else {
            count += 1
            mean += (location - mean) / Float(count)
        }
        if absolute { return count >= 4 || elapsed >= 0.18 ? mean : nil }
        return count >= 10 || elapsed >= 1.25 ? mean : nil
    }
}

struct OpenEye {
    private var last: TimeInterval?
    private var aligned: TimeInterval?
    private var pending = 0
    private var target: Float = 0
    private var weight: Float = 0

    var isChoosing: Bool { Float(pending) != target || weight != target }

    mutating func observe(leftClosed: Float, rightClosed: Float, at now: TimeInterval) -> Float {
        let delta = now - (last ?? now)
        if delta > 0.20 || delta < 0 { self = OpenEye() }
        last = now
        let onlyLeft = rightClosed > 0.79 && leftClosed < 0.32
        let onlyRight = leftClosed > 0.79 && rightClosed < 0.32
        let choice = onlyLeft ? -1 : onlyRight ? 1 : 0
        if choice != pending {
            pending = choice
            aligned = now
        } else if let aligned, now - aligned >= (choice == 0 ? 0.15 : 0.35) {
            target = Float(choice)
        }
        let step = Float(max(0, min(0.06, delta)) * 4)
        weight += min(step, max(-step, target - weight))
        return weight
    }
}

struct EyePose {
    private var neutral: SIMD3<Float>?
    private var screenAxes: SIMD2<Float>?
    private let registerHeight: Bool
    private let lensSide: Float?
    let upperLeftCamera: Bool
    static let reference = SIMD3<Float>(0,260,350)

    static func position(_ offset: SIMD3<Float>) -> SIMD3<Float> {
        reference + offset
    }
    private var registration = EyeRegistration()
    private var centeredBias: Float = 0

    init(registerHeight: Bool = false, lensSide: Float? = nil, upperLeftCamera: Bool = false) {
        self.upperLeftCamera = upperLeftCamera
        self.registerHeight = registerHeight
        self.lensSide = lensSide
    }

    mutating func delta(view: simd_float4x4, face: simd_float4x4,
                        left: simd_float4x4, right: simd_float4x4,
                        mount: CameraMount = CameraMount(), hinge: Double? = nil,
                        time: TimeInterval? = nil, openEye: Float = 0, choosingEye: Bool = false) -> SIMD3<Float>? {
        let eyes = (left.columns.3 + right.columns.3) * 0.5
        let camera = view * (face * eyes)
        guard camera.x.isFinite, camera.y.isFinite, camera.z.isFinite, camera.z < 0 else { return nil }
        let span = view * (face * (left.columns.3 - right.columns.3))
        if screenAxes == nil {
            let up = (view * face).columns.1.y
            guard up.isFinite, span.x.isFinite else { return nil }
            if time != nil && (abs(span.x) < 0.017 || (mount.folded && abs(up) < 0.25)) { return nil }
            let signedSpan: Float = span.x < -0.017 ? -1 : 1
            screenAxes = SIMD2(-signedSpan, mount.folded && up < 0 ? -1 : 1)
        }
        guard let axes = screenAxes else { return nil }
        let lateral = upperLeftCamera ? -axes.x : axes.x
        func screenPoint(_ point: SIMD4<Float>) -> SIMD3<Float> {
            mount.viewer(SIMD3(lateral * point.x, axes.y * point.y, -point.z) * (1000 * mount.scale), at: hinge)
        }
        var viewer = screenPoint(camera)
        guard viewer.x.isFinite, viewer.y.isFinite, viewer.z.isFinite else { return nil }
        let viewpoint = mount.folded ? min(1, max(-1, mount.selectedEye ?? openEye)) : 0
        var bias = SIMD3<Float>.zero
        if viewpoint != 0 {
            let line = screenPoint(camera - span * 0.5) - screenPoint(camera + span * 0.5)
            let towardRight: Float = line.x * mount.sideSign < 0 ? -1 : 1
            let endpoint = mount.selectedEye == nil ? viewpoint : towardRight * viewpoint
            bias = line * (endpoint * 0.5)
            bias.x *= mount.sideSign
        }
        if neutral == nil {
            let initial: SIMD3<Float>
            if let time {
                let absolute = registerHeight && mount.measuredEye && lensSide != nil
                guard let origin = registration.register(viewer, at: time, absolute: absolute) else { return nil }
                initial = origin
            } else { initial = viewer }
            if mount.folded && mount.selectedEye == nil && lensSide == nil && choosingEye { return nil }
            if registerHeight && mount.measuredEye {
                neutral = SIMD3(initial.x, Self.reference.y, Self.reference.z)
                viewer = initial
            } else {
                neutral = initial
            }
            if mount.folded, let lensSide {
                neutral?.x = -lensSide
            } else {
                centeredBias = bias.x
            }
        }
        guard let neutral else { return nil }
        var offset = viewer - neutral + bias
        offset.x = viewer.x - neutral.x + (bias.x - centeredBias) * mount.sideSign
        return offset.x.isFinite && offset.y.isFinite && offset.z.isFinite ? offset : nil
    }
}
