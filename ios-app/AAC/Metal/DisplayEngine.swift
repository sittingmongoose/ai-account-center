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

    #if LANDSCAPE_LAB
    var latest: DisplayPose? { newest }
    var lost: Bool { newest == nil && loss != nil }
    var waiting: Bool { newest != nil || loss != nil }
    #endif

    func forEach(_ body: (DisplayPose) throws -> Void) rethrows {
        if let loss { try body(loss) }
        for pose in history { try body(pose) }
        if let newest { try body(newest) }
    }
}

#if LANDSCAPE_LAB
struct PoseCadence {
    private var arrivals = [Double]()

    mutating func note(_ arrival: Double) {
        if arrivals.count == 6 { arrivals.removeFirst() }
        arrivals.append(arrival)
    }

    func arrives(after now: Double, by latest: Double) -> Bool {
        guard let last = arrivals.last, arrivals.count == 6 else { return false }
        let steps = zip(arrivals.dropFirst(), arrivals).map { $0 - $1 }.sorted()
        let next = last + steps[steps.count / 2]
        return next > now && next <= latest
    }
}

struct DrawCosts {
    static let window = 120
    static let margin = 1.0
    private var recent = [Double]()

    mutating func note(_ cost: Double) {
        if recent.count == Self.window { recent.removeFirst() }
        recent.append(cost)
    }

    var bound: Double? { recent.count == Self.window ? recent.max().map { $0 + Self.margin } : nil }
}
#endif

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
    #if LANDSCAPE_LAB
    var requested = 0.0
    var dispatched = 0.0
    #endif
    var deadline = 0.0
    var budgetUsesDeadline = false
    let plan: DisplayPlan
    let updates: LandscapeUpdates
    let headroom: Double
    let maximumFPS: Int
    let thermal: ProcessInfo.ThermalState
    let backdrop: SIMD3<Float>
    let presentedAudio: @MainActor @Sendable (Double, Double, Double, LandscapeSound) -> Void
}

struct LandscapeReport: Sendable {
    #if MAC_TAKE_LAB
    var takeRaster: MacTakeRaster?
    #endif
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
    #if LANDSCAPE_LAB
    let resolvedDepthBytes: Int
    let directPacket: Bool
    let testPhases: SIMD4<Double>
    let extraCPU: Double
    let extraDue: Bool
    let targetWork: Int
    let displayHz: Int
    let pendingWork: Bool
    let poseAge: Double?
    let poseWait: Double?
    let horizon: Double
    let dispatch: Double
    let eyeTime: Double?
    let eyeArrival: Double?
    let target: Double
    let shown: [(time: Double, id: Int)]
    let poseWaitDrawn: Double?
    let deadline: Double
    let presentSlack: Double?
    let hold: Double
    let drawCost: Double?
    #endif
}

extension DisplayBudget {
    mutating func sample(_ metrics: MetalFlightSnapshot, fps: Int, thermal: ProcessInfo.ThermalState) {
        let completions = metrics.completions(after: measured)
        let deliveries = metrics.deliveries(after: delivered)
        var ci = completions.startIndex
        var di = deliveries.startIndex
        while ci < completions.endIndex || di < deliveries.endIndex {
            if ci < completions.endIndex &&
                (di == deliveries.endIndex || completions[ci].began <= deliveries[di].began) {
                let entry = completions[ci]
                sample(entry.sequence, entry.gpu, frameMs: entry.frame, gpuWindowMs: entry.gpuWindowMs,
                       began: entry.began, fps: fps, thermal: thermal)
                ci += 1
            } else {
                let delivery = deliveries[di]
                presentation(delivery.sequence, delayMs: delivery.delay, skipped: delivery.skipped,
                             began: delivery.began, fps: fps)
                di += 1
            }
        }
    }
}

actor DisplayEngine {
    #if LANDSCAPE_LAB
    private let workRequest = ProcessInfo.processInfo.environment["LANDSCAPE_RESERVE"].flatMap(Int.init)
    private var debt = 0.0
    private var workEpoch: Double?
    private var queued: (LandscapeFrame, DisplayPlan, Double, Double)?
    private var due = false
    private var extraCPU = 0.0
    private let roomLimit = ProcessInfo.processInfo.environment["LANDSCAPE_DEPTH"].flatMap(Int.init) ?? 3
    private var latest: Double?
    private var shownPose: DisplayPose?
    private var unshownPose: DisplayPose?
    private var recentPoses = [DisplayPose]()

    func drawSpare(after target: Double) throws {
        guard let (frame, plan, token, interval) = queued, token == target else { return }
        queued = nil
        guard let renderer, let testSurface, renderer.metrics.inFlight < roomLimit else { return }
        let tick = CACurrentMediaTime()
        var extra = frame
        extra.now += interval * 0.5
        latest = extra.now
        clock.advance(plan, now: extra.now, reset: false, pendingCut: renderer.pendingCut)
        highlights.update(available: lastAvailable, plan: plan, delta: clock.delta)
        extra.time = clock.clock
        extra.delta = clock.delta
        extra.progress = clock.progress
        extra.limit = Float(highlights.value)
        extra.reset = false
        if try renderer.render(extra, into: testSurface, began: tick) != nil {
            debt -= 1
            extraCPU = (CACurrentMediaTime() - tick) * 1000
        }
    }
    private var lastAvailable = 1.0
    private var testSurface: (any MTLTexture)?
    private let lockedRatio = Double(ProcessInfo.processInfo.environment["LANDSCAPE_FIXED"] ?? "")
    #endif
    private var renderer: LandscapeRenderer?
    private var budget = DisplayBudget()
    private var clock = LandscapeClock()
    private var highlights = DisplayHighlightLimit()
    private var reset = true
    private var sequence = 0
    private var prepared: (json: String, scene: LandscapeScene)?
    private var nextDraw: CheckedContinuation<Void, Never>?

    private func resumePreparation() {
        let waiting = nextDraw
        nextDraw = nil
        waiting?.resume()
    }

    func start(metrics: MetalFlightMetrics? = nil) throws -> [String: Bool] {
        guard let device = MTLCreateSystemDefaultDevice(), device.supportsFamily(.metal4),
              let library = device.makeDefaultLibrary(), let resources = Bundle.main.resourceURL else {
            throw LandscapeFailure.unavailable
        }
        let renderer = try LandscapeRenderer(device: device, library: library, resources: resources, metrics: metrics)
        self.renderer = renderer
        var features = LandscapeK5.launch.capabilities(renderer.capabilities)
        features["refresh"] = true
        return features
    }

    func prepare(_ json: String, serial: Int) async {
        guard !Task.isCancelled, serial > sequence, let renderer else { return }
        sequence = serial
        prepared = nil
        resumePreparation()
        do {
            var refresh = try renderer.preparation(json)
            while refresh == nil {
                await withCheckedContinuation { nextDraw = $0 }
                guard !Task.isCancelled, serial == sequence else { return }
                refresh = try renderer.preparation(json)
            }
            guard let refresh else { return }
            let next = try await renderer.builder.make(refresh)
            guard !Task.isCancelled, serial == sequence else { return }
            prepared = (json, next)
        } catch {
            return
        }
    }

    func discard(_ serial: Int) {
        guard serial == sequence else { return }
        prepared = nil
        resumePreparation()
    }

    func set(_ json: String) throws {
        guard let renderer else { throw LandscapeFailure.unavailable }
        defer { prepared = nil }
        if let prepared, prepared.json.utf8.elementsEqual(json.utf8), try renderer.activate(prepared.scene) {
            reset = true
            return
        }
        #if LANDSCAPE_LAB
        let navigationBegan = CACurrentMediaTime()
        #endif
        try renderer.navigate(json)
        #if LANDSCAPE_LAB
        let dispatchTime = (CACurrentMediaTime()-navigationBegan)*1000
        Task { @MainActor in DemoController.instance?.log(["nav": dispatchTime, "start": navigationBegan]) }
        #endif
        reset = true
    }

    func draw(_ frame: PresentedFrame) throws -> LandscapeReport {
        defer { resumePreparation() }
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
        #if LANDSCAPE_LAB
        let arrived = updates.poses.latest
        if let arrived { shownPose = arrived } else if updates.poses.lost || updates.recenter { shownPose = nil }
        if let arrived { unshownPose = arrived } else if updates.poses.lost || updates.recenter { unshownPose = nil }
        #endif
        try updates.poses.forEach { pose in
            try scene.pose(time: pose.time, offset: pose.offset, valid: pose.valid, now: pose.arrival)
            #if LANDSCAPE_LAB
            if pose.valid {
                if recentPoses.count == 8 { recentPoses.removeFirst() }
                recentPoses.append(pose)
            }
            #endif
        }
        let fps = plan.fast ? frame.maximumFPS : min(30, frame.maximumFPS)
        let resetting = reset || updates.reset || updates.restart
        budget.configure(plan.resolution, fps: fps, after: stats.gpuSamples, at: start,
                         presented: stats.presentationSamples, restarting: frame.budgetUsesDeadline && resetting)
        let method: LandscapeResolve
        var ratio: Double
        switch plan.resolution {
        case .auto, .adaptiveTemporal:
            budget.sample(stats, fps: fps, thermal: frame.thermal)
            ratio = budget.ratio
            method = plan.resolution == .adaptiveTemporal ? .temporal : .native
        case .spatial: (method, ratio) = (.spatial, 0.75)
        case .temporal: (method, ratio) = (.temporal, 0.75)
        case .native: (method, ratio) = (.native, 1)
        }
        #if LANDSCAPE_LAB
        if let lockedRatio { ratio = lockedRatio }
        #endif
        let texture = frame.surface.drawable.texture
        var input = try LandscapeFrame(width: texture.width, height: texture.height, ratio: ratio,
                                       hinge: plan.hinge, gap: plan.gap)
        input.now = max(start, frame.target) * 1000
        #if LANDSCAPE_LAB
        if let latest, latest >= input.now && !resetting { input.now = latest.nextUp }
        if resetting {
            workEpoch = nil
            debt = 0
        }
        queued = nil
        #endif
        clock.advance(plan, now: input.now, reset: resetting, pendingCut: renderer.pendingCut)
        highlights.update(available: frame.headroom, plan: plan, delta: clock.delta)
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
        input.backdrop = frame.backdrop
        var audio: (@MainActor @Sendable (Double, LandscapeSound) -> Void)?
        if plan.ambience == true {
            let deliver = frame.presentedAudio
            let progress = clock.progress
            let time = clock.clock
            audio = { stamp, sound in deliver(stamp, time, progress, sound) }
        }
        let result = try renderer.render(input, into: texture, drawable: frame.surface.drawable,
                                         began: start, target: frame.target,
                                         deadline: frame.budgetUsesDeadline
                                            ? DisplayBudget.deadline(presenting: frame.target, fps: frame.maximumFPS) : 0,
                                         audio: audio)
        #if LANDSCAPE_LAB
        let submitted = CACurrentMediaTime()
        #endif
        reset = result == nil && resetting
        #if LANDSCAPE_LAB
        let eyeTime = result?.eyeTime
        let eyeArrival = eyeTime.flatMap { time in recentPoses.last(where: { $0.time == time })?.arrival }
        let waitDrawn = result == nil ? nil : unshownPose.map { frame.requested * 1000 - $0.arrival }
        if result != nil { unshownPose = nil }
        let shown = result == nil ? [] : renderer.shown
        let extraDue = due
        let previousCost = extraCPU
        if result != nil {
            extraCPU = 0
            due = false
        }
        latest = input.now
        let targetWork = workRequest ?? fps
        if targetWork > 120, !resetting, plan.fast, plan.live, !plan.reduced {
            let origin = workEpoch ?? frame.target
            let interval = max(frame.target - origin, 0)
            workEpoch = max(frame.target, origin)
            if interval > 0 {
                debt += interval * Double(targetWork) - (result == nil ? 0 : 1)
                debt = min(2 + (debt - floor(debt)), debt)
            }
            if debt >= 1, result != nil {
                due = true
                let outWidth = texture.width, outHeight = texture.height, outFormat = texture.pixelFormat
                if testSurface?.width != outWidth || testSurface?.height != outHeight || testSurface?.pixelFormat != outFormat {
                    let d = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: outFormat, width: outWidth, height: outHeight, mipmapped: false)
                    d.usage = [.renderTarget, .shaderRead]
                    d.storageMode = .private
                    testSurface = texture.device.makeTexture(descriptor: d)
                }
                guard testSurface != nil else { throw LandscapeFailure.invalidFrame }
                queued = (input, plan, frame.target, 1000 / Double(frame.maximumFPS))
                lastAvailable = frame.headroom
            }
        }
        let report = LandscapeReport(before: stats, metrics: renderer.metrics, result: result, limit: highlights.value, quality: ratio,
                               pointID: updates.point?.id, contact: contact,
                               changing: result?.changing == true || highlights.changing || clock.progress < 1,
                               clock: clock.clock, progress: clock.progress, cpu: (CACurrentMediaTime() - start) * 1000, resolvedDepthBytes: renderer.resolvedDepthBytes, directPacket: renderer.directPacket, testPhases: renderer.testPhases,
                               extraCPU: previousCost, extraDue: extraDue, targetWork: targetWork, displayHz: fps, pendingWork: due && result != nil,
                               poseAge: result == nil ? nil : shownPose.map { input.now - $0.time },
                               poseWait: result == nil ? nil : arrived.map { frame.requested * 1000 - $0.arrival },
                               horizon: (frame.target - frame.requested) * 1000, dispatch: (start - frame.requested) * 1000,
                               eyeTime: eyeTime, eyeArrival: eyeArrival, target: frame.target,
                               shown: shown, poseWaitDrawn: waitDrawn,
                               deadline: (frame.deadline - frame.requested) * 1000,
                               presentSlack: result == nil ? nil : (frame.deadline - submitted) * 1000,
                               hold: (frame.dispatched - frame.requested) * 1000,
                               drawCost: result == nil ? nil : (submitted - frame.dispatched) * 1000)
        #if MAC_TAKE_LAB
        var measured = report
        measured.takeRaster = .init(policy: plan.resolution.rawValue, displayHz: fps, clock: input.time,
                                    width: input.width, height: input.height,
                                    outputWidth: input.outputWidth, outputHeight: input.outputHeight)
        return measured
        #else
        return report
        #endif
        #else
        return LandscapeReport(before: stats, metrics: renderer.metrics, result: result, limit: highlights.value, quality: ratio,
                               pointID: updates.point?.id, contact: contact,
                               changing: result?.changing == true || highlights.changing || clock.progress < 1,
                               clock: clock.clock, progress: clock.progress, cpu: (CACurrentMediaTime() - start) * 1000)
        #endif
    }
}

struct DisplayMetrics {
    private var start = 0.0
    private var base = MetalFlightSnapshot()
    private var gpu = [Double]()
    #if LANDSCAPE_LAB
    private let commandTimeline = ProcessInfo.processInfo.environment["LANDSCAPE_TIMELINE"] == "1"
    private var completionStart = [Double]()
    private var initiation = [Double]()
    #endif
    private var renderTimes = [Double]()
    private var cpu = [Double]()
    #if LANDSCAPE_LAB
    private var additional = [Double]()
    private var demands = 0
    private var actuals = 0
    private var compiledDraws = 0
    private var cpuStages = [SIMD4<Double>]()
    private var poseAges = [Double]()
    private var poseWaits = [Double]()
    private var horizons = [Double]()
    private var dispatches = [Double]()
    private var poseWaitsDrawn = [Double]()
    private var deadlines = [Double]()
    private var slacks = [Double]()
    private var unlit = [(id: Int, eye: Double?, arrival: Double?, target: Double)]()
    private var litAges = [Double]()
    private var litArrivals = [Double]()
    private var litLates = [Double]()
    private var litHeld = 0
    private var litUnreported = 0
    private var settled = 0
    private var holds = [Double]()
    private var eyes = [[Int]]()
    private var growth: Double?
    #endif
    private var stamps = [Double]()
    private var boundary = 0.0
    private var last = MetalFlightSnapshot()

    #if LANDSCAPE_LAB
    private mutating func retire(below id: Int) {
        let waiting = unlit.count
        unlit.removeAll { $0.id < id }
        litUnreported += waiting - unlit.count
    }
    #endif

    mutating func collect(_ frame: LandscapeReport, force: Bool, now: Double = CACurrentMediaTime()) -> [String: Any]? {
        let stats = frame.metrics
        if start == 0 {
            start = now
            base = frame.before
            last = frame.before
        }
        if let result = frame.result {
            cpu.append(frame.cpu)
            #if LANDSCAPE_LAB
            if frame.directPacket { compiledDraws += 1 }
            cpuStages.append(frame.testPhases)
            horizons.append(frame.horizon)
            dispatches.append(frame.dispatch)
            deadlines.append(frame.deadline)
            if let slack = frame.presentSlack { slacks.append(slack) }
            if frame.hold > 0 { holds.append(frame.hold) }
            unlit.append((result.frame, frame.eyeTime, frame.eyeArrival, frame.target))
            growth = result.shownGrowth
            if let eye = result.shownEye {
                eyes.append([Int((frame.target * 10000).rounded()), frame.eyeTime.map { Int(($0 * 10).rounded()) } ?? -1]
                    + [eye.x, eye.y, eye.z].map { Int(($0 * 100).rounded()) })
            }
            #endif
        }
        #if LANDSCAPE_LAB
        if let age = frame.poseAge { poseAges.append(age) }
        if let wait = frame.poseWait { poseWaits.append(wait) }
        if let wait = frame.poseWaitDrawn { poseWaitsDrawn.append(wait) }
        for shown in frame.shown {
            guard let index = unlit.firstIndex(where: { $0.id == shown.id }) else { continue }
            let drawn = unlit.remove(at: index)
            litLates.append((shown.time - drawn.target) * 1000)
            if let eye = drawn.eye {
                litAges.append(shown.time * 1000 - eye)
                if let arrival = drawn.arrival { litArrivals.append(shown.time * 1000 - arrival) }
            } else {
                litHeld += 1
            }
        }
        if let newest = frame.shown.map({ $0.id }).max() { retire(below: newest) }
        #endif
        for entry in stats.completions(after: last.gpuSamples) {
            gpu.append(entry.gpu)
            #if LANDSCAPE_LAB
            if commandTimeline {
                completionStart.append(entry.gpuStart)
                initiation.append(entry.began)
            }
            #endif
            if entry.frame > 0 { renderTimes.append(entry.frame) }
        }
        #if LANDSCAPE_LAB
        if frame.extraDue { demands += 1 }
        if frame.extraCPU > 0 { additional.append(frame.extraCPU) }
        if frame.result != nil { actuals += 1 }
        #endif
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
            func percentile(_ ordered: [Double], _ fraction: Double) -> Double? {
                ordered.isEmpty ? nil : ordered[max(0, Int(ceil(Double(ordered.count) * fraction)) - 1)]
            }
            let gpuOrder = gpu.sorted(), renderOrder = renderTimes.sorted(), cpuOrder = cpu.sorted()
            fields["gpu"] = percentile(gpuOrder, 0.95)
            fields["render"] = percentile(renderOrder, 0.95)
            fields["cpu"] = percentile(cpuOrder, 0.95)
            #if LANDSCAPE_LAB
            let spreads: [(String, [Double], [Int])] = [
                ("poseAge", poseAges, [50, 95]), ("poseWait", poseWaits, [50, 95]), ("horizon", horizons, [5, 50]),
                ("dispatch", dispatches, [50, 95]), ("poseWaitDrawn", poseWaitsDrawn, [50, 95]), ("deadline", deadlines, [5, 50]),
                ("presentSlack", slacks, [5, 50]), ("litAge", litAges, [50, 95]), ("litArrival", litArrivals, [50, 95]),
                ("litLate", litLates, [50, 95]), ("hold", holds, [50, 95])
            ]
            for (name, values, fractions) in spreads {
                let ordered = values.sorted()
                for fraction in fractions { fields[name + String(fraction)] = percentile(ordered, Double(fraction) / 100) }
            }
            fields["poseFrames"] = poseAges.count
            retire(below: settled)
            settled = (unlit.last?.id ?? 0) + 1
            fields["litFrames"] = litAges.count
            fields["litHeld"] = litHeld
            fields["litUnreported"] = litUnreported
            fields["holds"] = holds.count
            poseAges.removeAll(keepingCapacity: true)
            poseWaits.removeAll(keepingCapacity: true)
            horizons.removeAll(keepingCapacity: true)
            dispatches.removeAll(keepingCapacity: true)
            poseWaitsDrawn.removeAll(keepingCapacity: true)
            deadlines.removeAll(keepingCapacity: true)
            slacks.removeAll(keepingCapacity: true)
            litAges.removeAll(keepingCapacity: true)
            litArrivals.removeAll(keepingCapacity: true)
            litLates.removeAll(keepingCapacity: true)
            litHeld = 0
            litUnreported = 0
            holds.removeAll(keepingCapacity: true)
            #endif
            let sorted = stamps.sorted()
            var previous = boundary
            var intervals = [Double]()
            for stamp in sorted where stamp > previous {
                if previous > 0 { intervals.append((stamp - previous) * 1000) }
                previous = stamp
            }
            boundary = previous
            fields["interval"] = percentile(intervals.sorted(), 0.95)
            #if LANDSCAPE_LAB
            fields["windows"] = intervals.count
            fields["late"] = intervals.filter { $0 > 12.5 }.count
            fields["longest"] = intervals.max()
            fields["sampleMs"] = seconds * 1000
            fields["targetWork"] = frame.targetWork
            fields["displayHz"] = frame.displayHz
            fields["depthBytes"] = frame.resolvedDepthBytes
            fields["transientDepth"] = true
            fields["additions"] = additional
            fields["extraDue"] = demands
            fields["ordinary"] = actuals
            fields["elapsedWork"] = true
            fields["carriedSupplement"] = true
            fields["queueDepthLimit"] = ProcessInfo.processInfo.environment["LANDSCAPE_DEPTH"].flatMap(Int.init) ?? 3
            fields["retired"] = stats.completed - base.completed
            fields["measuredGPU"] = stats.gpuSamples - base.gpuSamples
            fields["faults"] = stats.failed - base.failed
            fields["currentQueue"] = stats.inFlight
            fields["workPerSec"] = Double(stats.completed - base.completed) / seconds
            fields["frames"] = stats.presented - base.presented
            fields["gpuTrace"] = gpu
            if commandTimeline {
                fields["startsGPU"] = completionStart
                fields["startsRender"] = initiation
                fields["sampledAt"] = now
                fields["retiredAtSample"] = stats.gpuSamples
            }
            fields["renderTrace"] = renderTimes
            fields["gpuMedian"] = gpuOrder.isEmpty ? nil : gpuOrder[gpuOrder.count / 2]
            fields["cpuMedian"] = cpuOrder.isEmpty ? nil : cpuOrder[cpuOrder.count / 2]
            fields["renderMedian"] = renderOrder.isEmpty ? nil : renderOrder[renderOrder.count / 2]
            #endif

            start = now
            base = stats
            gpu.removeAll(keepingCapacity: true)
            #if LANDSCAPE_LAB
            if commandTimeline {
                completionStart.removeAll(keepingCapacity: true)
                initiation.removeAll(keepingCapacity: true)
            }
            #endif
            renderTimes.removeAll(keepingCapacity: true)
            #if LANDSCAPE_LAB
            fields["cpuTrace"] = cpu
            fields["jscTrace"] = cpuStages.map { $0.x }
            fields["prepTrace"] = cpuStages.map { $0.y }
            fields["uploadTrace"] = cpuStages.map { $0.z }
            fields["encodeTrace"] = cpuStages.map { $0.w }
            fields["presentTrace"] = intervals
            fields["eyeTrace"] = eyes
            fields["growth"] = growth
            eyes.removeAll(keepingCapacity: true)
            fields["directPackets"] = compiledDraws
            fields["executedPackets"] = cpuStages.count
            compiledDraws = 0
            cpuStages.removeAll(keepingCapacity: true)
            additional.removeAll(keepingCapacity: true)
            demands = 0
            actuals = 0
            #endif
            cpu.removeAll(keepingCapacity: true)
            stamps.removeAll(keepingCapacity: true)
        }
        return fields
    }
}
