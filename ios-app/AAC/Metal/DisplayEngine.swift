import Foundation
import Metal
import QuartzCore

struct DisplayPose: Sendable {
    let time: Double
    let offset: SIMD3<Double>
    let valid: Bool
}

struct LandscapeUpdates: Sendable {
    var layout: String?
    var control: String?
    var pose: DisplayPose?
    var recenter = false
    var restart = false
    var reset = false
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
    let presentedAudio: @MainActor @Sendable (Double, Double, Double) -> Void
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
            sample(entry.sequence, entry.gpu, frameMs: entry.frame, fps: fps, thermal: thermal)
        }
    }
}

actor DisplayEngine {
    private var renderer: LandscapeRenderer?
    private var budget = DisplayBudget()
    private var clock = LandscapeClock()
    private var highlights = DisplayHighlightLimit()
    private var reset = true
    private var resolution: DisplayPlan.Resolution?
    private var previousFPS = 0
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
        try renderer.set(json)
        reset = true
    }

    func draw(_ frame: PresentedFrame) throws -> LandscapeReport {
        guard let renderer else { throw LandscapeFailure.unavailable }
        let start = CACurrentMediaTime()
        let updates = frame.updates
        let scene = renderer.scene
        let plan = frame.plan
        let stats = renderer.metrics
        let contact = try updates.point.map { try scene.point(x: $0.x, y: $0.y) }
        if let layout = updates.layout { try scene.configure(layout) }
        if let control = updates.control { try scene.control(control) }
        if updates.recenter { try scene.recenter() }
        if let pose = updates.pose {
            try scene.pose(time: pose.time, offset: pose.offset, valid: pose.valid, now: start * 1000)
        }
        if updates.restart { try scene.restart() }
        let fps = plan.fast ? frame.maximumFPS : 30
        if resolution != plan.resolution || fps != previousFPS {
            resolution = plan.resolution
            previousFPS = fps
            budget = DisplayBudget(after: stats.gpuSamples)
        }
        let method: LandscapeResolve
        let ratio: Double
        switch plan.resolution {
        case .auto:
            budget.sample(stats, fps: fps, thermal: frame.thermal)
            ratio = budget.ratio
            method = .native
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
        input.cinematic = plan.cinematic
        input.effects = plan.effects
        if plan.ambience == true {
            let deliver = frame.presentedAudio
            let progress = clock.progress
            let time = clock.clock
            frame.surface.drawable.addPresentedHandler { drawable in
                let timestamp = drawable.presentedTime
                guard timestamp > 0 else { return }
                Task { @MainActor in deliver(timestamp, time, progress) }
            }
        }
        let result = try renderer.render(input, into: texture, drawable: frame.surface.drawable, presentedAt: frame.target, began: start)
        reset = result == nil && resetting
        return LandscapeReport(before: stats, metrics: renderer.metrics, result: result, limit: highlights.value, quality: ratio,
                               pointID: updates.point?.id, contact: contact,
                               changing: result?.changing != false || highlights.changing || clock.progress < 1,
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
