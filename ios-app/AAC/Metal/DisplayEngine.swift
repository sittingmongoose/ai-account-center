import Foundation
import Metal
import QuartzCore

struct DisplayPose: Sendable {
    let time: Double
    let arrival: Double
    let offset: SIMD3<Double>
    let valid: Bool
}

struct DisplayPoses: Sendable {
    private var history: [DisplayPose] = []
    private var newest: DisplayPose?
    private var loss: DisplayPose?

    mutating func append(_ delta: SIMD3<Float>?, capture: TimeInterval, arrival: TimeInterval) {
        guard capture.isFinite, arrival.isFinite else { return }
        let time = capture * 1000
        if let last = newest ?? loss, time <= last.time { return }
        guard let delta else {
            history.removeAll(keepingCapacity: true)
            newest = nil
            loss = DisplayPose(time: time, arrival: arrival * 1000, offset: .zero, valid: false)
            return
        }
        if let newest {
            if history.count == 4 { history.removeFirst() }
            history.append(newest)
        }
        newest = DisplayPose(time: time, arrival: arrival * 1000, offset: SIMD3<Double>(delta), valid: true)
    }

    func forEach(_ body: (DisplayPose) throws -> Void) rethrows {
        if let loss { try body(loss) }
        for pose in history { try body(pose) }
        if let newest { try body(newest) }
    }
}

struct LandscapeUpdates: Sendable {
    var layout: String?
    var control: String?
    var poses = DisplayPoses()
    var recenter = false
    var restart = false
    var reset = false
    var press: (time: Double, stamp: Double)?
    var pointTime = 0.0
    var point: LandscapePoint?
}

struct PresentationSurface: @unchecked Sendable {
    let drawable: any CAMetalDrawable
}

struct PresentedFrame: Sendable {
    let surface: PresentationSurface
    let target: Double
    let plan: DisplayPlan
    let updates: LandscapeUpdates
    let headroom: Double
    let maximumFPS: Int
    let thermal: ProcessInfo.ThermalState
    let presentedAudio: @MainActor @Sendable (Double, Double, Double, LandscapeSound) -> Void
}

struct LandscapeReport: Sendable {
    let before: MetalFlightSnapshot
    let metrics: MetalFlightSnapshot
    let result: LandscapeResult?
    let limit: Double
    let quality: Double
    let pointID: Int?
    let contact: String?
    let changing: Bool
    let clock: Double
    let progress: Double
    let cpu: Double
}

extension DisplayBudget {
    mutating func sample(_ metrics: MetalFlightSnapshot, fps: Int, thermal: ProcessInfo.ThermalState) {
        for entry in metrics.completions(after: measured) {
            sample(entry.sequence, entry.gpu, frameMs: entry.frame, began: entry.began, fps: fps, thermal: thermal)
        }
    }
}

actor DisplayEngine {
    private var renderer: LandscapeRenderer?
    private var budget = DisplayBudget()
    private var clock = LandscapeClock()
    private var highlights = DisplayHighlightLimit()
    private var reset = true
    private var sequence = 0
    private var prepared: (json: String, scene: LandscapeScene)?

    func start() throws -> [String: Bool] {
        guard let device = MTLCreateSystemDefaultDevice(), device.supportsFamily(.metal4),
              let library = device.makeDefaultLibrary(), let resources = Bundle.main.resourceURL else {
            throw LandscapeFailure.unavailable
        }
        let renderer = try LandscapeRenderer(device: device, library: library, resources: resources)
        self.renderer = renderer
        var features = renderer.capabilities
        features["refresh"] = true
        return features
    }

    func prepare(_ json: String, serial: Int) async {
        guard !Task.isCancelled, serial > sequence, let renderer else { return }
        sequence = serial
        prepared = nil
        guard let refresh = try? renderer.preparation(json),
              let next = try? await renderer.builder.make(refresh),
              !Task.isCancelled, serial == sequence else { return }
        prepared = (json, next)
    }

    func discard(_ serial: Int) {
        if serial == sequence { prepared = nil }
    }

    func set(_ json: String) throws {
        guard let renderer else { throw LandscapeFailure.unavailable }
        defer { prepared = nil }
        if let prepared, prepared.json.utf8.elementsEqual(json.utf8), try renderer.activate(prepared.scene) {
            reset = true
            return
        }
        try renderer.navigate(json)
        reset = true
    }

    func draw(_ frame: PresentedFrame) throws -> LandscapeReport {
        guard let renderer else { throw LandscapeFailure.unavailable }
        let start = CACurrentMediaTime()
        let updates = frame.updates
        if updates.restart { renderer.restart() }
        let scene = renderer.scene
        let plan = frame.plan
        let stats = renderer.metrics
        let press = updates.press
        if let press, press.time == updates.point?.pressedAt {
            try renderer.pin(press.time, at: press.stamp)
        }
        let contact = try updates.point.map {
            try renderer.point(x: $0.x, y: $0.y, at: updates.pointTime, press: $0.pressedAt)
        }
        if let press, press.time != updates.point?.pressedAt {
            try renderer.pin(press.time, at: press.stamp)
        }
        if let layout = updates.layout { try scene.configure(layout) }
        if let control = updates.control { try scene.control(control) }
        if updates.recenter { try scene.recenter() }
        try updates.poses.forEach { pose in
            try scene.pose(time: pose.time, offset: pose.offset, valid: pose.valid, now: pose.arrival)
        }
        let fps = plan.fast ? frame.maximumFPS : 30
        budget.configure(plan.resolution, fps: fps, after: stats.gpuSamples, at: start)
        let method: LandscapeResolve
        let ratio: Double
        switch plan.resolution {
        case .auto, .adaptiveTemporal:
            budget.sample(stats, fps: fps, thermal: frame.thermal)
            ratio = budget.ratio
            method = plan.resolution == .adaptiveTemporal ? .temporal : .native
        case .spatial: (method, ratio) = (.spatial, 0.75)
        case .temporal: (method, ratio) = (.temporal, 0.75)
        case .native: (method, ratio) = (.native, 1)
        }
        let texture = frame.surface.drawable.texture
        var input = try LandscapeFrame(width: texture.width, height: texture.height, ratio: ratio,
                                       hinge: plan.hinge, gap: plan.gap)
        input.now = max(start, frame.target) * 1000
        let resetting = reset || updates.reset || updates.restart
        clock.advance(plan, now: input.now, reset: resetting)
        highlights.update(available: frame.headroom, intensity: plan.hdr ? plan.intensity : 0, delta: clock.delta)
        input.progress = clock.progress
        input.time = clock.clock
        input.delta = plan.reduced ? 500 : clock.delta
        input.tracking = plan.tracking
        input.reset = resetting
        input.limit = Float(highlights.value)
        input.resolve = method
        input.adaptiveTemporal = plan.resolution == .adaptiveTemporal
        input.cinematic = plan.cinematic
        input.effects = plan.effects
        var audio: (@MainActor @Sendable (Double, LandscapeSound) -> Void)?
        if plan.ambience == true {
            let deliver = frame.presentedAudio
            let progress = clock.progress
            let time = clock.clock
            audio = { stamp, sound in deliver(stamp, time, progress, sound) }
        }
        let result = try renderer.render(input, into: texture, drawable: frame.surface.drawable, began: start, audio: audio)
        reset = result == nil && resetting
        return LandscapeReport(before: stats, metrics: renderer.metrics, result: result, limit: highlights.value, quality: ratio,
                               pointID: updates.point?.id, contact: contact,
                               changing: result?.changing == true || highlights.changing || clock.progress < 1,
                               clock: clock.clock, progress: clock.progress, cpu: (CACurrentMediaTime() - start) * 1000)
    }
}

struct DisplayMetrics {
    private var start = 0.0
    private var base = MetalFlightSnapshot()
    private var gpu = [Double]()
    private var renderTimes = [Double]()
    private var cpu = [Double]()
    private var stamps = [Double]()
    private var boundary = 0.0
    private var last = MetalFlightSnapshot()

    mutating func collect(_ frame: LandscapeReport, force: Bool, now: Double = CACurrentMediaTime()) -> [String: Any]? {
        let stats = frame.metrics
        if start == 0 {
            start = now
            base = frame.before
            last = frame.before
        }
        if let _ = frame.result { cpu.append(frame.cpu) }
        for entry in stats.completions(after: last.gpuSamples) {
            gpu.append(entry.gpu)
            if entry.frame > 0 { renderTimes.append(entry.frame) }
        }
        stamps.append(contentsOf: stats.presentations(after: last.presented))
        last = stats
        let seconds = now - start
        guard force || seconds >= 0.7 else { return nil }
        var fields: [String: Any] = ["limit": frame.limit, "ratio": frame.quality, "clock": frame.clock,
                                     "progress": frame.progress]
        if let result = frame.result {
            fields["method"] = result.resolve.rawValue
            fields["draws"] = result.draws
            fields["triangles"] = result.triangles
        }
        if seconds >= 0.4 {
            fields["fps"] = Double(stats.presented - base.presented) / seconds
            fields["submitted"] = Double(stats.submitted - base.submitted) / seconds
            fields["skipped"] = stats.skipped - base.skipped
            fields["busy"] = stats.busy - base.busy
            func p95(_ values: [Double]) -> Double? {
                values.isEmpty ? nil : values.sorted()[Int(ceil(Double(values.count) * 0.95)) - 1]
            }
            fields["gpu"] = p95(gpu)
            fields["render"] = p95(renderTimes)
            fields["cpu"] = p95(cpu)
            let sorted = stamps.sorted()
            var previous = boundary
            var intervals = [Double]()
            for stamp in sorted where stamp > previous {
                if previous > 0 { intervals.append((stamp - previous) * 1000) }
                previous = stamp
            }
            boundary = previous
            fields["interval"] = p95(intervals)
            start = now
            base = stats
            gpu.removeAll(keepingCapacity: true)
            renderTimes.removeAll(keepingCapacity: true)
            cpu.removeAll(keepingCapacity: true)
            stamps.removeAll(keepingCapacity: true)
        }
        return fields
    }
}
