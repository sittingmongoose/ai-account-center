import Foundation

struct DisplayPlan: Decodable, Equatable, Sendable {
    enum Resolution: String, Decodable, Sendable {
        case auto, native, spatial, temporal, adaptiveTemporal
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
    let hdrCeiling: Double?
    let tracking: Bool
    let poseStatusOnly: Bool?
    let dark: Bool

    init?(json: String) {
        guard json.utf8.count <= 8192,
              var value = try? JSONDecoder().decode(Self.self, from: Data(json.utf8)),
              let layout = try? JSONDecoder().decode(Layout.self, from: Data(value.layout.utf8)),
              ["duo", "flat"].contains(layout.config.mode), (1...10_000).contains(layout.config.heightMm),
              layout.config.angle > 0, layout.config.angle <= 180, value.version >= 0, (value.epoch ?? 0) >= 0,
              (100...5000).contains(value.duration), (0...1).contains(value.intensity),
              (1...DisplayHighlightLimit.peak).contains(value.hdrCeiling ?? 1),
              value.replay >= 0 else { return nil }
        value.geometry = layout
        guard (0...0.1).contains(value.gap) else { return nil }
        if let hinge = value.hinge, !(0.1...0.9).contains(hinge) { return nil }
        self = value
    }
}

enum SceneCover: String {
    case dashboard = "false"
    case behindPage = "true"
    case alone

    var fillsTheGlass: Bool { self != .dashboard }
    var isInFront: Bool { self == .alone }
}

struct LandscapeMessage {
    enum Action: String {
        case open, stop, pause, cover, set, prepare, control, plan, restart, press, point
    }

    let id: Int
    let action: Action
    let data: String
    let serial: Int
    let plan: DisplayPlan?
    let point: LandscapePoint?
    let cover: SceneCover?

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
        point = action == .point || action == .press ? try? JSONDecoder().decode(LandscapePoint.self, from: Data(data.utf8)) : nil
        cover = action == .cover ? SceneCover(rawValue: data) : nil
        switch action {
        case .plan: guard plan != nil else { return nil }
        case .press, .point:
            guard let point, point.id > 0, (0...1).contains(point.x), (0...1).contains(point.y) else { return nil }
            if action == .press && point.pressedAt == nil { return nil }
        case .cover: guard cover != nil else { return nil }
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
    let pressedAt: Double?
}

struct PresentationEpoch {
    private(set) var token: UInt64 = 0
    private(set) var visible = false

    mutating func invalidate() {
        token &+= 1
        visible = false
    }

    func needsFrame(changing: Bool, live: Bool, tracking: Bool, pending: Bool, refining: Bool = false) -> Bool {
        !visible || changing || live || tracking || pending || refining
    }

    mutating func presented(_ revision: UInt64, at stamp: Double) -> Bool {
        guard !visible, revision == token, stamp.isFinite, stamp > 0 else { return false }
        visible = true
        return true
    }
}

struct DisplayBudget {
    private struct Pace {
        var index = 0
        var recovery = 0
        var trial = 0
        var conservative = false
        var calm = 0
        var patience = DisplayBudget.calmFrames
        var temperature: ProcessInfo.ThermalState?
    }

    private struct Drop {
        let before: Pace
        var frames = 0
        var spare = 0
    }

    private struct Tail {
        var highest = 0.0
        var second = 0.0
        var third = 0.0

        mutating func record(_ value: Double) {
            third = max(third, min(second, value))
            second = max(second, min(highest, value))
            highest = max(highest, value)
        }
    }

    private struct SubmissionLoad {
        var samples = 0
        var totalGpu = 0.0
        var gpu = Tail()
        var demand = Tail()
        var pending = 0
        var spareWindows = 0
        var requiredGpu = Double.infinity
        var proposedGpu = Double.infinity
    }

    private var load = SubmissionLoad()
    private var loadBegan = 0.0
    private var active = Pace()
    private var history = [Int: Pace]()
    private(set) var measured: Int
    private(set) var delivered: Int
    private var pressure = 0
    private var severe = 0
    private var fastest = Double.infinity
    private var unproven: Drop?
    private var revertWait = 0
    private var headroom = 0
    private var cooldown = 0
    private var cadenceDebt = 0
    private var peakGpu = 0.0
    private var queueMs = 0.0
    private var mode: DisplayPlan.Resolution?
    private var cadence = 0
    private var modeBegan = 0.0
    private static let latePenalty = 30
    private static let settlingFrames = 24
    private static let doubtFrames = 48
    private static let provingFrames = 12
    private static let revertPause = 480
    private static let fullStep = 2
    private static let recoveryMargin = 0.94
    private static let fit = 0.97
    private static let calmFrames = 480
    private static let longestPatience = 7680
    private static let loadSamples = 60
    private static let ratios = [1.0, 0.96, 0.92, 0.88, 0.84, 0.80, 0.76, 0.72, 0.68, 0.64, 0.6]

    init(after sequence: Int = 0, presented: Int = 0) {
        measured = sequence
        delivered = presented
    }

    var ratio: Double { Self.ratios[active.index] }

    static func deadline(presenting target: Double, fps: Int) -> Double { target - 1 / Double(fps) }

    mutating func configure(_ resolution: DisplayPlan.Resolution, fps: Int, after sequence: Int,
                            at start: Double = 0, presented: Int = 0, restarting: Bool = false) {
        if mode != resolution || fps != cadence {
            if cadence > 30 { history[cadence] = active }
            let saved = mode == resolution ? history : [:]
            self = DisplayBudget(after: sequence, presented: presented)
            mode = resolution
            modeBegan = start
            cadence = fps
            history = saved
            if let previous = saved[fps] { active = previous }
        }
        if restarting {
            load = SubmissionLoad()
            loadBegan = start
            unproven = unproven.map { Drop(before: $0.before) }
            revertWait = 0
            headroom = 0
            severe = 0
            cooldown = Self.settlingFrames
            active.calm = 0
            active.patience = Self.calmFrames
        }
    }

    mutating func sample(_ count: Int, _ gpuMs: Double, frameMs: Double = 0, gpuWindowMs: Double = 0,
                         began: Double = 0, fps: Int, thermal: ProcessInfo.ThermalState) {
        guard count > measured else { return }
        measured = count
        guard began >= modeBegan, gpuMs.isFinite, gpuMs > 0 else { return }
        let limit = 1000.0 / Double(min(120, max(30, fps)))
        let floor = (thermal == .critical ? 4 : thermal == .serious ? 2 : 0) * Self.fullStep
        if thermal != active.temperature {
            load = SubmissionLoad()
            active.temperature = thermal
            active.trial = 0
            active.recovery = 0
            active.conservative = false
            active.calm = 0
            active.patience = Self.calmFrames
            unproven = nil
            headroom = 0
        }
        if active.index < floor { move(floor) }
        peakGpu = max(gpuMs, peakGpu * 0.98)
        queueMs = gpuWindowMs.isFinite && gpuWindowMs > limit ? gpuWindowMs : 0
        let queued = queueMs > 0
        let slack = queued ? queueMs / limit - 1 : 0
        let utilization = floor > 0 ? 0.72 : min(0.95, 0.83 + 0.24 * slack)
        let throughputTarget = limit * utilization
        let missed = queued ? gpuMs > queueMs
            : frameMs.isFinite && frameMs >= gpuMs && frameMs > limit && gpuMs > throughputTarget
        if cooldown <= 20 && (missed || gpuMs > limit * 1.25) && active.index < Self.ratios.count - 1 {
            severe += 1
            fastest = min(fastest, gpuMs)
            if severe == 3 {
                let desired = ratio * (throughputTarget / fastest).squareRoot()
                var next = min(active.index + Self.fullStep, Self.ratios.count - 1)
                while next < min(active.index + 3 * Self.fullStep, Self.ratios.count - 1) && Self.ratios[next] > desired {
                    next = min(next + Self.fullStep, Self.ratios.count - 1)
                }
                let before = unproven?.before ?? (revertWait == 0 ? active : nil)
                move(next)
                unproven = before.map { Drop(before: $0) }
                return
            }
        } else {
            severe = 0
            fastest = .infinity
        }
        let halfPeriod = limit * 0.5
        let window = gpuWindowMs.isFinite && gpuWindowMs >= halfPeriod ? gpuWindowMs : limit
        let constrained = window < limit && began >= loadBegan
        let windowFraction = cadenceDebt > Self.latePenalty ? utilization : 1.0
        let target = min(throughputTarget, max(halfPeriod, window * windowFraction))
        if revertWait > 0 { revertWait -= 1 }
        if var drop = unproven {
            let growth = Self.ratios[drop.before.index] / ratio
            drop.frames += 1
            drop.spare = gpuMs * growth * growth < target * Self.recoveryMargin ? drop.spare + 1 : 0
            unproven = drop.frames < Self.doubtFrames ? drop : nil
            if drop.spare == Self.provingFrames {
                move(drop.before.index)
                active = drop.before
                revertWait = Self.revertPause
                return
            }
        }
        if constrained && cooldown <= 20 {
            observe(gpuMs, gpuMs / min(window, throughputTarget), floor: floor, utilization: utilization)
        }
        if cooldown > 0 {
            cooldown -= 1
            return
        }
        pressure = gpuMs > target ? pressure + 1 : max(pressure - 2, 0)
        let gain = Self.ratios[max(0, active.index - Self.fullStep)] / ratio
        let hot = floor > 0 && fps >= 90
        let fixed = hot && !active.conservative ? min(gpuMs, limit * 0.24) : 0
        let projected = fixed + (gpuMs - fixed) * gain * gain
        if active.trial > 0 && gpuMs < target * Self.recoveryMargin && cadenceDebt == 0 {
            active.trial -= 1
            if active.trial == 0 {
                active.conservative = false
                active.patience = Self.calmFrames
            }
        }
        if active.recovery > 0 { active.recovery -= 1 }
        if active.index > floor && !constrained {
            let threshold = active.recovery > 0 ? (hot ? 0.96 : 0.90) : (hot ? 0.98 : Self.recoveryMargin)
            let spare = projected < target * threshold && cadenceDebt == 0
            headroom = spare ? headroom + 1 : max(0, headroom - (hot && gpuMs <= target ? 2 : 5))
            let calm = floor == 0 && gpuMs < target && projected < limit * Self.fit && cadenceDebt == 0
            active.calm = calm ? active.calm + 1 : max(0, active.calm - 1)
        } else {
            headroom = 0
            active.calm = 0
        }
        if pressure >= 7, active.index + 1 < Self.ratios.count {
            move(min(active.index + Self.fullStep, Self.ratios.count - 1))
        } else if constrained && load.pending != 0 {
            let quiet = gpuMs < window * utilization * utilization
            if quiet || (load.spareWindows >= 2 && gpuMs < target) {
                let prior = load.proposedGpu
                move(active.index + load.pending)
                load.requiredGpu = prior
            }
        } else if headroom >= (active.recovery > 0 ? 240 : 120) || active.calm >= active.patience, active.index > floor {
            move(max(floor, active.index - Self.fullStep))
        }
    }

    private mutating func observe(_ gpuMs: Double, _ cost: Double, floor: Int, utilization: Double) {
        load.gpu.record(gpuMs)
        load.demand.record(cost)
        load.totalGpu += gpuMs
        load.samples += 1
        guard load.samples == Self.loadSamples else { return }
        let tail = load.demand.third
        let recoveryTail = load.requiredGpu.isFinite ? load.demand.second : tail
        let highGpu = load.gpu.third
        let typicalGpu = load.totalGpu / Double(load.samples)
        let burst = tail > Self.recoveryMargin && typicalGpu < highGpu * utilization
        let previous = load.requiredGpu
        let spare = load.spareWindows
        load = SubmissionLoad()
        load.requiredGpu = previous
        if burst && highGpu < previous && active.index + 1 < Self.ratios.count {
            let scale = Self.ratios[active.index + 1] / ratio
            load.proposedGpu = highGpu * (1 + scale * scale) * 0.5
            load.pending = 1
        } else if active.index > floor && cadenceDebt == 0 {
            let threshold = active.recovery > 0 || previous.isFinite ? 0.90 : Self.recoveryMargin
            var step = min(Self.fullStep, active.index - floor)
            while step > 0 {
                let growth = Self.ratios[active.index - step] / ratio
                if recoveryTail * growth * growth < threshold {
                    load.spareWindows = min(2, spare + 1)
                    if active.recovery == 0 || spare > 0 { load.pending = -step }
                    break
                }
                step -= 1
            }
        }
    }

    mutating func presentation(_ count: Int, delayMs: Double = 0, skipped: Bool = false,
                               began: Double = 0, fps: Int) {
        guard count > delivered else { return }
        delivered = count
        guard began >= modeBegan, cooldown == 0 else { return }
        let limit = 1000.0 / Double(min(120, max(30, fps)))
        let late = skipped || (delayMs.isFinite && delayMs > limit * 0.5)
        if late {
            if peakGpu >= max(limit * 0.5, queueMs) {
                load.pending = max(0, load.pending)
                load.spareWindows = 0
                cadenceDebt = min(cadenceDebt + Self.latePenalty, 75)
                headroom = 0
                if cadenceDebt >= 75, active.index + 1 < Self.ratios.count {
                    move(min(active.index + Self.fullStep, Self.ratios.count - 1))
                }
            }
        } else if cadenceDebt > 0 {
            cadenceDebt -= 1
        }
    }

    private mutating func move(_ step: Int) {
        if step < active.index {
            active.trial = 144
            active.recovery = 0
        } else if active.trial > 0 {
            active.trial = 0
            active.recovery = 480
            active.conservative = true
            active.patience = min(2 * active.patience, Self.longestPatience)
        }
        active.calm = 0
        load = SubmissionLoad()
        pressure = 0
        headroom = 0
        severe = 0
        fastest = .infinity
        unproven = nil
        cadenceDebt = 0
        peakGpu = 0
        active.index = step
        cooldown = Self.settlingFrames
    }
}

struct DisplayHighlightLimit {
    static let peak = 1600.0 / 203.0
    private(set) var value = 1.0
    private(set) var target = 1.0
    private var remaining = 0.0

    var changing: Bool { remaining > 0 }

    mutating func update(available: Double, plan: DisplayPlan, delta: Double) {
        update(available: available, intensity: plan.hdr ? plan.intensity : 0, ceiling: plan.hdrCeiling, delta: delta)
    }

    mutating func update(available: Double, intensity: Double, ceiling: Double?, delta: Double) {
        let limit = available.isFinite ? min(Self.peak, max(1, available)) : 1
        let scaled = 1 + (limit - 1) * min(1, max(0, intensity))
        let next = ceiling.map { min($0, scaled) } ?? scaled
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
    private var levels: [Double]?
    private var kind: String?

    mutating func presented(_ plan: DisplayPlan, current: DisplayPlan?, at stamp: Double, clock: Double,
                            progress: Double, levels: [Double]? = nil, kind: String? = nil) -> Bool? {
        guard stamp.isFinite, stamp > timestamp, let current, current.version == plan.version,
              current.replay == plan.replay, current.epoch == plan.epoch, current.ambience == true,
              current.live == plan.live, current.intro == plan.intro, current.reduced == plan.reduced else { return nil }
        timestamp = stamp
        return sample(plan, clock: clock, progress: progress, levels: levels, kind: kind)
    }

    private mutating func sample(_ plan: DisplayPlan, clock: Double, progress: Double, levels: [Double]?, kind: String?) -> Bool? {
        guard plan.ambience == true else {
            version = -1
            return nil
        }
        let active = !plan.reduced && (plan.live || plan.intro && progress < 1)
        let changed = version != plan.version || replay != plan.replay || epoch != (plan.epoch ?? 0)
        let update = active ? clock - time >= 1.0 / 24 - 0.00001 : levels != self.levels
        guard changed || playing != active || kind != self.kind || update else { return nil }
        self.kind = kind
        self.levels = levels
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

    mutating func advance(_ plan: DisplayPlan, now: Double, reset: Bool, pendingCut: Double? = nil) {
        if plan.replay != replay {
            replay = plan.replay
            elapsed = 0
            clock = 0
            last = nil
        }
        delta = reset ? 0 : min(65, max(0, now - (last ?? now)))
        last = now
        let next = plan.reduced ? plan.duration : min(plan.duration, elapsed + delta)
        if let pendingCut, next / plan.duration >= pendingCut {
            let current = elapsed / plan.duration
            progress = current < pendingCut ? current : 0
        } else {
            elapsed = next
            progress = elapsed / plan.duration
        }
        if !plan.reduced && (plan.live || plan.intro && progress < 1) { clock += delta / 1000 }
    }
}
