import Foundation

struct DisplayPlan: Decodable, Equatable, Sendable {
    enum Resolution: String, Decodable, Sendable {
        case auto, native, spatial, temporal
    }

    let resolution: Resolution
    struct Layout: Decodable, Equatable, Sendable {
        struct Config: Decodable, Equatable, Sendable {
            let mode: String
            let heightMm: Double
            let stripMm: Double
            let hinge: Double
            let angle: Double
        }
        let config: Config
    }
    let version: Int
    let epoch: Int?
    let layout: String
    private var geometry: Layout?
    var hinge: Double? { geometry?.config.mode == "duo" ? geometry?.config.hinge : nil }
    var gap: Double {
        guard let config = geometry?.config, config.mode == "duo" else { return 0 }
        return config.stripMm / config.heightMm
    }
    let duration: Double
    let replay: Int
    let fast: Bool
    let live: Bool
    let ambience: Bool?
    let intro: Bool
    let reduced: Bool
    let effects: Bool
    let cinematic: Bool
    let hdr: Bool
    let intensity: Double
    let tracking: Bool
    let dark: Bool

    init?(json: String) {
        guard json.utf8.count <= 8192,
              var value = try? JSONDecoder().decode(Self.self, from: Data(json.utf8)),
              let layout = try? JSONDecoder().decode(Layout.self, from: Data(value.layout.utf8)),
              ["duo", "flat"].contains(layout.config.mode), (1...10_000).contains(layout.config.heightMm),
              layout.config.angle > 0, layout.config.angle <= 180, value.version >= 0, (value.epoch ?? 0) >= 0,
              (100...5000).contains(value.duration), (0...1).contains(value.intensity),
              value.replay >= 0 else { return nil }
        value.geometry = layout
        guard (0...0.1).contains(value.gap) else { return nil }
        if let hinge = value.hinge, !(0.1...0.9).contains(hinge) { return nil }
        self = value
    }
}

struct LandscapeMessage {
    enum Action: String {
        case open, stop, pause, set, prepare, control, plan, restart, point
    }

    let id: Int
    let action: Action
    let data: String
    let serial: Int
    let plan: DisplayPlan?
    let point: LandscapePoint?

    init?(_ body: Any) {
        guard let message = body as? [String: Any], message["action"] as? String == "metal",
              let number = message["generation"] as? NSNumber,
              CFGetTypeID(number) != CFBooleanGetTypeID(),
              let generation = Int(exactly: number.doubleValue), (1...9_007_199_254_740_991).contains(generation),
              let name = message["operation"] as? String, let action = Action(rawValue: name),
              let data = message["payload"] as? String, data.utf8.count <= (action == .set || action == .prepare ? 6_291_456 : 8192) else { return nil }
        id = generation
        self.action = action
        self.data = data
        if action == .prepare {
            guard let value = message["serial"] as? NSNumber, CFGetTypeID(value) != CFBooleanGetTypeID(),
                  let sequence = Int(exactly: value.doubleValue), (1...9_007_199_254_740_991).contains(sequence) else { return nil }
            serial = sequence
        } else {
            serial = 0
        }
        plan = action == .plan ? DisplayPlan(json: data) : nil
        point = action == .point ? try? JSONDecoder().decode(LandscapePoint.self, from: Data(data.utf8)) : nil
        switch action {
        case .plan: guard plan != nil else { return nil }
        case .point:
            guard let point, point.id > 0, (0...1).contains(point.x), (0...1).contains(point.y) else { return nil }
        case .set, .prepare, .control:
            guard data.first == "{", data.last == "}" else { return nil }
        default: guard data.isEmpty else { return nil }
        }
    }
}

struct LandscapePoint: Decodable, Sendable {
    let x: Double
    let y: Double
    let id: Int
}

struct PresentationEpoch {
    private(set) var token: UInt64 = 0
    private(set) var visible = false

    mutating func invalidate() {
        token &+= 1
        visible = false
    }

    func needsFrame(changing: Bool, live: Bool, tracking: Bool, pending: Bool) -> Bool {
        !visible || changing || live || tracking || pending
    }

    mutating func presented(_ revision: UInt64, at stamp: Double) -> Bool {
        guard !visible, revision == token, stamp.isFinite, stamp > 0 else { return false }
        visible = true
        return true
    }
}

struct DisplayBudget {
    private(set) var measured: Int
    private var pressure = 0
    private var severe = 0
    private var fastest = Double.infinity
    private var headroom = 0
    private var cooldown = 0
    private var index = 0
    private static let ratios = [1.0, 0.92, 0.84, 0.76, 0.68, 0.6]

    init(after sequence: Int = 0) {
        measured = sequence
    }

    var ratio: Double { Self.ratios[index] }

    mutating func sample(_ count: Int, _ gpuMs: Double, frameMs: Double = 0, fps: Int, thermal: ProcessInfo.ThermalState) {
        guard count > measured else { return }
        measured = count
        guard gpuMs.isFinite, gpuMs > 0 else { return }
        let limit = 1000.0 / Double(min(120, max(30, fps)))
        let floor = thermal == .critical ? 4 : thermal == .serious ? 2 : 0
        if index < floor { move(floor) }
        let target = limit * (floor > 0 ? 0.72 : 0.83)
        let missed = frameMs.isFinite && frameMs >= gpuMs && frameMs > limit && gpuMs > target
        if cooldown <= 20 && (missed || gpuMs > limit * 1.25) && index < Self.ratios.count - 1 {
            severe += 1
            fastest = min(fastest, gpuMs)
            if severe == 3 {
                let desired = ratio * (target / fastest).squareRoot()
                var next = index + 1
                while next < min(index + 3, Self.ratios.count - 1) && Self.ratios[next] > desired {
                    next += 1
                }
                move(next)
                return
            }
        } else {
            severe = 0
            fastest = .infinity
        }
        if cooldown > 0 {
            cooldown -= 1
            return
        }
        pressure = gpuMs > target ? pressure + 1 : max(pressure - 2, 0)
        let gain = Self.ratios[max(0, index - 1)] / ratio
        let projected = gpuMs * gain * gain
        headroom = index > floor && projected < target * 0.94 ? headroom + 1 : max(0, headroom - 5)
        if pressure >= 7, index + 1 < Self.ratios.count {
            move(index + 1)
        } else if headroom >= 120, index > floor {
            move(index - 1)
        }
    }

    private mutating func move(_ step: Int) {
        pressure = 0
        headroom = 0
        severe = 0
        fastest = .infinity
        index = step
        cooldown = 24
    }
}

struct DisplayHighlightLimit {
    private(set) var value = 1.0
    private var target = 1.0
    private var remaining = 0.0

    var changing: Bool { remaining > 0 }

    mutating func update(available: Double, intensity: Double, delta: Double) {
        let limit = available.isFinite ? min(1600.0 / 203.0, max(1, available)) : 1
        let next = 1 + (limit - 1) * min(1, max(0, intensity))
        if next != target {
            target = next
            remaining = target > value ? 600 : 0
        }
        let elapsed = min(100, max(0, delta))
        if remaining > elapsed {
            value += (target - value) * elapsed / remaining
            remaining -= elapsed
        } else {
            value = target
            remaining = 0
        }
    }
}

struct LandscapeAudioClock {
    private var version = -1
    private var replay = -1
    private var epoch = -1
    private var time = 0.0
    private var playing = false
    private var timestamp = 0.0

    mutating func presented(_ plan: DisplayPlan, current: DisplayPlan?, at stamp: Double, clock: Double, progress: Double) -> Bool? {
        guard stamp.isFinite, stamp > timestamp, let current, current.version == plan.version,
              current.replay == plan.replay, current.epoch == plan.epoch, current.ambience == true,
              current.live == plan.live, current.intro == plan.intro, current.reduced == plan.reduced else { return nil }
        timestamp = stamp
        return sample(plan, clock: clock, progress: progress)
    }

    private mutating func sample(_ plan: DisplayPlan, clock: Double, progress: Double) -> Bool? {
        guard plan.ambience == true else {
            version = -1
            return nil
        }
        let active = !plan.reduced && (plan.live || plan.intro && progress < 1)
        let changed = version != plan.version || replay != plan.replay || epoch != (plan.epoch ?? 0)
        guard changed || playing != active || active && clock - time >= 1.0 / 24 - 0.00001 else { return nil }
        version = plan.version
        replay = plan.replay
        epoch = plan.epoch ?? 0
        time = clock
        playing = active
        return active
    }
}

struct LandscapeClock {
    private(set) var elapsed = 0.0
    private(set) var clock = 0.0
    private(set) var delta = 0.0
    private(set) var progress = 0.0
    private var last: Double?
    private var replay = -1

    mutating func advance(_ plan: DisplayPlan, now: Double, reset: Bool) {
        if plan.replay != replay {
            replay = plan.replay
            elapsed = 0
            clock = 0
            last = nil
        }
        delta = reset ? 0 : min(65, max(0, now - (last ?? now)))
        last = now
        elapsed = plan.reduced ? plan.duration : min(plan.duration, elapsed + delta)
        progress = elapsed / plan.duration
        if !plan.reduced && (plan.live || plan.intro && progress < 1) { clock += delta / 1000 }
    }
}
