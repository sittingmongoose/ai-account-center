import Metal
import QuartzCore
import Synchronization

nonisolated struct MetalFlightSnapshot: Sendable {
    struct Timing: Sendable {
        let sequence: Int
        let gpu: Double
        let frame: Double
        let began: Double
        let gpuStart: Double
    }

    private static let history = 16
    private var timings = [Timing]()
    private var stamps = [Double]()
    private(set) var submitted = 0
    private(set) var completed = 0
    private(set) var failed = 0
    private(set) var peakInFlight = 0
    private(set) var busy = 0
    private(set) var lastError: String?
    private(set) var gpuSamples = 0
    private(set) var gpuStartTime = 0.0
    private(set) var gpuEndTime = 0.0
    private(set) var frameMilliseconds = 0.0
    private(set) var presented = 0
    private(set) var skipped = 0
    private(set) var presentedTime = 0.0
    private(set) var previousPresentedTime = 0.0

    var inFlight: Int { submitted - completed }
    var gpuMilliseconds: Double { (gpuEndTime - gpuStartTime) * 1000 }

    func completions(after sequence: Int) -> ArraySlice<Timing> {
        timings.suffix(max(0, gpuSamples - sequence))
    }

    func presentations(after sequence: Int) -> ArraySlice<Double> {
        stamps.suffix(max(0, presented - sequence))
    }

    mutating func recordSubmission() {
        submitted += 1
        peakInFlight = max(peakInFlight, inFlight)
    }

    mutating func recordBusy() {
        busy += 1
    }

    mutating func recordCompletion(start: Double, end: Double, error: String?, began: Double = 0) {
        completed += 1
        if let error {
            failed += 1
            lastError = error
        } else if start.isFinite, start > 0, end.isFinite, end >= start {
            gpuSamples += 1
            let duration = began > 0 && began <= start ? (end - began) * 1000 : 0
            if timings.count == Self.history { timings.removeFirst() }
            timings.append(Timing(sequence: gpuSamples, gpu: (end - start) * 1000, frame: duration, began: began, gpuStart: start))
            if end >= gpuEndTime {
                gpuStartTime = start
                gpuEndTime = end
                frameMilliseconds = duration
            }
        }
    }

    mutating func recordPresentation(_ time: Double) {
        guard time.isFinite, time > 0 else {
            skipped += 1
            return
        }
        presented += 1
        if stamps.count == Self.history { stamps.removeFirst() }
        stamps.append(time)
        if time > presentedTime {
            previousPresentedTime = presentedTime
            presentedTime = time
        } else if time < presentedTime, time > previousPresentedTime {
            previousPresentedTime = time
        }
    }
}

nonisolated struct PresentedFrames {
    private var entries = Array(repeating: (time: 0.0, id: 0), count: 16)
    private var next = 0

    mutating func record(_ id: Int, at time: Double) {
        guard id > 0, time.isFinite, time > 0 else { return }
        entries[next] = (time, id)
        next = (next + 1) % entries.count
    }

    func frame(at time: Double) -> Int {
        var best = (time: 0.0, id: 0)
        for entry in entries where entry.time <= time {
            if entry.time > best.time || (entry.time == best.time && entry.id > best.id) {
                best = entry
            }
        }
        return best.id
    }
}

nonisolated final class MetalFlightMetrics: Sendable {
    private struct State {
        var occupied = 0
        var next = 0
        var snapshot = MetalFlightSnapshot()
        var frames = PresentedFrames()
    }

    private let state = Mutex(State())

    func snapshot() -> MetalFlightSnapshot {
        state.withLock { $0.snapshot }
    }

    fileprivate func acquire() -> Int? {
        state.withLock { value in
            for _ in 0..<MetalFlights.capacity {
                let slot = value.next
                value.next = (slot + 1) % MetalFlights.capacity
                if value.occupied & (1 << slot) == 0 {
                    value.occupied |= 1 << slot
                    return slot
                }
            }
            value.snapshot.recordBusy()
            return nil
        }
    }

    fileprivate func abort(_ slot: Int) {
        state.withLock { $0.occupied &= ~(1 << slot) }
    }

    fileprivate func submit() {
        state.withLock { $0.snapshot.recordSubmission() }
    }

    fileprivate func complete(_ slot: Int, feedback: any MTL4CommitFeedback, began: Double) {
        let error = feedback.error?.localizedDescription
        let start = feedback.gpuStartTime
        let end = feedback.gpuEndTime
        state.withLock {
            $0.snapshot.recordCompletion(start: start, end: end, error: error, began: began)
            $0.occupied &= ~(1 << slot)
        }
    }

    func frame(at time: Double) -> Int {
        state.withLock { $0.frames.frame(at: time) }
    }

    fileprivate func present(_ time: Double, id: Int) {
        state.withLock {
            $0.frames.record(id, at: time)
            $0.snapshot.recordPresentation(time)
        }
    }
}

nonisolated final class MetalFlight {
    fileprivate let began: Double
    fileprivate(set) var committed = 0.0
    let slot: Int
    let commandBuffer: any MTL4CommandBuffer
    let residency: any MTLResidencySet
    fileprivate var retained: [Any] = []

    fileprivate init(began: Double, slot: Int, commandBuffer: any MTL4CommandBuffer, residency: any MTLResidencySet) {
        self.began = began
        self.slot = slot
        self.commandBuffer = commandBuffer
        self.residency = residency
    }

    func keep(_ object: Any) {
        retained.append(object)
    }
}

nonisolated final class MetalFlights {
    enum Failure: Error {
        case unavailable
        case invalidFlight
        case incompatibleDrawable
    }

    private struct Slot {
        let allocator: any MTL4CommandAllocator
        var commandBuffer: any MTL4CommandBuffer
        var stale = false
        let residency: any MTLResidencySet
        var recording: MetalFlight?

        init(device: any MTLDevice) throws {
            guard let allocator = device.makeCommandAllocator(),
                  let commandBuffer = device.makeCommandBuffer() else { throw Failure.unavailable }
            self.allocator = allocator
            self.commandBuffer = commandBuffer
            residency = try device.makeResidencySet(descriptor: MTLResidencySetDescriptor())
        }
    }

    private struct Lifetime: @unchecked Sendable {
        let queue: any MTL4CommandQueue
        let slot: Slot
        let retained: [Any]
    }

    fileprivate static let capacity = 3
    private let queue: any MTL4CommandQueue
    private var layerResidency: (any MTLResidencySet)?
    private var slots: [Slot]
    let metrics = MetalFlightMetrics()

    convenience init(device: any MTLDevice) throws {
        guard device.supportsFamily(.metal4), let queue = device.makeMTL4CommandQueue() else {
            throw Failure.unavailable
        }
        try self.init(queue: queue)
    }

    init(queue: any MTL4CommandQueue) throws {
        self.queue = queue
        slots = try (0..<Self.capacity).map { _ in try Slot(device: queue.device) }
    }

    deinit {
        if let layerResidency { queue.removeResidencySet(layerResidency) }
        for slot in slots where slot.recording != nil {
            slot.commandBuffer.endCommandBuffer()
        }
    }

    func snapshot() -> MetalFlightSnapshot {
        metrics.snapshot()
    }

    func retireEffects() {
        for slot in slots.indices { slots[slot].stale = true }
    }

    func begin(at start: Double = CACurrentMediaTime(), replacingEffects: Bool = false) throws -> MetalFlight? {
        guard let index = metrics.acquire() else { return nil }
        if replacingEffects { retireEffects() }
        if slots[index].stale {
            guard let buffer = queue.device.makeCommandBuffer() else {
                metrics.abort(index)
                throw Failure.unavailable
            }
            slots[index].commandBuffer = buffer
            slots[index].stale = false
        }
        let slot = slots[index]
        slot.allocator.reset()
        slot.commandBuffer.beginCommandBuffer(allocator: slot.allocator)
        let flight = MetalFlight(began: start, slot: index, commandBuffer: slot.commandBuffer, residency: slot.residency)
        slots[index].recording = flight
        return flight
    }

    func abort(_ flight: MetalFlight) {
        guard slots[flight.slot].recording === flight else { return }
        flight.commandBuffer.endCommandBuffer()
        flight.residency.removeAllAllocations()
        flight.residency.commit()
        slots[flight.slot].recording = nil
        flight.retained = []
        metrics.abort(flight.slot)
    }

    func submit(_ flight: MetalFlight, drawable: (any CAMetalDrawable)? = nil, frameID: Int = 0,
                completed: (@Sendable (Bool) -> Void)? = nil) throws {
        let index = flight.slot
        guard slots[index].recording === flight else { throw Failure.invalidFlight }
        if let drawable {
            let layer = drawable.layer
            guard drawable.texture.device === queue.device, layer.device === queue.device else {
                abort(flight)
                throw Failure.incompatibleDrawable
            }
            let layerSet = layer.residencySet
            if layerSet !== layerResidency {
                if let layerResidency { queue.removeResidencySet(layerResidency) }
                queue.addResidencySet(layerSet)
                layerResidency = layerSet
            }
            flight.keep(layerSet)
            flight.keep(drawable)
            drawable.addPresentedHandler { [metrics] in metrics.present($0.presentedTime, id: frameID) }
        }
        flight.residency.commit()
        flight.commandBuffer.useResidencySet(flight.residency)
        flight.commandBuffer.endCommandBuffer()
        slots[index].recording = nil
        let lifetime = Lifetime(queue: queue, slot: slots[index], retained: flight.retained)
        flight.retained = []
        let options = MTL4CommitOptions()
        options.addFeedbackHandler { [metrics, began = flight.began] feedback in
            withExtendedLifetime(lifetime) {
                lifetime.slot.residency.removeAllAllocations()
                lifetime.slot.residency.commit()
                metrics.complete(index, feedback: feedback, began: began)
            }
            completed?(feedback.error == nil)
        }
        metrics.submit()
        if let drawable { queue.waitForDrawable(drawable) }
        let commands = [flight.commandBuffer]
        flight.committed = CACurrentMediaTime()
        queue.commit(commands, options: options)
        if let drawable {
            queue.signalDrawable(drawable)
            drawable.present()
        }
    }
}
