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

struct TrackingCommand {
    enum Action: String {
        case start, stop, recenter
    }

    let revision: Int
    let mount: CameraMount
    let action: Action
    let generation: Int
    let gestures: Bool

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

struct CameraMount {
    let upper: Bool
    let folded: Bool
    let follow: Bool
    let opening: Float
    let distance: Float

    init(_ message: [String: Any] = [:]) {
        upper = message["camera"] as? String != "floor"
        folded = message["mode"] as? String == "duo"
        follow = message["auto"] as? Bool == true
        let angle = (message["angle"] as? NSNumber)?.floatValue ?? 105
        opening = (90...150).contains(angle) ? angle : 105
        let offset = (message["cameraMm"] as? NSNumber)?.floatValue ?? 68
        distance = (0...130).contains(offset) ? offset : 68
    }

    func viewer(_ local: SIMD3<Float>, at hinge: Double?) -> SIMD3<Float> {
        guard folded else { return local }
        let angle = follow ? hinge.flatMap { (90...150).contains($0) ? Float($0) : nil } ?? opening : opening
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

struct EyePose {
    private var neutral: SIMD3<Float>?

    mutating func delta(view: simd_float4x4, face: simd_float4x4,
                        left: simd_float4x4, right: simd_float4x4,
                        mount: CameraMount = CameraMount(), hinge: Double? = nil) -> SIMD3<Float>? {
        let eyes = (left.columns.3 + right.columns.3) * 0.5
        let camera = view * (face * eyes)
        guard camera.x.isFinite, camera.y.isFinite, camera.z.isFinite, camera.z < 0 else { return nil }
        let viewer = mount.viewer(SIMD3(-camera.x, camera.y, -camera.z) * 1000, at: hinge)
        guard let neutral else {
            self.neutral = viewer
            return .zero
        }
        let offset = viewer - neutral
        return offset.x.isFinite && offset.y.isFinite && offset.z.isFinite ? offset : nil
    }
}
