import Foundation

@MainActor
final class MacPace {
    enum State: String, Encodable {
        case drawing, scene, plan, surface, drawable, pending, busy, submitted
    }

    struct Phases: Encodable {
        let sceneMs: Double
        let prepMs: Double
        let uploadMs: Double
        let encodeMs: Double
    }

    struct Draw: Encodable {
        let frame: Int?
        let ratio: Double
        let dispatchMs: Double
        let cpuMs: Double
        let committed: Double?
        let submittedSlackMs: Double?
        let returned: Double
        let inFlight: Int
        let gpuThrough: Int
        let deliveryThrough: Int
        let poseAgeMs: Double?
        let eyeMs: Double?
        let phases: Phases?
    }

    private struct Tick: Encodable {
        let tick: Int
        let run: Int
        let name: String
        let version: Int
        let hz: Int
        let latency: Float
        let requested: Double
        let afterInput: Double
        let deadline: Double
        let target: Double
        let activating: Bool
        var state = State.pending
        var dispatched: Double?
        var draw: Draw?
        #if MAC_TAKE_LAB
        var takeRaster: MacTakeRaster?
        #endif
        var reportEnd: Double?
    }

    private struct Completion: Encodable {
        let completion: Int
        let began: Double
        let gpuStart: Double
        let gpuMs: Double
        let offscreen: Bool
    }

    private struct Delivery: Encodable {
        let delivery: Int
        let began: Double
        let presented: Double
    }

    private struct Footer: Encodable {
        let ticks: Int
        let gpu: Int
        let deliveries: Int
        let dropped: Int
        let faults: Int
        let storageBytes: Int
        let captureEnd: Double
        let submittedAtEnd: Int
        let gpuAtEnd: Int
        let deliveriesAtEnd: Int
        let drainEnd: Double
        let submitted: Int
        let completed: Int
        let drawables: Int
        let pendingReports: Int
        let invalidPresentations: Int
        let timedOut: Bool
        let complete: Bool
    }

    private typealias Checkpoint = (time: Double, snapshot: MetalFlightSnapshot)
    private var cutoff: Checkpoint?
    private var terminal: Checkpoint?
    private var finished: (@MainActor () -> Void)?
    private var timedOut = false
    private var pendingReports = 0
    private var drawables = 0
    let metrics = MetalFlightMetrics()
    private struct Events<Record>: RandomAccessCollection {
        private var pages = [[Record]]()
        private(set) var endIndex = 0
        let startIndex = 0
        let limit: Int
        let pageSize: Int

        init(limit: Int) {
            self.limit = limit
            pageSize = Swift.min(limit, 65_536)
        }

        var allocatedBytes: Int {
            pages.reduce(pages.capacity * MemoryLayout<[Record]>.stride) {
                $0 + $1.capacity * MemoryLayout<Record>.stride
            }
        }

        subscript(index: Int) -> Record {
            get { pages[index / pageSize][index % pageSize] }
            _modify { yield &pages[index / pageSize][index % pageSize] }
        }

        mutating func append(_ value: Record) {
            precondition(endIndex < limit)
            if endIndex % pageSize == 0 {
                var page = [Record]()
                page.reserveCapacity(Swift.min(pageSize, limit - endIndex))
                pages.append(page)
            }
            pages[endIndex / pageSize].append(value)
            endIndex += 1
        }
    }

    private let limit: Int
    private var ticks: Events<Tick>
    private var completions: Events<Completion>
    private var deliveries: Events<Delivery>
    private var gpuCount = 0
    private var deliveryCount = 0
    private var dropped = 0
    var run = 0
    var name = ""

    init(limit: Int) {
        self.limit = limit
        ticks = Events(limit: limit)
        completions = Events(limit: limit)
        deliveries = Events(limit: limit)
    }

    convenience init?(visits: Int, seconds: TimeInterval, readiness: TimeInterval, peak: Int) {
        guard visits > 0, seconds > 0, readiness >= 0, peak > 0,
              let perVisit = Int(exactly: ((seconds + readiness) * Double(peak)).rounded(.up)),
              perVisit > 0, perVisit <= Int.max / visits else { return nil }
        self.init(limit: visits * perVisit)
    }

    func update(version: Int, hz: Int, latency: Float, requested: Double, afterInput: Double,
                deadline: Double, target: Double, activating: Bool) -> Int? {
        guard ticks.count < limit else { dropped += 1; return nil }
        let id = ticks.count
        ticks.append(Tick(tick: id, run: run, name: name, version: version, hz: hz, latency: latency,
                          requested: requested, afterInput: afterInput, deadline: deadline, target: target,
                          activating: activating))
        return id
    }

    func refuse(_ id: Int?, _ state: State) {
        if let id { ticks[id].state = state }
    }

    func dispatch(_ id: Int?, at stamp: Double) {
        pendingReports += 1
        if let id { ticks[id].dispatched = stamp }
    }

    #if MAC_TAKE_LAB
    func recordRaster(_ raster: MacTakeRaster?, at id: Int?) {
        if let id { ticks[id].takeRaster = raster }
    }

    func measuredTake(_ policy: MacTakePolicy, origin: Double, duration: Double) -> Bool {
        var measured = false
        for tick in ticks where tick.requested >= origin && tick.requested < origin + duration {
            guard tick.hz == 60 else { return false }
            guard let draw = tick.draw else { continue }
            guard let raster = tick.takeRaster, raster.matches(policy, hz: tick.hz, ratio: draw.ratio) else { return false }
            if draw.frame != nil { measured = true }
        }
        return measured
    }
    #endif

    func receive(_ id: Int?, _ draw: Draw, _ snapshot: MetalFlightSnapshot) {
        if draw.frame != nil { drawables += 1 }
        guard let id else { return }
        ticks[id].draw = draw
        ticks[id].state = draw.frame == nil ? .busy : .submitted
        collect(snapshot)
    }

    private func collect(_ snapshot: MetalFlightSnapshot) {
        let gpu = snapshot.completions(after: gpuCount)
        let display = snapshot.deliveries(after: deliveryCount)
        dropped += abs(snapshot.gpuSamples - gpuCount - gpu.count)
        dropped += abs(snapshot.presentationSamples - deliveryCount - display.count)
        gpuCount = snapshot.gpuSamples
        deliveryCount = snapshot.presentationSamples
        for event in gpu {
            guard completions.count < limit else { dropped += 1; continue }
            completions.append(Completion(completion: event.sequence, began: event.began,
                                          gpuStart: event.gpuStart, gpuMs: event.gpu, offscreen: event.offscreen))
        }
        for event in display {
            guard deliveries.count < limit else { dropped += 1; continue }
            deliveries.append(Delivery(delivery: event.sequence, began: event.began, presented: event.time))
        }
    }

    func reported(_ id: Int?, at stamp: Double) {
        if let id { ticks[id].reportEnd = stamp }
        pendingReports -= 1
        if finished != nil { resolve() }
    }

    func drain(until deadline: DispatchTime = .now() + .seconds(1), _ done: @escaping @MainActor () -> Void) {
        finished = done
        cutoff = metrics.observe { [weak self] in self?.resolve() }
        resolve()
        if finished != nil {
            DispatchQueue.main.asyncAfter(deadline: deadline) { [weak self] in self?.resolve(expired: true) }
        }
    }

    private func resolve(expired: Bool = false) {
        guard let finished else { return }
        let snapshot = metrics.snapshot()
        guard expired || (pendingReports == 0 && snapshot.inFlight == 0 && snapshot.presentationSamples >= drawables) else { return }
        self.finished = nil
        timedOut = expired
        let end = metrics.observe(nil)
        terminal = end
        collect(end.snapshot)
        finished()
    }

    private func matched() -> Bool {
        let starts = completions.lazy.filter { !$0.offscreen }.map(\.began).sorted()
        guard starts.count == drawables, starts == deliveries.map(\.began).sorted() else { return false }
        var index = 0
        for tick in ticks {
            guard tick.state != .pending, tick.dispatched == nil || tick.reportEnd != nil else { return false }
            guard tick.state == .submitted else { continue }
            guard index < starts.count, let sent = tick.dispatched, let draw = tick.draw, let committed = draw.committed,
                  sent <= starts[index], starts[index] <= committed,
                  (starts[index] - tick.requested) * 1000 == draw.dispatchMs,
                  index == 0 || starts[index] > starts[index - 1] else { return false }
            index += 1
        }
        return index == drawables
    }

    func write(to url: URL) throws -> Bool {
        try Data().write(to: url)
        guard let cutoff, let terminal else { return false }
        let file = try FileHandle(forWritingTo: url)
        defer { try? file.close() }
        let encoder = JSONEncoder()
        var block = Data()
        func emit<T: Encodable>(_ record: T) throws {
            block.append(try encoder.encode(record))
            block.append(10)
            if block.count >= 262_144 {
                try file.write(contentsOf: block)
                block.removeAll(keepingCapacity: true)
            }
        }
        for tick in ticks { try emit(tick) }
        for event in completions { try emit(event) }
        for event in deliveries { try emit(event) }
        let bytes = ticks.allocatedBytes + completions.allocatedBytes + deliveries.allocatedBytes
        let final = terminal.snapshot
        let complete = !timedOut && pendingReports == 0 && dropped == 0 && final.failed == 0
            && final.invalidPresentations == 0 && final.submitted == final.completed && final.completed == gpuCount
            && deliveryCount == drawables && matched()
        try emit(Footer(ticks: ticks.count, gpu: gpuCount, deliveries: deliveryCount, dropped: dropped,
                        faults: final.failed, storageBytes: bytes, captureEnd: cutoff.time,
                        submittedAtEnd: cutoff.snapshot.submitted, gpuAtEnd: cutoff.snapshot.gpuSamples,
                        deliveriesAtEnd: cutoff.snapshot.presentationSamples, drainEnd: terminal.time,
                        submitted: final.submitted, completed: final.completed, drawables: drawables,
                        pendingReports: pendingReports, invalidPresentations: final.invalidPresentations,
                        timedOut: timedOut, complete: complete))
        try file.write(contentsOf: block)
        try file.synchronize()
        return complete
    }
}
